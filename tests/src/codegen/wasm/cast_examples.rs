// Small programs that lean on `expr as T`, compiled, run under wasmtime and
// compared with Rust (#559).
//
// `cast.rs` covers the conversion operator systematically, pair by pair. The
// programs here are the other half: checksums, hashes, pixel formats, fixed
// point, fees, dates, wire formats — code a user would write, where conversions
// of several widths and both signednesses meet loops, arrays, structs, calls
// and each other in one body.
//
// Every expected value comes from a Rust reference beside the program, written
// against Rust's own integers and, where the standard library has the answer
// (`to_string`, `from_le_bytes`, `midpoint`, `isqrt`, `u128` products), against
// that rather than a transcription of the program under test. A reference
// returns `None` where a checked conversion or operator must trap, and the trap
// is asserted by kind, so a machine trap does not pass for a guard.

#[cfg(test)]
mod cast_example_tests {
    use crate::utils::wasm_codegen;
    use wasmtime::{Engine, Instance, Module, Store, Trap, WasmParams, WasmResults};

    /// Where the tests place an array argument. An array parameter is a pointer
    /// into the module's memory, and the stack grows down from the top of the
    /// page, so the low addresses are free.
    const ARRAY_AT: u32 = 1024;

    /// Pseudo-random vectors run per program, beside its boundary values.
    const STREAM: usize = 200;

    const U8_EDGES: [u8; 7] = [0, 1, 2, 127, 128, 254, 255];
    const U16_EDGES: [u16; 8] = [0, 1, 255, 256, 32_767, 32_768, 65_534, 65_535];
    const I16_EDGES: [i16; 9] = [i16::MIN, -32_767, -256, -1, 0, 1, 255, 32_766, i16::MAX];
    const U32_EDGES: [u32; 10] = [
        0,
        1,
        255,
        256,
        65_535,
        65_536,
        i32::MAX as u32,
        1 << 31,
        u32::MAX - 1,
        u32::MAX,
    ];
    const I32_EDGES: [i32; 11] =
        [i32::MIN, i32::MIN + 1, -65_536, -129, -1, 0, 1, 128, 65_535, i32::MAX - 1, i32::MAX];
    const U64_EDGES: [u64; 10] = [
        0,
        1,
        255,
        65_536,
        i32::MAX as u64,
        u32::MAX as u64,
        1 << 32,
        i64::MAX as u64,
        1 << 63,
        u64::MAX,
    ];
    const I64_EDGES: [i64; 12] = [
        i64::MIN,
        i64::MIN + 1,
        i32::MIN as i64 - 1,
        i32::MIN as i64,
        -1,
        0,
        1,
        i32::MAX as i64,
        i32::MAX as i64 + 1,
        u32::MAX as i64,
        u32::MAX as i64 + 1,
        i64::MAX,
    ];

    /// A deterministic xorshift64 stream. Each draw keeps a random number of
    /// its high bits, so small magnitudes come up as often as large ones.
    struct Stream(u64);

    impl Stream {
        fn new(seed: u64) -> Self {
            Self(seed ^ 0x9E37_79B9_7F4A_7C15)
        }

        fn raw(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn u64(&mut self) -> u64 {
            let shift = self.raw() % 64;
            self.raw() >> shift
        }

        fn i64(&mut self) -> i64 {
            let shift = self.raw() % 64;
            (self.raw() as i64) >> shift
        }

        fn u32(&mut self) -> u32 {
            let shift = self.raw() % 32;
            (self.raw() >> 32) as u32 >> shift
        }

        fn i32(&mut self) -> i32 {
            let shift = self.raw() % 32;
            (self.raw() >> 32) as i32 >> shift
        }

        fn u16(&mut self) -> u16 {
            (self.raw() >> 48) as u16
        }

        fn i16(&mut self) -> i16 {
            self.u16() as i16
        }

        fn u8(&mut self) -> u8 {
            (self.raw() >> 56) as u8
        }
    }

    /// Every ordered pair of two edge lists.
    fn pairs<A: Copy, B: Copy>(a: &[A], b: &[B]) -> Vec<(A, B)> {
        a.iter()
            .flat_map(|&x| b.iter().map(move |&y| (x, y)))
            .collect()
    }

    /// A compiled program and how many of its calls returned and trapped.
    struct Program {
        store: Store<()>,
        instance: Instance,
        returned: usize,
        trapped: usize,
    }

    impl Program {
        fn new(source: &str) -> Self {
            let wasm = wasm_codegen(source);
            inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("invalid module: {e}"));
            let engine = Engine::default();
            let module =
                Module::new(&engine, &wasm).unwrap_or_else(|e| panic!("module build: {e}"));
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[])
                .unwrap_or_else(|e| panic!("instantiate: {e}"));
            Self { store, instance, returned: 0, trapped: 0 }
        }

        /// Places the little-endian bytes of an array argument at [`ARRAY_AT`].
        fn place(&mut self, bytes: &[u8]) {
            self.instance
                .get_memory(&mut self.store, "memory")
                .expect("the module exports its memory")
                .write(&mut self.store, ARRAY_AT as usize, bytes)
                .expect("the array fits in memory");
        }

        /// Calls `name` and compares it with the reference: `Some` is the value
        /// it must return, `None` says a guard must trap. A trap abandons the
        /// callee's frame, so the stack pointer is put back after one; the many
        /// trapping calls of a test would otherwise run the stack down.
        fn check<P, R>(&mut self, name: &str, args: P, expected: Option<R>)
        where
            P: WasmParams + std::fmt::Debug + Copy,
            R: WasmResults + std::fmt::Debug + PartialEq,
        {
            let f = self
                .instance
                .get_typed_func::<P, R>(&mut self.store, name)
                .unwrap_or_else(|e| panic!("get {name}: {e}"));
            let stack = self.instance.get_global(&mut self.store, "__stack_pointer");
            let top = stack.map(|global| global.get(&mut self.store));
            let outcome = f.call(&mut self.store, args);
            if let (Err(_), Some(global), Some(top)) = (&outcome, stack, top) {
                global.set(&mut self.store, top).expect("`__stack_pointer` is mutable");
            }
            match (outcome, expected) {
                (Ok(got), Some(expected)) => {
                    assert_eq!(got, expected, "{name} {args:?}");
                    self.returned += 1;
                }
                (Ok(got), None) => panic!("{name} {args:?} must trap, returned {got:?}"),
                (Err(error), Some(expected)) => {
                    panic!("{name} {args:?} must return {expected:?}, trapped: {error}")
                }
                (Err(error), None) => {
                    let trap = error
                        .downcast_ref::<Trap>()
                        .unwrap_or_else(|| panic!("{name} {args:?} failed without a trap: {error}"));
                    assert_eq!(
                        *trap,
                        Trap::UnreachableCodeReached,
                        "{name} {args:?} must trap through a guard, not through the machine"
                    );
                    self.trapped += 1;
                }
            }
        }

        /// The vectors reached only results: the program never traps.
        fn never_trapped(&self) {
            assert!(self.returned > 0, "no call returned");
            assert_eq!(self.trapped, 0, "the reference expects no trap");
        }

        /// The vectors reached both outcomes, so neither half was vacuous.
        fn returned_and_trapped(&self) {
            assert!(self.returned > 0, "no call returned");
            assert!(self.trapped > 0, "no call trapped");
        }
    }

    // --- checksums and hashes ---

    #[test]
    fn fletcher16_and_adler32_checksums() {
        let mut p = Program::new(
            r#"
            pub fn fletcher16(data: [u8; 16]) -> u16 {
                let mut lo: u16 = 0;
                let mut hi: u16 = 0;
                let mut i: u32 = 0;
                loop i < 16 {
                    lo = (lo + data[i] as u16) % 255;
                    hi = (hi + lo) % 255;
                    i = i + 1;
                }
                return (hi as u32 * 256 + lo as u32) as u16;
            }

            pub fn adler32(data: [u8; 16], len: u8) -> u32 {
                let mut a: u32 = 1;
                let mut b: u32 = 0;
                let mut i: u8 = 0;
                loop i < len && i < 16 {
                    a = (a + data[i] as u32) % 65521;
                    b = (b + a) % 65521;
                    i = i + 1;
                }
                return (b << 16) | a;
            }
            "#,
        );
        let mut stream = Stream::new(1);
        let mut inputs = vec![[0u8; 16], [255; 16], *b"Wikipedia\0\0\0\0\0\0\0"];
        inputs.extend((0..STREAM).map(|_| std::array::from_fn(|_| stream.u8())));
        for data in inputs {
            p.place(&data);
            let (lo, hi) = data.iter().fold((0u64, 0u64), |(lo, hi), &b| {
                let lo = lo + u64::from(b);
                (lo, hi + lo)
            });
            p.check("fletcher16", ARRAY_AT, Some((hi % 255 * 256 + lo % 255) as u32));
            for len in [0u8, 1, 9, 15, 16, 200] {
                let used = &data[..usize::from(len).min(16)];
                let (a, b) = used.iter().fold((1u64, 0u64), |(a, b), &x| {
                    let a = a + u64::from(x);
                    (a, b + a)
                });
                let expected = (b % 65_521 * 65_536 + a % 65_521) as u32;
                p.check("adler32", (ARRAY_AT, u32::from(len)), Some(expected));
            }
        }
        p.place(b"Wikipedia\0\0\0\0\0\0\0");
        p.check("adler32", (ARRAY_AT, 9u32), Some(0x11E6_0398u32));
        p.never_trapped();
    }

    #[test]
    fn fnv1a_hash_of_an_integer_key() {
        let mut p = Program::new(
            r#"
            const OFFSET: u64 = 14695981039346656037;
            const PRIME: u64 = 1099511628211;

            pub fn fnv1a(key: u32) -> u64 {
                let mut h: u64 = OFFSET;
                let mut rest: u32 = key;
                let mut i: u8 = 0;
                loop i < 4 {
                    let octet: u8 = wrapping(rest as u8);
                    h = wrapping((h ^ octet as u64) * PRIME);
                    rest = rest >> 8;
                    i = i + 1;
                }
                return h;
            }

            pub fn folded(key: u32) -> u32 {
                let h: u64 = fnv1a(key);
                return wrapping((h ^ (h >> 32)) as u32);
            }

            pub fn bucket(key: u32, buckets: u16) -> u16 {
                if buckets == 0 { return 0; }
                return (fnv1a(key) % buckets as u64) as u16;
            }
            "#,
        );
        fn reference(key: u32) -> u64 {
            key.to_le_bytes().iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
            })
        }
        let mut stream = Stream::new(2);
        let mut keys = U32_EDGES.to_vec();
        keys.extend((0..STREAM).map(|_| stream.u32()));
        for key in keys {
            let h = reference(key);
            p.check("fnv1a", key, Some(h));
            p.check("folded", key, Some((h >> 32) as u32 ^ h as u32));
            for buckets in U16_EDGES {
                let expected = h.checked_rem(u64::from(buckets)).unwrap_or(0);
                p.check("bucket", (key, u32::from(buckets)), Some(expected as u32));
            }
        }
        p.never_trapped();
    }

    #[test]
    fn crc16_ccitt_fed_a_byte_at_a_time() {
        let mut p = Program::new(
            r#"
            fn step(crc: u16, octet: u8) -> u16 {
                let mut c: u16 = crc ^ (octet as u16 << 8);
                let mut bit: i32 = 0;
                loop bit < 8 {
                    if c >= 32768 { c = (c << 1) ^ 4129; } else { c = c << 1; }
                    bit = bit + 1;
                }
                return c;
            }

            pub fn crc16(message: u64) -> u16 {
                let mut crc: u16 = 65535;
                let mut shift: u64 = 64;
                loop shift > 0 {
                    shift = shift - 8;
                    crc = step(crc, wrapping((message >> shift) as u8));
                }
                return crc;
            }
            "#,
        );
        fn reference(message: u64) -> u32 {
            let mut crc = 0xFFFFu32;
            for i in (0..64).rev() {
                let feedback = (crc >> 15) ^ (message >> i) as u32 & 1;
                crc = (crc << 1) & 0xFFFF;
                if feedback == 1 {
                    crc ^= 0x1021;
                }
            }
            crc
        }
        let mut stream = Stream::new(3);
        let mut messages = U64_EDGES.to_vec();
        messages.extend((0..STREAM).map(|_| stream.u64()));
        for message in messages {
            p.check("crc16", message, Some(reference(message)));
        }
        p.never_trapped();
    }

    #[test]
    fn internet_checksum_folds_its_carries() {
        let mut p = Program::new(
            r#"
            pub fn checksum(words: [u16; 10]) -> u16 {
                let mut sum: u32 = 0;
                let mut i: i32 = 0;
                loop i < 10 {
                    sum = sum + words[i] as u32;
                    i = i + 1;
                }
                loop sum > 65535 {
                    sum = (sum & 65535) + (sum >> 16);
                }
                return ~(sum as u16);
            }
            "#,
        );
        let ipv4 = [
            0x4500u16, 0x0073, 0x0000, 0x4000, 0x4011, 0x0000, 0xC0A8, 0x0001, 0xC0A8, 0x00C7,
        ];
        let mut stream = Stream::new(4);
        let mut headers = vec![[0u16; 10], [65_535; 10], ipv4];
        headers.extend((0..STREAM).map(|_| std::array::from_fn(|_| stream.u16())));
        for words in headers {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            p.place(&bytes);
            let total: u32 = words.iter().map(|&w| u32::from(w)).sum();
            let ones_complement = if total == 0 { 0 } else { (total - 1) % 65_535 + 1 };
            p.check("checksum", ARRAY_AT, Some(65_535 - ones_complement));
        }
        let bytes: Vec<u8> = ipv4.iter().flat_map(|w| w.to_le_bytes()).collect();
        p.place(&bytes);
        p.check("checksum", ARRAY_AT, Some(0xB861u32));
        p.never_trapped();
    }

    // --- pixels ---

    #[test]
    fn rgba_channels_pack_unpack_and_swap() {
        let mut p = Program::new(
            r#"
            struct Rgba { r: u8; g: u8; b: u8; a: u8; }

            fn unpack(pixel: u32) -> Rgba {
                return Rgba {
                    r: wrapping((pixel >> 24) as u8),
                    g: wrapping((pixel >> 16) as u8),
                    b: wrapping((pixel >> 8) as u8),
                    a: wrapping(pixel as u8)
                };
            }

            pub fn pack(r: u8, g: u8, b: u8, a: u8) -> u32 {
                return (r as u32 << 24) | (g as u32 << 16) | (b as u32 << 8) | a as u32;
            }

            pub fn to_bgra(pixel: u32) -> u32 {
                let c: Rgba = unpack(pixel);
                return pack(c.b, c.g, c.r, c.a);
            }

            pub fn gray(pixel: u32) -> u8 {
                let c: Rgba = unpack(pixel);
                return ((c.r as u32 * 77 + c.g as u32 * 150 + c.b as u32 * 29) >> 8) as u8;
            }
            "#,
        );
        let mut stream = Stream::new(5);
        let mut pixels = U32_EDGES.to_vec();
        pixels.extend([0xFF80_01FE, 0x0102_0304, 0x8080_8080]);
        pixels.extend((0..STREAM).map(|_| stream.u32()));
        for pixel in pixels {
            let [r, g, b, a] = pixel.to_be_bytes();
            let args = (u32::from(r), u32::from(g), u32::from(b), u32::from(a));
            p.check("pack", args, Some(pixel));
            p.check("to_bgra", pixel, Some(u32::from_be_bytes([b, g, r, a])));
            p.check("gray", pixel, Some((args.0 * 77 + args.1 * 150 + args.2 * 29) / 256));
        }
        p.never_trapped();
    }

    #[test]
    fn alpha_blend_rounds_to_the_nearest_level() {
        let mut p = Program::new(
            r#"
            pub fn blend(src: u8, dst: u8, alpha: u8) -> u8 {
                let over: u32 = src as u32 * alpha as u32;
                let under: u32 = dst as u32 * (255 - alpha) as u32;
                return ((over + under + 127) / 255) as u8;
            }
            "#,
        );
        for (src, dst) in pairs(&U8_EDGES, &U8_EDGES) {
            for alpha in 0..=255u32 {
                let (s, d, t) = (f64::from(src), f64::from(dst), f64::from(alpha) / 255.0);
                let expected = (s * t + d * (1.0 - t)).round() as u32;
                p.check("blend", (u32::from(src), u32::from(dst), alpha), Some(expected));
            }
        }
        p.never_trapped();
    }

    #[test]
    fn rgb565_round_trip_replicates_the_high_bits() {
        let mut p = Program::new(
            r#"
            pub fn to_565(r: u8, g: u8, b: u8) -> u16 {
                return ((r >> 3) as u16 << 11) | ((g >> 2) as u16 << 5) | (b >> 3) as u16;
            }

            fn widen5(v: u8) -> u8 { return (v << 3) | (v >> 2); }
            fn widen6(v: u8) -> u8 { return (v << 2) | (v >> 4); }

            pub fn from_565(c: u16) -> u32 {
                let r: u8 = widen5((c >> 11) as u8);
                let g: u8 = widen6(((c >> 5) & 63) as u8);
                let b: u8 = widen5((c & 31) as u8);
                return (r as u32 << 16) | (g as u32 << 8) | b as u32;
            }
            "#,
        );
        for c in 0..=65_535u32 {
            let (r, g, b) = (c / 2048, c / 32 % 64, c % 32);
            let (r8, g8, b8) = (r * 8 + r / 4, g * 4 + g / 16, b * 8 + b / 4);
            p.check("from_565", c, Some(r8 * 65_536 + g8 * 256 + b8));
            p.check("to_565", (r8, g8, b8), Some(c));
        }
        p.never_trapped();
    }

    // --- fixed point and money ---

    #[test]
    fn q16_fixed_point_widens_and_narrows_back() {
        let mut p = Program::new(
            r#"
            pub fn q16_mul(a: i32, b: i32) -> i32 {
                return ((a as i64 * b as i64) >> 16) as i32;
            }

            pub fn q16_div(a: i32, b: i32) -> i32 {
                if b == 0 { return 0; }
                return (a as i64 * 65536 / b as i64) as i32;
            }

            pub fn q16_floor(x: i32) -> i16 { return (x >> 16) as i16; }

            pub fn q16_from(whole: i16) -> i32 { return whole as i32 * 65536; }
            "#,
        );
        let mut stream = Stream::new(6);
        let mut inputs = pairs(&I32_EDGES, &I32_EDGES);
        inputs.extend((0..STREAM).map(|_| (stream.i32(), stream.i32())));
        for (a, b) in inputs {
            let product = (i128::from(a) * i128::from(b)).div_euclid(65_536);
            p.check("q16_mul", (a, b), i32::try_from(product).ok());
            let quotient = (i128::from(a) * 65_536).checked_div(i128::from(b)).unwrap_or(0);
            p.check("q16_div", (a, b), i32::try_from(quotient).ok());
            p.check("q16_floor", a, Some(a.div_euclid(65_536)));
        }
        for whole in I16_EDGES {
            p.check("q16_from", i32::from(whole), Some(i32::from(whole) * 65_536));
        }
        p.returned_and_trapped();
    }

    #[test]
    fn q15_audio_gain_saturates() {
        let mut p = Program::new(
            r#"
            fn saturate(x: i32) -> i16 {
                if x > 32767 { return 32767; }
                if x < -32768 { return -32768; }
                return x as i16;
            }

            pub fn gain(sample: i16, factor: i16) -> i16 {
                return saturate((sample as i32 * factor as i32) >> 15);
            }

            pub fn mix(a: i16, b: i16) -> i16 {
                return saturate(a as i32 + b as i32);
            }
            "#,
        );
        let mut stream = Stream::new(7);
        let mut inputs = pairs(&I16_EDGES, &I16_EDGES);
        inputs.extend((0..STREAM).map(|_| (stream.i16(), stream.i16())));
        for (a, b) in inputs {
            let args = (i32::from(a), i32::from(b));
            let scaled = (i64::from(a) * i64::from(b)).div_euclid(32_768);
            p.check("gain", args, Some(scaled.clamp(-32_768, 32_767) as i32));
            p.check("mix", args, Some(i32::from(a.saturating_add(b))));
        }
        p.never_trapped();
    }

    #[test]
    fn basis_point_fee_and_percentage() {
        let mut p = Program::new(
            r#"
            pub fn fee(amount: u32, bps: u16) -> u32 {
                return (amount as u64 * bps as u64 / 10000) as u32;
            }

            pub fn after_fee(amount: u32, bps: u16) -> u32 {
                return amount - fee(amount, bps);
            }

            pub fn percent(part: u32, whole: u32) -> u8 {
                if whole == 0 { return 0; }
                return (part as u64 * 100 / whole as u64) as u8;
            }
            "#,
        );
        let mut stream = Stream::new(8);
        let rates = [0u16, 1, 30, 9_999, 10_000, 10_001, 65_535];
        let mut fees = pairs(&U32_EDGES, &rates);
        fees.extend((0..STREAM).map(|_| (stream.u32(), stream.u16())));
        for (amount, bps) in fees {
            let exact = u128::from(amount) * u128::from(bps) / 10_000;
            let args = (amount, u32::from(bps));
            let fee = u32::try_from(exact).ok();
            p.check("fee", args, fee);
            p.check("after_fee", args, fee.and_then(|fee| amount.checked_sub(fee)));
        }
        let mut shares = pairs(&U32_EDGES, &U32_EDGES);
        shares.extend((0..STREAM).map(|_| (stream.u32(), stream.u32())));
        for (part, whole) in shares {
            let exact = (u128::from(part) * 100).checked_div(u128::from(whole)).unwrap_or(0);
            p.check("percent", (part, whole), u8::try_from(exact).ok().map(u32::from));
        }
        p.returned_and_trapped();
    }

    #[test]
    fn invoice_line_totals_through_struct_fields() {
        let mut p = Program::new(
            r#"
            struct Line {
                cents: u32;
                quantity: u16;
                discount: i8;

                fn total(self) -> i64 {
                    let gross: i64 = self.cents as i64 * self.quantity as i64;
                    return gross - gross * self.discount as i64 / 100;
                }
            }

            pub fn total(cents: u32, quantity: u16, discount: i8) -> u32 {
                let line: Line = Line { cents: cents, quantity: quantity, discount: discount };
                return line.total() as u32;
            }
            "#,
        );
        let mut stream = Stream::new(9);
        let mut lines: Vec<(u32, u16, i8)> = vec![
            (1_999, 3, 10),
            (100, 1, 100),
            (100, 1, 101),
            (100, 1, 127),
            (u32::MAX, 1, 0),
            (u32::MAX, 1, -1),
            (u32::MAX, u16::MAX, 100),
            (65_536, 65_535, 0),
            (65_536, 65_535, -128),
        ];
        lines.extend((0..STREAM).map(|_| (stream.u32(), stream.u16() >> 6, stream.u8() as i8)));
        for (cents, quantity, discount) in lines {
            let gross = i128::from(cents) * i128::from(quantity);
            let net = gross - gross * i128::from(discount) / 100;
            p.check(
                "total",
                (cents, u32::from(quantity), i32::from(discount)),
                u32::try_from(net).ok(),
            );
        }
        p.returned_and_trapped();
    }

    // --- narrowing by hand ---

    #[test]
    fn clamp_then_narrow_never_traps() {
        let mut p = Program::new(
            r#"
            pub fn clamp_u8(x: i32) -> u8 {
                if x < 0 { return 0; }
                if x > 255 { return 255; }
                return x as u8;
            }

            pub fn clamp_i32(x: i64) -> i32 {
                let mut y: i64 = x;
                if y > 2147483647 { y = 2147483647; }
                if y < -2147483648 { y = -2147483648; }
                return y as i32;
            }

            pub fn clamp_signed(x: u64) -> i64 {
                let top: u64 = 9223372036854775807;
                if x > top { return top as i64; }
                return x as i64;
            }
            "#,
        );
        let mut stream = Stream::new(10);
        for x in I32_EDGES.into_iter().chain([254, 255, 256, 257]) {
            p.check("clamp_u8", x, Some(x.clamp(0, 255) as u32));
        }
        for x in I64_EDGES {
            p.check("clamp_i32", x, Some(x.clamp(-(1 << 31), (1 << 31) - 1) as i32));
        }
        for x in U64_EDGES {
            p.check("clamp_signed", x, Some(i64::try_from(x).unwrap_or(i64::MAX)));
        }
        for _ in 0..STREAM {
            let (a, b, c) = (stream.i32(), stream.i64(), stream.u64());
            p.check("clamp_u8", a, Some(a.clamp(0, 255) as u32));
            p.check("clamp_i32", b, Some(b.clamp(-(1 << 31), (1 << 31) - 1) as i32));
            p.check("clamp_signed", c, Some(i64::try_from(c).unwrap_or(i64::MAX)));
        }
        p.never_trapped();
    }

    #[test]
    fn fits_test_by_round_trip() {
        let mut p = Program::new(
            r#"
            pub fn fits_i8(x: i64) -> bool { return wrapping(x as i8) as i64 == x; }
            pub fn fits_u16(x: i64) -> bool { return wrapping(x as u16) as i64 == x; }
            pub fn fits_u32(x: u64) -> bool { return wrapping(x as u32) as u64 == x; }

            pub fn narrow_or(x: i64, fallback: i8) -> i8 {
                if fits_i8(x) { return x as i8; }
                return fallback;
            }
            "#,
        );
        let mut stream = Stream::new(11);
        let mut inputs = I64_EDGES.to_vec();
        inputs.extend([-129, -128, 127, 128, 255, 256, 65_535, 65_536]);
        inputs.extend((0..STREAM).map(|_| stream.i64()));
        for x in inputs {
            p.check("fits_i8", x, Some(i32::from(i8::try_from(x).is_ok())));
            p.check("fits_u16", x, Some(i32::from(u16::try_from(x).is_ok())));
            let u = x as u64;
            p.check("fits_u32", u, Some(i32::from(u32::try_from(u).is_ok())));
            p.check("narrow_or", (x, -7i32), Some(i32::from(i8::try_from(x).unwrap_or(-7))));
        }
        p.never_trapped();
    }

    // --- bits ---

    #[test]
    fn sign_and_zero_extension_of_packed_fields() {
        let mut p = Program::new(
            r#"
            pub fn low_signed(word: u32) -> i32 { return wrapping(word as i8) as i32; }
            pub fn low_unsigned(word: u32) -> i32 { return wrapping(word as u8) as i32; }
            pub fn high_half(word: u32) -> i64 { return wrapping((word >> 16) as i16) as i64; }

            pub fn i_type_immediate(instruction: u32) -> i32 {
                return wrapping(instruction as i32) >> 20;
            }

            pub fn branch_target(pc: u32, instruction: u32) -> u32 {
                return (pc as i64 + i_type_immediate(instruction) as i64) as u32;
            }
            "#,
        );
        let mut stream = Stream::new(12);
        let mut words = U32_EDGES.to_vec();
        words.extend([0x7F, 0x80, 0x8000_7FFF, 0xFFF0_0013, 0x7FF0_0013, 0x8000_0013]);
        words.extend((0..STREAM).map(|_| stream.u32()));
        for word in words {
            let bytes = word.to_le_bytes();
            p.check("low_signed", word, Some(i32::from(i8::from_le_bytes([bytes[0]]))));
            p.check("low_unsigned", word, Some(i32::from(bytes[0])));
            let high = i16::from_le_bytes([bytes[2], bytes[3]]);
            p.check("high_half", word, Some(i64::from(high)));
            let field = i32::from(word.to_be_bytes()[0]) * 16 + i32::from(bytes[2] >> 4);
            let immediate = if field >= 2048 { field - 4096 } else { field };
            p.check("i_type_immediate", word, Some(immediate));
            for pc in [0u32, 4, 2047, 2048, 0x8000_0000, u32::MAX - 2046, u32::MAX] {
                p.check("branch_target", (pc, word), pc.checked_add_signed(immediate));
            }
        }
        p.returned_and_trapped();
    }

    #[test]
    fn zigzag_maps_small_magnitudes_to_small_codes() {
        let mut p = Program::new(
            r#"
            pub fn encode(n: i32) -> u32 {
                return wrapping(((n << 1) ^ (n >> 31)) as u32);
            }

            pub fn decode(code: u32) -> i32 {
                let half: i32 = (code >> 1) as i32;
                if (code & 1) == 1 { return ~half; }
                return half;
            }

            pub fn encode_wide(n: i64) -> u64 {
                if n < 0 { return (-(n + 1)) as u64 * 2 + 1; }
                return n as u64 * 2;
            }
            "#,
        );
        let mut stream = Stream::new(13);
        let mut inputs: Vec<i64> = I64_EDGES.to_vec();
        inputs.extend(I32_EDGES.map(i64::from));
        inputs.extend((0..STREAM).map(|_| stream.i64()));
        inputs.extend((0..STREAM).map(|_| i64::from(stream.i32())));
        for n in inputs {
            let wide = i128::from(n);
            let code = if wide < 0 { -2 * wide - 1 } else { 2 * wide };
            p.check("encode_wide", n, Some(u64::try_from(code).expect("every code fits")));
            if let Ok(narrow) = i32::try_from(n) {
                let code = u32::try_from(code).expect("every code fits");
                p.check("encode", narrow, Some(code));
                p.check("decode", code, Some(narrow));
            }
        }
        p.never_trapped();
    }

    #[test]
    fn little_endian_bytes_assemble_at_every_width() {
        let mut p = Program::new(
            r#"
            pub fn read_u64(bytes: [u8; 8]) -> u64 {
                let mut value: u64 = 0;
                let mut i: i32 = 8;
                loop i > 0 {
                    i = i - 1;
                    if i >= 0 && i < 8 { value = (value << 8) | bytes[i] as u64; }
                }
                return value;
            }

            pub fn read_i32(bytes: [u8; 8]) -> i32 {
                return bytes[0] as i32
                    | (bytes[1] as i32 << 8)
                    | (bytes[2] as i32 << 16)
                    | (wrapping(bytes[3] as i8) as i32 << 24);
            }

            pub fn read_i16(bytes: [u8; 8]) -> i16 {
                return wrapping((bytes[0] as u16 | (bytes[1] as u16 << 8)) as i16);
            }

            pub fn write_byte(value: i64, index: u8) -> u8 {
                if index > 7 { return 0; }
                return wrapping((value >> (index as i64 * 8)) as u8);
            }
            "#,
        );
        let mut stream = Stream::new(14);
        let mut values = U64_EDGES.to_vec();
        values.extend([0x8877_6655_4433_2211, 0x7F80_FF00_80FF_807F]);
        values.extend((0..STREAM).map(|_| stream.u64()));
        for value in values {
            let b = value.to_le_bytes();
            p.place(&b);
            p.check("read_u64", ARRAY_AT, Some(value));
            p.check("read_i32", ARRAY_AT, Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            p.check("read_i16", ARRAY_AT, Some(i32::from(i16::from_le_bytes([b[0], b[1]]))));
            for (index, &byte) in b.iter().enumerate() {
                p.check("write_byte", (value as i64, index as u32), Some(u32::from(byte)));
            }
            p.check("write_byte", (value as i64, 8u32), Some(0u32));
        }
        p.never_trapped();
    }

    #[test]
    fn leb128_encoding_packed_into_a_word() {
        let mut p = Program::new(
            r#"
            pub fn encoded_len(value: u32) -> u8 {
                let mut rest: u32 = value >> 7;
                let mut n: u8 = 1;
                loop rest != 0 {
                    rest = rest >> 7;
                    n = n + 1;
                }
                return n;
            }

            pub fn encode(value: u32) -> u64 {
                let mut rest: u32 = value;
                let mut out: u64 = 0;
                let mut i: u8 = 0;
                let len: u8 = encoded_len(value);
                loop i < len {
                    let mut octet: u8 = (rest & 127) as u8;
                    rest = rest >> 7;
                    if rest != 0 { octet = octet | 128; }
                    out = out | (octet as u64 << (i as u64 * 8));
                    i = i + 1;
                }
                return out;
            }

            pub fn decode(packed: u64) -> u32 {
                let mut value: u64 = 0;
                let mut shift: u64 = 0;
                let mut rest: u64 = packed;
                loop {
                    let octet: u8 = wrapping(rest as u8);
                    value = value | ((octet & 127) as u64 << shift);
                    shift = shift + 7;
                    rest = rest >> 8;
                    if octet < 128 { break; }
                }
                return value as u32;
            }
            "#,
        );
        let mut stream = Stream::new(15);
        let mut values = U32_EDGES.to_vec();
        values.extend([127, 128, 16_383, 16_384, 2_097_151, 2_097_152, 268_435_455, 268_435_456]);
        values.extend((0..STREAM).map(|_| stream.u32()));
        for value in values {
            let mut buffer = Vec::new();
            leb128_reference(&mut buffer, value);
            let mut word = [0u8; 8];
            word[..buffer.len()].copy_from_slice(&buffer);
            let packed = u64::from_le_bytes(word);
            p.check("encoded_len", value, Some(buffer.len() as u32));
            p.check("encode", value, Some(packed));
            p.check("decode", packed, Some(value));
        }
        // Five groups carry 35 bits: one that sets bit 32 is over-long for u32.
        p.check("decode", 0x0F_FFFF_FFFFu64, Some(u32::MAX));
        p.check::<u64, u32>("decode", 0x10_8080_8080, None);
        p.check::<u64, u32>("decode", 0x7F_FFFF_FFFF, None);
        p.returned_and_trapped();
    }

    /// Unsigned LEB128, appended to `buffer` a byte at a time.
    fn leb128_reference(buffer: &mut Vec<u8>, value: u32) {
        let mut rest = value;
        while rest >= 0x80 {
            buffer.push(rest.to_le_bytes()[0] | 0x80);
            rest /= 128;
        }
        buffer.push(rest.to_le_bytes()[0]);
    }

    // --- digits and tables ---

    #[test]
    fn decimal_digits_of_a_wide_integer() {
        let mut p = Program::new(
            r#"
            pub fn digit_sum(n: u64) -> u8 {
                let mut rest: u64 = n;
                let mut sum: u8 = 0;
                loop rest > 0 {
                    sum = sum + (rest % 10) as u8;
                    rest = rest / 10;
                }
                return sum;
            }

            pub fn ascii_at(n: u32, position: u8) -> u8 {
                let mut text: [u8; 10] = [48, 48, 48, 48, 48, 48, 48, 48, 48, 48];
                let mut rest: u32 = n;
                let mut i: i32 = 9;
                loop i >= 0 && i < 10 {
                    text[i] = (rest % 10) as u8 + 48;
                    rest = rest / 10;
                    i = i - 1;
                }
                if position < 10 { return text[position]; }
                return 0;
            }

            pub fn to_bcd(n: u32) -> u16 {
                let ones: u16 = (n % 10) as u16;
                let tens: u16 = (n / 10 % 10) as u16;
                let hundreds: u16 = (n / 100 % 10) as u16;
                let thousands: u16 = (n / 1000) as u8 as u16;
                return ((thousands * 16 + hundreds) * 16 + tens) * 16 + ones;
            }
            "#,
        );
        let mut stream = Stream::new(16);
        let mut wide = U64_EDGES.to_vec();
        wide.extend([9_999_999_999_999_999_999, 10_000_000_000_000_000_000]);
        wide.extend((0..STREAM).map(|_| stream.u64()));
        for n in wide {
            let sum: u32 = n.to_string().bytes().map(|b| u32::from(b - b'0')).sum();
            p.check("digit_sum", n, Some(sum));
        }
        let mut narrow = U32_EDGES.to_vec();
        narrow.extend([9, 10, 9_999, 15_999, 16_000, 255_999, 256_000]);
        narrow.extend((0..STREAM).map(|_| stream.u32()));
        for n in narrow {
            for (position, byte) in format!("{n:010}").bytes().enumerate() {
                p.check("ascii_at", (n, position as u32), Some(u32::from(byte)));
            }
            p.check("ascii_at", (n, 10u32), Some(0u32));
            // Fifteen thousands still fit the top nibble; sixteen overflow it,
            // and 256 already overflow the conversion to `u8`.
            let bcd = (n < 16_000).then(|| {
                let text = format!("{:x}{:03}", n / 1000, n % 1000);
                u32::from_str_radix(&text, 16).expect("hexadecimal text")
            });
            p.check("to_bcd", n, bcd);
        }
        p.returned_and_trapped();
    }

    #[test]
    fn hex_digit_table_indexed_by_converted_nibbles() {
        let mut p = Program::new(
            r#"
            const HEX: [u8; 16] = [
                48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100, 101, 102
            ];

            pub fn hex_char(value: u64, position: u8) -> u8 {
                let shift: u64 = position as u64 * 4;
                if shift > 60 { return 32; }
                let nibble: u32 = ((value >> shift) & 15) as u32;
                if nibble < 16 { return HEX[nibble]; }
                return 0;
            }

            pub fn hex_value(char: u8) -> i8 {
                if char >= 48 && char <= 57 { return (char - 48) as i8; }
                if char >= 97 && char <= 102 { return (char - 87) as i8; }
                return -1;
            }
            "#,
        );
        let mut stream = Stream::new(17);
        let mut values = U64_EDGES.to_vec();
        values.extend([0x0123_4567_89AB_CDEF]);
        values.extend((0..STREAM / 4).map(|_| stream.u64()));
        for value in values {
            for (position, byte) in format!("{value:016x}").bytes().rev().enumerate() {
                p.check("hex_char", (value, position as u32), Some(u32::from(byte)));
            }
            p.check("hex_char", (value, 16u32), Some(32u32));
            p.check("hex_char", (value, 255u32), Some(32u32));
        }
        for byte in 0..=255u8 {
            let digit = match byte {
                b'0'..=b'9' | b'a'..=b'f' => char::from(byte).to_digit(16),
                _ => None,
            };
            let expected = digit.map_or(-1, |d| d as i32);
            p.check("hex_value", u32::from(byte), Some(expected));
        }
        p.never_trapped();
    }

    #[test]
    fn slot_lookup_from_a_64_bit_key() {
        let mut p = Program::new(
            r#"
            const WEIGHT: [i64; 6] = [-3, 0, 5, 4294967296, -9000000000, 7];

            pub fn slot(key: u64) -> i64 {
                let i: u32 = (key % 6) as u32;
                if i < 6 { return WEIGHT[i]; }
                return 0;
            }

            pub fn ring(offset: i64) -> i64 {
                let i: u8 = (((offset % 6) + 6) % 6) as u8;
                if i < 6 { return WEIGHT[i]; }
                return 0;
            }

            pub fn total_weight(rounds: u8) -> i32 {
                let mut i: u8 = 0;
                let mut total: i64 = 0;
                loop i < rounds {
                    total = total + slot(i as u64);
                    i = i + 1;
                }
                return total as i32;
            }
            "#,
        );
        let weight = [-3i64, 0, 5, 4_294_967_296, -9_000_000_000, 7];
        let mut stream = Stream::new(18);
        let mut keys = U64_EDGES.to_vec();
        keys.extend((0..12).chain((0..STREAM).map(|_| stream.u64())));
        for key in keys {
            p.check("slot", key, Some(weight[(key % 6) as usize]));
            let offset = key as i64;
            p.check("ring", offset, Some(weight[offset.rem_euclid(6) as usize]));
        }
        for rounds in 0..=255u8 {
            let total: i64 = weight.iter().cycle().take(usize::from(rounds)).sum();
            p.check("total_weight", u32::from(rounds), i32::try_from(total).ok());
        }
        p.returned_and_trapped();
    }

    #[test]
    fn histogram_of_samples_into_wider_counters() {
        let mut p = Program::new(
            r#"
            pub fn weighted_bucket(samples: [u8; 16], which: u8) -> u64 {
                let mut buckets: [u16; 4] = [0, 0, 0, 0];
                let mut i: u32 = 0;
                loop i < 16 {
                    let b: u32 = (samples[i] >> 6) as u32;
                    if b < 4 { buckets[b] = buckets[b] + samples[i] as u16; }
                    i = i + 1;
                }
                if which < 4 { return buckets[which] as u64; }
                return 0;
            }
            "#,
        );
        let mut stream = Stream::new(19);
        let mut inputs = vec![[0u8; 16], [255; 16], [63; 16], [64; 16]];
        inputs.extend((0..STREAM).map(|_| std::array::from_fn(|_| stream.u8())));
        for samples in inputs {
            p.place(&samples);
            for which in 0..5u32 {
                let expected: u64 = samples
                    .iter()
                    .map(|&s| u64::from(s))
                    .filter(|s| s / 64 == u64::from(which))
                    .sum();
                p.check("weighted_bucket", (ARRAY_AT, which), Some(expected));
            }
        }
        p.never_trapped();
    }

    // --- averages, sums and distances ---

    #[test]
    fn averages_through_a_wider_type() {
        let mut p = Program::new(
            r#"
            pub fn average(a: u32, b: u32) -> u32 {
                return ((a as u64 + b as u64) / 2) as u32;
            }

            pub fn midpoint(a: i32, b: i32) -> i32 {
                return ((a as i64 + b as i64) / 2) as i32;
            }

            pub fn mean(samples: [i16; 8]) -> i16 {
                let mut sum: i32 = 0;
                let mut i: u8 = 0;
                loop i < 8 {
                    sum = sum + samples[i] as i32;
                    i = i + 1;
                }
                return (sum / 8) as i16;
            }
            "#,
        );
        let mut stream = Stream::new(20);
        let mut unsigned = pairs(&U32_EDGES, &U32_EDGES);
        unsigned.extend((0..STREAM).map(|_| (stream.u32(), stream.u32())));
        for (a, b) in unsigned {
            p.check("average", (a, b), Some(a.midpoint(b)));
        }
        let mut signed = pairs(&I32_EDGES, &I32_EDGES);
        signed.extend((0..STREAM).map(|_| (stream.i32(), stream.i32())));
        for (a, b) in signed {
            p.check("midpoint", (a, b), Some(a.midpoint(b)));
        }
        let mut samples = vec![[i16::MIN; 8], [i16::MAX; 8], [-1, 0, 0, 0, 0, 0, 0, 0]];
        samples.extend((0..STREAM).map(|_| std::array::from_fn(|_| stream.i16())));
        for samples in samples {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            p.place(&bytes);
            let sum: i64 = samples.iter().map(|&s| i64::from(s)).sum();
            p.check("mean", ARRAY_AT, Some((sum / 8) as i32));
        }
        p.never_trapped();
    }

    #[test]
    fn narrow_counter_drives_a_wide_accumulator() {
        let mut p = Program::new(
            r#"
            pub fn sum_of_cubes(n: u8) -> u64 {
                let mut i: u8 = 0;
                let mut sum: u64 = 0;
                loop i < n {
                    i = i + 1;
                    let x: u64 = i as u64;
                    sum = sum + x * x * x;
                }
                return sum;
            }

            pub fn triangle(n: i64) -> u16 {
                let mut i: i64 = 0;
                let mut sum: u16 = 0;
                loop i < n {
                    i = i + 1;
                    sum = sum + i as u16;
                }
                return sum;
            }
            "#,
        );
        for n in 0..=255u64 {
            let triangle = n * (n + 1) / 2;
            p.check("sum_of_cubes", n as u32, Some(triangle * triangle));
        }
        for n in -2..=400i64 {
            let sum = if n > 0 { n * (n + 1) / 2 } else { 0 };
            p.check("triangle", n, u16::try_from(sum).ok().map(u32::from));
        }
        p.returned_and_trapped();
    }

    #[test]
    fn distance_across_signedness() {
        let mut p = Program::new(
            r#"
            pub fn abs_diff(a: i32, b: i32) -> u32 {
                let d: i64 = a as i64 - b as i64;
                if d < 0 { return (-d) as u32; }
                return d as u32;
            }

            pub fn magnitude(x: i32) -> u32 {
                if x < 0 { return (-(x as i64)) as u32; }
                return x as u32;
            }

            pub fn delta(before: u32, after: u32) -> i32 {
                return (after as i64 - before as i64) as i32;
            }

            pub fn precedes(a: u32, b: u32) -> bool {
                return wrapping((a - b) as i32) < 0;
            }
            "#,
        );
        let mut stream = Stream::new(21);
        let mut inputs = pairs(&I32_EDGES, &I32_EDGES);
        inputs.extend((0..STREAM).map(|_| (stream.i32(), stream.i32())));
        for (a, b) in inputs {
            p.check("abs_diff", (a, b), Some(a.abs_diff(b)));
            p.check("magnitude", a, Some(a.unsigned_abs()));
            let (before, after) = (a as u32, b as u32);
            p.check("delta", (before, after), after.checked_signed_diff(before));
            let behind = (u64::from(before) + (1 << 32) - u64::from(after)) % (1 << 32);
            p.check("precedes", (before, after), Some(i32::from(behind >= 1 << 31)));
        }
        p.returned_and_trapped();
    }

    // --- time ---

    #[test]
    fn unix_seconds_to_a_calendar_date() {
        let mut p = Program::new(
            r#"
            pub fn days(seconds: i64) -> i32 {
                let mut d: i64 = seconds / 86400;
                if seconds % 86400 < 0 { d = d - 1; }
                return d as i32;
            }

            pub fn weekday(seconds: i64) -> u8 {
                return (((days(seconds) as i64 + 4) % 7 + 7) % 7) as u8;
            }

            pub fn yyyymmdd(seconds: i64) -> i32 {
                let z: i64 = days(seconds) as i64 + 719468;
                let mut era: i64 = z / 146097;
                if z % 146097 < 0 { era = era - 1; }
                let doe: u32 = (z - era * 146097) as u32;
                let yoe: u32 = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
                let doy: u16 = (doe - (365 * yoe + yoe / 4 - yoe / 100)) as u16;
                let mp: u8 = ((5 * doy as u32 + 2) / 153) as u8;
                let day: u8 = (doy as u32 - (153 * mp as u32 + 2) / 5) as u8 + 1;
                let mut month: u8 = mp + 3;
                let mut year: i64 = yoe as i64 + era * 400;
                if month > 12 {
                    month = month - 12;
                    year = year + 1;
                }
                return (year * 10000 + month as i64 * 100 + day as i64) as i32;
            }
            "#,
        );
        fn is_leap(year: i64) -> bool {
            year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
        }
        // A calendar walked one day at a time from 1600-01-01, a Saturday.
        let mut day = -135_140i64;
        let mut weekday = 6u32;
        for year in 1600..2401i64 {
            let february = if is_leap(year) { 29 } else { 28 };
            let months = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (month, &length) in months.iter().enumerate() {
                for date in 1..=length {
                    let second = match date % 3 {
                        0 => 0,
                        1 => 86_399,
                        _ => 43_200,
                    };
                    let seconds = day * 86_400 + second;
                    let expected = year * 10_000 + (month as i64 + 1) * 100 + date;
                    p.check("yyyymmdd", seconds, Some(expected as i32));
                    p.check("weekday", seconds, Some(weekday));
                    day += 1;
                    weekday = (weekday + 1) % 7;
                }
            }
        }
        p.check("yyyymmdd", 0i64, Some(19_700_101));
        let mut stream = Stream::new(22);
        let mut seconds = I64_EDGES.to_vec();
        let last = (i64::from(i32::MAX) + 1) * 86_400;
        seconds.extend([last - 1, last, i64::from(i32::MIN) * 86_400 - 1]);
        seconds.extend((0..STREAM).map(|_| stream.i64()));
        for s in seconds {
            p.check("days", s, i32::try_from(s.div_euclid(86_400)).ok());
        }
        p.returned_and_trapped();
    }

    #[test]
    fn clock_time_from_milliseconds() {
        let mut p = Program::new(
            r#"
            struct Clock { hour: u8; minute: u8; second: u8; milli: u16; }

            fn split(ms: u64) -> Clock {
                let seconds: u32 = (ms / 1000) as u32;
                return Clock {
                    hour: (seconds / 3600) as u8,
                    minute: (seconds / 60 % 60) as u8,
                    second: (seconds % 60) as u8,
                    milli: (ms % 1000) as u16
                };
            }

            pub fn display(ms: u64) -> u64 {
                let c: Clock = split(ms);
                let hms: u32 = c.hour as u32 * 10000 + c.minute as u32 * 100 + c.second as u32;
                return hms as u64 * 1000 + c.milli as u64;
            }
            "#,
        );
        let mut stream = Stream::new(23);
        let mut inputs = U64_EDGES.to_vec();
        inputs.extend([999, 1_000, 59_999, 86_399_999, 921_599_999, 921_600_000]);
        inputs.extend((0..STREAM).map(|_| stream.u64()));
        inputs.extend((0..STREAM).map(|_| stream.u64() % 1_000_000_000));
        for ms in inputs {
            let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
            let shown = (hours < 256)
                .then(|| hours * 10_000_000 + minutes * 100_000 + ms % 60_000);
            p.check("display", ms, shown);
        }
        p.returned_and_trapped();
    }

    // --- arithmetic built from narrower limbs ---

    #[test]
    fn high_half_of_a_64_bit_product() {
        let mut p = Program::new(
            r#"
            fn low(x: u64) -> u64 { return wrapping(x as u32) as u64; }

            pub fn mul_hi(a: u64, b: u64) -> u64 {
                let a_hi: u64 = a >> 32;
                let b_hi: u64 = b >> 32;
                let mid: u64 = a_hi * low(b) + ((low(a) * low(b)) >> 32);
                let cross: u64 = low(a) * b_hi + low(mid);
                return a_hi * b_hi + (mid >> 32) + (cross >> 32);
            }

            pub fn mul_hi_32(a: u32, b: u32) -> u32 {
                return ((a as u64 * b as u64) >> 32) as u32;
            }
            "#,
        );
        let mut stream = Stream::new(24);
        let mut inputs = pairs(&U64_EDGES, &U64_EDGES);
        inputs.extend((0..STREAM).map(|_| (stream.u64(), stream.u64())));
        for (a, b) in inputs {
            p.check("mul_hi", (a, b), Some(((u128::from(a) * u128::from(b)) >> 64) as u64));
            let narrow = (a as u32, b as u32);
            p.check(
                "mul_hi_32",
                narrow,
                Some((u128::from(narrow.0) * u128::from(narrow.1) / (1 << 32)) as u32),
            );
        }
        p.never_trapped();
    }

    #[test]
    fn integer_square_root_narrows_its_result() {
        let mut p = Program::new(
            r#"
            pub fn isqrt(n: u64) -> u32 {
                let mut root: u64 = 0;
                let mut rest: u64 = n;
                let mut bit: u64 = 1 << 62;
                loop bit != 0 {
                    if rest >= root + bit {
                        rest = rest - (root + bit);
                        root = (root >> 1) + bit;
                    } else {
                        root = root >> 1;
                    }
                    bit = bit >> 2;
                }
                return root as u32;
            }

            pub fn hypotenuse(a: i32, b: i32) -> u32 {
                let x: i64 = a as i64;
                let y: i64 = b as i64;
                return isqrt((x * x) as u64 + (y * y) as u64);
            }
            "#,
        );
        let mut stream = Stream::new(25);
        let mut inputs = U64_EDGES.to_vec();
        for root in [2u64, 3, 65_535, 65_536, u64::from(u32::MAX)] {
            inputs.extend([root * root - 1, root * root, root * root + 1]);
        }
        inputs.extend((0..STREAM).map(|_| stream.u64()));
        for n in inputs {
            p.check("isqrt", n, Some(n.isqrt() as u32));
        }
        let mut legs = pairs(&I32_EDGES, &I32_EDGES);
        legs.extend((0..STREAM).map(|_| (stream.i32(), stream.i32())));
        for (a, b) in legs {
            let squares = u128::from(a.unsigned_abs()).pow(2) + u128::from(b.unsigned_abs()).pow(2);
            p.check("hypotenuse", (a, b), Some(squares.isqrt() as u32));
        }
        p.never_trapped();
    }

    #[test]
    fn splitmix_generator_draws_in_a_range() {
        let mut p = Program::new(
            r#"
            fn mix(seed: u64) -> u64 {
                let mut z: u64 = wrapping(seed + 11400714819323198485);
                z = wrapping((z ^ (z >> 30)) * 13787848793156543929);
                z = wrapping((z ^ (z >> 27)) * 10723151780598845931);
                return z ^ (z >> 31);
            }

            pub fn below(seed: u64, bound: u32) -> u32 {
                let high: u32 = (mix(seed) >> 32) as u32;
                return ((high as u64 * bound as u64) >> 32) as u32;
            }

            pub fn between(seed: u64, low: i16, high: i16) -> i16 {
                if low > high { return low; }
                let span: u32 = (high as i32 - low as i32) as u32 + 1;
                return (low as i32 + below(seed, span) as i32) as i16;
            }

            pub fn coin(seed: u64) -> i8 {
                return wrapping(mix(seed) as i8) >> 7;
            }
            "#,
        );
        fn mix(seed: u64) -> u64 {
            let z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(seed: u64, bound: u64) -> u64 {
            (mix(seed) / (1 << 32)) * bound / (1 << 32)
        }
        let mut stream = Stream::new(26);
        let mut seeds = U64_EDGES.to_vec();
        seeds.extend((0..STREAM).map(|_| stream.u64()));
        for seed in seeds {
            for bound in U32_EDGES {
                p.check("below", (seed, bound), Some(below(seed, u64::from(bound)) as u32));
            }
            for (low, high) in [(i16::MIN, i16::MAX), (-6, 6), (5, 5), (1, 0), (stream.i16(), 0)] {
                let (l, h) = (i64::from(low), i64::from(high));
                let drawn = if l > h { l } else { l + below(seed, (h - l + 1) as u64) as i64 };
                p.check("between", (seed, low as i32, high as i32), Some(drawn as i32));
            }
            p.check("coin", seed, Some(if mix(seed) & 0x80 == 0 { 0 } else { -1i32 }));
        }
        p.never_trapped();
    }

    #[test]
    fn bit_counts_come_back_as_small_integers() {
        let mut p = Program::new(
            r#"
            pub fn ones(x: u64) -> u8 {
                let mut rest: u64 = x;
                let mut n: u8 = 0;
                loop rest != 0 {
                    n = n + (rest & 1) as u8;
                    rest = rest >> 1;
                }
                return n;
            }

            pub fn log2(x: u64) -> i8 {
                let mut rest: u64 = x;
                let mut n: i8 = -1;
                loop rest != 0 {
                    n = n + 1;
                    rest = rest >> 1;
                }
                return n;
            }

            pub fn imbalance(x: i64) -> i8 {
                let set: u8 = ones(wrapping(x as u64));
                return set as i8 - (64 - set) as i8;
            }
            "#,
        );
        let mut stream = Stream::new(27);
        let mut inputs = U64_EDGES.to_vec();
        inputs.extend((0..STREAM).map(|_| stream.u64()));
        for x in inputs {
            p.check("ones", x, Some(x.count_ones()));
            p.check("log2", x, Some(63 - x.leading_zeros() as i32));
            let difference = x.count_ones() as i32 - x.count_zeros() as i32;
            p.check("imbalance", x as i64, Some(difference));
        }
        p.never_trapped();
    }

    // --- registers and wire formats ---

    #[test]
    fn sensor_register_to_engineering_units() {
        let mut p = Program::new(
            r#"
            fn celsius_tenths(register: u16) -> i16 {
                return wrapping(register as i16) >> 4;
            }

            fn fahrenheit_tenths(celsius: i16) -> i16 {
                return (celsius as i32 * 9 / 5 + 320) as i16;
            }

            pub fn read(register: u16) -> i16 {
                return fahrenheit_tenths(celsius_tenths(register));
            }

            pub fn microvolts(register: u16, gain: u8) -> i32 {
                let reading: i64 = wrapping(register as i16) as i32 as i64;
                return (reading * 7813 * gain as i64 / 1000) as i32;
            }

            pub fn rounded_degrees(register: u16) -> i8 {
                return (read(register) / 10) as i8;
            }
            "#,
        );
        for register in 0..=65_535u32 {
            let signed = i64::from(register) - if register >= 32_768 { 65_536 } else { 0 };
            let celsius = signed.div_euclid(16);
            let fahrenheit = celsius * 9 / 5 + 320;
            p.check("read", register, Some(fahrenheit as i32));
            let degrees = i8::try_from(fahrenheit / 10).ok().map(i32::from);
            p.check("rounded_degrees", register, degrees);
            for gain in [0u32, 1, 8, 255] {
                let scaled = signed * 7813 * i64::from(gain) / 1000;
                p.check("microvolts", (register, gain), i32::try_from(scaled).ok());
            }
        }
        p.returned_and_trapped();
    }

    #[test]
    fn packet_header_fields_from_one_word() {
        let mut p = Program::new(
            r#"
            struct Header { version: u8; urgent: bool; length: u16; offset: i32; }

            fn parse(word: u64) -> Header {
                return Header {
                    version: (word >> 60) as u8,
                    urgent: ((word >> 59) & 1) == 1,
                    length: ((word >> 32) & 65535) as u16,
                    offset: wrapping(word as i32)
                };
            }

            pub fn payload_end(word: u64) -> u32 {
                let h: Header = parse(word);
                let mut header_size: u8 = h.version * 4;
                if h.urgent { header_size = header_size + 8; }
                return (h.offset as i64 + header_size as i64 + h.length as i64) as u32;
            }
            "#,
        );
        let mut stream = Stream::new(28);
        let mut words = U64_EDGES.to_vec();
        words.extend([0x4000_0028_0000_0100, 0x4800_0028_FFFF_FF00, 0xF800_FFFF_7FFF_FFFF]);
        words.extend((0..STREAM).map(|_| stream.raw()));
        for word in words {
            let b = word.to_be_bytes();
            let version = i64::from(b[0] / 16);
            let urgent = i64::from(b[0] / 8 % 2);
            let length = i64::from(u16::from_be_bytes([b[2], b[3]]));
            let offset = i64::from(i32::from_be_bytes([b[4], b[5], b[6], b[7]]));
            let end = offset + version * 4 + urgent * 8 + length;
            p.check("payload_end", word, u32::try_from(end).ok());
        }
        p.returned_and_trapped();
    }

    #[test]
    fn token_transfer_with_a_signed_delta() {
        let mut p = Program::new(
            r#"
            struct Account { balance: u64; nonce: u8; }

            fn apply(account: Account, delta: i64) -> Account {
                let mut next: u64 = account.balance;
                if delta < 0 {
                    next = next - (-(delta + 1)) as u64 - 1;
                } else {
                    next = next + delta as u64;
                }
                return Account { balance: next, nonce: account.nonce + 1 };
            }

            pub fn transfer(payer: u64, payee: u64, amount: u64) -> i64 {
                let a: Account = Account { balance: payer, nonce: 254 };
                let b: Account = Account { balance: payee, nonce: 0 };
                let signed: i64 = amount as i64;
                let paid: Account = apply(a, -signed);
                let received: Account = apply(b, signed);
                return received.balance as i64 - paid.balance as i64;
            }
            "#,
        );
        fn reference(from: u64, to: u64, amount: u64) -> Option<i64> {
            i64::try_from(amount).ok()?;
            let paid = from.checked_sub(amount)?;
            let received = to.checked_add(amount)?;
            i64::try_from(received).ok()?.checked_sub(i64::try_from(paid).ok()?)
        }
        let mut stream = Stream::new(29);
        let mut inputs = Vec::new();
        for (from, to) in pairs(&U64_EDGES, &U64_EDGES) {
            inputs.extend(U64_EDGES.map(|amount| (from, to, amount)));
        }
        for _ in 0..STREAM {
            let from = stream.u64();
            let amount = stream.u64();
            inputs.push((from, stream.u64(), amount));
            inputs.push((from, stream.u64(), amount % from.max(1)));
        }
        for (from, to, amount) in inputs {
            p.check("transfer", (from, to, amount), reference(from, to, amount));
        }
        p.returned_and_trapped();
    }

    #[test]
    fn a_bad_element_traps_midway_through_a_batch() {
        let mut p = Program::new(
            r#"
            pub fn compact(readings: [i64; 4]) -> u32 {
                let mut narrow: [u8; 4] = [0, 0, 0, 0];
                let mut i: i32 = 0;
                loop i < 4 {
                    narrow[i] = (readings[i] / 1000) as u8;
                    i = i + 1;
                }
                return narrow[0] as u32
                    | (narrow[1] as u32 << 8)
                    | (narrow[2] as u32 << 16)
                    | (narrow[3] as u32 << 24);
            }

            pub fn first_bad(readings: [i64; 4]) -> i8 {
                let mut i: i8 = 0;
                loop i >= 0 && i < 4 {
                    let scaled: i64 = readings[i] / 1000;
                    if wrapping(scaled as u8) as i64 != scaled { break; }
                    i = i + 1;
                }
                if i == 4 { return -1; }
                return i;
            }
            "#,
        );
        let mut batches = vec![
            [0i64, 1_000, 254_999, 255_999],
            [-999, 999, 128_000, 127_999],
            [i64::MIN, 0, 0, 0],
            [0, 0, 0, i64::MAX],
        ];
        for position in 0..4 {
            for bad in [256_000i64, -1_000, 1 << 40, 4_294_967_296_000] {
                let mut batch = [7_000i64; 4];
                batch[position] = bad;
                batches.push(batch);
            }
        }
        let mut stream = Stream::new(30);
        batches.extend((0..STREAM).map(|_| {
            std::array::from_fn(|_| i64::from(stream.u32() % 262_144))
        }));
        for batch in batches {
            let bytes: Vec<u8> = batch.iter().flat_map(|r| r.to_le_bytes()).collect();
            p.place(&bytes);
            let narrow = batch.map(|r| u8::try_from(r / 1000).ok());
            let bad = narrow.iter().position(Option::is_none);
            let packed = match narrow {
                [Some(a), Some(b), Some(c), Some(d)] => Some(u32::from_le_bytes([a, b, c, d])),
                _ => None,
            };
            p.check("compact", ARRAY_AT, packed);
            p.check("first_bad", ARRAY_AT, Some(bad.map_or(-1, |i| i as i32)));
        }
        p.returned_and_trapped();
    }
}
