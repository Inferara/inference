// `u128` and `i128` operators, conversions, draws and refusals in code
// generation (#559).
//
// The golden families `u128_plumbing` and `i128_plumbing` pin the bytes and
// run the plumbing. This file holds what is measured against Rust rather than
// against a golden:
//
// - `operator_matrix`: `== != < <= > >=` and `& | ^ ~` over the cross product
//   of edge values with both words varied independently, plus a deterministic
//   pseudo-random stream, against Rust's own `u128`/`i128`;
// - `cast_lattice`: every ordered pair of the ten integer types classified by
//   a test-side oracle computed from ranges, and every pair with a 128-bit side
//   compiled and run: a checked conversion traps exactly outside the target, a
//   wrapping one equals Rust's `as`;
// - `value_arity_sites`: one test per site that had to learn a 128-bit value
//   is two operand-stack entries, with the site named in the test;
// - `wide_draws`: `@` at a 128-bit type is two `i64` draws, low word first;
// - `wide_boundaries`: what is still refused is refused by a positioned
//   diagnostic, never by a panic, and what used to be refused now builds.

/// The fixtures of the two plumbing families, run as the operator matrices'
/// subject: each exports `eq`, `ne`, `lt`, `le`, `gt`, `ge`, `and_is`, `or_is`,
/// `xor_is`, `not_is` and the `*_low` projections.
#[cfg(test)]
fn plumbing_fixture(name: &str) -> Vec<u8> {
    let path = crate::utils::get_test_data_path()
        .join("codegen")
        .join("wasm")
        .join(name)
        .join(format!("{name}.inf"));
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    crate::utils::wasm_codegen(&source)
}

/// A deterministic xorshift64 stream.
#[cfg(test)]
struct XorShift(u64);

#[cfg(test)]
impl XorShift {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// 128 bits from two draws, low word first.
    fn next_u128(&mut self) -> u128 {
        let lo = u128::from(self.next_u64());
        let hi = u128::from(self.next_u64());
        hi << 64 | lo
    }
}

#[cfg(test)]
mod operator_matrix {
    use super::{XorShift, plumbing_fixture};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{S, W},
        Runner, low,
    };

    /// The edge bit patterns: 0, 1, 2^32±1, 2^63±1, 2^64±1, 2^127±1, the
    /// maxima and minima of both types and their neighbours, -1 and the
    /// negated powers, as patterns; each word's top bit alone; and pairs that
    /// differ only in the low word, only in the high word, or only in the low
    /// word's top bit.
    fn edges() -> Vec<u128> {
        let mut values = vec![0u128, 1, 2, u128::MAX, u128::MAX - 1];
        for k in [32, 63, 64, 127] {
            let p = 1u128 << k;
            values.extend([p - 1, p, p + 1]);
            let n = p.wrapping_neg();
            values.extend([n.wrapping_sub(1), n, n.wrapping_add(1)]);
        }
        values.extend([
            5 << 64 | 1,
            5 << 64 | 2,
            5 << 64 | 1 << 63,
            1 << 64 | 7,
            2 << 64 | 7,
            u128::MAX << 64 | 7,
            (u128::MAX - 1) << 64 | 7,
            u128::MAX << 64 | 1 << 63,
            u128::MAX << 64 | ((1 << 63) - 1),
        ]);
        values.sort_unstable();
        values.dedup();
        values
    }

    /// The pairs every operator is measured on: the cross product of
    /// [`edges`], each edge against itself with one word's bit flipped, and a
    /// pseudo-random stream of pairs, some of whose high words are made equal
    /// so the low word decides.
    fn pairs() -> Vec<(u128, u128)> {
        let edges = edges();
        let mut pairs: Vec<(u128, u128)> = edges
            .iter()
            .flat_map(|&a| edges.iter().map(move |&b| (a, b)))
            .collect();
        for &a in &edges {
            for flip in [1, 1 << 63, 1 << 64, 1 << 127] {
                pairs.extend([(a, a ^ flip), (a ^ flip, a)]);
            }
        }
        let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
        for i in 0..600 {
            let a = rng.next_u128();
            let mut b = rng.next_u128();
            if i % 3 == 0 {
                b = (a & !0u128 << 64) | (b & u128::from(u64::MAX));
            }
            pairs.push((a, b));
        }
        pairs
    }

    #[test]
    fn u128_comparisons_match_rust() {
        let mut run = Runner::new(&plumbing_fixture("u128_plumbing"));
        let pairs = pairs();
        assert!(pairs.len() > 1_500, "only {} pairs", pairs.len());
        for (a, b) in pairs {
            for (op, want) in [
                ("eq", a == b),
                ("ne", a != b),
                ("lt", a < b),
                ("le", a <= b),
                ("gt", a > b),
                ("ge", a >= b),
            ] {
                assert_eq!(run.truth(op, &[W(a), W(b)]), want, "{a:#x} {op} {b:#x}");
            }
        }
    }

    #[test]
    fn i128_comparisons_match_rust() {
        let mut run = Runner::new(&plumbing_fixture("i128_plumbing"));
        for (a, b) in pairs() {
            let (a, b) = (a as i128, b as i128);
            for (op, want) in [
                ("eq", a == b),
                ("ne", a != b),
                ("lt", a < b),
                ("le", a <= b),
                ("gt", a > b),
                ("ge", a >= b),
            ] {
                assert_eq!(run.truth(op, &[S(a), S(b)]), want, "{a} {op} {b}");
            }
        }
    }

    /// The comparisons that only the low word decides, at a high word that is
    /// all ones — negative for `i128`, where the low word must still compare
    /// unsigned — and at a high word that is zero.
    #[test]
    fn the_low_word_compares_unsigned_at_both_signednesses() {
        let mut unsigned = Runner::new(&plumbing_fixture("u128_plumbing"));
        let mut signed = Runner::new(&plumbing_fixture("i128_plumbing"));
        for hi in [0u128, u128::MAX << 64, 5 << 64] {
            let small = hi | 1;
            let large = hi | 1 << 63;
            assert!(unsigned.truth("lt", &[W(small), W(large)]), "{hi:#x}");
            assert!(!unsigned.truth("lt", &[W(large), W(small)]), "{hi:#x}");
            assert!(unsigned.truth("ge", &[W(large), W(small)]), "{hi:#x}");
            assert!(signed.truth("lt", &[W(small), W(large)]), "{hi:#x}");
            assert!(signed.truth("le", &[W(small), W(large)]), "{hi:#x}");
            assert!(!signed.truth("gt", &[W(small), W(large)]), "{hi:#x}");
            assert!(signed.truth("ge", &[W(large), W(small)]), "{hi:#x}");
        }
        assert!(signed.truth("lt", &[S(-1), S(0)]));
        assert!(!unsigned.truth("lt", &[S(-1), S(0)]));
        assert!(signed.truth("lt", &[S(i128::MIN), S(i128::MAX)]));
        assert!(unsigned.truth("gt", &[S(i128::MIN), S(i128::MAX)]));
    }

    /// Each bitwise result is checked against the expected value — which must
    /// match — and against it with one bit flipped in each word, which must
    /// not, and its low word is read on its own.
    fn check_bitwise(run: &mut Runner, a: u128, b: u128) {
        for (op, low_op, want) in [
            ("and_is", "and_low", a & b),
            ("or_is", "or_low", a | b),
            ("xor_is", "xor_low", a ^ b),
        ] {
            assert!(run.truth(op, &[W(a), W(b), W(want)]), "{a:#x} {op} {b:#x}");
            for flip in [1, 1 << 63, 1 << 64, 1 << 127] {
                assert!(!run.truth(op, &[W(a), W(b), W(want ^ flip)]), "{a:#x} {op} {b:#x}");
            }
            assert_eq!(run.value(low_op, &[W(a), W(b)]), low(want), "{a:#x} {low_op} {b:#x}");
        }
        assert!(run.truth("not_is", &[W(a), W(!a)]), "~{a:#x}");
        assert!(!run.truth("not_is", &[W(a), W(!a ^ 1 << 64)]), "~{a:#x}");
        assert!(!run.truth("not_is", &[W(a), W(!a ^ 1)]), "~{a:#x}");
        assert_eq!(run.value("not_low", &[W(a)]), low(!a), "~{a:#x}");
    }

    #[test]
    fn bitwise_operators_match_rust_in_both_words() {
        for name in ["u128_plumbing", "i128_plumbing"] {
            let mut run = Runner::new(&plumbing_fixture(name));
            let edges = edges();
            for &a in &edges {
                for &b in &edges {
                    check_bitwise(&mut run, a, b);
                }
            }
            let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
            for _ in 0..300 {
                let (a, b) = (rng.next_u128(), rng.next_u128());
                check_bitwise(&mut run, a, b);
            }
        }
    }
}

/// Every ordered pair of the ten integer types, classified against an oracle
/// computed from Rust's own ranges, and every pair with a 128-bit side compiled
/// and run against Rust's integers.
#[cfg(test)]
mod cast_lattice {
    use super::XorShift;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg, Runner, validate_upstream,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use inference_type_checker::type_info::{CastKind, NumberType};
    use wasmtime::Trap;

    /// An integer of any of the ten types: negative ones as `i128`, the rest
    /// as `u128`, so the derived order is the numeric one across both.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Num {
        Neg(i128),
        Pos(u128),
    }

    impl Num {
        const fn signed(v: i128) -> Self {
            if v < 0 { Num::Neg(v) } else { Num::Pos(v as u128) }
        }

        /// The 128-bit two's-complement pattern of the value.
        fn bits(self) -> u128 {
            match self {
                Num::Neg(v) => v as u128,
                Num::Pos(v) => v,
            }
        }
    }

    /// One integer type, described by Rust's own type of the same name.
    #[derive(Clone, Copy)]
    struct Int {
        name: &'static str,
        bits: u32,
        min: Num,
        max: Num,
        /// Rust's `as` into this type, from any value's 128-bit pattern.
        convert: fn(u128) -> Num,
    }

    impl Int {
        fn holds(self, v: Num) -> bool {
            (self.min..=self.max).contains(&v)
        }

        /// `v` as the arguments a host passes for a value of this type.
        fn arg(self, v: Num) -> Arg {
            match self.bits {
                128 => Arg::W(v.bits()),
                64 => Arg::I64(v.bits() as i64),
                _ => Arg::I32(v.bits() as i32),
            }
        }

        /// `v`, a value of this type, as the machine word it comes back as.
        fn raw(self, v: Num) -> i128 {
            if self.bits == 64 {
                i128::from(v.bits() as i64)
            } else {
                i128::from(v.bits() as i32)
            }
        }
    }

    /// The [`Int`] for the Rust integer type `$t`, every field read off it.
    macro_rules! int {
        ($t:ident) => {
            Int {
                name: stringify!($t),
                bits: <$t>::BITS,
                min: Num::signed(<$t>::MIN as i128),
                max: if <$t>::MAX as u128 > i128::MAX as u128 {
                    Num::Pos(<$t>::MAX as u128)
                } else {
                    Num::signed(<$t>::MAX as i128)
                },
                convert: |bits| {
                    let v = bits as $t;
                    if <$t>::MIN == 0 { Num::Pos(v as u128) } else { Num::signed(v as i128) }
                },
            }
        };
    }

    const TYPES: [Int; 10] = [
        int!(i8),
        int!(i16),
        int!(i32),
        int!(i64),
        int!(i128),
        int!(u8),
        int!(u16),
        int!(u32),
        int!(u64),
        int!(u128),
    ];

    /// The boundary values of a pair, restricted to the values of `from`: both
    /// types' bounds and their neighbours, the small values, each power of two
    /// a bound of some type sits next to with its neighbours and negation, and
    /// values whose two words disagree about the sign.
    fn boundary_values(from: Int, to: Int) -> Vec<Num> {
        let mut bits: Vec<u128> = vec![0, 1, 2, u128::MAX, u128::MAX - 1];
        for bound in [from.min, from.max, to.min, to.max] {
            let b = bound.bits();
            bits.extend([b.wrapping_sub(1), b, b.wrapping_add(1)]);
        }
        for k in [7, 8, 15, 16, 31, 32, 63, 64, 127] {
            let p = 1u128 << k;
            for v in [p - 1, p, p + 1] {
                bits.extend([v, v.wrapping_neg()]);
            }
        }
        bits.extend([5 << 64 | 5, u128::MAX << 64 | 5, 1 << 64 | 1 << 63, ((1 << 63) - 1) | 1 << 64]);
        let mut values: Vec<Num> = bits
            .into_iter()
            .flat_map(|b| [(from.convert)(b), Num::signed(b as i128), Num::Pos(b)])
            .filter(|v| from.holds(*v))
            .collect();
        values.sort_unstable();
        values.dedup();
        values
    }

    /// The module for one pair: a checked conversion `c` and, when the pair
    /// can lose a value, a wrapping one `w`. A 128-bit target is observed by
    /// comparing it with an expected value passed as a second argument, which
    /// checks both words through the comparison.
    fn source(from: Int, to: Int, lossy: bool) -> String {
        let (f, t) = (from.name, to.name);
        let mut text = String::new();
        let conversions = if lossy { vec![("c", false), ("w", true)] } else { vec![("c", false)] };
        for (name, wrapping) in conversions {
            let expr = if wrapping { format!("wrapping(x as {t})") } else { format!("x as {t}") };
            if to.bits == 128 {
                text += &format!("pub fn {name}(x: {f}, e: {t}) -> bool {{ return {expr} == e; }}\n");
            } else {
                text += &format!("pub fn {name}(x: {f}) -> {t} {{ return {expr}; }}\n");
            }
        }
        text
    }

    /// The number of `if <cond>; unreachable; end` sequences in `wat`.
    fn guard_trap_shapes(wat: &str) -> usize {
        let lines: Vec<&str> = wat.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        lines
            .windows(3)
            .filter(|w| w[0].starts_with("if") && w[1] == "unreachable" && w[2] == "end")
            .count()
    }

    /// Asserts that `name` converts `v` to `want`, or traps in the guard when
    /// `want` is `None`. A 128-bit result is compared with the expected value
    /// and with it one bit off in each word, which must not match.
    fn assert_converts(run: &mut Runner, name: &str, from: Int, to: Int, v: Num, want: Option<Num>) {
        let what = format!("{} -> {}: `{name}({v:?})`", from.name, to.name);
        let arg = from.arg(v);
        match (want, to.bits) {
            (None, 128) => assert_eq!(
                run.call(name, &[arg, Arg::W(0)]),
                Err(Trap::UnreachableCodeReached),
                "{what} must trap in the guard"
            ),
            (None, _) => assert_eq!(
                run.call(name, &[arg]),
                Err(Trap::UnreachableCodeReached),
                "{what} must trap in the guard"
            ),
            (Some(want), 128) => {
                assert!(run.truth(name, &[arg, Arg::W(want.bits())]), "{what} must be {want:?}");
                for flip in [1, 1 << 64, 1 << 127] {
                    assert!(!run.truth(name, &[arg, Arg::W(want.bits() ^ flip)]), "{what}");
                }
            }
            (Some(want), _) => assert_eq!(run.value(name, &[arg]), to.raw(want), "{what}"),
        }
    }

    #[test]
    fn every_ordered_pair_is_classified_by_its_ranges() {
        let mut narrowing = 0usize;
        let mut lossless = 0usize;
        let mut with_a_wide_side = (0usize, 0usize);
        for (i, &from) in TYPES.iter().enumerate() {
            for (j, &to) in TYPES.iter().enumerate() {
                if i == j {
                    continue;
                }
                let lossy = !(to.holds(from.min) && to.holds(from.max));
                let number = |t: Int| t.name.parse::<NumberType>().expect("an integer type");
                assert_eq!(
                    NumberType::cast_kind(number(from), number(to)),
                    if lossy { CastKind::Narrowing } else { CastKind::Lossless },
                    "{} -> {}",
                    from.name,
                    to.name
                );
                if lossy {
                    narrowing += 1;
                } else {
                    lossless += 1;
                }
                if from.bits == 128 || to.bits == 128 {
                    if lossy {
                        with_a_wide_side.0 += 1;
                    } else {
                        with_a_wide_side.1 += 1;
                    }
                }
            }
        }
        assert_eq!(narrowing + lossless, 90, "ten types, ninety ordered pairs");
        assert_eq!(narrowing, 60, "the pairs that can lose a value");
        assert_eq!(lossless, 30, "the pairs that cannot");
        assert_eq!(
            with_a_wide_side,
            (22, 12),
            "every conversion from a 128-bit type narrows; into one, only a signed source into \
             `u128` does"
        );
    }

    #[test]
    fn every_pair_with_a_128_bit_side_converts_traps_and_wraps_like_rust() {
        let mut compiled = 0usize;
        let mut vectors = 0usize;
        for (i, &from) in TYPES.iter().enumerate() {
            for (j, &to) in TYPES.iter().enumerate() {
                if i == j || (from.bits != 128 && to.bits != 128) {
                    continue;
                }
                let (f, t) = (from.name, to.name);
                let lossy = !(to.holds(from.min) && to.holds(from.max));
                let wasm = wasm_codegen(&source(from, to, lossy));
                inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("{f} -> {t}: {e}"));
                validate_upstream(&wasm, false, &format!("{f} -> {t}"));
                let wat = wasmprinter::print_bytes(&wasm).expect("printable module");
                let checked = checked_indices(&wasm);
                if lossy {
                    assert_eq!(guard_trap_shapes(&wat), 1, "{f} -> {t}:\n{wat}");
                    assert_eq!(
                        checked,
                        Some(vec![export_index(&wasm, "c")]),
                        "{f} -> {t}: only the checked conversion is listed"
                    );
                } else {
                    assert_eq!(guard_trap_shapes(&wat), 0, "{f} -> {t}:\n{wat}");
                    assert_eq!(checked, None, "{f} -> {t}: a lossless module lists nothing");
                }
                compiled += 1;

                let mut run = Runner::new(&wasm);
                let mut values = boundary_values(from, to);
                let mut rng = XorShift(0x9E37_79B9_7F4A_7C15 ^ ((i as u64) << 8 | j as u64));
                values.extend((0..48).map(|_| (from.convert)(rng.next_u128())));
                for v in values {
                    assert!(from.holds(v), "{f} -> {t}: {v:?} is not a `{f}`");
                    let fits = to.holds(v);
                    assert_converts(&mut run, "c", from, to, v, fits.then_some(v));
                    if lossy {
                        let rust = (to.convert)(v.bits());
                        assert_converts(&mut run, "w", from, to, v, Some(rust));
                    }
                    vectors += 1;
                }
            }
        }
        assert_eq!(compiled, 34, "every ordered pair with a 128-bit side");
        assert!(vectors > 34 * 48, "only {vectors} vectors ran");
    }

    /// The boundaries a 128-bit guard tests are each adjacent to a value that
    /// passes: one past a bound traps, the bound itself does not.
    #[test]
    fn a_128_bit_guard_traps_exactly_one_past_each_bound() {
        type Case<'a> = (&'a str, &'a str, &'a [(u128, bool)]);
        let cases: [Case; 6] = [
            ("u128", "u64", &[(u128::from(u64::MAX), true), (1 << 64, false), (1 << 127, false)]),
            ("u128", "i64", &[(i64::MAX as u128, true), (1 << 63, false), (1 << 64 | 1, false)]),
            ("i128", "i64", &[
                (i64::MIN as i128 as u128, true),
                ((i64::MIN as i128 - 1) as u128, false),
                (i64::MAX as u128, true),
                (1 << 63, false),
            ]),
            ("i128", "u8", &[(255, true), (256, false), (0, true), (u128::MAX, false), (1 << 64, false)]),
            ("u128", "i128", &[(i128::MAX as u128, true), (1 << 127, false), (u128::MAX, false)]),
            ("i128", "u128", &[(0, true), (u128::MAX, false), (i128::MAX as u128, true), (1 << 127, false)]),
        ];
        for (f, t, rows) in cases {
            let from = TYPES.iter().find(|i| i.name == f).copied().expect("a type");
            let to = TYPES.iter().find(|i| i.name == t).copied().expect("a type");
            let mut run = Runner::new(&wasm_codegen(&source(from, to, true)));
            for &(bits, fits) in rows {
                let v = (from.convert)(bits);
                assert_eq!(to.holds(v), fits, "{f} -> {t}: the oracle on {v:?}");
                assert_converts(&mut run, "c", from, to, v, fits.then_some(v));
            }
        }
    }
}

/// The `line:column` of the first occurrence of `needle` in `source`, as a
/// diagnostic prints it.
#[cfg(test)]
fn position_of(source: &str, needle: &str) -> String {
    let offset = source
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` does not occur in `{source}`"));
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = offset - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
    format!("{line}:{column}")
}

/// One test per site that had to learn that a 128-bit value is two
/// operand-stack entries, two locals, two parameters or two memory words.
///
/// | site | test |
/// |---|---|
/// | expression statement drop | `expression_statement_drops_both_words` |
/// | named binding initialisation | `named_binding_sets_high_then_low` |
/// | identifier read | `identifier_read_gets_low_then_high` |
/// | scalar `@` | `wide_draws::a_scalar_draw_is_two_i64_draws_low_first` |
/// | call argument, free function | `call_arguments_keep_their_neighbours` |
/// | call argument, method | `call_arguments_keep_their_neighbours` |
/// | call argument, associated function | `call_arguments_keep_their_neighbours` |
/// | assignment to an identifier | `assignment_to_an_identifier_replaces_both_words` |
/// | array index write | `an_index_write_stores_sixteen_bytes_and_no_more` |
/// | array index read | `an_index_write_stores_sixteen_bytes_and_no_more` |
/// | array `@` leaf | `wide_draws::an_array_draw_fills_each_word_of_each_element` |
/// | struct field `@` leaf | `wide_draws::a_struct_draw_fills_both_words_of_a_wide_field` |
/// | binary comparison and bitwise | `binary_operands_are_two_words_each`, `operator_matrix` |
/// | conversion | `conversions_extend_and_truncate_through_their_marks`, `cast_lattice` |
/// | unary `~` | `complement_flips_both_words` |
/// | array literal leaf | `array_literal_leaves_store_both_words` |
/// | array-typed struct field | `an_array_field_of_a_struct_stores_both_words` |
/// | struct literal scalar field | `a_struct_literal_field_keeps_its_neighbours` |
/// | member read and write | `a_member_write_keeps_its_neighbours` |
/// | array repeat | `an_array_repeat_copies_both_words` |
/// | array `sret` return of literal elements | `a_returned_array_literal_stores_both_words` |
/// | struct `sret` return | `a_returned_struct_keeps_its_neighbours` |
/// | local declarations and names | `locals_are_declared_as_named_pairs` |
/// | export prologue | `the_entry_normalization_skips_a_wide_parameter_and_finds_the_next` |
/// | copy-on-entry of a compound holding one | `a_struct_holding_one_is_copied_on_entry` |
/// | array parameter copy with wide elements | `an_array_of_them_is_copied_on_entry_as_a_region` |
/// | scalar module constant | `a_module_constant_is_two_immediates_low_first` |
/// | choice entry arity | `wide_boundaries::a_reachability_function_with_a_wide_parameter_is_p004` |
/// | call to a function returning one: staging address, reload | `wide_results::shapes::a_call_passes_its_staging_address_and_reloads_both_words` |
/// | result staging region after other frame slots | `wide_results::shapes::a_staging_region_after_other_slots_is_addressed_by_its_offset` |
/// | `return` through the result pointer | `wide_results::shapes::the_callee_stores_both_words_through_its_leading_pointer`, `wide_results::results` |
/// | discarded call to a function returning one | `wide_results::shapes::a_discarded_call_loads_and_drops_nothing` |
/// | export prologue behind a result pointer | `wide_results::host_sret::narrow_parameters_after_the_pointer_are_normalized_in_place` |
/// | `self` receiver behind a result pointer | `wide_results::results::calls_in_every_position_return_both_words` (`method`) |
#[cfg(test)]
mod value_arity_sites {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, I64, S, W},
        Runner, bulk_memory_build, validate_upstream,
    };
    use crate::utils::wasm_codegen;

    const X: u128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;
    const Y: u128 = 0x8000_0000_0000_0001_7FFF_FFFF_FFFF_FFFE;

    /// The module for `source` at both instruction levels, each validated at
    /// its own upstream feature level and instantiated.
    fn runners(source: &str) -> [Runner; 2] {
        let default = wasm_codegen(source);
        validate_upstream(&default, false, source);
        let bulk = bulk_memory_build(source);
        validate_upstream(&bulk, true, source);
        [Runner::new(&default), Runner::new(&bulk)]
    }

    /// The trimmed instruction lines of the function `$name` in `source`'s WAT.
    fn body(source: &str, name: &str) -> Vec<String> {
        let wat = wasmprinter::print_bytes(wasm_codegen(source)).expect("printable module");
        let head = format!("(func ${name} ");
        let start = wat.find(&head).unwrap_or_else(|| panic!("no `{name}` in:\n{wat}"));
        let rest = &wat[start..];
        let end = rest[head.len()..].find("(func $").map_or(rest.len(), |e| e + head.len());
        rest[..end].lines().map(|l| l.trim().to_string()).collect()
    }

    /// The index of the first line equal to `line` at or after `from`.
    fn line_at(body: &[String], line: &str, from: usize) -> usize {
        body.iter()
            .skip(from)
            .position(|l| l == line)
            .map(|p| p + from)
            .unwrap_or_else(|| panic!("no `{line}` after line {from} in:\n{}", body.join("\n")))
    }

    #[test]
    fn expression_statement_drops_both_words() {
        let source = "pub fn f(a: u128, b: u128) -> i32 { a | b; ~a; a; return 7; }";
        let lines = body(source, "f");
        assert_eq!(lines.iter().filter(|l| *l == "drop").count(), 6, "{lines:#?}");
        let pairs = lines.windows(2).filter(|w| w[0] == "drop" && w[1] == "drop").count();
        assert!(pairs >= 3, "each discarded value drops two words together: {lines:#?}");
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[W(X), W(Y)]), 7);
        }
    }

    #[test]
    fn named_binding_sets_high_then_low() {
        let source = "pub fn f(x: u128, e: u128) -> bool { let a: u128 = x; return a == e; }";
        let lines = body(source, "f");
        let hi = line_at(&lines, "local.set $a.hi", 0);
        assert_eq!(lines[hi + 1], "local.set $a.lo", "{lines:#?}");
        assert_eq!(lines[hi - 2..hi], ["local.get $x.lo", "local.get $x.hi"], "{lines:#?}");
        for mut run in runners(source) {
            assert!(run.truth("f", &[W(X), W(X)]));
            assert!(!run.truth("f", &[W(X), W(X ^ 1 << 64)]));
        }
    }

    #[test]
    fn identifier_read_gets_low_then_high() {
        let source = "pub fn f(x: i128, e: i128) -> bool { let a: i128 = x; return a == e; }";
        let lines = body(source, "f");
        let lo = line_at(&lines, "local.get $a.lo", 0);
        assert_eq!(lines[lo + 1], "local.get $a.hi", "{lines:#?}");
        for mut run in runners(source) {
            assert!(run.truth("f", &[S(-5), S(-5)]));
            assert!(!run.truth("f", &[S(-5), S(-5 ^ 1 << 64)]));
        }
    }

    #[test]
    fn call_arguments_keep_their_neighbours() {
        cov_mark::check!(wasm_codegen_emit_wide_param);
        let source = "\
struct K {
    t: i32;
    fn m(self, a: i32, x: u128, b: i64, e: u128) -> i64 { if x == e { return b - (a as i64) + (self.t as i64); } return 0; }
    fn s(a: i32, x: u128, b: i64, e: u128) -> i64 { if x == e { return b - (a as i64); } return 0; }
}
fn g(a: i32, x: u128, b: i64, e: u128) -> i64 { if x == e { return b - (a as i64); } return 0; }
pub fn free(a: i32, x: u128, b: i64, e: u128) -> i64 { return g(a, x, b, e); }
pub fn method(a: i32, x: u128, b: i64, e: u128) -> i64 { let k: K = K { t: 100 }; return k.m(a, x, b, e); }
pub fn associated(a: i32, x: u128, b: i64, e: u128) -> i64 { return K::s(a, x, b, e); }
pub fn literal(a: i32, b: i64) -> i64 { return g(a, 18446744073709551621, b, 18446744073709551621); }
";
        for mut run in runners(source) {
            for x in [X, Y, 0, u128::MAX] {
                let args = [I32(3), W(x), I64(50), W(x)];
                assert_eq!(run.value("free", &args), 47, "{x:#x}");
                assert_eq!(run.value("method", &args), 147, "{x:#x}");
                assert_eq!(run.value("associated", &args), 47, "{x:#x}");
                for wrong in [x ^ 1, x ^ 1 << 64] {
                    let args = [I32(3), W(x), I64(50), W(wrong)];
                    assert_eq!(run.value("free", &args), 0, "{x:#x}");
                    assert_eq!(run.value("method", &args), 0, "{x:#x}");
                    assert_eq!(run.value("associated", &args), 0, "{x:#x}");
                }
            }
            assert_eq!(run.value("literal", &[I32(-4), I64(6)]), 10);
        }
    }

    #[test]
    fn assignment_to_an_identifier_replaces_both_words() {
        let source = "pub fn f(x: u128, e: u128) -> bool { let mut a: u128 = 0; a = x; return a == e; }";
        let lines = body(source, "f");
        let first = line_at(&lines, "local.set $a.hi", 0);
        let second = line_at(&lines, "local.set $a.hi", first + 1);
        assert_eq!(lines[second + 1], "local.set $a.lo", "{lines:#?}");
        assert_eq!(lines[second - 2..second], ["local.get $x.lo", "local.get $x.hi"]);
        for mut run in runners(source) {
            assert!(run.truth("f", &[W(Y), W(Y)]));
            assert!(!run.truth("f", &[W(Y), W(0)]));
        }
    }

    #[test]
    fn an_index_write_stores_sixteen_bytes_and_no_more() {
        let source = "\
pub fn f(a: u128, b: u128, c: u128, x: u128, i: u32) -> i32 {
    let mut arr: [u128; 3] = [a, b, c];
    if i < 3 {
        arr[i] = x;
        if arr[i] == x {
            if arr[0] == a { return 1; }
            if arr[1] == b { return 2; }
            return 3;
        }
        return 4;
    }
    return 5;
}
";
        for mut run in runners(source) {
            let (a, b, c) = (X, Y, !X);
            assert_eq!(run.value("f", &[W(a), W(b), W(c), W(u128::MAX), I32(2)]), 1);
            assert_eq!(run.value("f", &[W(a), W(b), W(c), W(u128::MAX), I32(0)]), 2);
            assert_eq!(run.value("f", &[W(a), W(b), W(c), W(u128::MAX), I32(1)]), 1);
            assert_eq!(run.value("f", &[W(a), W(b), W(c), W(0), I32(3)]), 5);
        }
    }

    #[test]
    fn binary_operands_are_two_words_each() {
        let source = "\
pub fn mixed(a: u128, b: u128, c: u128, d: u128) -> bool { return (a & b) == (c | d); }
pub fn nested(a: i128, b: i128, c: i128) -> bool { return ~(a ^ b) < c; }
";
        for mut run in runners(source) {
            for (a, b, c, d) in [(X, Y, 0, X & Y), (X, X, X, 0), (Y, !0, Y, 0), (X, Y, X, Y)] {
                assert_eq!(run.truth("mixed", &[W(a), W(b), W(c), W(d)]), (a & b) == (c | d));
            }
            for (a, b, c) in [(X as i128, Y as i128, 0i128), (-1, 0, 1), (5, 5, -1), (i128::MIN, 0, 0)] {
                assert_eq!(run.truth("nested", &[S(a), S(b), S(c)]), !(a ^ b) < c, "{a} {b} {c}");
            }
        }
    }

    #[test]
    fn conversions_extend_and_truncate_through_their_marks() {
        {
            cov_mark::check_count!(wasm_codegen_cast_extend_to_wide, 4);
            cov_mark::check_count!(wasm_codegen_cast_truncate_wide, 0);
            wasm_codegen(
                "pub fn f(a: i8, b: u64, c: i64) -> bool { return a as i128 == b as i128; } \
                 pub fn g(c: i64) -> bool { return c as u128 == c as u128; }",
            );
        }
        {
            cov_mark::check_count!(wasm_codegen_cast_extend_to_wide, 0);
            cov_mark::check_count!(wasm_codegen_cast_truncate_wide, 2);
            cov_mark::check_count!(wasm_codegen_cast_extend, 0);
            cov_mark::check_count!(wasm_codegen_cast_wrap, 0);
            wasm_codegen("pub fn f(a: u128) -> u64 { return a as u64; } pub fn g(a: i128) -> i8 { return a as i8; }");
        }
        {
            cov_mark::check_count!(wasm_codegen_cast_extend_to_wide, 0);
            cov_mark::check_count!(wasm_codegen_cast_truncate_wide, 0);
            cov_mark::check_count!(wasm_codegen_overflow_guard_cast, 1);
            wasm_codegen("pub fn f(a: u128, e: i128) -> bool { return a as i128 == e; }");
        }
    }

    #[test]
    fn complement_flips_both_words() {
        let source = "pub fn f(a: u128, e: u128) -> bool { return ~a == e; }";
        {
            cov_mark::check_count!(wasm_codegen_emit_unary_bitnot, 1);
            wasm_codegen(source);
        }
        for mut run in runners(source) {
            for a in [0, X, Y, u128::MAX] {
                assert!(run.truth("f", &[W(a), W(!a)]), "{a:#x}");
                assert!(!run.truth("f", &[W(a), W(!a ^ 1 << 64)]), "{a:#x}");
                assert!(!run.truth("f", &[W(a), W(a)]), "{a:#x}");
            }
        }
    }

    #[test]
    fn array_literal_leaves_store_both_words() {
        let source = "\
pub fn f(x: u128, i: u32, e: u128) -> bool {
    let arr: [u128; 4] = [x, 18446744073709551621, 0, ~x];
    if i < 4 { return arr[i] == e; }
    return false;
}
";
        for mut run in runners(source) {
            for (i, e) in [(0, X), (1, (1u128 << 64) + 5), (2, 0), (3, !X)] {
                assert!(run.truth("f", &[W(X), I32(i), W(e)]), "[{i}]");
                assert!(!run.truth("f", &[W(X), I32(i), W(e ^ 1 << 64)]), "[{i}]");
            }
        }
    }

    #[test]
    fn an_array_field_of_a_struct_stores_both_words() {
        let source = "\
struct H { t: i32; v: [u128; 2]; z: u8; }
pub fn f(x: u128, y: u128, i: u32, e: u128) -> i32 {
    let h: H = H { t: 9, v: [x, y], z: 200 };
    if i < 2 { if h.v[i] == e { return h.t + (h.z as i32); } }
    return 0;
}
";
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[W(X), W(Y), I32(0), W(X)]), 209);
            assert_eq!(run.value("f", &[W(X), W(Y), I32(1), W(Y)]), 209);
            assert_eq!(run.value("f", &[W(X), W(Y), I32(1), W(X)]), 0);
        }
    }

    #[test]
    fn a_struct_literal_field_keeps_its_neighbours() {
        let source = "\
struct S { a: u8; w: i128; b: i64; }
pub fn f(x: i128, e: i128) -> i64 {
    let s: S = S { a: 7, w: x, b: -3 };
    if s.w == e { return s.b * (s.a as i64); }
    return 0;
}
";
        for mut run in runners(source) {
            for x in [X as i128, -1, i128::MIN] {
                assert_eq!(run.value("f", &[S(x), S(x)]), -21, "{x}");
                assert_eq!(run.value("f", &[S(x), S(x ^ 1)]), 0, "{x}");
            }
        }
    }

    #[test]
    fn a_member_write_keeps_its_neighbours() {
        let source = "\
struct S { a: u8; w: u128; b: i64; }
pub fn f(x: u128, y: u128) -> i64 {
    let mut s: S = S { a: 7, w: x, b: -3 };
    s.w = y;
    if s.w == y { return s.b * (s.a as i64); }
    return 0;
}
";
        {
            cov_mark::check!(wasm_codegen_emit_member_access_write);
            wasm_codegen(source);
        }
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[W(X), W(Y)]), -21);
            assert_eq!(run.value("f", &[W(Y), W(u128::MAX)]), -21);
        }
    }

    #[test]
    fn an_array_repeat_copies_both_words() {
        let source = "\
pub fn f(x: u128, i: u32, e: u128) -> bool {
    let arr: [u128; 5] = [x; 5];
    if i < 5 { return arr[i] == e; }
    return false;
}
pub fn zero(i: u32) -> bool {
    let mut seen: bool = true;
    let mut k: i32 = 0;
    loop k < 2 {
        let mut arr: [i128; 3] = [0; 3];
        if i < 3 { seen = arr[i] == 0; arr[i] = -1; }
        k = k + 1;
    }
    return seen;
}
";
        {
            cov_mark::check!(wasm_codegen_emit_array_repeat);
            wasm_codegen(source);
        }
        for mut run in runners(source) {
            for i in 0..5 {
                assert!(run.truth("f", &[W(Y), I32(i), W(Y)]), "[{i}]");
                assert!(!run.truth("f", &[W(Y), I32(i), W(Y ^ 1 << 64)]), "[{i}]");
            }
            for i in 0..3 {
                assert!(run.truth("zero", &[I32(i)]), "a repeated zero is re-stored in a loop: [{i}]");
            }
        }
    }

    #[test]
    fn a_returned_array_literal_stores_both_words() {
        let source = "\
fn pair(a: u128, b: u128) -> [u128; 2] { return [a, b]; }
pub fn f(a: u128, b: u128, i: u32, e: u128) -> bool {
    let p: [u128; 2] = pair(a, b);
    if i < 2 { return p[i] == e; }
    return false;
}
";
        for mut run in runners(source) {
            assert!(run.truth("f", &[W(X), W(Y), I32(0), W(X)]));
            assert!(run.truth("f", &[W(X), W(Y), I32(1), W(Y)]));
            assert!(!run.truth("f", &[W(X), W(Y), I32(1), W(X)]));
        }
    }

    #[test]
    fn a_returned_struct_keeps_its_neighbours() {
        let source = "\
struct S { a: u8; w: u128; b: i64; }
fn make(x: u128) -> S { return S { a: 7, w: x, b: -3 }; }
pub fn f(x: u128, e: u128) -> i64 {
    let s: S = make(x);
    if s.w == e { return s.b * (s.a as i64); }
    return 0;
}
";
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[W(X), W(X)]), -21);
            assert_eq!(run.value("f", &[W(X), W(X ^ 1 << 127)]), 0);
        }
    }

    #[test]
    fn locals_are_declared_as_named_pairs() {
        let source = "\
pub fn f(p: i32, x: u128, q: i64) -> bool {
    let a: i32 = p;
    let w: u128 = x;
    let b: i64 = q;
    let v: i128 = -1;
    return w == x;
}
";
        let lines = body(source, "f");
        assert_eq!(
            lines[0],
            "(func $f (;0;) (type 0) (param $p i32) (param $x.lo i64) (param $x.hi i64) (param $q i64) (result i32)",
            "{lines:#?}"
        );
        assert!(
            lines[1].starts_with(
                "(local $a i32) (local $w.lo i64) (local $w.hi i64) (local $b i64) (local $v.lo i64) (local $v.hi i64)"
            ),
            "{lines:#?}"
        );
    }

    #[test]
    fn the_entry_normalization_skips_a_wide_parameter_and_finds_the_next() {
        let source = "\
pub fn f(a: u8, x: u128, b: i16, e: u128) -> i32 {
    if x == e { return (a as i32) * 100000 + (b as i32); }
    return -1;
}
";
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[I32(0x1FF), W(X), I32(0x1_8001), W(X)]), 25_500_000 - 32_767);
            assert_eq!(run.value("f", &[I32(3), W(u128::MAX), I32(-2), W(u128::MAX)]), 299_998);
            assert_eq!(run.value("f", &[I32(3), W(X), I32(-2), W(X ^ 1)]), -1);
        }
    }

    #[test]
    fn a_struct_holding_one_is_copied_on_entry() {
        let source = "\
struct S { a: u8; w: u128; }
fn overwrite(mut s: S, v: u128) -> bool { s.w = v; return s.w == v; }
pub fn f(x: u128, y: u128) -> i32 {
    let s: S = S { a: 1, w: x };
    if overwrite(s, y) { if s.w == x { return 1; } return 2; }
    return 0;
}
";
        {
            cov_mark::check!(wasm_codegen_emit_struct_param_copy);
            wasm_codegen(source);
        }
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[W(X), W(Y)]), 1, "the caller keeps its own value");
        }
    }

    #[test]
    fn an_array_of_them_is_copied_on_entry_as_a_region() {
        let source = "\
fn overwrite(mut a: [i128; 2], v: i128) -> bool { a[1] = v; return a[1] == v; }
pub fn f(x: i128, y: i128) -> i32 {
    let a: [i128; 2] = [x, x];
    if overwrite(a, y) { if a[1] == x { return 1; } return 2; }
    return 0;
}
";
        {
            cov_mark::check_count!(wasm_codegen_emit_array_param_copy, 1);
            cov_mark::check!(wasm_codegen_memcpy_unrolled);
            wasm_codegen(source);
        }
        {
            cov_mark::check!(wasm_codegen_memcpy_bulk);
            bulk_memory_build(source);
        }
        for mut run in runners(source) {
            assert_eq!(run.value("f", &[S(-7), S(i128::MIN)]), 1, "the caller keeps its own value");
        }
    }

    #[test]
    fn a_module_constant_is_two_immediates_low_first() {
        let source = "\
const K: u128 = 1512366075204170947332355369683137040;
pub fn f(e: u128) -> bool { return K == e; }
";
        {
            cov_mark::check!(wasm_codegen_module_const_scalar_read);
            wasm_codegen(source);
        }
        let lines = body(source, "f");
        let lo = line_at(&lines, &format!("i64.const {}", X as u64 as i64), 0);
        assert_eq!(lines[lo + 1], format!("i64.const {}", (X >> 64) as u64 as i64), "{lines:#?}");
        for mut run in runners(source) {
            assert!(run.truth("f", &[W(X)]));
            assert!(!run.truth("f", &[W(X ^ 1 << 64)]));
        }
    }
}

/// `@` at a 128-bit type: two `i64` draws, the first one the low word.
///
/// A draw is proof-only: analysis refuses one outside a specification (A042),
/// and a compile build strips a specification whole, so these modules are built
/// with analysis skipped, the way the `@` goldens are. They carry the
/// verification opcodes and can neither be printed as WAT nor run; they are
/// validated by the fork's own validator and read operator by operator.
#[cfg(test)]
mod wide_draws {
    use crate::utils::wasm_codegen_no_analysis;
    use inf_wasmparser::{Operator, Parser, Payload};

    /// A compact rendering of one operator, enough to read a draw's shape.
    #[derive(Debug, PartialEq, Eq)]
    enum Op {
        Draw64,
        Draw32,
        Set(u32),
        Get(u32),
        Const(i32),
        Add,
        Store64(u64),
        Other,
    }

    /// The operators of the last function body in `wasm`.
    fn last_body(wasm: &[u8]) -> Vec<Op> {
        inf_wasmparser::validate(wasm).unwrap_or_else(|e| panic!("invalid module: {e}"));
        let mut last = Vec::new();
        for payload in Parser::new(0).parse_all(wasm) {
            if let Ok(Payload::CodeSectionEntry(body)) = payload {
                last = body
                    .get_operators_reader()
                    .expect("operators")
                    .into_iter()
                    .map(|op| match op.expect("an operator") {
                        Operator::I64Uzumaki { .. } => Op::Draw64,
                        Operator::I32Uzumaki { .. } => Op::Draw32,
                        Operator::LocalSet { local_index } => Op::Set(local_index),
                        Operator::LocalGet { local_index } => Op::Get(local_index),
                        Operator::I32Const { value } => Op::Const(value),
                        Operator::I32Add => Op::Add,
                        Operator::I64Store { memarg } => Op::Store64(memarg.offset),
                        _ => Op::Other,
                    })
                    .collect();
            }
        }
        last
    }

    /// Each two-word leaf store in `ops`: the frame offset its address adds,
    /// and the word offset of its store.
    fn leaf_stores(ops: &[Op]) -> Vec<(i32, u64)> {
        ops.windows(5)
            .filter_map(|w| match w {
                [Op::Get(_), Op::Const(at), Op::Add, Op::Draw64, Op::Store64(word)] => Some((*at, *word)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_scalar_draw_is_two_i64_draws_low_first() {
        for ty in ["u128", "i128"] {
            let source = format!("pub fn f() {{ forall {{ let x: {ty} = @; let y: {ty} = x; }} }}");
            let wasm = {
                cov_mark::check_count!(wasm_codegen_emit_uzumaki_wide, 1);
                wasm_codegen_no_analysis(&source)
            };
            let ops = last_body(&wasm);
            let first = ops.iter().position(|o| *o == Op::Draw64).expect("a draw");
            assert_eq!(ops.iter().filter(|o| **o == Op::Draw64).count(), 2, "{ty}: {ops:?}");
            let [Op::Draw64, Op::Draw64, Op::Set(hi), Op::Set(lo)] = &ops[first..first + 4] else {
                panic!("{ty}: two draws, then the high word set before the low: {ops:?}");
            };
            assert_eq!(*hi, lo + 1, "{ty}: the second draw is the high word, one local on");
            let read = ops.windows(2).position(|w| w == [Op::Get(*lo), Op::Get(*hi)]);
            assert!(read.is_some(), "{ty}: the binding is read low word first: {ops:?}");
        }
    }

    #[test]
    fn a_draw_as_a_call_argument_is_two_words() {
        let source = "fn g(x: u128) -> bool { return x == x; } pub fn f() -> bool { return g(@); }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_uzumaki_wide, 1);
            wasm_codegen_no_analysis(source)
        };
        let ops = last_body(&wasm);
        assert_eq!(ops.iter().filter(|o| **o == Op::Draw64).count(), 2, "{ops:?}");
    }

    #[test]
    fn an_array_draw_fills_each_word_of_each_element() {
        let source = "pub fn f() { forall { let a: [i128; 3] = @; } }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_wide_leaf_uzumaki, 3);
            wasm_codegen_no_analysis(source)
        };
        let ops = last_body(&wasm);
        let stores = leaf_stores(&ops);
        assert_eq!(stores.len(), 6, "{ops:?}");
        let base = stores[0].0;
        let want: Vec<(i32, u64)> = (0..3).flat_map(|k| [(base + 16 * k, 0), (base + 16 * k, 8)]).collect();
        assert_eq!(stores, want, "each element is sixteen bytes on, its low word drawn first");
    }

    #[test]
    fn a_struct_draw_fills_both_words_of_a_wide_field() {
        let source = "\
struct S { t: i32; w: u128; v: [i128; 2]; b: bool; }
pub fn f() { forall { let s: S = @; } }
";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_wide_leaf_uzumaki, 3);
            wasm_codegen_no_analysis(source)
        };
        let ops = last_body(&wasm);
        let stores = leaf_stores(&ops);
        assert_eq!(stores.len(), 6, "{ops:?}");
        let base = stores[0].0;
        assert_eq!(
            stores,
            [(base, 0), (base, 8), (base + 16, 0), (base + 16, 8), (base + 32, 0), (base + 32, 8)],
            "`w` at +8 of the struct, then `v`'s two elements, each low word first"
        );
        assert_eq!(ops.iter().filter(|o| **o == Op::Draw32).count(), 2, "`t` and `b`: {ops:?}");
    }

    #[test]
    fn a_draw_in_struct_and_array_literal_positions_is_two_words() {
        let source = "\
struct S { t: i32; w: u128; }
pub fn f() { forall { let s: S = S { t: 1, w: @ }; let a: [i128; 2] = [@, 5]; } }
";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_uzumaki_wide, 2);
            wasm_codegen_no_analysis(source)
        };
        let ops = last_body(&wasm);
        assert_eq!(ops.iter().filter(|o| **o == Op::Draw64).count(), 4, "{ops:?}");
    }
}

/// What is still refused at 128 bits is refused by a diagnostic at the
/// construct's own position, with analysis run as a real build runs it, and
/// never by a panic; and the multiplication, division and remainder that were
/// refused until their routines existed now build and run.
#[cfg(test)]
mod wide_boundaries {
    use super::position_of;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt, codegen_attempt_with_mode};
    use inference_wasm_codegen::CompilationMode;

    /// The diagnostic the full pipeline gives `source`, which must be a refusal.
    fn refusal(source: &str, mode: CompilationMode) -> String {
        match codegen_attempt_with_mode(source, AnalysisMode::Run, mode) {
            CodegenAttempt::Ok(_) => panic!("`{source}` must be refused"),
            CodegenAttempt::Rejected(message) => message,
            CodegenAttempt::Panicked(payload) => panic!("`{source}` panicked: {payload}"),
        }
    }

    /// Every function shape that declares a 128-bit result compiles through
    /// the full pipeline, and a call to one returns the value its callee
    /// computed.
    #[test]
    fn a_function_returning_a_wide_integer_compiles_and_returns_its_value() {
        for ty in ["u128", "i128"] {
            for source in [
                format!("pub fn f() -> {ty} {{ return 1; }}"),
                format!(
                    "struct S {{ a: i32;\n    fn m(self) -> {ty} {{ return 1; }}\n}}\npub fn f() -> i32 {{ return 0; }}"
                ),
                format!(
                    "struct S {{ a: i32;\n    fn n(a: i32) -> {ty} {{ return 1; }}\n}}\npub fn f() -> i32 {{ return 0; }}"
                ),
                format!("fn g(x: {ty}) -> {ty} {{ return x; }}\npub fn f(x: {ty}) -> bool {{ return g(x) == x; }}"),
            ] {
                let attempt =
                    codegen_attempt_with_mode(&source, AnalysisMode::Run, CompilationMode::Compile);
                match attempt {
                    CodegenAttempt::Ok(_) => {}
                    CodegenAttempt::Rejected(message) => {
                        panic!("`{source}` was refused: {message}")
                    }
                    CodegenAttempt::Panicked(payload) => panic!("`{source}` panicked: {payload}"),
                }
            }
        }
        let source = "fn g(x: u128) -> u128 { return x; }\npub fn f(x: u128) -> bool { return g(x) == x; }";
        let CodegenAttempt::Ok(output) =
            codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Compile)
        else {
            panic!("`{source}` must compile");
        };
        let mut runner = Runner::new(output.wasm());
        for value in [0, 1, u128::from(u64::MAX), u128::MAX, 1 << 64 | 7] {
            assert!(runner.truth("f", &[Arg::W(value)]), "g({value}) == {value}");
        }
    }

    /// The module `source` builds to through the full pipeline, which must
    /// not refuse it.
    fn built(source: &str) -> Vec<u8> {
        match codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Compile) {
            CodegenAttempt::Ok(output) => output.wasm().to_vec(),
            CodegenAttempt::Rejected(message) => panic!("`{source}` was refused: {message}"),
            CodegenAttempt::Panicked(payload) => panic!("`{source}` panicked: {payload}"),
        }
    }

    /// The pairs the formerly refused operators are run on: zero, one and
    /// all-ones divisors, words that vary on their own, and `i128::MIN`.
    const PAIRS: &[(u128, u128)] = &[
        (0, 0),
        (7, 0),
        (0, 7),
        (7, 2),
        (1 << 64, 1 << 64),
        (u128::MAX, 1),
        (u128::MAX, u128::MAX),
        (1 << 127, u128::MAX),
        (1 << 127, 2),
        (0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210, 0xFFFF_FFFF),
        (u128::MAX / 3, 3),
    ];

    /// `*`, `/` and `%` at both 128-bit types compile through the full
    /// pipeline, call their routine, and compute what Rust computes: a checked
    /// product traps where `checked_mul` is `None`, a division by zero traps,
    /// and `i128::MIN / -1` traps where `i128::MIN % -1` is `0`.
    #[test]
    fn each_arithmetic_operator_compiles_and_matches_rust() {
        for ty in ["u128", "i128"] {
            for op in ["*", "/", "%"] {
                let source = format!("pub fn f(a: {ty}, b: {ty}) -> bool {{ return a {op} b == a; }}");
                let wasm = if op == "*" {
                    cov_mark::check_count!(wasm_codegen_wide_mul_call, 1);
                    cov_mark::check_count!(wasm_codegen_wide_divmod_call, 0);
                    cov_mark::check_count!(wasm_codegen_wide_routine_appended, 1);
                    built(&source)
                } else {
                    cov_mark::check_count!(wasm_codegen_wide_mul_call, 0);
                    cov_mark::check_count!(wasm_codegen_wide_divmod_call, 1);
                    cov_mark::check_count!(wasm_codegen_wide_routine_appended, 1);
                    built(&source)
                };
                let mut run = Runner::new(&wasm);
                for &(a, b) in PAIRS {
                    let result = if ty == "u128" {
                        match op {
                            "*" => a.checked_mul(b),
                            "/" => a.checked_div(b),
                            _ => a.checked_rem(b),
                        }
                        .map(|r| r == a)
                    } else {
                        let (a, b) = (a as i128, b as i128);
                        match op {
                            "*" => a.checked_mul(b),
                            "/" => a.checked_div(b),
                            _ => (b != 0).then(|| a.wrapping_rem(b)),
                        }
                        .map(|r| r == a)
                    };
                    let args = [Arg::W(a), Arg::W(b)];
                    run.expect_value("f", &args, result.map(i128::from));
                }
            }
        }
    }

    /// The three operators written among the 128-bit arithmetic that lowered
    /// before them — as an operand of a sum, a shift or a negation, or with
    /// them as operands — compile and compute the composition Rust computes,
    /// trapping wherever any one of its operators does.
    #[test]
    fn the_operators_compose_with_the_rest_of_the_128_bit_arithmetic() {
        let distance = |n: u128| (n as u64 & 127) as u32;
        let product = built("pub fn f(a: u128, b: u128) -> u128 { return (a + b) * (a << b); }");
        let quotient = built("pub fn f(a: i128, b: i128) -> i128 { return -(a / b) + (a >> b); }");
        let remainder =
            built("pub fn f(a: u128, b: u128) -> u128 { return wrapping(a - (a % b)) << b; }");
        let (mut product, mut quotient, mut remainder) =
            (Runner::new(&product), Runner::new(&quotient), Runner::new(&remainder));
        let mut traps = 0;
        let mut returns = 0;
        for &(a, b) in PAIRS.iter().chain(&[(3, 64), (1 << 70, 5), (5, 1 << 70)]) {
            let want = a.checked_add(b).and_then(|s| s.checked_mul(a << distance(b)));
            product.expect_wide("f", &[Arg::W(a), Arg::W(b)], want);
            let (sa, sb) = (a as i128, b as i128);
            let want = sa
                .checked_div(sb)
                .and_then(i128::checked_neg)
                .and_then(|n| n.checked_add(sa >> distance(b)));
            quotient.expect_wide("f", &[Arg::S(sa), Arg::S(sb)], want.map(|v| v as u128));
            let want = a.checked_rem(b).map(|r| a.wrapping_sub(r) << distance(b));
            remainder.expect_wide("f", &[Arg::W(a), Arg::W(b)], want);
            traps += usize::from(want.is_none());
            returns += usize::from(want.is_some());
        }
        assert!(traps > 0 && returns > 3, "both sides of the zero divisor: {traps}, {returns}");
    }

    /// A product nested inside a comparison of bitwise results lowers where it
    /// stands: its words are compared with the other side's.
    #[test]
    fn a_nested_product_lowers_inside_a_comparison() {
        let source = "pub fn f(a: u128, b: u128) -> bool { return (a & b) == ~(a * b); }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_wide_mul_call, 1);
            built(source)
        };
        let mut run = Runner::new(&wasm);
        let fixed = u128::MAX / 3;
        for (a, b) in PAIRS.iter().copied().chain([(fixed, 1), (1, fixed), (u128::MAX, 0)]) {
            let want = a.checked_mul(b).map(|p| i128::from((a & b) == !p));
            run.expect_value("f", &[Arg::W(a), Arg::W(b)], want);
        }
        assert_eq!(run.value("f", &[Arg::W(0), Arg::W(5)]), 0);
    }

    #[test]
    fn an_extern_taking_a_struct_holding_one_is_refused() {
        let source = "struct S { a: i32; w: u128; }\nexternal fn h(s: S) -> i32;\nuse { h } from lib;\npub fn main() -> i32 { return 1; }";
        let message = {
            cov_mark::check!(wasm_codegen_wide_extern_signature_rejected);
            refusal(source, CompilationMode::Compile)
        };
        assert!(
            message.contains(&format!(
                "{}: `u128` cannot appear in an `external fn` signature yet",
                position_of(source, "S) -> i32")
            )),
            "{message}"
        );
        assert!(message.contains("#565"), "{message}");
    }

    /// A reachability function with a 128-bit parameter counts it as two
    /// frame slots when it plans its choices, and the obligation translation
    /// refuses the parameter with P004: a diagnostic, not a panic, whatever
    /// the kind and whether a narrow choice follows the wide parameter.
    #[test]
    fn a_reachability_function_with_a_wide_parameter_is_p004() {
        for kind in ["exists", "unique"] {
            for ty in ["u128", "i128"] {
                for body in [
                    "let n: i32 = @; assert(n == seed);",
                    "let n: i64 = @; let m: i32 = @; assert(m == seed);",
                ] {
                    let source = format!(
                        "spec S {{ fn r(w: {ty}, seed: i32) {kind} {{ {body} }} }}\npub fn main() -> i32 {{ return 0; }}"
                    );
                    let message = refusal(&source, CompilationMode::Proof);
                    assert!(message.contains("P004"), "{source}: {message}");
                    assert!(message.contains(&format!("type `{ty}`")), "{source}: {message}");
                    assert!(message.contains("#559"), "{source}: {message}");
                    match codegen_attempt(&source, AnalysisMode::Run) {
                        CodegenAttempt::Ok(_) => {}
                        CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                            panic!("a compile build strips the specification: {source}: {m}")
                        }
                    }
                }
            }
        }
    }

    /// A 128-bit `@` in an `exists` or `unique` body is P004 in a proof
    /// build, while the same draw in a `forall` body, and a 128-bit parameter
    /// of one, build in a proof build too: the pair becomes two `i64` choice
    /// parameters.
    #[test]
    fn a_wide_draw_is_p004_only_in_a_reachability_body() {
        for ty in ["u128", "i128"] {
            let body = format!("let v: {ty} = @; assert(v == v);");
            for kind in ["exists", "unique"] {
                let source =
                    format!("spec S {{ fn r() {kind} {{ {body} }} }}\npub fn main() -> i32 {{ return 0; }}");
                let message = refusal(&source, CompilationMode::Proof);
                assert!(message.contains("P004"), "{source}: {message}");
                assert!(message.contains("#559"), "{source}: {message}");
            }
            for source in [
                format!(
                    "spec S {{ fn r() forall {{ {body} }} }}\n\
                     pub fn main() -> i32 {{ return 0; }}"
                ),
                format!(
                    "spec S {{ fn r(x: {ty}, y: i32) forall {{ assert(y == y); }} }}\n\
                     pub fn main() -> i32 {{ return 0; }}"
                ),
            ] {
                match codegen_attempt_with_mode(&source, AnalysisMode::Run, CompilationMode::Proof) {
                    CodegenAttempt::Ok(_) => {}
                    CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                        panic!("a `forall` body takes a 128-bit value: {source}: {m}")
                    }
                }
            }
        }
    }
}
