// The scalar adapters a proof build appends for the functions whose 128-bit result
// its obligations read (#560): one per half, since a compiled function stores the
// two words of such a result through an address its caller hands it.
//
// - `module_shape_tests`: the committed module of `spec_wide_results.inf`, where the
//   adapters are in it, and that those of one function differ only in the word they
//   load;
// - `behaviour_tests`: each adapter run against the bytes the function behind it
//   writes to its result, and the fixture's claims run over many inputs.

#[cfg(test)]
mod module_shape_tests {
    use crate::codegen::wasm::adapter_runtime::adapters;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        assert_golden_in_corpus, validate_upstream,
    };
    use crate::codegen::wasm::wide_runtime::bodies;
    use crate::utils::{
        assert_wasms_modules_equivalence, assert_wat_equivalence, codegen_output_with_mode,
        get_test_data_path, get_test_wasm_path, get_test_wat_path,
    };
    use inference_wasm_codegen::{CodegenOutput, CompilationMode};

    const NAME: &str = "spec_wide_results";

    fn build(mode: CompilationMode) -> CodegenOutput {
        codegen_output_with_mode(&super::fixture(), mode)
    }

    /// The fixture's proof build is the committed module, which any WebAssembly 1.0
    /// tool reads.
    #[test]
    fn the_proof_build_matches_its_golden() {
        let proof = build(CompilationMode::Proof);
        validate_upstream(proof.wasm(), false, NAME);
        let path = get_test_wasm_path(module_path!(), NAME);
        let golden = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        assert_wasms_modules_equivalence(&golden, proof.wasm());
        assert!(get_test_wat_path(module_path!(), NAME).exists(), "the WAT golden is missing");
        assert_wat_equivalence(proof.wasm(), module_path!(), NAME);
        assert_golden_in_corpus(module_path!(), NAME);
    }

    /// One adapter per word read, however many obligations read it, after every
    /// function of the program: by callee, and within a callee in the order of the
    /// words, a low half before its high half.
    #[test]
    fn the_adapters_come_last_by_callee_and_then_by_word() {
        let proof = build(CompilationMode::Proof);
        let found = adapters(proof.wasm());
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "decode$result.lo",
                "decode$result.hi",
                "encode$result.whole",
                "encode$result.rem",
                "mirror$result.lo",
                "mirror$result.hi",
                "renumber$result.seq",
                "renumber$result.amount.lo",
                "renumber$result.amount.hi",
            ]
        );
        let functions = bodies(proof.wasm()).len();
        let first = u32::try_from(functions - names.len()).expect("few functions");
        let indices: Vec<u32> = found.iter().map(|&(index, _)| index).collect();
        assert_eq!(indices, (first..first + 9).collect::<Vec<_>>());
    }

    #[test]
    fn a_compile_build_carries_no_adapter() {
        assert_eq!(adapters(build(CompilationMode::Compile).wasm()), []);
    }

    /// The instructions of the function `name` in the fixture's module.
    fn operators(name: &str) -> Vec<String> {
        let proof = build(CompilationMode::Proof);
        let body = bodies(proof.wasm())
            .into_iter()
            .find(|body| body.name == name)
            .unwrap_or_else(|| panic!("no `{name}`"));
        let reader = inf_wasmparser::BinaryReader::new(&body.bytes, 0);
        inf_wasmparser::FunctionBody::new(reader)
            .get_operators_reader()
            .expect("the body reads")
            .into_iter()
            .map(|operator| format!("{:?}", operator.expect("an instruction")))
            .collect()
    }

    /// The halves of one result are read by functions that make one call, in frames
    /// laid out alike, and differ in one load after it. So they trap on the same
    /// arguments, and an obligation may read the halves one by one.
    #[test]
    fn the_halves_of_one_result_differ_in_one_load() {
        for result in ["decode$result", "mirror$result", "renumber$result.amount"] {
            let [low, high] = ["lo", "hi"].map(|half| operators(&format!("{result}.{half}")));
            assert_eq!(low.len(), high.len(), "{result}");
            let differing: Vec<usize> = (0..low.len()).filter(|&at| low[at] != high[at]).collect();
            let [at] = differing[..] else {
                panic!("`{result}`: {low:?}\nagainst {high:?}");
            };
            for operators in [&low, &high] {
                assert!(operators[at].starts_with("I64Load "), "`{result}`: {}", operators[at]);
                assert!(operators[..at].iter().any(|operator| operator.starts_with("Call")));
            }
        }
    }

    mod regenerate {
        use super::{NAME, build, get_test_data_path};
        use crate::utils::regenerate_wat;
        use inference_wasm_codegen::CompilationMode;

        #[test]
        #[ignore]
        fn regenerate_spec_wide_results_wasm() {
            let dir = get_test_data_path().join("codegen").join("wasm").join(NAME);
            std::fs::create_dir_all(&dir).expect("the golden directory");
            let proof = build(CompilationMode::Proof);
            let path = dir.join(format!("{NAME}.wasm"));
            std::fs::write(&path, proof.wasm())
                .unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
            println!("Regenerated: {} ({} bytes)", path.display(), proof.wasm().len());
            regenerate_wat(proof.wasm(), &dir, NAME);
        }
    }
}

#[cfg(test)]
fn fixture() -> String {
    let path =
        crate::utils::get_test_data_path().join("inf").join("spec_wide_results.inf");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

/// Each adapter against the bytes the function behind it writes, and against what
/// the function is for.
#[cfg(test)]
mod behaviour_tests {
    use crate::codegen::wasm::adapter_runtime::Param::{Region, Scalar};
    use crate::codegen::wasm::adapter_runtime::{
        Leaf, Param, Runner, WORDS, assert_components_agree,
    };

    /// The two words of a 128-bit result at `RESULT + 0`.
    const HALVES: [(&str, Leaf); 2] = [("lo", ("u64", 0)), ("hi", ("u64", 8))];

    /// A 128-bit integer passed as an argument of its own.
    const LOW: Param = Scalar("u64");
    const HIGH: Param = Scalar("u64");

    /// `n` as the words an adapter takes and returns.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn words(n: u128) -> [i64; 2] {
        [n as i64, (n >> 64) as i64]
    }

    /// The 128-bit value the two adapters of `result` return for `args`.
    #[allow(clippy::cast_sign_loss)]
    fn wide(runner: &mut Runner, result: &str, args: &[i64]) -> u128 {
        let [low, high] = ["lo", "hi"].map(|half| {
            let word = runner.call(&format!("{result}.{half}"), args).expect("a word");
            u128::from(word as u64)
        });
        high << 64 | low
    }

    /// Every pair of words the adapter tests draw from.
    fn wides() -> impl Iterator<Item = u128> {
        #[allow(clippy::cast_sign_loss)]
        let word = |word: i64| u128::from(word as u64);
        WORDS.into_iter().flat_map(move |high| WORDS.map(|low| word(high) << 64 | word(low)))
    }

    /// The functions are exported here, so that they can be called beside their
    /// adapters.
    #[test]
    fn every_function_of_the_fixture_agrees_with_its_adapters() {
        let source = super::fixture().replace("\nfn ", "\npub fn ");
        assert_components_agree(&source, "decode", &[Region(&[("u64", 0), ("u64", 8)])], &HALVES);
        assert_components_agree(
            &source,
            "encode",
            &[LOW, HIGH],
            &[("whole", ("u64", 0)), ("rem", ("u64", 8))],
        );
        assert_components_agree(&source, "mirror", &[LOW, HIGH], &HALVES);
        assert_components_agree(
            &source,
            "renumber",
            &[Region(&[("u16", 0), ("u64", 8), ("u64", 16)]), Scalar("u16")],
            &[("seq", ("u16", 0)), ("amount.lo", ("u64", 8)), ("amount.hi", ("u64", 16))],
        );
    }

    /// The fixture's claims, over every pair of words: the proof is about the
    /// adapters, and this is what they compute.
    #[test]
    fn the_claims_of_the_fixture_hold_of_its_adapters() {
        let mut runner = Runner::of(&super::fixture());
        for n in wides() {
            let [low, high] = words(n);
            let head = ["whole", "rem"].map(|field| {
                runner.call(&format!("encode$result.{field}"), &[low, high]).expect("a word")
            });
            assert_eq!(head, [high, low], "{n:#x}");
            assert_eq!(wide(&mut runner, "decode$result", &head), n);

            let mirrored = wide(&mut runner, "mirror$result", &[low, high]);
            assert_eq!(mirrored, !n);
            assert_eq!(mirrored.wrapping_add(n), u128::MAX, "minus one");
            assert_eq!(wide(&mut runner, "mirror$result", &words(mirrored)), n);

            let entry = [7, low, high, 9];
            assert_eq!(runner.call("renumber$result.seq", &entry), Some(9));
            assert_eq!(wide(&mut runner, "renumber$result.amount", &entry), n);
        }
    }

    /// Scalars of every width in front of and behind a 128-bit one, and a result of
    /// either sign.
    #[test]
    fn a_wide_result_of_scalars_is_read_back_as_stored() {
        for ty in ["u128", "i128"] {
            assert_components_agree(
                &format!(
                    "pub fn mix(a: u8, n: {ty}, b: u32, c: bool) -> {ty} {{\n\
                       if c {{ return n ^ (a as {ty}); }}\n\
                       return ~n & (b as {ty}); }}\n\
                     spec S {{ fn f(n: {ty}) forall {{ assert(mix(1, n, 2, true) == n); }} }}"
                ),
                "mix",
                &[Scalar("u8"), LOW, HIGH, Scalar("u32"), Scalar("bool")],
                &HALVES,
            );
        }
    }

    /// Two 128-bit fields and a 128-bit element of a result, each half at its own
    /// offset, with a 128-bit leaf in the argument as well.
    #[test]
    fn wide_leaves_of_a_result_keep_their_places() {
        const PAIR: &[Leaf] = &[("u32", 0), ("u64", 8), ("u64", 16), ("u64", 24), ("u64", 32)];
        assert_components_agree(
            "struct Pair { id: u32; first: u128; second: i128; }\n\
             pub fn turn(p: Pair, k: i128) -> Pair {\n\
               return Pair { id: p.id, first: ~p.first, second: p.second ^ k }; }\n\
             spec S { fn f() forall { let p: Pair = @; let q: Pair = turn(p, 0); \
             assert(p == q); } }",
            "turn",
            &[Region(PAIR), LOW, HIGH],
            &[
                ("id", PAIR[0]),
                ("first.lo", PAIR[1]),
                ("first.hi", PAIR[2]),
                ("second.lo", PAIR[3]),
                ("second.hi", PAIR[4]),
            ],
        );
        assert_components_agree(
            "pub fn swap(a: [u128; 2]) -> [u128; 2] { return [a[1], a[0]]; }\n\
             spec S { fn f() forall { let a: [u128; 2] = @; let b: [u128; 2] = swap(a); \
             assert(a == b); } }",
            "swap",
            &[Region(&[("u64", 0), ("u64", 8), ("u64", 16), ("u64", 24)])],
            &[
                ("0.lo", ("u64", 0)),
                ("0.hi", ("u64", 8)),
                ("1.lo", ("u64", 16)),
                ("1.hi", ("u64", 24)),
            ],
        );
    }

    /// The product of two amounts traps where it does not fit, and both halves trap
    /// there; where it fits, both return.
    #[test]
    fn both_halves_trap_on_the_same_arguments() {
        let mut runner = Runner::of(
            "pub fn scale(n: u128, by: u64) -> u128 { return n * (by as u128); }\n\
             spec S { fn f(n: u128) forall { assert(scale(n, 1) == n); } }",
        );
        for (n, by, product) in [
            (0, -1, Some(0)),
            (1 << 127, 1, Some(1 << 127)),
            (1 << 127, 2, None),
            (u128::from(u64::MAX), -1, Some(u128::from(u64::MAX) * u128::from(u64::MAX))),
            (u128::MAX, 2, None),
        ] {
            let [low, high] = words(n);
            let args = [low, high, by];
            if let Some(product) = product {
                assert_eq!(wide(&mut runner, "scale$result", &args), product, "{n} by {by}");
                continue;
            }
            for half in ["lo", "hi"] {
                let trap = runner
                    .try_call(&format!("scale$result.{half}"), &args)
                    .expect_err("the product overflows");
                assert_eq!(
                    trap.downcast_ref::<wasmtime::Trap>(),
                    Some(&wasmtime::Trap::UnreachableCodeReached),
                    "{half} on {args:?}"
                );
            }
        }
    }
}
