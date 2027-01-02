//! Linking a proof build whose obligations apply scalar adapters.
//!
//! An adapter is a function the proof build appends to the program, with a stack
//! frame of its own and a call to one of the program's functions (#560). Linking
//! moves every function index, checks the form of every frame and measures the
//! deepest call chain, so each test here builds the program and its library from
//! source, links them, and looks at the adapters in the merged module: what they
//! compute, what they are charged for, and what the emitted proof applies.

#[cfg(test)]
mod extern_link_adapters_tests {
    use crate::codegen::wasm::adapter_runtime::Param::{Region, Scalar};
    use crate::codegen::wasm::adapter_runtime::{
        Leaf, Runner, WORDS, adapters, assert_components_agree_in, drawn, stored,
    };
    use crate::rocq_test_support::translate;
    use crate::utils::{codegen_output_with_mode, proof_wasm_codegen_multi_file};
    use inference::wasm_link::{SearchPath, resolve_external_modules};
    use inference::{
        ExternalSpecPolicy, LinkError, LinkOptions, LinkOutput, StackCharge, link_with_options,
        parse, type_check,
    };
    use inference_wasm_codegen::CompilationMode;

    fn compile(source: &str, mode: CompilationMode) -> Vec<u8> {
        codegen_output_with_mode(source, mode).wasm().to_vec()
    }

    /// Links the proof build of `program` against `libraries`, given as
    /// `(module, bytes)`, the way the driver does.
    fn link(
        program: &str,
        libraries: &[(&str, Vec<u8>)],
        external_specs: ExternalSpecPolicy,
    ) -> Result<LinkOutput, LinkError> {
        link_built(program, &compile(program, CompilationMode::Proof), libraries, external_specs)
    }

    fn link_built(
        program: &str,
        built: &[u8],
        libraries: &[(&str, Vec<u8>)],
        external_specs: ExternalSpecPolicy,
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
            built,
            &externals.module_bytes(),
            Some(&externals.contracts),
            &LinkOptions { external_specs, ..LinkOptions::default() },
        )
        .map_err(|e| e.downcast().expect("a link error"))
    }

    fn adapter_names(wasm: &[u8]) -> Vec<String> {
        adapters(wasm).into_iter().map(|(_, name)| name).collect()
    }

    /// A library function with a stack frame, in the ways one can have it: an
    /// array, a struct handed back by a helper, and a 128-bit product, whose
    /// routine the merged module holds once.
    const LIBRARIES: [&str; 3] = [
        "pub fn mix(a: u64, b: u64) -> u64 { let xs: [u64; 3] = [a, b, 7]; return (xs[0] ^ xs[1]) | xs[2]; }",
        "struct P { x: u64; y: u64; }\nfn pair(a: u64, b: u64) -> P { let p: P = P { x: a ^ b, y: 9 }; return p; }\npub fn mix(a: u64, b: u64) -> u64 { let p: P = pair(a, b); return p.x | p.y; }",
        "pub fn mix(a: u64, b: u64) -> u64 { let p: u128 = (a as u128) * (b as u128); return wrapping((p >> 64) as u64) ^ wrapping(p as u64); }",
    ];

    /// Two imports, so that every function of the program moves by two, and an
    /// adapter of each kind. Each callee reaches the library, and `fold` and `step`
    /// have a frame of their own between the adapter's and the library's.
    const PROGRAM: &str = "\
external fn mix(a: u64, b: u64) -> u64;
external fn turn(a: u64) -> u64;
use { mix } from mathlib;
use { turn } from other;
struct Head { whole: u64; rem: u32; }
pub fn fold(h: Head) -> u64 {
    let kept: [u64; 2] = [h.whole, 5];
    let r: u64 = mix(h.whole, h.rem as u64);
    if kept[1] != 5 { return 0; }
    return r ^ kept[0];
}
pub fn step(h: Head, by: u64) -> Head {
    let next: Head = Head { whole: mix(turn(h.whole), by), rem: h.rem };
    return next;
}
pub fn widen(h: Head) -> u128 {
    return ((mix(h.whole, 1) as u128) << 64) | (h.rem as u128);
}
pub fn note(h: Head) { let r: u64 = fold(h); if r == 0 { return; } }
spec Heads {
    fn f() forall {
        let h: Head = @;
        let by: u64 = @;
        let next: Head = step(h, by);
        note(next);
        assert(next.rem == h.rem);
        assert(fold(next) == fold(next));
        assert(next.whole == next.whole);
        assert(widen(h) == widen(h));
    }
}";
    const OTHER: &str = "pub fn turn(a: u64) -> u64 { let xs: [u64; 2] = [3, a]; return xs[1] ^ xs[0]; }";
    const HEAD: [Leaf; 2] = [("u64", 0), ("u32", 8)];

    /// Every adapter crosses the link under its own name and still agrees with the
    /// function behind it, which now runs on one stack with the library's frames.
    /// `Runner::call` checks besides that the stack pointer comes back.
    #[test]
    fn adapters_agree_with_their_callees_in_a_linked_module() {
        let before = adapter_names(&compile(PROGRAM, CompilationMode::Proof));
        assert_eq!(
            before,
            [
                "fold$result",
                "step$result.whole",
                "step$result.rem",
                "widen$result.lo",
                "widen$result.hi",
                "note$call"
            ]
        );
        for library in LIBRARIES {
            let libraries = [
                ("mathlib", compile(library, CompilationMode::Compile)),
                ("other", compile(OTHER, CompilationMode::Compile)),
            ];
            let linked = link(PROGRAM, &libraries, ExternalSpecPolicy::Warn)
                .unwrap_or_else(|e| panic!("{e}\n{library}"));
            assert_eq!(adapter_names(&linked.wasm), before, "{library}");

            let mut runner = Runner::of_module(&linked.wasm);
            assert_components_agree_in(
                &mut runner,
                library,
                "step",
                &[Region(&HEAD), Scalar("u64")],
                &[("whole", ("u64", 0)), ("rem", ("u32", 8))],
            );
            assert_components_agree_in(
                &mut runner,
                library,
                "widen",
                &[Region(&HEAD)],
                &[("lo", ("u64", 0)), ("hi", ("u64", 8))],
            );
            for round in 0..WORDS.len() {
                let (whole, rem) = (drawn("u64", round, 0), drawn("u32", round, 1));
                runner.write(256, &whole.to_le_bytes());
                runner.write(264, &rem.to_le_bytes()[..4]);
                let want = runner.call("fold", &[256]);
                assert_eq!(runner.call("fold$result", &[whole, rem]), want, "{whole:x} {rem:x}");
                assert_eq!(runner.call("note$call", &[whole, rem]), None);
            }
        }
    }

    /// A specification cannot apply an external function that takes an array, and a
    /// function of the program that forwards to it is the way round. The address the
    /// library then reads is the adapter's own frame.
    #[test]
    fn an_adapter_s_array_reaches_the_library_through_a_forwarding_function() {
        let library = "\
pub fn sum(xs: [u64; 4], scale: u64) -> u64 {
    let factors: [u64; 2] = [scale, 1];
    let mut total: u64 = 0;
    let mut i: i32 = 0;
    loop i < 4 { total = wrapping(total + xs[i] * factors[0] + factors[1]); i = i + 1; }
    return total;
}";
        let program = "\
external fn sum(xs: [u64; 4], scale: u64) -> u64;
use { sum } from mathlib;
fn total(xs: [u64; 4], scale: u64) -> u64 { return sum(xs, scale); }
spec Totals { fn f() forall { let xs: [u64; 4] = @; assert(total(xs, 0) == 4); } }";
        let libraries = [("mathlib", compile(library, CompilationMode::Compile))];
        let linked = link(program, &libraries, ExternalSpecPolicy::Warn).expect("links");
        let mut runner = Runner::of_module(&linked.wasm);
        for round in 0..WORDS.len() {
            let args: Vec<i64> = (0..5).map(|leaf| drawn("u64", round, leaf)).collect();
            let want = args[..4]
                .iter()
                .fold(0i64, |sum, x| sum.wrapping_add(x.wrapping_mul(args[4])).wrapping_add(1));
            assert_eq!(runner.call("total$result", &args), Some(want), "{args:x?}");
        }
    }

    /// The obligations of the linked module apply the adapters at the places the
    /// adapters have in the module record, the library's bodies included in it.
    #[test]
    fn a_linked_proof_applies_the_adapters_where_they_now_are() {
        let libraries = [
            ("mathlib", compile(LIBRARIES[0], CompilationMode::Compile)),
            ("other", compile(OTHER, CompilationMode::Compile)),
        ];
        let built = compile(PROGRAM, CompilationMode::Proof);
        let linked = link(PROGRAM, &libraries, ExternalSpecPolicy::Warn).expect("links");
        let found = adapters(&linked.wasm);
        assert_eq!(found[0].0 + 2, adapters(&built)[0].0, "both imports are gone");

        let v = translate("linked", "linked", &linked.wasm);
        let record: Vec<&str> = v
            .lines()
            .filter_map(|line| {
                line.strip_prefix("Definition ")?.strip_suffix(" : module_func := {|")
            })
            .collect();
        // The record leaves the specification function out, and the adapters come
        // after it, so an ordinal is one less than the index.
        for (index, name) in found {
            let ordinal = index as usize - 1;
            assert_eq!(record[ordinal], name.replace(['$', '.'], "_"), "{record:?}");
            let form = if name.ends_with("$call") { "HA_app_ok" } else { "T_app" };
            assert!(v.contains(&format!("{form} {ordinal} (")), "`{name}` is applied in:\n{v}");
        }
    }

    /// The program's frame-size check cannot see into a library, so the measure of
    /// the merged module is what has to include the adapter's frame. The argument is
    /// a module constant: the specification function passes its address and needs no
    /// frame, and only the adapter writes it out.
    #[test]
    fn the_stack_measure_charges_an_adapter_s_frame() {
        let program = "\
external fn mix(a: u64, b: u64) -> u64;
use { mix } from mathlib;
pub fn total(xs: [u64; 6]) -> u64 { return mix(xs[0], xs[5]); }
const XS: [u64; 6] = [6, 0, 0, 0, 0, 3];
spec Totals { fn f() forall { assert(total(XS) == 5); } }";
        let library = |elements: usize| {
            let source = format!(
                "pub fn mix(a: u64, b: u64) -> u64 {{ let xs: [u64; {elements}] = [a; {elements}]; return xs[0] ^ b; }}"
            );
            crate::utils::wasm_codegen_with_features(
                &source,
                inference_wasm_codegen::EmitFeatures { bulk_memory: true },
            )
        };
        let error = link(program, &[("mathlib", library(8190))], ExternalSpecPolicy::Warn)
            .expect_err("the library's frame leaves no room");
        let LinkError::StackBudgetExceeded { chain, needed, available } = &error else {
            panic!("refused for another reason: {error}");
        };
        assert_eq!(
            chain[0],
            StackCharge::Function { name: "total$result".to_string(), bytes: 48 },
            "{error}"
        );
        // The constant takes 48 bytes of the 65536 above the stack.
        assert_eq!((*needed, *available), (65520 + 48, 65488));

        // Six `u64`s are the adapter's whole frame: with that much left the program
        // links, and with 16 bytes less it does not.
        let linked = link(program, &[("mathlib", library(8180))], ExternalSpecPolicy::Warn)
            .unwrap_or_else(|e| panic!("exactly fits: {e}"));
        let mut runner = Runner::of_module(&linked.wasm);
        assert_eq!(runner.call("total$result", &[6, 0, 0, 0, 0, 3]), Some(5));
        link(program, &[("mathlib", library(8182))], ExternalSpecPolicy::Warn)
            .expect_err("16 bytes over");

        // The same program without its specification has no adapter to charge.
        let compiled = compile(program, CompilationMode::Compile);
        link_built(program, &compiled, &[("mathlib", library(8186))], ExternalSpecPolicy::Warn)
            .unwrap_or_else(|e| panic!("a compile build has no adapter: {e}"));
    }

    /// A library whose specification applies an adapter of its own `total`, and a
    /// `total_of` that takes the same values as single scalars.
    const LIBRARY_WITH_A_SPEC: &str = "\
struct Pair { a: u32; b: u32; }
fn total(p: Pair) -> u64 { return (p.a as u64) + (p.b as u64); }
pub fn total_of(a: u32, b: u32) -> u64 { let p: Pair = Pair { a: a, b: b }; return total(p); }
spec TotalSpec {
    fn f() forall { let p: Pair = @; assert(total(p) >= (p.a as u64)); }
}";
    /// The program has a `total` too, over another struct, with an adapter of the
    /// same name as the library's.
    const PROGRAM_BESIDE_A_SPEC: &str = "\
external fn total_of(a: u32, b: u32) -> u64;
use { total_of } from mathlib;
struct Trio { x: u32; y: u32; z: u32; }
pub fn total(t: Trio) -> u64 { return total_of(t.x, t.y) + (t.z as u64); }
spec Sums { fn f() forall { let t: Trio = @; assert(total(t) >= (t.z as u64)); } }";

    /// A library's adapters stay in the library, whose obligations are the only
    /// thing that names them, and the program's keep the names they have.
    #[test]
    fn a_proof_mode_library_leaves_its_adapters_behind() {
        let library = compile(LIBRARY_WITH_A_SPEC, CompilationMode::Proof);
        assert_eq!(adapter_names(&library), ["total$result"], "the premise of this test");
        for policy in [ExternalSpecPolicy::Ignore, ExternalSpecPolicy::Warn] {
            let linked = link(PROGRAM_BESIDE_A_SPEC, &[("mathlib", library.clone())], policy)
                .unwrap_or_else(|e| panic!("{policy:?}: {e}"));
            assert_eq!(adapter_names(&linked.wasm), ["total$result"]);
            let mut runner = Runner::of_module(&linked.wasm);
            for round in 0..WORDS.len() {
                let words = [0, 1, 2].map(|leaf| drawn("u32", round, leaf));
                let sum = words.iter().map(|&word| stored("u32", word) & 0xFFFF_FFFF).sum();
                assert_eq!(runner.call("total$result", &words), Some(sum), "{words:x?}");
            }
            translate("linked", "linked", &linked.wasm);
        }
    }

    /// Adopting an obligation that applies the library's adapter is refused with the
    /// cause, and what the message offers works.
    #[test]
    fn adopting_an_obligation_over_a_library_s_adapter_is_refused() {
        let library = compile(LIBRARY_WITH_A_SPEC, CompilationMode::Proof);
        let error = link(
            PROGRAM_BESIDE_A_SPEC,
            &[("mathlib", library.clone())],
            ExternalSpecPolicy::Adopt,
        )
        .expect_err("no import reaches an adapter");
        assert!(
            matches!(
                &error,
                LinkError::AdoptedObligationUnmergedSymbol { symbol, imported: false, .. }
                    if symbol == "total$result"
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the obligation linked module `mathlib` ships under specification `TotalSpec` is \
             about a call to `total`, which takes a struct or an array, or returns a struct, an \
             array or a 128-bit integer. Such an obligation applies `total$result`, an adapter \
             the library's proof build generated, and only the bodies a satisfied import \
             transitively reaches cross the merge: no function calls an adapter and no import \
             can name one, so the merged module holds nothing the obligation could be about. \
             Link without adopting its specifications. To claim the property in this program, \
             compile the library's source as part of it; or, in the library, export a function \
             that takes and returns single scalars and makes the call, state the property over \
             that function, and import it here"
        );

        // The library states the property over the exported function instead.
        let restated = LIBRARY_WITH_A_SPEC.replace(
            "let p: Pair = @; assert(total(p) >= (p.a as u64));",
            "let a: u32 = @; let b: u32 = @; assert(total_of(a, b) >= (a as u64));",
        );
        assert_ne!(restated, LIBRARY_WITH_A_SPEC);
        let linked = link(
            PROGRAM_BESIDE_A_SPEC,
            &[("mathlib", compile(&restated, CompilationMode::Proof))],
            ExternalSpecPolicy::Adopt,
        )
        .unwrap_or_else(|e| panic!("a scalar function the program imports: {e}"));
        let v = translate("linked", "linked", &linked.wasm);
        assert!(v.contains("Theorem valid_output__mathlib_TotalSpec"), "{v}");
        assert!(v.contains("Theorem valid_output__Sums"), "{v}");

        // The library is a source file of the program, adapter and all.
        let entry = "\
use mathlib;
pub fn sum(a: u32, b: u32) -> u64 { return mathlib::total_of(a, b); }";
        let whole = proof_wasm_codegen_multi_file(&[
            (vec![], entry),
            (vec!["mathlib"], LIBRARY_WITH_A_SPEC),
        ]);
        assert_eq!(adapter_names(&whole), ["mathlib.total$result"]);
    }
}
