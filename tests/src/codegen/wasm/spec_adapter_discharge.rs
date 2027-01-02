// The module whose claims about scalar adapters are proved in full downstream
// against its exact bytes (#560). It is kept small, so what it covers is pinned
// here: a fixture that lost a store width or a kind of load would still match a
// regenerated golden, and the proof would cover less than it says.
//
// - `module_shape_tests`: the committed module of `spec_adapter_discharge.inf`,
//   which adapters are in it, and which stores and loads they are made of;
// - `behaviour_tests`: each adapter run against the function behind it, and the
//   fixture's claims run over the adapters.

#[cfg(test)]
fn fixture() -> String {
    let path = crate::utils::get_test_data_path().join("inf").join("spec_adapter_discharge.inf");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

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

    const NAME: &str = "spec_adapter_discharge";

    /// The adapters that read one leaf of `revise`'s result each, with the load
    /// each of them ends in.
    const REVISE: [(&str, &str); 5] = [
        ("revise$result.amount.lo", "I64Load"),
        ("revise$result.amount.hi", "I64Load"),
        ("revise$result.delta", "I32Load"),
        ("revise$result.level", "I32Load16S"),
        ("revise$result.kind", "I32Load8U"),
    ];

    /// The stores that write one `Entry` to a frame, in the order of its leaves.
    const ENTRY_STORES: [&str; 5] = ["I64Store", "I64Store", "I32Store", "I32Store16", "I32Store8"];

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

    /// One adapter per result leaf, one for a scalar result and one for no result,
    /// after every function of the source.
    #[test]
    fn every_kind_of_adapter_is_in_the_module() {
        let proof = build(CompilationMode::Proof);
        let found = adapters(proof.wasm());
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        let revise = REVISE.map(|(name, _)| name);
        assert_eq!(names, [&revise[..], &["below$result", "note$call"]].concat());
        let functions = bodies(proof.wasm()).len();
        let first = u32::try_from(functions - names.len()).expect("few functions");
        let indices: Vec<u32> = found.iter().map(|&(index, _)| index).collect();
        assert_eq!(indices, (first..first + 7).collect::<Vec<_>>());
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

    /// The names of the instructions of `operators` that `select` picks, without
    /// their operands.
    fn named<'a>(operators: &'a [String], select: &str) -> Vec<&'a str> {
        operators
            .iter()
            .map(|operator| operator.split(' ').next().expect("an instruction has a name"))
            .filter(|name| name.contains(select))
            .collect()
    }

    /// An argument is written with a store of each width; one passed twice is
    /// written twice.
    #[test]
    fn the_adapters_store_a_leaf_of_every_width() {
        for name in REVISE.map(|(name, _)| name).iter().chain(&["note$call"]) {
            assert_eq!(named(&operators(name), "Store"), ENTRY_STORES, "{name}");
        }
        assert_eq!(
            named(&operators("below$result"), "Store"),
            [ENTRY_STORES, ENTRY_STORES].concat()
        );
    }

    /// The adapters of `revise` are one body up to the last load, which has the
    /// width and the sign of the leaf it reads; the other two load nothing.
    #[test]
    fn the_adapters_of_one_function_differ_in_the_last_load() {
        let [first, rest @ ..] = REVISE.map(|(name, load)| {
            let operators = operators(name);
            assert_eq!(named(&operators, "Load"), [load], "{name}");
            let at = operators.iter().position(|operator| operator.contains("Load"));
            let at = at.expect("a load");
            assert!(operators[..at].iter().any(|operator| operator.starts_with("Call")), "{name}");
            let mut shared = operators;
            shared.remove(at);
            (at, shared)
        });
        for (other, (name, _)) in rest.iter().zip(&REVISE[1..]) {
            assert_eq!(*other, first, "{name}");
        }
        for name in ["below$result", "note$call"] {
            assert!(named(&operators(name), "Load").is_empty(), "{name}");
        }
    }

    mod regenerate {
        use super::{NAME, build, get_test_data_path};
        use crate::utils::regenerate_wat;
        use inference_wasm_codegen::CompilationMode;

        #[test]
        #[ignore]
        fn regenerate_spec_adapter_discharge_wasm() {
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

/// Each adapter against the function behind it, and the fixture's claims over the
/// adapters: a claim that is false of a run cannot be proved of the module.
#[cfg(test)]
mod behaviour_tests {
    use crate::codegen::wasm::adapter_runtime::Param::{Region, Scalar};
    use crate::codegen::wasm::adapter_runtime::{
        Leaf, Runner, assert_components_agree, drawn, stored,
    };

    /// The leaves of an `Entry` by path, with their types and offsets.
    const ENTRY: [(&str, Leaf); 5] = [
        ("amount.lo", ("u64", 0)),
        ("amount.hi", ("u64", 8)),
        ("delta", ("i32", 16)),
        ("level", ("i16", 20)),
        ("kind", ("u8", 22)),
    ];

    /// The function is exported here, so that it can be called beside its adapters.
    #[test]
    fn the_leaves_of_a_revision_are_the_bytes_the_function_writes() {
        const REGION: &[Leaf] = &[ENTRY[0].1, ENTRY[1].1, ENTRY[2].1, ENTRY[3].1, ENTRY[4].1];
        assert_components_agree(
            &super::fixture().replace("\nfn ", "\npub fn "),
            "revise",
            &[Scalar("i16"), Region(REGION), Scalar("u8")],
            &ENTRY,
        );
    }

    /// The claims, over words inside the declared types, as the proof has them.
    #[test]
    fn the_claims_of_the_fixture_hold_of_its_adapters() {
        let mut runner = Runner::of(&super::fixture());
        let mut raised = [false; 2];
        for round in 0..16 {
            let word = |ty, leaf| stored(ty, drawn(ty, round, leaf));
            let entry: Vec<i64> =
                ENTRY.iter().enumerate().map(|(leaf, (_, (ty, _)))| word(ty, leaf)).collect();
            let (level, kind) = (word("i16", 5), word("u8", 6));
            let mut revise = |level: i64, kind: i64| -> Vec<i64> {
                let args = [&[level][..], &entry, &[kind]].concat();
                ENTRY
                    .iter()
                    .map(|(path, _)| {
                        runner.call(&format!("revise$result.{path}"), &args).expect("a word")
                    })
                    .collect()
            };
            assert_eq!(revise(level, kind), [&entry[..3], &[level, kind]].concat());
            let next = revise(level, entry[4]);

            let twice = [&entry[..], &entry].concat();
            assert_eq!(runner.call("below$result", &twice), Some(0), "{entry:x?}");
            let higher = entry[3] < level;
            raised[usize::from(higher)] = true;
            assert_eq!(
                runner.call("below$result", &[entry.clone(), next].concat()),
                Some(i64::from(higher)),
                "{entry:x?} against the level {level}"
            );
            assert_eq!(runner.call("note$call", &entry), None);
        }
        assert_eq!(raised, [true; 2], "the levels drawn must go both ways");
    }
}
