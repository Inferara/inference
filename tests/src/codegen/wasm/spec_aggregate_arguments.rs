// The scalar adapters a proof build appends for the functions its obligations
// apply to a struct or an array (#560).
//
// - `module_shape_tests`: the committed module of `spec_aggregate_arguments.inf`, where
//   the adapters are in it, and what they leave alone;
// - `behaviour_tests`: each adapter run against an ordinary function that builds the
//   same aggregates from the same scalars and makes the same call.

/// The index and name of every scalar adapter `wasm` carries, in index order.
#[cfg(test)]
fn adapters(wasm: &[u8]) -> Vec<(u32, String)> {
    super::wide_runtime::bodies(wasm)
        .into_iter()
        .filter(|body| body.name.contains('$'))
        .map(|body| (body.index, body.name))
        .collect()
}

#[cfg(test)]
mod module_shape_tests {
    use super::adapters;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        assert_golden_in_corpus, validate_upstream,
    };
    use crate::codegen::wasm::wide_runtime::bodies;
    use crate::utils::{
        assert_wasms_modules_equivalence, assert_wat_equivalence, codegen_output_with_mode,
        get_test_data_path, get_test_wasm_path, get_test_wat_path,
    };
    use inference_wasm_codegen::{CodegenOutput, CompilationMode};

    const NAME: &str = "spec_aggregate_arguments";

    fn source() -> String {
        let path = get_test_data_path().join("inf").join(format!("{NAME}.inf"));
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    }

    fn build(mode: CompilationMode) -> CodegenOutput {
        codegen_output_with_mode(&source(), mode)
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

    /// One adapter per applied callee, however many obligations share it, after
    /// every function of the program and in the order of the callees.
    #[test]
    fn the_adapters_come_last_in_the_order_of_their_callees() {
        let proof = build(CompilationMode::Proof);
        let found = adapters(proof.wasm());
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "older$result",
                "usable$result",
                "note$call",
                "largest$result",
                "width$result",
                "Head.same$result"
            ]
        );
        let functions = bodies(proof.wasm()).len();
        let first = u32::try_from(functions - names.len()).expect("few functions");
        let indices: Vec<u32> = found.iter().map(|&(index, _)| index).collect();
        assert_eq!(indices, (first..first + 6).collect::<Vec<_>>());
    }

    /// An adapter is a function of the module and nothing more: not an export, not
    /// a specification function, not one with a source frame or an overflow guard.
    #[test]
    fn an_adapter_is_listed_nowhere_but_the_name_section() {
        let proof = build(CompilationMode::Proof);
        let indices: Vec<u32> = adapters(proof.wasm()).into_iter().map(|(index, _)| index).collect();
        for payload in inf_wasmparser::Parser::new(0).parse_all(proof.wasm()) {
            if let inf_wasmparser::Payload::ExportSection(reader) = payload.expect("it parses") {
                for export in reader {
                    let export = export.expect("an export");
                    assert!(
                        export.kind != inf_wasmparser::ExternalKind::Func
                            || !indices.contains(&export.index),
                        "`{}` exports an adapter",
                        export.name
                    );
                }
            }
        }
        for listed in proof.spec_func_indices_by_spec().values().flatten() {
            assert!(!indices.contains(listed), "function {listed} is no specification function");
        }
        for key in proof.frame_sizes().keys().chain(proof.guarded_functions()) {
            assert!(!key.to_string().contains('$'), "{key}");
        }
    }

    #[test]
    fn a_compile_build_carries_no_adapter() {
        assert_eq!(adapters(build(CompilationMode::Compile).wasm()), []);
    }

    /// What decides is what the finished obligations apply. A call whose value no
    /// claim reads asks for an adapter while it is translated and needs none in the
    /// end; a call over scalars needs none to begin with.
    #[test]
    fn only_an_applied_adapter_is_emitted() {
        let program = |claim: &str| {
            format!(
                "fn head(a: [i32; 2]) -> i32 {{ return a[0]; }}\n\
                 fn plain(x: i32) -> i32 {{ return x; }}\n\
                 spec S {{ fn f() forall {{ let a: [i32; 2] = @; let x: i32 = head(a); \
                 assert({claim}); }} }}"
            )
        };
        let names = |claim: &str| -> Vec<String> {
            let output = codegen_output_with_mode(&program(claim), CompilationMode::Proof);
            adapters(output.wasm()).into_iter().map(|(_, name)| name).collect()
        };
        assert_eq!(names("plain(a[0]) == a[0]"), [""; 0]);
        assert_eq!(names("x == a[0]"), ["head$result"]);
    }

    /// Two parameters without a name leave two leaves with one name in the `name`
    /// section, which is a debugging aid: nothing resolves a local by it.
    #[test]
    fn leaves_of_unnamed_parameters_may_share_a_name() {
        const SOURCE: &str = "\
fn blind(_: [i32; 2], _: [i32; 2], n: i32) -> i32 { return n; }
spec Unread { fn f() forall { let a: [i32; 2] = @; assert(blind(a, a, 7) == 7); } }";
        let output = codegen_output_with_mode(SOURCE, CompilationMode::Proof);
        validate_upstream(output.wasm(), false, "unnamed parameters");
        let v = inference_wasm_to_v_translator::wasm_parser::translate_bytes(
            "unnamed",
            output.wasm(),
            output.spec_func_indices_by_spec(),
            output.hspecs(),
        )
        .expect("the proof translation reads the module");
        assert!(v.contains("Definition blind_result"), "{v}");
    }

    mod regenerate {
        use super::{NAME, build, get_test_data_path};
        use crate::utils::regenerate_wat;
        use inference_wasm_codegen::CompilationMode;

        #[test]
        #[ignore]
        fn regenerate_spec_aggregate_arguments_wasm() {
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

/// Each adapter against a function of the program that takes the same scalars,
/// builds the same aggregates and makes the same call. That function is compiled
/// like any other and shares no code with the adapter.
#[cfg(test)]
mod behaviour_tests {
    use super::adapters;
    use crate::utils::codegen_output_with_mode;
    use inference_wasm_codegen::CompilationMode;
    use wasmtime::{Engine, ExternType, Instance, Module, Store, Val, ValType};

    /// `wasm` with every adapter exported under its own name.
    fn with_adapters_exported(wasm: &[u8]) -> Vec<u8> {
        let wat = wasmprinter::print_bytes(wasm).expect("the module prints");
        let open = wat.trim_end().strip_suffix(')').expect("a module ends with its parenthesis");
        let exports: String = adapters(wasm)
            .into_iter()
            .map(|(index, name)| format!("  (export \"{name}\" (func {index}))\n"))
            .collect();
        wat::parse_str(format!("{open}{exports})")).expect("the exports are valid")
    }

    struct Runner {
        store: Store<()>,
        instance: Instance,
    }

    impl Runner {
        fn of(source: &str) -> Self {
            let output = codegen_output_with_mode(source, CompilationMode::Proof);
            let engine = Engine::default();
            let module = Module::new(&engine, with_adapters_exported(output.wasm()))
                .expect("the module compiles");
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[]).expect("it instantiates");
            Self { store, instance }
        }

        /// The parameter types of the export `name`.
        fn params(&mut self, name: &str) -> Vec<ValType> {
            let export = self.instance.get_export(&mut self.store, name);
            let ty = export.unwrap_or_else(|| panic!("no `{name}`")).ty(&self.store);
            let ExternType::Func(ty) = ty else { panic!("`{name}` is a function") };
            ty.params().collect()
        }

        /// The result of `name` on `args`, or `None` when it returns nothing. The
        /// stack pointer has to come back to where it was.
        fn call(&mut self, name: &str, args: &[i64]) -> Option<i64> {
            let before = self.stack_pointer();
            let result = self
                .try_call(name, args)
                .unwrap_or_else(|trap| panic!("`{name}` on {args:?}: {trap}"));
            assert_eq!(self.stack_pointer(), before, "`{name}` leaves the stack pointer moved");
            result
        }

        /// Runs `name` on `args`, each cut to its parameter's width.
        fn try_call(&mut self, name: &str, args: &[i64]) -> wasmtime::Result<Option<i64>> {
            let params = self.params(name);
            assert_eq!(params.len(), args.len(), "`{name}` takes one parameter per word");
            #[allow(clippy::cast_possible_truncation)]
            let args: Vec<Val> = params
                .iter()
                .zip(args)
                .map(|(ty, &arg)| match ty {
                    ValType::I32 => Val::I32(arg as i32),
                    ValType::I64 => Val::I64(arg),
                    other => panic!("no program value has the type {other}"),
                })
                .collect();
            let func = self.instance.get_func(&mut self.store, name).expect("a function");
            let mut results = vec![Val::I32(0); func.ty(&self.store).results().len()];
            func.call(&mut self.store, &args, &mut results)?;
            Ok(match results.as_slice() {
                [] => None,
                [Val::I32(word)] => Some(i64::from(*word)),
                [Val::I64(word)] => Some(*word),
                other => panic!("one word at most: {other:?}"),
            })
        }

        fn stack_pointer(&mut self) -> i32 {
            let global = self.instance.get_global(&mut self.store, "__stack_pointer");
            global.expect("a module with a frame exports it").get(&mut self.store).unwrap_i32()
        }
    }

    /// The word a value of the source type `ty` is read back as once `word` has been
    /// stored through it.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn stored(ty: &str, word: i64) -> i64 {
        match ty {
            "bool" | "u8" => i64::from(word as u8),
            "i8" => i64::from(word as i8),
            "u16" => i64::from(word as u16),
            "i16" => i64::from(word as i16),
            "i32" | "u32" => i64::from(word as i32),
            "i64" | "u64" => word,
            other => panic!("no width is recorded for `{other}`"),
        }
    }

    /// Words that sit on both sides of every width, and patterns with no repeated
    /// byte, so that a swapped or shifted store cannot go unseen.
    const WORDS: [i64; 16] = [
        0,
        1,
        -1,
        0x7F,
        0x80,
        0xFF,
        0x100,
        0x1FF,
        0x7FFF,
        0x8000,
        0x1_0000,
        0x7FFF_FFFF,
        0x8000_0000,
        0x0102_0304_0506_0708,
        i64::MIN,
        i64::MAX,
    ];

    /// The word the `leaf`-th parameter of type `ty` takes on round `round`. A
    /// `bool` leaf takes the words whose stored byte is one a program can store.
    fn drawn(ty: &str, round: usize, leaf: usize) -> i64 {
        if ty == "bool" {
            return [0, 1, 0x100, 0x101][(round + leaf) % 4];
        }
        WORDS[(round * (2 * leaf + 1) + leaf) % WORDS.len()]
    }

    /// Runs the adapter `name` of the program against its `direct` function over
    /// words outside the leaves' types as well as inside them. `leaves` is the
    /// source type of every parameter the two share; the adapter gets the raw
    /// words and `direct` the stored ones. A parameter that is a `scalar` of the
    /// callee is stored by neither, and the obligation is what keeps it inside its
    /// type, so both get one word.
    fn assert_agrees(source: &str, name: &str, leaves: &[&str]) {
        let mut runner = Runner::of(source);
        for round in 0..WORDS.len() {
            let (raw, kept): (Vec<i64>, Vec<i64>) = leaves
                .iter()
                .enumerate()
                .map(|(leaf, ty)| {
                    let scalar = ty.strip_prefix("scalar ");
                    let ty = scalar.unwrap_or(ty);
                    let word = drawn(ty, round, leaf);
                    let kept = stored(ty, word);
                    (if scalar.is_some() { kept } else { word }, kept)
                })
                .unzip();
            assert_eq!(
                runner.call(name, &raw),
                runner.call("direct", &kept),
                "{name} on {raw:x?}, stored as {kept:x?}, in:\n{source}"
            );
        }
    }

    /// One leaf of every width between two others, read back on its own. The
    /// neighbours are read too, so a store that is too wide shows.
    #[test]
    fn every_width_of_leaf_reaches_the_callee_as_stored() {
        for ty in ["bool", "u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64"] {
            for (field, result) in [("low", "u8"), ("value", ty), ("high", "i16")] {
                let source = format!(
                    "struct Cell {{ low: u8; value: {ty}; high: i16; }}\n\
                     fn read(c: Cell) -> {result} {{ return c.{field}; }}\n\
                     pub fn direct(low: u8, value: {ty}, high: i16) -> {result} {{\n\
                       let c: Cell = Cell {{ low: low, value: value, high: high }};\n\
                       return read(c);\n\
                     }}\n\
                     spec S {{ fn f() forall {{ let c: Cell = @; assert(read(c) == c.{field}); }} }}"
                );
                assert_agrees(&source, "read$result", &["u8", ty, "i16"]);
            }
        }
    }

    /// A 128-bit leaf takes two words, the low one first.
    #[test]
    fn both_words_of_a_128_bit_leaf_reach_the_callee() {
        for (ty, half) in [("u128", "u64"), ("i128", "i64")] {
            let source = format!(
                "struct Pair {{ tag: u8; wide: {ty}; }}\n\
                 fn agree(p: Pair, w: {ty}, bias: {half}) -> bool {{ return p.wide == w; }}\n\
                 spec S {{ fn f() forall {{ let p: Pair = @; let w: {ty} = @; \
                 assert(agree(p, w, 0) == agree(p, w, 1)); }} }}"
            );
            let mut runner = Runner::of(&source);
            for (lo, hi) in [(0, 0), (1, 2), (-1, 0), (0, -1), (i64::MIN, 7), (7, i64::MIN)] {
                for (low, high) in [(lo, hi), (hi, lo), (lo, hi ^ 1), (lo ^ 1, hi)] {
                    assert_eq!(
                        runner.call("agree$result", &[9, lo, hi, low, high, 0]),
                        Some(i64::from((lo, hi) == (low, high))),
                        "{ty}: ({lo}, {hi}) against ({low}, {high})"
                    );
                }
            }
        }
    }

    #[test]
    fn the_elements_of_an_array_keep_their_places() {
        for (ty, len) in [("u8", 5), ("i16", 3), ("i32", 4), ("i64", 3), ("bool", 3)] {
            for index in 0..len {
                let params: Vec<String> = (0..len).map(|n| format!("e{n}: {ty}")).collect();
                let elements: Vec<String> = (0..len).map(|n| format!("e{n}")).collect();
                let source = format!(
                    "fn at(a: [{ty}; {len}]) -> {ty} {{ return a[{index}]; }}\n\
                     pub fn direct({}) -> {ty} {{ let a: [{ty}; {len}] = [{}]; return at(a); }}\n\
                     spec S {{ fn f() forall {{ let a: [{ty}; {len}] = @; \
                     assert(at(a) == a[{index}]); }} }}",
                    params.join(", "),
                    elements.join(", ")
                );
                assert_agrees(&source, "at$result", &vec![ty; len]);
            }
        }
    }

    /// Every element of a matrix, weighted by its place, so that no two orders of
    /// the leaves give the same sum.
    #[test]
    fn a_matrix_is_taken_row_by_row() {
        assert_agrees(
            "fn digest(m: [[i32; 2]; 3]) -> i32 { return wrapping(m[0][0] + 3 * m[0][1] + \
             5 * m[1][0] + 7 * m[1][1] + 11 * m[2][0] + 13 * m[2][1]); }\n\
             pub fn direct(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {\n\
               let m: [[i32; 2]; 3] = [[a, b], [c, d], [e, f]]; return digest(m); }\n\
             spec S { fn f() forall { let m: [[i32; 2]; 3] = @; \
             assert(digest(m) == digest(m)); } }",
            "digest$result",
            &["i32"; 6],
        );
    }

    /// Scalars before, between and after two aggregates, one of them a struct that
    /// holds an array, and an associated function rather than a free one.
    #[test]
    fn scalars_and_aggregates_keep_their_order() {
        assert_agrees(
            "struct Row {\n\
               tag: u8; cells: [i16; 3]; ok: bool;\n\
               fn digest(k: u16, r: Row, n: i64, a: [u32; 2], last: i8) -> i64 {\n\
                 if r.ok { return n; }\n\
                 return wrapping(n + 3 * (k as i64) + 5 * (r.tag as i64) + \
                   7 * (r.cells[0] as i64) + 11 * (r.cells[1] as i64) + \
                   13 * (r.cells[2] as i64) + 17 * (a[0] as i64) + 19 * (a[1] as i64) + \
                   23 * (last as i64));\n\
               }\n\
             }\n\
             pub fn direct(k: u16, tag: u8, c0: i16, c1: i16, c2: i16, ok: bool, n: i64, \
               a0: u32, a1: u32, last: i8) -> i64 {\n\
               let r: Row = Row { tag: tag, cells: [c0, c1, c2], ok: ok };\n\
               let a: [u32; 2] = [a0, a1];\n\
               return Row::digest(k, r, n, a, last);\n\
             }\n\
             spec S { fn f() forall { let r: Row = @; let a: [u32; 2] = @; \
             assert(Row::digest(1, r, 2, a, 3) == Row::digest(1, r, 2, a, 3)); } }",
            "Row.digest$result",
            &[
                "scalar u16",
                "u8",
                "i16",
                "i16",
                "i16",
                "bool",
                "scalar i64",
                "u32",
                "u32",
                "scalar i8",
            ],
        );
    }

    /// The callee changes its own copy: the change is visible in its result and
    /// never in the other argument, and the callee's frame below the adapter's is
    /// given back with it.
    #[test]
    fn a_callee_with_a_frame_of_its_own_runs_below_the_adapter() {
        assert_agrees(
            "struct P { x: i32; y: i32; }\n\
             fn shift(mut p: P, q: P) -> i32 {\n\
               p.x = q.y; p.y = 1; return wrapping(p.x + 3 * p.y + 5 * q.x + 7 * q.y); }\n\
             pub fn direct(a: i32, b: i32, c: i32, d: i32) -> i32 {\n\
               let p: P = P { x: a, y: b }; let q: P = P { x: c, y: d }; return shift(p, q); }\n\
             spec S { fn f() forall { let p: P = @; assert(shift(p, p) == shift(p, p)); } }",
            "shift$result",
            &["i32"; 4],
        );
    }

    /// A function without a result runs, and leaves the stack pointer where it was
    /// from either of its exits.
    #[test]
    fn a_function_without_a_result_returns() {
        let mut runner = Runner::of(
            "struct R { live: bool; n: i64; }\n\
             fn note(r: R) { if r.live { return; } let mut a: [i64; 3] = [r.n; 3]; a[0] = 1; }\n\
             spec S { fn f() forall { let r: R = @; note(r); } }",
        );
        for live in [0, 1, 0x100, 0x101] {
            assert_eq!(runner.call("note$call", &[live, -5]), None);
        }
    }

    /// An enum field is an `i32` leaf holding the variant's tag.
    #[test]
    fn an_enum_leaf_is_its_tag() {
        let mut runner = Runner::of(
            "enum Side { Left, Right }\n\
             struct Turn { pad: u8; side: Side; }\n\
             fn right(t: Turn) -> bool { return t.side == Side::Right; }\n\
             spec S { fn f() forall { let t: Turn = @; assert(right(t) == right(t)); } }",
        );
        assert_eq!(runner.call("right$result", &[0xFF, 0]), Some(0));
        assert_eq!(runner.call("right$result", &[0xFF, 1]), Some(1));
    }

    /// A trap of the callee is a trap of the adapter.
    #[test]
    fn a_trap_in_the_callee_is_not_hidden() {
        const SOURCE: &str = "\
fn width(ends: [i32; 2]) -> i32 { return ends[1] - ends[0]; }
spec S { fn f() forall { let e: [i32; 2] = @;
  assume { assert(e[0] >= 0 && e[0] <= e[1]); } assert(width(e) >= 0); } }";
        let mut runner = Runner::of(SOURCE);
        assert_eq!(runner.call("width$result", &[3, 10]), Some(7));
        let overflow = runner.try_call("width$result", &[1, i64::from(i32::MIN)]);
        let trap = overflow.expect_err("the subtraction overflows");
        assert_eq!(
            trap.downcast_ref::<wasmtime::Trap>(),
            Some(&wasmtime::Trap::UnreachableCodeReached)
        );
    }
}
