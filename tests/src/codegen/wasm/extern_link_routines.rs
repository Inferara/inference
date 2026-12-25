//! Linking Inference libraries that apply `*`, `/` and `%` to 128-bit values:
//! the linked module keeps one copy of each routine that implements them, and
//! still computes what Rust does.

#[cfg(test)]
mod extern_link_routines_tests {
    use crate::codegen::wasm::wide_runtime::{
        bodies,
        proof_translation::{assert_routine_prints_its_committed_body, module_funcs},
    };
    use crate::rocq_test_support::translate;
    use crate::utils::{AnalysisMode, codegen_impl_with_features};
    use inf_wasmparser::{BinaryReader, FunctionBody, Operator, Parser, Payload};
    use inference::wasm_link::{SearchPath, resolve_external_modules};
    use inference::{LinkOptions, link_with_options, parse, type_check};
    use inference_wasm_codegen::{CompilationMode, EmitFeatures, Target};
    use wasmtime::{Engine, Instance, Module, Store};

    const DIVIDE: &str = "__inf_divmod128_u";

    fn compile(source: &str, mode: CompilationMode) -> Vec<u8> {
        codegen_impl_with_features(
            source,
            Target::Wasm32,
            mode,
            Target::Wasm32.default_opt_level(),
            AnalysisMode::Run,
            EmitFeatures::default(),
        )
        .unwrap_or_else(|e| panic!("must compile: {e}\n{source}"))
        .wasm()
        .to_vec()
    }

    /// Links `program`, compiled in `mode`, against `libraries`, given as
    /// `(module, bytes)`.
    fn link(program: &str, mode: CompilationMode, libraries: &[(&str, &[u8])]) -> Vec<u8> {
        let dir = tempfile::tempdir().expect("a library directory");
        for (name, bytes) in libraries {
            std::fs::write(dir.path().join(format!("{name}.wasm")), bytes).expect("written");
        }
        let typed = type_check(parse(program).expect("parses")).expect("type-checks");
        let mut search_path = SearchPath::new();
        search_path.push_lib_dir(dir.path().to_path_buf());
        let externals = resolve_external_modules(&typed, &search_path, None).expect("resolves");
        link_with_options(
            &compile(program, mode),
            &externals.module_bytes(),
            Some(&externals.contracts),
            &LinkOptions::default(),
        )
        .unwrap_or_else(|e| panic!("must link: {e}\n{program}"))
        .wasm
    }

    /// An operation on two 128-bit values: its name, its source over `a` and `b`,
    /// their type, and what it computes, or `None` when it traps.
    type Operation = (&'static str, &'static str, &'static str, fn(u128, u128) -> Option<u128>);

    const OPERATIONS: [Operation; 6] = [
        ("div_u", "a / b", "u128", u128::checked_div),
        ("rem_u", "a % b", "u128", u128::checked_rem),
        ("mul_u", "wrapping(a * b)", "u128", |a, b| Some(a.wrapping_mul(b))),
        ("div_s", "a / b", "i128", |a, b| {
            let quotient = a.cast_signed().checked_div(b.cast_signed());
            quotient.map(i128::cast_unsigned)
        }),
        ("rem_s", "a % b", "i128", |a, b| {
            (b != 0).then(|| a.cast_signed().wrapping_rem(b.cast_signed()).cast_unsigned())
        }),
        ("mul_s", "wrapping(a * b)", "i128", |a, b| Some(a.wrapping_mul(b))),
    ];

    const OPERANDS: &[(u128, u128)] = &[
        (100, 7),
        (0, 5),
        (5, 0),
        (u128::MAX, 1),
        (u128::MAX, u128::MAX),
        (1 << 127, u128::MAX),
        (u128::MAX, 3 << 64),
        ((1 << 64) + 5, 604_800),
        (0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210, 0x1_0000_0000_0000_0001),
        (0xFEDC_BA98_7654_3210_0123_4567_89AB_CDEF, 0xFFFF_FFFF_FFFF_FF85),
    ];

    const PARAMETERS: &str = "(ah: u64, al: u64, bh: u64, bl: u64) -> u64";

    /// Functions `{prefix}_{operation}`, each taking the two operands as words,
    /// as an `external fn` cannot take them whole, and returning the exclusive or
    /// of the two words of its result.
    fn operations(prefix: &str, operations: &[Operation]) -> String {
        operations
            .iter()
            .map(|(name, expression, ty, _)| {
                let operand = |high: &str, low: &str| {
                    let joined = format!("(({high} as u128) << 64) | ({low} as u128)");
                    if *ty == "u128" { joined } else { format!("wrapping(({joined}) as {ty})") }
                };
                format!(
                    "pub fn {prefix}_{name}{PARAMETERS} {{
                       let a: {ty} = {};
                       let b: {ty} = {};
                       let r: {ty} = {expression};
                       return wrapping((r >> 64) as u64) ^ wrapping(r as u64);
                     }}\n",
                    operand("ah", "al"),
                    operand("bh", "bl"),
                )
            })
            .collect()
    }

    /// Functions `run_{module}_{operation}` that call the function `module`
    /// exports for that operation.
    fn callers(module: &str, operations: &[Operation]) -> String {
        operations
            .iter()
            .map(|(name, ..)| {
                format!(
                    "external fn {module}_{name}{PARAMETERS};
                     use {{ {module}_{name} }} from {module};
                     pub fn run_{module}_{name}{PARAMETERS} {{ return {module}_{name}(ah, al, bh, bl); }}\n"
                )
            })
            .collect()
    }

    /// Asserts that `{prefix}_{operation}` of `wasm` computes what Rust does, and
    /// traps where Rust has no result.
    fn assert_computes(wasm: &[u8], prefix: &str, operations: &[Operation]) {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).expect("a valid module");
        for (name, _, _, value) in operations {
            for &(a, b) in OPERANDS {
                // A trap leaves the stack pointer moved, so every call gets an
                // instance of its own.
                let mut store = Store::new(&engine, ());
                let instance = Instance::new(&mut store, &module, &[]).expect("instantiates");
                let got = instance
                    .get_typed_func::<(i64, i64, i64, i64), i64>(
                        &mut store,
                        &format!("{prefix}_{name}"),
                    )
                    .expect("exported")
                    .call(&mut store, (high(a), low(a), high(b), low(b)))
                    .ok();
                let want = value(a, b).map(|r| high(r) ^ low(r));
                assert_eq!(got, want, "{prefix}_{name}: {a:#x} and {b:#x}");
            }
        }
    }

    fn high(value: u128) -> i64 {
        ((value >> 64) as u64).cast_signed()
    }

    fn low(value: u128) -> i64 {
        (value as u64).cast_signed()
    }

    /// The name of every function of `wasm` that is a copy of a routine.
    fn copies(wasm: &[u8]) -> Vec<String> {
        let names = bodies(wasm).into_iter().map(|body| body.name);
        names.filter(|name| name.contains("__inf_")).collect()
    }

    /// The names of the functions that `caller` calls.
    fn callees(wasm: &[u8], caller: &str) -> Vec<String> {
        let functions = bodies(wasm);
        let body = functions.iter().find(|f| f.name == caller).expect("a function of the module");
        FunctionBody::new(BinaryReader::new(&body.bytes, 0))
            .get_operators_reader()
            .expect("a body")
            .into_iter()
            .filter_map(|op| match op.expect("an operator") {
                Operator::Call { function_index } => functions
                    .iter()
                    .find(|f| f.index == function_index)
                    .map(|f| f.name.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_program_and_two_libraries_that_divide_keep_one_copy() {
        let (quotient, remainder) = (&OPERATIONS[..1], &OPERATIONS[1..2]);
        let a = compile(&operations("a", quotient), CompilationMode::Compile);
        let b = compile(&operations("b", remainder), CompilationMode::Compile);
        for library in [&a, &b] {
            assert_eq!(copies(library), [DIVIDE]);
        }
        let program =
            operations("own", quotient) + &callers("a", quotient) + &callers("b", remainder);
        let linked = link(&program, CompilationMode::Compile, &[("a", &a), ("b", &b)]);
        assert_eq!(copies(&linked), [DIVIDE]);
        for caller in ["own_div_u", "a::a_div_u", "b::b_rem_u"] {
            assert_eq!(callees(&linked, caller), [DIVIDE], "{caller}");
        }
        assert_computes(&linked, "own", quotient);
        assert_computes(&linked, "run_a", quotient);
        assert_computes(&linked, "run_b", remainder);
    }

    #[test]
    fn all_four_routines_are_kept_once_under_their_own_names() {
        let [a, b] =
            ["a", "b"].map(|m| compile(&operations(m, &OPERATIONS), CompilationMode::Compile));
        let calls = callers("a", &OPERATIONS) + &callers("b", &OPERATIONS);
        for own in [String::new(), operations("own", &OPERATIONS)] {
            let program = format!("{own}{calls}");
            let linked = link(&program, CompilationMode::Compile, &[("a", &a), ("b", &b)]);
            let mut kept = copies(&linked);
            kept.sort_unstable();
            assert_eq!(
                kept,
                ["__inf_divmod128_s", DIVIDE, "__inf_mul128_s", "__inf_mul128_u"]
            );
            assert_computes(&linked, "run_a", &OPERATIONS);
            assert_computes(&linked, "run_b", &OPERATIONS);
            if !own.is_empty() {
                assert_computes(&linked, "own", &OPERATIONS);
            }
        }
    }

    /// `wasm` with `instruction`, one byte, added at the start of the body of
    /// `function`.
    fn with_instruction(wasm: &[u8], function: &str, instruction: u8) -> Vec<u8> {
        use wasm_encoder::{CodeSection, RawSection};
        let mut code = CodeSection::new();
        for body in bodies(wasm) {
            let mut bytes = body.bytes;
            if body.name == function {
                let start = FunctionBody::new(BinaryReader::new(&bytes, 0))
                    .get_operators_reader()
                    .expect("a body")
                    .original_position();
                bytes.insert(start, instruction);
            }
            code.raw(&bytes);
        }
        let mut module = wasm_encoder::Module::new();
        for payload in Parser::new(0).parse_all(wasm) {
            let payload = payload.expect("the module parses");
            if matches!(payload, Payload::CodeSectionStart { .. }) {
                module.section(&code);
            } else if let Some((id, range)) = payload.as_section() {
                module.section(&RawSection { id, data: &wasm[range] });
            }
        }
        module.finish()
    }

    /// What a library built by another version of the compiler looks like.
    #[test]
    fn a_library_with_another_body_keeps_its_own() {
        const UNREACHABLE: u8 = 0x00;
        const NOP: u8 = 0x01;
        let quotient = &OPERATIONS[..1];
        let library = compile(&operations("a", quotient), CompilationMode::Compile);
        let same = compile(&operations("b", quotient), CompilationMode::Compile);
        let program =
            operations("own", quotient) + &callers("a", quotient) + &callers("b", quotient);
        for (instruction, runs) in [(NOP, true), (UNREACHABLE, false)] {
            let other = with_instruction(&library, DIVIDE, instruction);
            let linked = link(&program, CompilationMode::Compile, &[("a", &other), ("b", &same)]);
            assert_eq!(copies(&linked), [DIVIDE, "a::#__inf_divmod128_u"]);
            assert_eq!(callees(&linked, "a::a_div_u"), ["a::#__inf_divmod128_u"]);
            assert_eq!(callees(&linked, "b::b_div_u"), [DIVIDE]);
            assert_computes(&linked, "own", quotient);
            assert_computes(&linked, "run_b", quotient);
            if runs {
                assert_computes(&linked, "run_a", quotient);
            } else {
                let traps: Operation = ("div_u", "", "", |_, _| None);
                assert_computes(&linked, "run_a", &[traps]);
            }
        }
    }

    /// The Rocq name of [`DIVIDE`].
    const DIVIDE_DEFINITION: &str = "f_inf_divmod128_u";

    /// The text of the definition of `name` in `v`.
    fn definition<'v>(v: &'v str, name: &str) -> &'v str {
        let head = format!("Definition {name} : module_func :=");
        let start = v.find(&head).unwrap_or_else(|| panic!("no `{head}` in:\n{v}"));
        let end = v[start..].find("|}.").expect("the definition ends");
        &v[start..start + end]
    }

    /// Program and library are both proof builds, and each has a specification
    /// function, which the translation leaves out. The calls are by index, so the
    /// kept copy has to be the one they count to.
    #[test]
    fn a_linked_proof_build_defines_the_division_once() {
        let specification = |callee: &str| {
            format!(
                "fn same(x: i32) -> i32 {{ return x; }}
                 spec {callee} {{ fn holds() forall {{ let n: i32 = @; assert(same(n) == n); }} }}\n"
            )
        };
        let quotient = &OPERATIONS[..1];
        let library = operations("a", quotient) + &specification("OfLibrary");
        let library = compile(&library, CompilationMode::Proof);
        for own in [operations("own", quotient), String::new()] {
            let divides = !own.is_empty();
            let program = specification("OfProgram") + &own + &callers("a", quotient);
            let linked = link(&program, CompilationMode::Proof, &[("a", &library)]);
            assert_eq!(copies(&linked), [DIVIDE]);
            let v = translate("the linked program", "output", &linked);
            let functions = module_funcs(&v);
            let routines: Vec<usize> = (0..functions.len())
                .filter(|&at| functions[at].contains("inf_"))
                .collect();
            let [index] = routines[..] else {
                panic!("one routine: {functions:?}");
            };
            assert_eq!(functions[index], DIVIDE_DEFINITION);
            assert_eq!(v.matches(": module_func :=").count(), functions.len());
            assert!(!v.contains("holds : module_func"), "a specification function is left out");
            let call = format!("BI_call {index}%N");
            let mut callers = vec!["a_a_div_u"];
            if divides {
                callers.push("own_div_u");
            }
            for caller in callers {
                let body = definition(&v, caller);
                assert_eq!(body.matches("BI_call").count(), 1, "{body}");
                assert!(body.contains(&call), "`{caller}` must `{call}`:\n{body}");
            }
            assert_eq!(v.matches(&call).count(), if divides { 2 } else { 1 });
            assert_routine_prints_its_committed_body(&v, "wide_div_routines.v", DIVIDE_DEFINITION);
        }
    }

    /// The prefix is refused only at the start of a function's own name, so the
    /// methods of a struct named with it are functions people wrote. The program
    /// and the library each keep theirs, though the bodies are equal.
    #[test]
    fn a_method_of_a_struct_named_with_the_prefix_is_not_shared() {
        let double = "struct __inf_Acc { v: i32; fn twice(x: i32) -> i32 { return wrapping(x * 2); } }\n";
        let library = format!("{double}pub fn f(x: i32) -> i32 {{ return __inf_Acc::twice(x); }}");
        let library = compile(&library, CompilationMode::Compile);
        let caller = "external fn f(x: i32) -> i32; use { f } from lib;\n";
        for (own, call) in [(double, "wrapping(f(x) + __inf_Acc::twice(x))"), ("", "f(x)")] {
            let program = format!("{caller}{own}pub fn run(x: i32) -> i32 {{ return {call}; }}");
            let linked = link(&program, CompilationMode::Compile, &[("lib", &library)]);
            let names: Vec<String> = bodies(&linked).into_iter().map(|body| body.name).collect();
            let twice = |name: &str| names.iter().filter(|n| *n == name).count();
            assert_eq!(twice("lib::#__inf_Acc.twice"), 1, "{names:?}");
            assert_eq!(twice("__inf_Acc.twice"), usize::from(!own.is_empty()), "{names:?}");
        }
    }
}
