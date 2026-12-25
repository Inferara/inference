// The routines code generation synthesizes for 128-bit `*`, `/` and `%`
// (#559): `__inf_mul128_u`, `__inf_mul128_s`, `__inf_divmod128_u` and
// `__inf_divmod128_s`.
//
// - `wide_runtime_tests`: the golden family that demands all four, at four
//   tiers — the fork's validator and an upstream one at WebAssembly 1.0, the
//   committed bytes, the committed WAT, and execution against Rust;
// - `routine_bytes`: the routines as a contract a proof will read — each
//   body's size, the instructions it may and may not hold, the same bytes in
//   every module — and each body run on its own, outside any program, against
//   Rust over inputs no call site would pass;
// - `module_shape`: which routines a module carries, where, under what names,
//   exported or listed nowhere, in compile and proof builds;
// - `reserved_names`: the `__inf_` prefix refused for a function of the
//   program, at every kind of function and in every file;
// - `proof_translation`: the `.v` of a proof build that carries routines.
//
// The operators as a program sees them are measured in `wide_muldiv.rs`.

/// The routine names in the order a module that needs several carries them.
#[cfg(test)]
const ROUTINES: [&str; 4] = [
    "__inf_mul128_u",
    "__inf_mul128_s",
    "__inf_divmod128_u",
    "__inf_divmod128_s",
];

/// One defined function of a module: its index, its `name`-section name, and
/// its body's bytes — locals declarations and instructions, without the size
/// prefix.
#[cfg(test)]
pub(super) struct Body {
    pub(super) index: u32,
    pub(super) name: String,
    pub(super) bytes: Vec<u8>,
}

/// Every defined function of `wasm`, in index order.
#[cfg(test)]
pub(super) fn bodies(wasm: &[u8]) -> Vec<Body> {
    use inf_wasmparser::{KnownCustom, Name, Parser, Payload};
    let mut names = rustc_hash::FxHashMap::default();
    let mut imports = 0;
    let mut raw = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.expect("the module parses") {
            Payload::ImportSection(reader) => imports = reader.count(),
            Payload::CodeSectionEntry(body) => raw.push(wasm[body.range()].to_vec()),
            Payload::CustomSection(reader) => {
                if let KnownCustom::Name(subsections) = reader.as_known() {
                    for subsection in subsections {
                        if let Name::Function(map) = subsection.expect("the name section parses") {
                            for naming in map {
                                let naming = naming.expect("a name entry");
                                names.insert(naming.index, naming.name.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    raw.into_iter()
        .enumerate()
        .map(|(position, bytes)| {
            let index = imports + u32::try_from(position).expect("few functions");
            let name = names
                .get(&index)
                .cloned()
                .unwrap_or_else(|| panic!("function {index} is unnamed"));
            Body { index, name, bytes }
        })
        .collect()
}

/// The routines `wasm` carries, by name, in index order.
#[cfg(test)]
pub(super) fn routine_names(wasm: &[u8]) -> Vec<String> {
    bodies(wasm)
        .into_iter()
        .filter(|body| body.name.starts_with("__inf_"))
        .map(|body| body.name)
        .collect()
}

/// The body of the routine `name` in `wasm`.
#[cfg(test)]
fn routine_body(wasm: &[u8], name: &str) -> Vec<u8> {
    bodies(wasm)
        .into_iter()
        .find(|body| body.name == name)
        .unwrap_or_else(|| panic!("the module carries no `{name}`"))
        .bytes
}

/// The four-tier golden family that demands every routine.
#[cfg(test)]
mod wide_runtime_tests {
    use super::{ROUTINES, routine_body, routine_names};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, S, W},
        Runner, assert_golden_in_corpus, assert_golden_tiers, assert_proof_build_identical,
        bulk_memory_build, fixture_source,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    const TEST_NAME: &str = "wide_runtime";

    const HORIZON: u128 = 604_800;

    /// Values whose two words vary independently, read as `u128` and as
    /// `i128`.
    const VALUES: &[u128] = &[
        0,
        1,
        2,
        3,
        HORIZON,
        (1 << 32) + 1,
        (1 << 63) - 1,
        (1 << 64) - 1,
        1 << 64,
        (1 << 64) + 1,
        0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210,
        (1 << 127) - 1,
        1 << 127,
        u128::MAX - 1,
        u128::MAX,
    ];

    /// The exports that carry a checked product, the only 128-bit operator
    /// that is a guard.
    const GUARDED: &[&str] = &["mul_u", "mul_i", "round_trip", "power"];

    /// The exports that carry no guard of their own: wrapping products,
    /// divisions, which no mode governs, and a call whose callee guards.
    const UNGUARDED: &[&str] = &[
        "mul_u_wrapping",
        "mul_i_wrapping",
        "div_u",
        "rem_u",
        "div_i",
        "rem_i",
        "ledger_share",
    ];

    fn source() -> String {
        fixture_source(module_path!(), TEST_NAME)
    }

    #[test]
    fn wide_runtime_test() {
        assert_golden_tiers(module_path!(), TEST_NAME);
    }

    #[test]
    fn the_golden_validates_as_wasm_1_0() {
        assert_golden_in_corpus(module_path!(), TEST_NAME);
    }

    #[test]
    fn proof_and_compile_builds_are_byte_identical() {
        assert_proof_build_identical(module_path!(), TEST_NAME);
    }

    /// The fixture demands every routine, and the module carries them after
    /// every function of the source, in the order the compiler lists them.
    #[test]
    fn the_golden_carries_all_four_routines_last() {
        let wasm = wasm_codegen(&source());
        assert_eq!(routine_names(&wasm), ROUTINES);
        let bodies = super::bodies(&wasm);
        let tail: Vec<&str> = bodies[bodies.len() - 4..].iter().map(|b| b.name.as_str()).collect();
        assert_eq!(tail, ROUTINES, "the routines are the last four functions");
    }

    /// The opt-in bulk-memory build changes how a frame is filled, not a
    /// routine, which has no frame: their bytes are the default build's.
    #[test]
    fn the_bulk_memory_build_carries_the_same_routines() {
        let text = source();
        let (default, bulk) = (wasm_codegen(&text), bulk_memory_build(&text));
        for name in ROUTINES {
            assert_eq!(routine_body(&default, name), routine_body(&bulk, name), "{name}");
        }
    }

    #[test]
    fn the_checked_section_lists_exactly_the_guarded_functions() {
        let wasm = wasm_codegen(&source());
        let listed: FxHashSet<u32> = checked_indices(&wasm)
            .expect("a module with a checked 128-bit product carries `inference.checked`")
            .into_iter()
            .collect();
        for name in GUARDED {
            assert!(listed.contains(&export_index(&wasm, name)), "`{name}` is not listed");
        }
        for name in UNGUARDED {
            assert!(!listed.contains(&export_index(&wasm, name)), "`{name}` is listed");
        }
        for body in super::bodies(&wasm) {
            if body.name.starts_with("__inf_") {
                assert!(!listed.contains(&body.index), "the routine `{}` is listed", body.name);
            }
        }
    }

    #[test]
    fn every_export_matches_rust() {
        let mut run = Runner::new(&wasm_codegen(&source()));
        for &a in VALUES {
            for &b in VALUES {
                let args = [W(a), W(b)];
                run.expect_wide("mul_u", &args, a.checked_mul(b));
                run.expect_wide("mul_u_wrapping", &args, Some(a.wrapping_mul(b)));
                run.expect_wide("div_u", &args, a.checked_div(b));
                run.expect_wide("rem_u", &args, a.checked_rem(b));
                run.expect_wide("ledger_share", &args, a.checked_div(b));
                let (sa, sb) = (a as i128, b as i128);
                let args = [S(sa), S(sb)];
                run.expect_wide("mul_i", &args, sa.checked_mul(sb).map(|v| v as u128));
                run.expect_wide("mul_i_wrapping", &args, Some(sa.wrapping_mul(sb) as u128));
                run.expect_wide("div_i", &args, sa.checked_div(sb).map(|v| v as u128));
                let remainder = (sb != 0).then(|| sa.wrapping_rem(sb) as u128);
                run.expect_wide("rem_i", &args, remainder);
                run.expect_wide("mean", &args, Some((sa.wrapping_add(sb) / 2) as u128));
                for &c in &VALUES[..6] {
                    let want = a
                        .checked_mul(b)
                        .zip(a.checked_rem(c))
                        .and_then(|(p, r)| p.checked_div(c).and_then(|q| q.checked_add(r)));
                    run.expect_wide("scaled_quotient", &[W(a), W(b), W(c)], want);
                }
            }
            let whole = u64::try_from(a / HORIZON).ok();
            run.expect_value("whole_weeks", &[W(a)], whole.map(|w| i128::from(w as i64)));
            let left = u32::try_from(a % HORIZON).expect("below a week");
            run.expect_value("seconds_left", &[W(a)], Some(i128::from(left as i32)));
            assert!(run.truth("round_trip", &[W(a)]), "{a}");
            let s = a as i128;
            for n in [0, 1, 2, 3, 4, 7] {
                let want = (0..n).try_fold(1i128, |r, _| r.checked_mul(s));
                run.expect_wide("power", &[S(s), I32(n)], want.map(|v| v as u128));
            }
        }
        run.expect_wide("power", &[S(-3), I32(80)], Some((-3i128).pow(80) as u128));
        run.expect_wide("power", &[S(-3), I32(81)], None);
        run.expect_wide("power", &[S(-2), I32(127)], Some(i128::MIN as u128));
        run.expect_wide("power", &[S(2), I32(127)], None);
    }
}

/// Regenerates the `wide_runtime` golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::wide_runtime::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    #[test]
    #[ignore]
    fn regenerate_wide_runtime_wasm() {
        let dir = get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("wide_runtime");
        let source = std::fs::read_to_string(dir.join("wide_runtime.inf"))
            .expect("failed to read wide_runtime.inf");
        let actual = wasm_codegen(&source);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("wide_runtime.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!(
            "Regenerated: {} ({} bytes)",
            wasm_path.display(),
            actual.len()
        );
        regenerate_wat(&actual, &dir, "wide_runtime");
    }
}

/// The routines as a contract: their bytes, what those bytes may hold, and
/// what each body computes when it runs alone.
#[cfg(test)]
mod routine_bytes {
    use super::super::wide_arith::XorShift;
    use super::{ROUTINES, routine_body};
    use crate::utils::wasm_codegen;
    use inf_wasmparser::{BinaryReader, FunctionBody, Operator};
    use wasmtime::{Config, Engine, Instance, Module, Store, Trap, TypedFunc};

    /// A module demanding all four routines, from the source of the
    /// `wide_runtime` golden family.
    fn golden_module() -> Vec<u8> {
        let path = crate::utils::get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("wide_runtime")
            .join("wide_runtime.inf");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        wasm_codegen(&source)
    }

    /// A second, unrelated module demanding all four: imports ahead of every
    /// function, a different function count, other frames and other names.
    fn other_module() -> Vec<u8> {
        wasm_codegen(
            "external fn host(x: i32) -> i32;\n\
             use { host } from env;\n\
             struct S { a: i32; b: [u8; 3]; }\n\
             fn z(x: i128, y: i128) -> i128 { return (x % y) * y; }\n\
             fn y(x: u128, y: u128) -> u128 { return wrapping(x * y) / y; }\n\
             pub fn w(n: i32) -> i32 { let s: S = S { a: n, b: [1, 2, 3] }; return host(s.a); }\n\
             pub fn v(x: i128, y: i128) -> i128 { return z(x, y) / y; }\n\
             pub fn u(x: u128) -> u128 { return y(x, 3) % 7; }\n",
        )
    }

    /// The size of each routine's body in bytes: locals declarations and
    /// instructions, without the size prefix.
    const SIZES: [(&str, usize); 4] = [
        ("__inf_mul128_u", 409),
        ("__inf_mul128_s", 536),
        ("__inf_divmod128_u", 608),
        ("__inf_divmod128_s", 737),
    ];

    fn operators(bytes: &[u8]) -> Vec<Operator<'_>> {
        FunctionBody::new(BinaryReader::new(bytes, 0))
            .get_operators_reader()
            .expect("a body's operators")
            .into_iter()
            .map(|op| op.expect("an operator"))
            .collect()
    }

    /// A routine's bytes are a function of the routine alone: two modules
    /// that share nothing else carry the same four bodies.
    #[test]
    fn every_routine_body_is_the_same_in_every_module() {
        let (golden, other) = (golden_module(), other_module());
        assert_ne!(golden.len(), other.len(), "the two modules differ");
        for name in ROUTINES {
            assert_eq!(routine_body(&golden, name), routine_body(&other, name), "{name}");
        }
    }

    /// Each body is the size [`SIZES`] records, holds no `unreachable`, no `call`, no
    /// global access and no memory growth, stores only through its address
    /// parameter at the offsets of its result, and divides only in the
    /// division routines, by `i64.div_u` and `i64.rem_u` in equal number — one
    /// pair for each word of the dividend and one for each digit of either
    /// two-digit division — and no signed division, which could trap on an
    /// overflow. A division routine loops exactly once, 64 times; a
    /// multiplication has no loop.
    #[test]
    fn every_routine_body_holds_only_what_its_contract_allows() {
        let wasm = golden_module();
        for (name, size) in SIZES {
            let bytes = routine_body(&wasm, name);
            assert_eq!(bytes.len(), size, "{name} body bytes");
            let ops = operators(&bytes);
            let count = |wanted: &dyn Fn(&Operator<'_>) -> bool| ops.iter().filter(|op| wanted(op)).count();
            assert_eq!(count(&|op| matches!(op, Operator::Unreachable)), 0, "{name}");
            assert_eq!(
                count(&|op| matches!(op, Operator::Call { .. } | Operator::CallIndirect { .. })),
                0,
                "{name}"
            );
            assert_eq!(
                count(&|op| matches!(op, Operator::GlobalGet { .. } | Operator::GlobalSet { .. })),
                0,
                "{name}"
            );
            assert_eq!(count(&|op| matches!(op, Operator::MemoryGrow { .. })), 0, "{name}");
            let divides = name.starts_with("__inf_divmod");
            let divisions = if divides { 2 + 2 + 2 } else { 0 };
            assert_eq!(count(&|op| matches!(op, Operator::I64DivU)), divisions, "{name}");
            assert_eq!(count(&|op| matches!(op, Operator::I64RemU)), divisions, "{name}");
            assert_eq!(
                count(&|op| matches!(
                    op,
                    Operator::I64DivS
                        | Operator::I64RemS
                        | Operator::I32DivS
                        | Operator::I32DivU
                        | Operator::I32RemS
                        | Operator::I32RemU
                )),
                0,
                "{name}"
            );
            assert_eq!(count(&|op| matches!(op, Operator::Loop { .. })), usize::from(divides), "{name}");
            if divides {
                assert_eq!(
                    count(&|op| matches!(op, Operator::I32Const { value: 64 })),
                    1,
                    "{name}: the loop runs 64 times"
                );
            }
            let stores: Vec<u64> = ops
                .iter()
                .filter_map(|op| match op {
                    Operator::I64Store { memarg } => Some(memarg.offset),
                    _ => None,
                })
                .collect();
            let want: &[u64] = if divides { &[0, 8, 16, 24] } else { &[0, 8] };
            assert_eq!(stores, want, "{name} stores its result words, low first");
            assert!(
                !ops.iter().any(|op| matches!(
                    op,
                    Operator::I32Store { .. }
                        | Operator::I64Load { .. }
                        | Operator::I32Load { .. }
                        | Operator::I64Store8 { .. }
                        | Operator::I64Store16 { .. }
                        | Operator::I64Store32 { .. }
                )),
                "{name} reads no memory and writes only its result"
            );
        }
    }

    /// A module holding nothing but the routine `name`'s body, exported as
    /// `routine`, with one page of exported memory.
    fn alone(name: &str, body: &[u8]) -> Vec<u8> {
        use wasm_encoder::{
            CodeSection, ExportKind, ExportSection, FunctionSection, MemorySection, MemoryType,
            Module, TypeSection, ValType,
        };
        let mut module = Module::new();
        let mut types = TypeSection::new();
        let results: &[ValType] = if name.starts_with("__inf_mul") { &[ValType::I32] } else { &[] };
        types.ty().function(
            [ValType::I64, ValType::I64, ValType::I64, ValType::I64, ValType::I32],
            results.iter().copied(),
        );
        module.section(&types);
        let mut functions = FunctionSection::new();
        functions.function(0);
        module.section(&functions);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        module.section(&memories);
        let mut exports = ExportSection::new();
        exports.export("routine", ExportKind::Func, 0);
        exports.export("memory", ExportKind::Memory, 0);
        module.section(&exports);
        let mut code = CodeSection::new();
        code.raw(body);
        module.section(&code);
        module.finish()
    }

    /// The address a routine run alone writes its result at, and the bytes
    /// either side of the result it must leave alone.
    const OUT: usize = 1024;
    const GUARD: usize = 16;

    /// Fuel for one call of a routine, far past what any operands cost it, so
    /// a routine that does not terminate traps instead of hanging the suite.
    const FUEL: u64 = 1_000_000;

    /// One routine run on its own: its four operand words and its address
    /// in, the words it wrote and its result out, and the fuel the call spent.
    struct Alone {
        store: Store<()>,
        instance: Instance,
        result_bytes: usize,
        spent: u64,
    }

    impl Alone {
        fn new(name: &str) -> Self {
            let wasm = alone(name, &routine_body(&golden_module(), name));
            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::WASM1)
                .validate_all(&wasm)
                .unwrap_or_else(|e| panic!("{name} alone is invalid at Wasm 1.0: {e}"));
            let mut config = Config::new();
            config.consume_fuel(true);
            let engine = Engine::new(&config).expect("an engine with fuel metering");
            let module = Module::new(&engine, &wasm).expect("the routine alone compiles");
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[]).expect("it instantiates");
            let result_bytes = if name.starts_with("__inf_mul") { 16 } else { 32 };
            Self { store, instance, result_bytes, spent: 0 }
        }

        /// The routine on `(a, b)`: the flag a multiplication returns, or `0`,
        /// and the words written through its address, or the trap. Every byte
        /// beside the result keeps the pattern written there before the call.
        fn call(&mut self, a: u128, b: u128) -> Result<(i32, Vec<u8>), Trap> {
            let memory = self.instance.get_memory(&mut self.store, "memory").expect("memory");
            let region = GUARD + self.result_bytes + GUARD;
            let pattern: Vec<u8> = (0..region).map(|i| (i * 13 + 5) as u8 | 0x40).collect();
            memory.write(&mut self.store, OUT - GUARD, &pattern).expect("in bounds");
            let args = (
                a as u64 as i64,
                (a >> 64) as u64 as i64,
                b as u64 as i64,
                (b >> 64) as u64 as i64,
                OUT as i32,
            );
            self.store.set_fuel(FUEL).expect("fuel metering is on");
            let flag = if self.result_bytes == 16 {
                let f: TypedFunc<(i64, i64, i64, i64, i32), i32> =
                    self.instance.get_typed_func(&mut self.store, "routine").expect("the routine");
                f.call(&mut self.store, args)
            } else {
                let f: TypedFunc<(i64, i64, i64, i64, i32), ()> =
                    self.instance.get_typed_func(&mut self.store, "routine").expect("the routine");
                f.call(&mut self.store, args).map(|()| 0)
            };
            self.spent = FUEL - self.store.get_fuel().expect("fuel metering is on");
            let flag = flag.map_err(|e| *e.downcast_ref::<Trap>().expect("a wasm trap"))?;
            let mut bytes = vec![0u8; region];
            memory.read(&self.store, OUT - GUARD, &mut bytes).expect("in bounds");
            assert_eq!(bytes[..GUARD], pattern[..GUARD], "the routine wrote below its address");
            assert_eq!(
                bytes[GUARD + self.result_bytes..],
                pattern[GUARD + self.result_bytes..],
                "the routine wrote past its result"
            );
            Ok((flag, bytes[GUARD..GUARD + self.result_bytes].to_vec()))
        }

        /// The routine on `(a, b)`, which must not trap: its flag and its
        /// result's 128-bit words.
        fn words(&mut self, a: u128, b: u128) -> (i32, Vec<u128>) {
            let (flag, bytes) = self
                .call(a, b)
                .unwrap_or_else(|trap| panic!("({a:#x}, {b:#x}) trapped: {trap:?}"));
            let words = bytes
                .chunks(16)
                .map(|chunk| u128::from_le_bytes(chunk.try_into().expect("16 bytes")))
                .collect();
            (flag, words)
        }
    }

    /// Operand pairs over every path of every routine: an edge cross product
    /// with zero divisors, then a stream whose bit lengths are drawn.
    fn pairs() -> Vec<(u128, u128)> {
        let mut edges = vec![0u128, 1, 2, 3];
        for k in [32, 63, 64, 96, 126, 127] {
            let p = 1u128 << k;
            edges.extend([p - 1, p, p + 1, p.wrapping_neg()]);
        }
        edges.extend([u128::MAX, u128::MAX - 1, u128::from(u64::MAX) << 64]);
        let mut pairs: Vec<(u128, u128)> =
            edges.iter().flat_map(|&a| edges.iter().map(move |&b| (a, b))).collect();
        let mut rng = XorShift(0x1234_5678_9ABC_DEF1);
        let drawn = |rng: &mut XorShift| {
            let bits = rng.next_u64() % 129;
            let value = if bits == 0 { 0 } else { rng.next_u128() >> (128 - bits) | 1u128 << (bits - 1) };
            if rng.next_u64() & 1 == 1 { value.wrapping_neg() } else { value }
        };
        for _ in 0..2000 {
            let a = drawn(&mut rng);
            let b = drawn(&mut rng);
            pairs.push((a, b));
        }
        pairs
    }

    /// `__inf_mul128_u` stores the wrapped product and returns 1 exactly when
    /// the exact product leaves `u128`, under no call site's guard.
    #[test]
    fn mul128_u_alone_returns_the_wrapped_product_and_the_overflow_flag() {
        let mut routine = Alone::new("__inf_mul128_u");
        let (mut fits, mut overflows) = (0, 0);
        for (a, b) in pairs() {
            let overflow = a.checked_mul(b).is_none();
            assert_eq!(
                routine.words(a, b),
                (i32::from(overflow), vec![a.wrapping_mul(b)]),
                "{a:#x} * {b:#x}"
            );
            if overflow { overflows += 1 } else { fits += 1 }
        }
        assert!(fits > 500 && overflows > 500, "{fits} fit, {overflows} overflow");
    }

    /// `__inf_mul128_s` stores the wrapped signed product and returns 1
    /// exactly when the exact product leaves `i128`.
    #[test]
    fn mul128_s_alone_returns_the_wrapped_product_and_the_overflow_flag() {
        let mut routine = Alone::new("__inf_mul128_s");
        let (mut fits, mut overflows) = (0, 0);
        for (a, b) in pairs() {
            let (sa, sb) = (a as i128, b as i128);
            let overflow = sa.checked_mul(sb).is_none();
            assert_eq!(
                routine.words(a, b),
                (i32::from(overflow), vec![sa.wrapping_mul(sb) as u128]),
                "{sa} * {sb}"
            );
            if overflow { overflows += 1 } else { fits += 1 }
        }
        assert!(fits > 500 && overflows > 500, "{fits} fit, {overflows} overflow");
    }

    /// `__inf_divmod128_u` stores the quotient and the remainder; on a zero
    /// divisor, which no call site lets through, it neither traps nor
    /// hangs, whatever the dividend — including one that fits a word, the
    /// path whose `i64.div_u` would trap natively.
    #[test]
    fn divmod128_u_alone_divides_and_never_traps() {
        let mut routine = Alone::new("__inf_divmod128_u");
        let mut zero_divisors = 0;
        for (a, b) in pairs() {
            match (a.checked_div(b), a.checked_rem(b)) {
                (Some(q), Some(r)) => {
                    assert_eq!(routine.words(a, b), (0, vec![q, r]), "{a:#x} / {b:#x}");
                }
                _ => {
                    routine.words(a, b);
                    zero_divisors += 1;
                }
            }
        }
        assert!(zero_divisors > 10, "{zero_divisors}");
        for a in [0u128, 1, u128::from(u64::MAX), 1 << 64, u128::MAX] {
            routine.words(a, 0);
        }
    }

    /// `__inf_divmod128_s` stores the truncated quotient and the remainder
    /// with the dividend's sign: `i128::MIN / -1` wraps to `i128::MIN` with a
    /// remainder of `0`, which a call site turns into a trap for `/` and
    /// returns for `%`. A zero divisor neither traps nor hangs.
    #[test]
    fn divmod128_s_alone_divides_and_never_traps() {
        let mut routine = Alone::new("__inf_divmod128_s");
        let mut zero_divisors = 0;
        for (a, b) in pairs() {
            let (sa, sb) = (a as i128, b as i128);
            if sb == 0 {
                routine.words(a, b);
                zero_divisors += 1;
            } else {
                let want = vec![sa.wrapping_div(sb) as u128, sa.wrapping_rem(sb) as u128];
                assert_eq!(routine.words(a, b), (0, want), "{sa} / {sb}");
            }
        }
        assert!(zero_divisors > 10, "{zero_divisors}");
        assert_eq!(
            routine.words(i128::MIN as u128, u128::MAX),
            (0, vec![i128::MIN as u128, 0]),
            "MIN / -1 wraps; MIN % -1 is 0"
        );
        for a in [0u128, 7, i128::MIN as u128, u128::MAX] {
            routine.words(a, 0);
        }
    }

    /// The most fuel a division may spend, by the length of its operands: the
    /// significant bits of the dividend, those of the divisor, and a ceiling
    /// some way above what either routine spends. The lengths are the classes
    /// the routines tell apart, so a class that falls back to a slower way of
    /// dividing breaks its ceiling: a bit at a time costs a hundred times a
    /// one-word division, and ten times two estimated digits.
    const FUEL_CEILINGS: [(&str, [u64; 2], [u64; 2], u64); 5] = [
        ("operands of one word", [1, 64], [1, 64], 120),
        ("a divisor below 2^32", [65, 127], [1, 32], 160),
        ("a longer one-word divisor", [65, 127], [33, 64], 330),
        ("a two-word divisor", [65, 127], [65, 127], 4200),
        ("a zero divisor", [1, 127], [0, 0], 4200),
    ];

    /// A division costs what its operands' class allows, whatever their signs.
    /// Each class is measured where its quotient is all ones, which makes the
    /// loop subtract every time, and over a stream.
    #[test]
    fn a_division_stays_within_the_fuel_ceiling_of_its_class() {
        let mut unsigned = Alone::new("__inf_divmod128_u");
        let mut signed = Alone::new("__inf_divmod128_s");
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        let drawn = |rng: &mut XorShift, [shortest, longest]: [u64; 2]| {
            let bits = shortest + rng.next_u64() % (longest - shortest + 1);
            if bits == 0 { 0 } else { rng.next_u128() >> (128 - bits) | 1u128 << (bits - 1) }
        };
        for (class, dividend, divisor, ceiling) in FUEL_CEILINGS {
            let smallest = if divisor[0] == 0 { 0 } else { 1u128 << (divisor[0] - 1) };
            let mut operands = vec![((1u128 << (dividend[1] - 1)) * 2 - 1, smallest)];
            operands.extend((0..500).map(|_| (drawn(&mut rng, dividend), drawn(&mut rng, divisor))));
            for (a, b) in operands {
                unsigned.words(a, b);
                assert!(unsigned.spent <= ceiling, "{class}: {a:#x} / {b:#x} spends {}", unsigned.spent);
                for (a, b) in [(a, b), (a.wrapping_neg(), b), (a, b.wrapping_neg()), (a.wrapping_neg(), b.wrapping_neg())] {
                    signed.words(a, b);
                    assert!(
                        signed.spent <= ceiling,
                        "{class}: {} / {} spends {}",
                        a as i128,
                        b as i128,
                        signed.spent
                    );
                }
            }
        }
    }
}

/// Which routines a module carries, where, and what else knows about them.
#[cfg(test)]
mod module_shape {
    use super::{ROUTINES, bodies, routine_names};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use crate::utils::{
        AnalysisMode, CodegenAttempt, codegen_attempt_with_mode, codegen_output, wasm_codegen,
    };
    use inference_wasm_codegen::CompilationMode;

    fn attempt(source: &str, mode: CompilationMode) -> inference_wasm_codegen::CodegenOutput {
        match codegen_attempt_with_mode(source, AnalysisMode::Run, mode) {
            CodegenAttempt::Ok(output) => *output,
            CodegenAttempt::Rejected(m) => panic!("`{source}` was refused in {mode:?}: {m}"),
            CodegenAttempt::Panicked(m) => panic!("`{source}` panicked in {mode:?}: {m}"),
        }
    }

    /// A module whose bodies apply no 128-bit `*`, `/` or `%` carries no
    /// routine, however much other 128-bit arithmetic, and however many
    /// narrower products and divisions, it holds.
    #[test]
    fn a_module_without_the_operators_carries_no_routine() {
        let source = "\
fn g(x: u128) -> u128 { return ~x; }
pub fn f(a: u128, b: u128) -> u128 { return (a + b) - (a << b) ^ g(b >> 3); }
pub fn h(a: i128) -> i128 { return -a; }
pub fn k(a: i64, b: i64) -> i64 { return (a * b) / b % a; }
pub fn w(a: u128) -> u64 { return wrapping(a as u64) * 3 / 2; }
";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
            wasm_codegen(source)
        };
        assert!(routine_names(&wasm).is_empty());
        assert!(bodies(&wasm).iter().all(|body| !body.name.starts_with("__inf_")));
    }

    /// No committed golden but the family written for them carries a
    /// routine: every other golden's source applies none of the operators.
    #[test]
    fn only_the_wide_runtime_golden_carries_routines() {
        let mut carriers = Vec::new();
        for path in crate::corpus::golden_wasm_artifacts() {
            let wasm = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if bodies(&wasm).iter().any(|body| body.name.starts_with("__inf_")) {
                carriers.push(crate::corpus::relative_to_test_data(&path));
            }
        }
        assert_eq!(
            carriers.iter().map(|p| p.replace('\\', "/")).collect::<Vec<_>>(),
            ["codegen/wasm/wide_runtime/wide_runtime.wasm"]
        );
    }

    /// A module carries exactly the routines its operators call, in the
    /// compiler's order whatever order the source applies them in, as its
    /// last functions.
    #[test]
    fn a_module_carries_only_the_routines_it_calls_in_a_fixed_order() {
        for (source, want) in [
            ("pub fn f(a: u128, b: u128) -> u128 { return a * b; }", &["__inf_mul128_u"][..]),
            ("pub fn f(a: i128, b: i128) -> i128 { return a % b; }", &["__inf_divmod128_s"][..]),
            ("pub fn f(a: i128, b: i128) -> i128 { return a / b; }", &["__inf_divmod128_s"][..]),
            (
                "pub fn f(a: u128, b: u128) -> u128 { return a / b; }\npub fn g(a: i128, b: i128) -> i128 { return a * b; }",
                &["__inf_mul128_s", "__inf_divmod128_u"][..],
            ),
            (
                "pub fn f(a: i128, b: i128) -> i128 { return a % b; }\n\
                 pub fn g(a: u128, b: u128) -> u128 { return a % b; }\n\
                 pub fn h(a: i128, b: i128) -> i128 { return wrapping(a * b); }\n\
                 pub fn k(a: u128, b: u128) -> u128 { return wrapping(a * b); }",
                &ROUTINES[..],
            ),
        ] {
            let wasm = wasm_codegen(source);
            assert_eq!(routine_names(&wasm), want, "{source}");
            let all = bodies(&wasm);
            let tail: Vec<&str> = all[all.len() - want.len()..].iter().map(|b| b.name.as_str()).collect();
            assert_eq!(tail, want, "the routines are the last functions: {source}");
        }
    }

    /// Every site of one operator calls the one routine; the module carries
    /// it once.
    #[test]
    fn every_site_of_an_operator_shares_one_routine() {
        let source = "\
pub fn f(a: u128, b: u128) -> u128 { return wrapping(a * b * a); }
pub fn g(a: u128, b: u128) -> u128 { return wrapping(b * a); }
struct S { w: u128; fn m(self, k: u128) -> u128 { return wrapping(self.w * k); } }
pub fn h(a: u128, b: u128) -> u128 { let s: S = S { w: a }; return s.m(b); }
";
        let wasm = wasm_codegen(source);
        assert_eq!(routine_names(&wasm), ["__inf_mul128_u"]);
        let routine = bodies(&wasm).into_iter().find(|b| b.name == "__inf_mul128_u").expect("it").index;
        let wat = wasmprinter::print_bytes(&wasm).expect("printable");
        assert_eq!(wat.matches("call $__inf_mul128_u").count(), 4, "{wat}");
        assert_eq!(wat.matches("call ").count(), 5, "four products and the method call: {wat}");
        assert!(wat.contains(&format!("(func $__inf_mul128_u (;{routine};)")), "{wat}");
    }

    /// A routine is not exported, whatever the program exports; the only
    /// names that refer to one are its `name`-section entry and its callers'
    /// `call`s.
    #[test]
    fn a_routine_is_not_exported() {
        let path = crate::utils::get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("wide_runtime")
            .join("wide_runtime.inf");
        let wasm = wasm_codegen(&std::fs::read_to_string(path).expect("the fixture"));
        let routine_indices: Vec<u32> = bodies(&wasm)
            .into_iter()
            .filter(|b| b.name.starts_with("__inf_"))
            .map(|b| b.index)
            .collect();
        assert_eq!(routine_indices.len(), 4);
        let mut exported = 0;
        for payload in inf_wasmparser::Parser::new(0).parse_all(&wasm) {
            if let Ok(inf_wasmparser::Payload::ExportSection(reader)) = payload {
                for export in reader {
                    let export = export.expect("an export");
                    exported += 1;
                    assert!(!export.name.starts_with("__inf_"), "`{}` is exported", export.name);
                    if export.kind == inf_wasmparser::ExternalKind::Func {
                        assert!(!routine_indices.contains(&export.index), "`{}`", export.name);
                    }
                }
            }
        }
        assert!(exported > 10, "the program's own exports are there: {exported}");
    }

    /// A product used only in a method body is served like one in a free
    /// function: the routine is there and the method runs.
    #[test]
    fn a_product_in_a_method_body_alone_is_served() {
        let source = "\
struct Acc { w: i128;
    fn times(self, k: i128) -> i128 { return self.w * k; }
    fn per(self, k: i128) -> i128 { return self.w % k; }
}
pub fn f(a: i128, b: i128) -> i128 { let x: Acc = Acc { w: a }; return x.times(b) + x.per(b); }
";
        let wasm = wasm_codegen(source);
        assert_eq!(routine_names(&wasm), ["__inf_mul128_s", "__inf_divmod128_s"]);
        let mut run = Runner::new(&wasm);
        for (a, b) in [(7i128, -3i128), (-(1 << 100), 5), (i128::MIN, -1), (3, 0), (i128::MAX, 2)] {
            let want = a
                .checked_mul(b)
                .zip((b != 0).then(|| a.wrapping_rem(b)))
                .and_then(|(p, r)| p.checked_add(r));
            run.expect_wide("f", &[Arg::S(a), Arg::S(b)], want.map(|v| v as u128));
        }
    }

    /// The routines follow every function derived from the source in a
    /// proof build too: the free functions, the methods and the
    /// specification functions, whose indices the obligations name.
    #[test]
    fn the_routines_follow_the_specification_functions_in_a_proof_build() {
        let source = "\
struct Acc { w: u128;
    fn per(self, k: u128) -> u128 { return self.w / k; }
}
fn ident(x: i32) -> i32 { return x; }
pub fn f(a: u128, b: u128) -> u128 { let x: Acc = Acc { w: a }; return x.per(b) * b; }
spec Same { fn same() forall { let i: i32 = @; assert(ident(i) == i); } }
";
        let proof = attempt(source, CompilationMode::Proof);
        let all = bodies(proof.wasm());
        let names: Vec<&str> = all.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["ident", "f", "Acc.per", "same", "__inf_mul128_u", "__inf_divmod128_u"]);
        let spec_indices: Vec<u32> = proof.spec_func_indices_by_spec().values().flatten().copied().collect();
        assert_eq!(spec_indices, [3], "the specification function keeps its index");
        let compile = attempt(source, CompilationMode::Compile);
        let names: Vec<String> = bodies(compile.wasm()).into_iter().map(|b| b.name).collect();
        assert_eq!(
            names,
            ["ident", "f", "Acc.per", "__inf_mul128_u", "__inf_divmod128_u"],
            "a compile build strips the specification and the routines follow the rest"
        );
    }

    /// A 128-bit product in a `forall` body demands its routine in a proof
    /// build, which compiles the body, and nothing in a compile build, which
    /// strips it, leaving a module with no routine at all.
    #[test]
    fn a_product_in_a_specification_body_demands_a_routine_only_in_a_proof_build() {
        let source = "spec S { fn r() forall { let n: i32 = @; let w: u128 = n as u128; let v: u128 = w * w; assert(n == n); } }\npub fn main() -> i32 { return 0; }";
        let proof = attempt(source, CompilationMode::Proof);
        assert_eq!(routine_names(proof.wasm()), ["__inf_mul128_u"]);
        let compile = {
            cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
            attempt(source, CompilationMode::Compile)
        };
        assert!(routine_names(compile.wasm()).is_empty());
    }

    /// The compiler's records of the module's functions name no routine: no
    /// frame entry, no export signature, no guarded function.
    #[test]
    fn no_record_of_the_module_names_a_routine() {
        let output = codegen_output(
            "pub fn f(a: u128, b: u128) -> u128 { return a * b / a % b; }\npub fn g(a: i128, b: i128) -> i128 { return a * b / a % b; }",
        );
        assert_eq!(routine_names(output.wasm()), ROUTINES);
        assert!(output.frame_sizes().keys().all(|k| !k.to_string().starts_with("__inf_")));
        assert_eq!(output.frame_sizes().len(), 2);
        assert!(output.guarded_functions().iter().all(|k| !k.to_string().starts_with("__inf_")));
        assert_eq!(output.guarded_functions().len(), 2);
        assert!(output.export_signatures().iter().all(|s| !format!("{s:?}").contains("__inf_")));
    }
}

/// A function of the program named with the prefix reserved for the routines
/// is refused, in every mode, at every kind of function, in any file, and
/// whether or not the module would carry a routine; a name that only
/// resembles the prefix is not.
#[cfg(test)]
mod reserved_names {
    use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt_with_mode, try_type_check_multi_file};
    use inference_wasm_codegen::CompilationMode;

    /// The `line:column` of the first `needle` in `source`, 1-based.
    fn position_of(source: &str, needle: &str) -> String {
        let offset = source.find(needle).unwrap_or_else(|| panic!("`{needle}` not in `{source}`"));
        let before = &source[..offset];
        let line = before.matches('\n').count() + 1;
        let column = offset - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
        format!("{line}:{column}")
    }

    fn refusal(source: &str, mode: CompilationMode) -> String {
        match codegen_attempt_with_mode(source, AnalysisMode::Run, mode) {
            CodegenAttempt::Rejected(message) => message,
            CodegenAttempt::Ok(_) => panic!("`{source}` must be refused in {mode:?}"),
            CodegenAttempt::Panicked(m) => panic!("`{source}` panicked in {mode:?}: {m}"),
        }
    }

    fn expected(name: &str, at: &str) -> String {
        format!(
            "{at}: the function `{name}` is named with the prefix `__inf_`, which is reserved \
             for the routines the compiler generates; rename the function"
        )
    }

    #[test]
    fn every_kind_of_function_is_refused_in_every_mode() {
        for (source, name) in [
            ("pub fn __inf_mul128_u(x: i32) -> i32 { return x; }", "__inf_mul128_u"),
            ("fn __inf_helper(x: i32) -> i32 { return x; }\npub fn main() -> i32 { return __inf_helper(1); }", "__inf_helper"),
            ("pub fn __inf_(x: u128, y: u128) -> u128 { return x * y; }", "__inf_"),
            ("struct S { a: i32;\n    fn __inf_get(self) -> i32 { return self.a; }\n}\npub fn main() -> i32 { return 0; }", "__inf_get"),
            ("struct S { a: i32;\n    fn __inf_make(a: i32) -> S { let s: S = S { a: a }; return s; }\n}\npub fn main() -> i32 { return 0; }", "__inf_make"),
            ("spec Sp { fn __inf_r() forall { let n: i32 = @; assert(n == n); } }\npub fn main() -> i32 { return 0; }", "__inf_r"),
            ("spec Sp { fn __inf_helper(x: i32) -> i32 { return x; } fn r() forall { let n: i32 = @; assert(__inf_helper(n) == n); } }\npub fn main() -> i32 { return 0; }", "__inf_helper"),
        ] {
            for mode in [CompilationMode::Compile, CompilationMode::Proof] {
                let message = {
                    cov_mark::check_count!(wasm_codegen_reserved_function_name_rejected, 1);
                    refusal(source, mode)
                };
                let at = position_of(source, &format!("{name}("));
                assert_eq!(message, expected(name, &at), "{source} in {mode:?}");
            }
        }
    }

    #[test]
    fn a_method_of_a_specification_struct_is_refused() {
        let source = "spec Sp { struct T { a: i32;\n    fn __inf_m(self) -> i32 { return self.a; }\n}\nfn r() forall { let n: i32 = @; assert(n == n); } }\npub fn main() -> i32 { return 0; }";
        match codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Proof) {
            CodegenAttempt::Rejected(message) => {
                assert_eq!(message, expected("__inf_m", &position_of(source, "__inf_m(")));
            }
            CodegenAttempt::Ok(_) => panic!("refused"),
            CodegenAttempt::Panicked(m) => panic!("panicked: {m}"),
        }
    }

    #[test]
    fn a_function_in_an_imported_file_is_refused() {
        let main = "use util;\npub fn run() -> i32 { return util::helper(); }\n";
        let util = "pub fn helper() -> i32 { return __inf_twice(3); }\nfn __inf_twice(x: i32) -> i32 { return x + x; }\n";
        let ctx = try_type_check_multi_file(&[(vec![], main), (vec!["util"], util)])
            .expect("the program type-checks");
        let error = {
            cov_mark::check_count!(wasm_codegen_reserved_function_name_rejected, 1);
            inference_wasm_codegen::codegen(&ctx, "output", inference_wasm_codegen::CodegenOptions::default())
                .expect_err("the imported file's function is refused")
        };
        assert_eq!(error.to_string(), expected("__inf_twice", &position_of(util, "__inf_twice(x")));
    }

    #[test]
    fn a_name_that_only_resembles_the_prefix_is_accepted() {
        for name in ["_inf_x", "__infx", "__inf", "x__inf_", "a__inf_b", "__Inf_x", "inf_x", "___inf_x"] {
            let source = format!(
                "fn {name}(a: u128, b: u128) -> u128 {{ return a * b / b; }}\npub fn main(a: u128) -> u128 {{ return {name}(a, 3); }}"
            );
            match codegen_attempt_with_mode(&source, AnalysisMode::Run, CompilationMode::Compile) {
                CodegenAttempt::Ok(_) => {}
                CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                    panic!("`{name}` is not reserved: {m}")
                }
            }
        }
    }

    /// An `external fn` is an import named by its module and field, and never
    /// enters the `name` section, so the prefix is not refused there.
    #[test]
    fn an_imported_function_is_not_checked() {
        let source = "external fn __inf_host(x: i32) -> i32;\nuse { __inf_host } from env;\npub fn main() -> i32 { return __inf_host(1); }";
        match codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Compile) {
            CodegenAttempt::Ok(_) => {}
            CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => panic!("{m}"),
        }
    }
}

/// The `.v` a proof build translates to when its module carries routines:
/// they are ordinary module functions, after the ones the obligations name.
#[cfg(test)]
pub(super) mod proof_translation {
    use crate::rocq_test_support::generate_v;

    /// The `mod_funcs` entries of `v`, in order.
    pub(in crate::codegen::wasm) fn module_funcs(v: &str) -> Vec<String> {
        let start = v.find("mod_funcs :=").unwrap_or_else(|| panic!("no `mod_funcs` in:\n{v}"));
        let rest = &v[start + "mod_funcs :=".len()..];
        let end = rest.find("nil").expect("the list ends in `nil`");
        rest[..end]
            .split("::")
            .map(|item| item.trim().trim_start_matches('(').trim().to_string())
            .filter(|item| !item.is_empty())
            .collect()
    }

    #[test]
    fn the_routines_trail_every_retained_function_in_the_v() {
        let v = generate_v("spec_wide_routines.inf", "spec_wide_routines");
        let funcs = module_funcs(&v);
        let routines: Vec<&String> = funcs.iter().filter(|f| f.contains("inf_")).collect();
        assert_eq!(routines.len(), 4, "{funcs:?}");
        let first_routine = funcs.iter().position(|f| f.contains("inf_")).expect("a routine");
        assert_eq!(first_routine, funcs.len() - 4, "the routines are last: {funcs:?}");
        for routine in &routines {
            assert!(v.contains(&format!("Definition {routine} : module_func :=")), "{routine}:\n{v}");
        }
        assert!(v.contains("BOI_mul"), "a routine's products are translated");
        assert!(v.contains("(BOI_div SX_U)") && v.contains("(BOI_rem SX_U)"), "and its division");
    }

    /// The `Definition name : module_func` of `v` from `modfunc_locals` to its
    /// end, with every run of whitespace one space: the locals and the body,
    /// without the type index, which is the module's own.
    fn routine_definition(v: &str, name: &str) -> String {
        let head = format!("Definition {name} : module_func :=");
        let start = v.find(&head).unwrap_or_else(|| panic!("no `{head}` in:\n{v}"));
        let rest = &v[start..];
        let end = rest.find("|}.").unwrap_or_else(|| panic!("`{name}` does not end"));
        let definition = &rest[..end];
        let locals = definition
            .find("modfunc_locals")
            .unwrap_or_else(|| panic!("`{name}` declares no locals:\n{definition}"));
        definition[locals..].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The multiply routines are a contract a proof reads: wasm-verifier
    /// states its specifications of `__inf_mul128_u` and `__inf_mul128_s`
    /// over the locals and instructions committed in
    /// `tests/test_data/rocq/wide_mul_routines.v`. A change to either
    /// routine's body leaves those specifications about code no module
    /// carries, so it must fail here first.
    #[test]
    fn the_multiply_routines_print_the_bodies_their_specifications_read() {
        assert_routines_print_their_committed_bodies(
            "wide_mul_routines.v",
            ["f_inf_mul128_u", "f_inf_mul128_s"],
        );
    }

    /// The divide routines are the same kind of contract: wasm-verifier
    /// states its specifications of `__inf_divmod128_u` and
    /// `__inf_divmod128_s` over the locals and instructions committed in
    /// `tests/test_data/rocq/wide_div_routines.v`.
    #[test]
    fn the_divide_routines_print_the_bodies_their_specifications_read() {
        assert_routines_print_their_committed_bodies(
            "wide_div_routines.v",
            ["f_inf_divmod128_u", "f_inf_divmod128_s"],
        );
    }

    /// Asserts that proof mode prints, for each of `names`, the locals and
    /// instructions the fixture `tests/test_data/rocq/<fixture>` commits.
    fn assert_routines_print_their_committed_bodies(fixture: &str, names: [&str; 2]) {
        let v = generate_v("spec_wide_routines.inf", "spec_wide_routines");
        for name in names {
            assert_routine_prints_its_committed_body(&v, fixture, name);
        }
    }

    /// Asserts that `v` prints, for the routine `name`, the locals and
    /// instructions the fixture `tests/test_data/rocq/<fixture>` commits.
    #[track_caller]
    pub(in crate::codegen::wasm) fn assert_routine_prints_its_committed_body(
        v: &str,
        fixture: &str,
        name: &str,
    ) {
        let path = crate::utils::get_test_data_path().join("rocq").join(fixture);
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let printed = routine_definition(v, name);
        assert!(printed.len() > 1000, "`{name}` has a body: {printed}");
        assert_eq!(
            printed,
            routine_definition(&committed, name),
            "`{name}` no longer prints the body {} commits; the wasm-verifier \
             specification of this routine is stated over that body and has to move \
             with it",
            path.display()
        );
    }
}
