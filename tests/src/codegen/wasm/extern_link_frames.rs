//! Linking Inference libraries whose functions have stack frames, from source to
//! execution.
//!
//! The library and the program share one stack once linked. Every program here
//! holds an array of known values across the call and checks it afterwards, so a
//! library frame on top of the program's is a wrong answer, and every answer is
//! compared with the same computation in Rust.

#[cfg(test)]
mod extern_link_frames_tests {
    use crate::corpus::{
        carries_verification_operator, has_import_section, single_file_corpus_sources,
    };
    use crate::utils::{AnalysisMode, codegen_impl_with_features};
    use inference::wasm_link::{SearchPath, resolve_external_modules};
    use inference::{
        FrameRefusal, LinkError, LinkOptions, LinkOutput, link_with_options, parse, type_check,
    };
    use inference_wasm_codegen::{CompilationMode, EmitFeatures, Target};
    use std::collections::BTreeMap;
    use wasmtime::{Config, Engine, ExternType, Instance, Module, OptLevel, Store, Trap, Val, ValType};

    const BULK: EmitFeatures = EmitFeatures { bulk_memory: true };
    const PLAIN: EmitFeatures = EmitFeatures { bulk_memory: false };

    fn compile(source: &str, features: EmitFeatures) -> Vec<u8> {
        codegen_impl_with_features(
            source,
            Target::Wasm32,
            CompilationMode::Compile,
            Target::Wasm32.default_opt_level(),
            AnalysisMode::Run,
            features,
        )
        .unwrap_or_else(|e| panic!("must compile: {e}\n{source}"))
        .wasm()
        .to_vec()
    }

    /// Links `program` against `libraries`, given as `(module, bytes)`, with the
    /// write contracts its `external fn` declarations state.
    fn link(
        program: &str,
        features: EmitFeatures,
        libraries: &[(&str, Vec<u8>)],
    ) -> Result<LinkOutput, LinkError> {
        let dir = tempfile::tempdir().expect("a library directory");
        for (name, bytes) in libraries {
            std::fs::write(dir.path().join(format!("{name}.wasm")), bytes).expect("written");
        }
        let typed = type_check(parse(program).expect("parses")).expect("type-checks");
        let mut search_path = SearchPath::new();
        search_path.push_lib_dir(dir.path().to_path_buf());
        let externals = resolve_external_modules(&typed, &search_path, None).expect("resolves");
        link_with_options(
            &compile(program, features),
            &externals.module_bytes(),
            Some(&externals.contracts),
            &LinkOptions::default(),
        )
        .map_err(|e| e.downcast().expect("a link error"))
    }

    fn instantiate(wasm: &[u8]) -> (Store<()>, Instance) {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).expect("a valid module");
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).expect("instantiates");
        (store, instance)
    }

    /// What the export `name` returns for `(a, b)`, or `None` when it traps.
    fn call(wasm: &[u8], name: &str, a: u64, b: u64) -> Option<u64> {
        let (mut store, instance) = instantiate(wasm);
        instance
            .get_typed_func::<(i64, i64), i64>(&mut store, name)
            .expect("`(u64, u64) -> u64`")
            .call(&mut store, (a.cast_signed(), b.cast_signed()))
            .ok()
            .map(i64::cast_unsigned)
    }

    /// Calls `mix` with an array of known values in its own frame, and returns 0
    /// instead of the result when one of them changed.
    const GUARDED: &str = "\
external fn mix(a: u64, b: u64) -> u64;
use { mix } from mathlib;
pub fn run(a: u64, b: u64) -> u64 {
    let guard: [u64; 4] = [11, 22, 33, 44];
    let r: u64 = mix(a, b);
    if guard[0] != 11 { return 0; }
    if guard[1] != 22 { return 0; }
    if guard[2] != 33 { return 0; }
    if guard[3] != 44 { return 0; }
    return r;
}";

    /// What a library shows, its source, which exports `mix(u64, u64) -> u64`, and
    /// what that computes.
    type Library = (&'static str, &'static str, fn(u64, u64) -> u64);

    /// None of these returns 0 for [`ARGUMENTS`].
    const LIBRARIES: &[Library] = &[
        (
            "a local array",
            "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 3] = [a, b, 7]; return (xs[0] ^ xs[1]) | xs[2]; }",
            |a, b| (a ^ b) | 7,
        ),
        (
            "an array written by literal index",
            "pub fn mix(a: u64, b: u64) -> u64 { let mut xs: [u64; 4] = [1, 1, 1, 1]; xs[2] = a; xs[3] = b; return (xs[2] & xs[3]) | xs[0]; }",
            |a, b| (a & b) | 1,
        ),
        (
            "a struct returned by a helper",
            "struct P { x: u64; y: u64; }\nfn pair(a: u64, b: u64) -> P { let p: P = P { x: a ^ b, y: 9 }; return p; }\npub fn mix(a: u64, b: u64) -> u64 { let p: P = pair(a, b); return p.x | p.y; }",
            |a, b| (a ^ b) | 9,
        ),
        (
            "an array passed to a helper",
            "fn pick(xs: [u64; 3]) -> u64 { return xs[0] ^ xs[2]; }\npub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 3] = [a, 5, b]; return pick(xs) | 1; }",
            |a, b| (a ^ b) | 1,
        ),
        (
            "an array copied whole",
            "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 2] = [a, b]; let ys: [u64; 2] = xs; return (ys[0] ^ ys[1]) | 1; }",
            |a, b| (a ^ b) | 1,
        ),
        (
            "a 128-bit product",
            "pub fn mix(a: u64, b: u64) -> u64 { let p: u128 = (a as u128) * (b as u128); return (wrapping((p >> 64) as u64) ^ wrapping(p as u64)) | 1; }",
            |a, b| {
                let p = u128::from(a) * u128::from(b);
                ((p >> 64) as u64 ^ p as u64) | 1
            },
        ),
        (
            "a 128-bit remainder",
            "pub fn mix(a: u64, b: u64) -> u64 { let w: u128 = ((a as u128) << 64) | (b as u128); return wrapping((w % ((b as u128) + 1)) as u64) | 1; }",
            |a, b| ((((u128::from(a) << 64) | u128::from(b)) % (u128::from(b) + 1)) as u64) | 1,
        ),
        (
            "a helper that loops before it returns 128 bits",
            "fn spread(a: u64, n: u64) -> u128 { let mut r: u128 = 1; let mut i: u64 = 0; loop i < n { r = (r << 1) ^ (a as u128); i = i + 1; } return r; }\npub fn mix(a: u64, b: u64) -> u64 { let w: u128 = spread(a, b % 70); return wrapping((w >> 64) as u64) ^ wrapping(w as u64) | 1; }",
            |a, b| {
                let w = (0..b % 70).fold(1u128, |r, _| (r << 1) ^ u128::from(a));
                ((w >> 64) as u64 ^ w as u64) | 1
            },
        ),
        (
            "a loop before the epilogue",
            "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 2] = [a, 3]; let mut r: u64 = 1; let mut i: u64 = 0; loop i < b % 9 { r = (r ^ xs[0]) | xs[1]; i = i + 1; } return r; }",
            |a, b| (0..b % 9).fold(1, |r, _| (r ^ a) | 3),
        ),
        (
            "a loop left by a break, then an early return",
            "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 2] = [a | 1, b | 1]; let mut i: u64 = 0; loop i < 10 { if i == b % 20 { break; } i = i + 1; } if i < 10 { return xs[0]; } return xs[1]; }",
            |a, b| if b % 20 < 10 { a | 1 } else { b | 1 },
        ),
        (
            "both arms returning",
            "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 2] = [a | 1, b | 1]; if a > b { return xs[0]; } else { return xs[1]; } }",
            |a, b| if a > b { a | 1 } else { b | 1 },
        ),
        (
            "frames nested three deep",
            "fn low(a: u64) -> [u64; 2] { let xs: [u64; 2] = [a, a ^ 1]; return xs; }\nfn middle(a: u64, b: u64) -> [u64; 3] { let l: [u64; 2] = low(a); let xs: [u64; 3] = [l[0], l[1], b]; return xs; }\npub fn mix(a: u64, b: u64) -> u64 { let m: [u64; 3] = middle(a, b); return (m[0] ^ m[2]) | m[1] | 1; }",
            |a, b| (a ^ b) | (a ^ 1) | 1,
        ),
    ];

    const ARGUMENTS: &[(u64, u64)] = &[
        (0, 0),
        (1, 69),
        (u64::MAX, u64::MAX),
        (0x0123_4567_89AB_CDEF, 5),
        (0xFEDC_BA98_7654_3210, 0x8000_0000_0000_0013),
    ];

    #[test]
    fn a_library_with_frames_computes_what_it_computes_alone() {
        for &(what, source, value) in LIBRARIES {
            for library_features in [PLAIN, BULK] {
                let library = compile(source, library_features);
                for program_features in [PLAIN, BULK] {
                    let linked = link(GUARDED, program_features, &[("mathlib", library.clone())])
                        .unwrap_or_else(|e| panic!("{what}: {e}"));
                    for &(a, b) in ARGUMENTS {
                        let want = Some(value(a, b));
                        assert_eq!(call(&library, "mix", a, b), want, "{what}, alone: {a:#x} {b:#x}");
                        assert_eq!(call(&linked.wasm, "run", a, b), want, "{what}: {a:#x} {b:#x}");
                    }
                }
            }
        }
    }

    #[test]
    fn two_libraries_and_the_program_use_one_stack() {
        let program = "\
external fn mix(a: u64, b: u64) -> u64;
external fn blend(a: u64, b: u64) -> u64;
use { mix } from mathlib;
use { blend } from other;
pub fn run(a: u64, b: u64) -> u64 {
    let guard: [u64; 3] = [a, b, 5];
    let r: u64 = blend(mix(a, b), mix(b, a));
    if guard[0] != a { return 0; }
    if guard[1] != b { return 0; }
    return r ^ guard[2];
}";
        let other = "pub fn blend(a: u64, b: u64) -> u64 { let xs: [u64; 2] = [a, b]; let ys: [u64; 2] = xs; return ys[0] ^ ys[1] ^ 6; }";
        for &(what, source, value) in LIBRARIES {
            let libraries = [("mathlib", compile(source, PLAIN)), ("other", compile(other, PLAIN))];
            let linked =
                link(program, PLAIN, &libraries).unwrap_or_else(|e| panic!("{what}: {e}"));
            for &(a, b) in ARGUMENTS {
                assert_eq!(
                    call(&linked.wasm, "run", a, b),
                    Some(value(a, b) ^ value(b, a) ^ 3),
                    "{what}: {a:#x} {b:#x}"
                );
            }
        }
    }

    #[test]
    fn a_program_without_frames_or_memory_takes_a_library_with_frames() {
        let program = "external fn mix(a: u64, b: u64) -> u64;\nuse { mix } from mathlib;\npub fn run(a: u64, b: u64) -> u64 { return mix(a, b); }";
        for &(what, source, value) in LIBRARIES {
            let linked = link(program, PLAIN, &[("mathlib", compile(source, PLAIN))])
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            for &(a, b) in ARGUMENTS {
                assert_eq!(call(&linked.wasm, "run", a, b), Some(value(a, b)), "{what}");
            }
        }
    }

    /// `infc` normalizes a narrow parameter and checks an enum tag before the
    /// prologue, on both sides of the link.
    #[test]
    fn narrow_and_enum_parameters_before_a_prologue_link_and_run() {
        let library = "\
enum Op { Low, High }
fn choose(op: Op, xs: [u64; 2]) -> u64 { if op == Op::Low { return xs[0]; } return xs[1]; }
pub fn pick(high: bool, by: u8) -> u64 {
    let xs: [u64; 2] = [100, 200];
    if high { return choose(Op::High, xs) + (by as u64); }
    return choose(Op::Low, xs) + (by as u64);
}
pub fn tagged(op: Op, by: u8) -> u64 {
    let xs: [u64; 2] = [300, 400];
    return choose(op, xs) + (by as u64);
}";
        let program = "\
external fn pick(high: bool, by: u8) -> u64;
external fn tagged(op: Op, by: u8) -> u64;
use { pick, tagged } from mathlib;
enum Op { Low, High }
enum Side { Left, Right }
pub fn run(side: Side, high: bool, by: u8) -> u64 {
    let guard: [u64; 2] = [1, 2];
    let r: u64 = pick(high, by);
    if side == Side::Left { return r + guard[0]; }
    return r + guard[1];
}
pub fn run_tagged(op: Op, by: u8) -> u64 {
    let guard: [u64; 2] = [1, 2];
    let r: u64 = tagged(op, by);
    if guard[0] + guard[1] != 3 { return 0; }
    return r;
}";
        let library = compile(library, PLAIN);
        let linked = link(program, PLAIN, &[("mathlib", library)]).unwrap_or_else(|e| panic!("{e}"));
        let (mut store, instance) = instantiate(&linked.wasm);
        let run = instance
            .get_typed_func::<(i32, i32, i32), i64>(&mut store, "run")
            .expect("exported");
        for (side, high, by, want) in [(0, 0, 7, 108), (1, 1, 7, 209), (0, 1, 255, 456), (1, 0, 0x1FF, 357)] {
            assert_eq!(run.call(&mut store, (side, high, by)).expect("no trap"), want);
        }
        run.call(&mut store, (2, 0, 0)).expect_err("no such variant");
        let run_tagged = instance
            .get_typed_func::<(i32, i32), i64>(&mut store, "run_tagged")
            .expect("exported");
        for (op, by, want) in [(0, 7, 307), (1, 7, 407), (1, 255, 655)] {
            assert_eq!(run_tagged.call(&mut store, (op, by)).expect("no trap"), want);
        }
        run_tagged.call(&mut store, (2, 0)).expect_err("no such variant");
    }

    /// The library reads the program's array at a run-time index, which the
    /// caller's pointer justifies, and has a frame of its own besides.
    #[test]
    fn a_library_with_a_frame_may_index_the_programs_array() {
        let library = "\
pub fn sum(xs: [u64; 4], scale: u64) -> u64 {
    let factors: [u64; 2] = [scale, 1];
    let mut total: u64 = 0;
    let mut i: i32 = 0;
    loop i < 4 { total = total + xs[i] * factors[0] + factors[1]; i = i + 1; }
    return total;
}";
        let program = "\
external fn sum(xs: [u64; 4], scale: u64) -> u64;
use { sum } from mathlib;
pub fn run(a: u64, b: u64) -> u64 {
    let xs: [u64; 4] = [a, b, 3, 4];
    let r: u64 = sum(xs, 10);
    if xs[0] != a { return 0; }
    if xs[3] != 4 { return 0; }
    return r;
}";
        let linked = link(program, PLAIN, &[("mathlib", compile(library, PLAIN))])
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(call(&linked.wasm, "run", 1, 2), Some(104));
    }

    /// The reason a library is refused, and the function it names.
    #[track_caller]
    fn refused(library: &str, features: EmitFeatures) -> (String, FrameRefusal) {
        match link(GUARDED, PLAIN, &[("mathlib", compile(library, features))]) {
            Err(LinkError::LibraryFrameRefused { module, field, function, reason }) => {
                assert_eq!((module.as_str(), field.as_str()), ("mathlib", "mix"));
                (function, reason)
            }
            Err(e) => panic!("refused for another reason: {e}\n{library}"),
            Ok(_) => panic!("must be refused:\n{library}"),
        }
    }

    #[test]
    fn a_frame_indexed_at_run_time_is_refused() {
        let direct = "pub fn mix(a: u64, b: u64) -> u64 { let mut xs: [u64; 4] = [1, 2, 3, 4]; let mut i: i32 = 0; loop i < 4 { xs[i] = a; i = i + 1; } return xs[0] ^ b; }";
        let through_helper = "fn total(xs: [u64; 4]) -> u64 { let mut t: u64 = 0; let mut i: i32 = 0; loop i < 4 { t = t ^ xs[i]; i = i + 1; } return t; }\npub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 4] = [a, b, 3, 4]; return total(xs); }";
        for features in [PLAIN, BULK] {
            assert_eq!(
                refused(direct, features),
                ("mix".to_string(), FrameRefusal::RunTimeAddress)
            );
            assert_eq!(
                refused(through_helper, features),
                ("total".to_string(), FrameRefusal::RunTimeAddress)
            );
        }
    }

    /// The linker's message states code generation's limit for zeroing a frame
    /// store by store. A frame at the limit links, and the next larger one is
    /// refused unless the library is built with bulk memory, as the message says.
    #[test]
    fn a_frame_above_the_unrolled_limit_needs_bulk_memory() {
        let frame_of = |elements: usize| {
            let zeros = vec!["a"; elements].join(", ");
            format!(
                "pub fn mix(a: u64, b: u64) -> u64 {{ let xs: [u64; {elements}] = [{zeros}]; return (xs[{}] ^ b) | 1; }}",
                elements - 1
            )
        };
        for (elements, bytes) in [(16, 128), (18, 144)] {
            for features in [PLAIN, BULK] {
                let source = frame_of(elements);
                if bytes > 128 && features == PLAIN {
                    assert_eq!(
                        refused(&source, features),
                        ("mix".to_string(), FrameRefusal::LargeFrame { bytes })
                    );
                    continue;
                }
                let linked = link(GUARDED, PLAIN, &[("mathlib", compile(&source, features))])
                    .unwrap_or_else(|e| panic!("{bytes} bytes: {e}"));
                assert_eq!(call(&linked.wasm, "run", 6, 3), Some(5), "{bytes} bytes");
            }
        }
    }

    /// The merged chain is measured, so a program that A036 accepted is refused
    /// when a library's frames no longer fit beside its own.
    #[test]
    fn a_library_frame_that_does_not_fit_the_stack_is_refused() {
        let library = |elements: usize| {
            let source = format!(
                "pub fn mix(a: u64, b: u64) -> u64 {{ let xs: [u64; {elements}] = [{}]; return xs[0] ^ b; }}",
                vec!["a"; elements].join(", ")
            );
            compile(&source, BULK)
        };
        // The program's frame is 48 bytes and the stack 65536.
        let error = link(GUARDED, PLAIN, &[("mathlib", library(8190))]).expect_err("refused");
        let LinkError::StackBudgetExceeded { needed, available, chain } = &error else {
            panic!("refused for another reason: {error}");
        };
        assert_eq!(chain.len(), 2, "{error}");
        assert_eq!(*available, 65536);
        assert!(*needed > 65536, "{error}");
        let over = usize::try_from(needed.next_multiple_of(16) - 65536).expect("small") / 8;
        let linked = link(GUARDED, PLAIN, &[("mathlib", library(8190 - over))])
            .unwrap_or_else(|e| panic!("exactly fits: {e}"));
        assert_eq!(call(&linked.wasm, "run", 6, 3), Some(5));
    }

    /// A program that calls `lib::{export}` with its own arguments from a frame
    /// of known values, and traps if one of them changed.
    fn guarded_caller(export: &str, params: &[ValType], results: &[ValType]) -> Vec<u8> {
        let list = |keyword: &str, types: &[ValType]| {
            types.iter().fold(String::new(), |text, ty| format!("{text} ({keyword} {ty})"))
        };
        let signature = list("param", params) + &list("result", results);
        let fp = params.len();
        let arguments = (0..params.len()).fold(String::new(), |t, i| format!("{t} local.get {i}"));
        wat::parse_str(format!(
            "(module (import \"lib\" \"{export}\" (func $f{signature}))
               (memory (export \"memory\") 1 1)
               (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 65536))
               (func (export \"run\"){signature} (local i32)
                 global.get $sp i32.const 32 i32.sub local.tee {fp} global.set $sp
                 local.get {fp} i64.const 0x1111111122222222 i64.store
                 local.get {fp} i64.const 0x3333333344444444 i64.store offset=24
                 {arguments} call $f
                 local.get {fp} i64.load i64.const 0x1111111122222222 i64.ne
                 local.get {fp} i64.load offset=24 i64.const 0x3333333344444444 i64.ne
                 i32.or if unreachable end
                 local.get {fp} i32.const 32 i32.add global.set $sp))"
        ))
        .expect("a valid program")
    }

    /// The results of `export`, `Err` with the trap when it traps, and `None`
    /// when it runs out of fuel.
    fn outcome(module: &Module, export: &str, args: &[Val]) -> Option<Result<Vec<u64>, Trap>> {
        let mut store = Store::new(module.engine(), ());
        store.set_fuel(100_000).expect("fuel is on");
        let instance = Instance::new(&mut store, module, &[]).expect("instantiates");
        let function = instance.get_func(&mut store, export).expect("exported");
        let mut results = vec![Val::I32(0); function.ty(&store).results().len()];
        match function.call(&mut store, args, &mut results) {
            Ok(()) => Some(Ok(results
                .iter()
                .map(|result| match result {
                    Val::I32(value) => u64::from(value.cast_unsigned()),
                    Val::I64(value) => value.cast_unsigned(),
                    other => panic!("no such result type: {other:?}"),
                })
                .collect())),
            Err(error) => match error.downcast::<Trap>().expect("a trap") {
                Trap::OutOfFuel => None,
                trap => Some(Err(trap)),
            },
        }
    }

    /// Links every exported function of the corpus as a library. Each either
    /// computes what it computes alone, or is refused for something its source
    /// does: no function `infc` emits may be refused for handling the stack
    /// pointer in another way, or for leaving its frame.
    #[test]
    fn every_corpus_export_links_and_runs_as_alone_or_is_refused_for_its_source() {
        let mut config = Config::new();
        config.consume_fuel(true).cranelift_opt_level(OptLevel::None);
        let engine = Engine::new(&config).expect("an engine");
        let mut linked = 0;
        let mut refused: BTreeMap<&str, usize> = BTreeMap::new();
        for (path, source) in single_file_corpus_sources() {
            for features in [PLAIN, BULK] {
                let Ok(output) = codegen_impl_with_features(
                    &source,
                    Target::Wasm32,
                    CompilationMode::Compile,
                    Target::Wasm32.default_opt_level(),
                    AnalysisMode::Skip,
                    features,
                ) else {
                    continue;
                };
                let library = output.wasm();
                if has_import_section(library) || carries_verification_operator(library) {
                    continue;
                }
                let module = Module::new(&engine, library).expect("a valid module");
                for export in module.exports() {
                    let ExternType::Func(ty) = export.ty() else {
                        continue;
                    };
                    let (params, results): (Vec<_>, Vec<_>) =
                        (ty.params().collect(), ty.results().collect());
                    let program = guarded_caller(export.name(), &params, &results);
                    let what = format!("{path}::{}, bulk memory {}", export.name(), features.bulk_memory);
                    let merged = match inference::link(&program, &[("lib", library)], None) {
                        Ok(merged) => merged,
                        Err(e) => {
                            let kind = match e.downcast_ref().expect("a link error") {
                                LinkError::LibraryFrameRefused { reason, .. } => match reason {
                                    FrameRefusal::RunTimeAddress => "run-time address",
                                    FrameRefusal::LargeFrame { .. } => "large frame",
                                    FrameRefusal::MixedPointer => "mixed pointer",
                                    FrameRefusal::BulkCopy { .. } => "bulk copy",
                                    FrameRefusal::NotCanonical | FrameRefusal::OutsideFrame => {
                                        panic!("{what}: {e}")
                                    }
                                },
                                LinkError::RequiresRelocatableBuild { .. } => "relocatable",
                                _ => panic!("{what}: {e}"),
                            };
                            *refused.entry(kind).or_default() += 1;
                            continue;
                        }
                    };
                    linked += 1;
                    let merged = Module::new(&engine, merged).expect("a valid module");
                    for value in [0i32, 1, 3, 40] {
                        let args: Vec<Val> = params
                            .iter()
                            .map(|ty| match ty {
                                ValType::I64 => Val::I64(value.into()),
                                _ => Val::I32(value),
                            })
                            .collect();
                        let alone = outcome(&module, export.name(), &args);
                        if alone.is_some() {
                            assert_eq!(outcome(&merged, "run", &args), alone, "{what} at {value}");
                        }
                    }
                }
            }
        }
        // Every kind of refusal the corpus is known to hold, so that a sweep that
        // linked nothing, or stopped refusing, does not pass.
        let kinds: Vec<&str> = refused.keys().copied().collect();
        assert_eq!(kinds, ["bulk copy", "large frame", "relocatable", "run-time address"]);
        assert!(linked > 1500, "only {linked} exports linked; refused: {refused:?}");
    }
}
