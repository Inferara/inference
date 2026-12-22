// Integer conversions, `expr as T`, among the eight executable integer types
// (#559).
//
// Four tiers over one fixture, as for the overflow-guard catalogue: the
// module's bytes, its WAT, validation (the fork's own validator and an
// unmodified upstream one at the WebAssembly 1.0 level, which is the envelope
// the embedded targets run), and an execution matrix under wasmtime.
//
// Beside the fixture sits a matrix over every ordered pair of the eight types,
// generated here rather than checked in: for each pair a checked conversion and,
// when the pair can lose a value, a `wrapping(...)` one, each run against Rust's
// own integers over the boundary values of both types and a deterministic
// pseudo-random stream. A value the target holds must come back exact and must
// not trap; one it does not hold must trap through the guard's `unreachable`
// (asserted by kind, so a machine trap does not pass for a guard); a wrapping
// conversion must equal Rust's `as` and never trap.
//
// The named tests further down each aim at one way the lowering can be wrong —
// the extension's signedness taken from the target instead of the source, a
// missing re-narrowing after a wrapping conversion, a bound off by one, an upper
// comparison read at the target's signedness — so that a regression of that
// shape fails a test whose name says what broke.

#[cfg(test)]
mod cast_tests {
    use crate::utils::{
        assert_wasms_modules_equivalence, assert_wat_equivalence, codegen_with_full_config,
        get_test_file_path, get_test_wasm_path, wasm_codegen,
    };
    use inference_wasm_codegen::{CompilationMode, OptLevel, Target};
    use rustc_hash::FxHashSet;
    use wasmtime::{Engine, Instance, Module, Store, Trap, TypedFunc, WasmParams, WasmResults};

    const TEST_NAME: &str = "cast";

    /// The fixture's functions that carry at least one guard, a conversion's or
    /// an operator's. Every other exported function is lossless or wrapping
    /// throughout and must carry none.
    const GUARDED: &[&str] = &[
        "i8_to_u8",
        "u8_to_i8",
        "i16_to_i8",
        "u16_to_i8",
        "i32_to_u8",
        "i32_to_i8",
        "u32_to_u16",
        "i8_to_u32",
        "u32_to_i32",
        "i32_to_u32",
        "i64_to_i32",
        "u64_to_u32",
        "u64_to_i64",
        "i64_to_u64",
        "i64_to_u8",
        "i8_to_u64",
        "checked_inside_wrapping",
        "as_argument",
        "as_index",
        "in_condition",
        "nested_lossless",
        "nested_guards",
        "precedence",
        "negate_then_convert",
        "arithmetic_then_convert",
        "product_then_convert",
        "on_field",
        "on_element",
        "in_loop",
        "in_branch",
    ];

    /// The fixture's exported functions that carry no guard at all.
    const UNGUARDED: &[&str] = &[
        "i8_to_i16",
        "u8_to_i16",
        "u8_to_i8_wrapping",
        "i16_to_u8_wrapping",
        "i32_to_u8_wrapping",
        "u32_to_i16_wrapping",
        "i8_to_u32_wrapping",
        "u16_to_i32",
        "u32_to_i32_wrapping",
        "i64_to_i16_wrapping",
        "u64_to_i64_wrapping",
        "i8_to_i64",
        "u16_to_i64",
        "u32_to_i64",
        "u32_to_u64",
        "i8_to_u64_wrapping",
        "i32_to_u64_wrapping",
    ];

    /// The fixture source.
    fn source() -> String {
        let path = get_test_file_path(module_path!(), TEST_NAME);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    }

    /// The fixture compiled, instantiated and ready to call.
    struct Fixture {
        store: Store<()>,
        instance: Instance,
    }

    impl Fixture {
        fn new() -> Self {
            let wasm = wasm_codegen(&source());
            let engine = Engine::default();
            let module =
                Module::new(&engine, &wasm).unwrap_or_else(|e| panic!("module build: {e}"));
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[])
                .unwrap_or_else(|e| panic!("instantiate: {e}"));
            Self { store, instance }
        }

        fn func<P: WasmParams, R: WasmResults>(&mut self, name: &str) -> TypedFunc<P, R> {
            self.instance
                .get_typed_func(&mut self.store, name)
                .unwrap_or_else(|e| panic!("get {name}: {e}"))
        }

        /// Calls `name` and asserts it returns `expected` without trapping.
        fn value<P, R>(&mut self, name: &str, args: P, expected: R)
        where
            P: WasmParams + std::fmt::Debug + Copy,
            R: WasmResults + std::fmt::Debug + PartialEq,
        {
            let f = self.func::<P, R>(name);
            let got = f
                .call(&mut self.store, args)
                .unwrap_or_else(|e| panic!("{name}{args:?} must not trap: {e}"));
            assert_eq!(got, expected, "{name}{args:?}");
        }

        /// Calls `name` and asserts it traps through a guard's `unreachable`.
        fn traps<P, R>(&mut self, name: &str, args: P)
        where
            P: WasmParams + std::fmt::Debug + Copy,
            R: WasmResults + std::fmt::Debug,
        {
            let f = self.func::<P, R>(name);
            match f.call(&mut self.store, args) {
                Ok(got) => panic!("{name}{args:?} must trap, returned {got:?}"),
                Err(error) => assert_guard_trap(&error, &format!("{name}{args:?}")),
            }
        }
    }

    /// Asserts that a call's failure was a guard firing rather than a trap the
    /// machine raised on its own.
    fn assert_guard_trap(error: &wasmtime::Error, what: &str) {
        let trap = error
            .downcast_ref::<Trap>()
            .unwrap_or_else(|| panic!("{what} failed without a wasm trap: {error}"));
        assert_eq!(
            *trap,
            Trap::UnreachableCodeReached,
            "{what} must trap through the guard's `unreachable`, not through the machine"
        );
    }

    /// The function indices the module's `inference.checked` section lists, or
    /// `None` when the module carries no such section.
    pub(super) fn checked_indices(wasm: &[u8]) -> Option<Vec<u32>> {
        for payload in inf_wasmparser::Parser::new(0).parse_all(wasm) {
            let inf_wasmparser::Payload::CustomSection(reader) =
                payload.expect("a generated module parses")
            else {
                continue;
            };
            if reader.name() != inference_wasm_codegen::CHECKED_SECTION_NAME {
                continue;
            }
            let mut data = inf_wasmparser::BinaryReader::new(reader.data(), 0);
            let version = data.read_var_u32().expect("a section version");
            assert_eq!(version, inference_wasm_codegen::CHECKED_SECTION_VERSION);
            let count = data.read_var_u32().expect("an index count");
            let indices = (0..count)
                .map(|_| data.read_var_u32().expect("a function index"))
                .collect();
            assert_eq!(data.bytes_remaining(), 0, "trailing bytes in the section");
            return Some(indices);
        }
        None
    }

    /// The function index each exported function name refers to.
    pub(super) fn export_index(wasm: &[u8], name: &str) -> u32 {
        for payload in inf_wasmparser::Parser::new(0).parse_all(wasm) {
            if let inf_wasmparser::Payload::ExportSection(reader) =
                payload.expect("a generated module parses")
            {
                for export in reader {
                    let export = export.expect("an export entry");
                    if export.name == name
                        && export.kind == inf_wasmparser::ExternalKind::Func
                    {
                        return export.index;
                    }
                }
            }
        }
        panic!("the module exports no function `{name}`")
    }

    /// Validates `wasm` with an unmodified upstream validator at the
    /// WebAssembly 1.0 feature level.
    pub(super) fn validate_as_wasm_1_0(wasm: &[u8], label: &str) {
        use wasmparser::{Validator, WasmFeatures};

        Validator::new_with_features(WasmFeatures::WASM1)
            .validate_all(wasm)
            .unwrap_or_else(|e| panic!("{label} does not validate as WebAssembly 1.0: {e}"));
    }

    /// The number of `if <cond>; unreachable; end` sequences in `wat`, the one
    /// shape every guard traps through.
    pub(super) fn guard_trap_shapes(wat: &str) -> usize {
        let lines: Vec<&str> = wat
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        lines
            .windows(3)
            .filter(|window| {
                window[0].starts_with("if") && window[1] == "unreachable" && window[2] == "end"
            })
            .count()
    }

    /// The WAT body of the function `$name`, up to the next function.
    fn function_wat<'a>(wat: &'a str, name: &str) -> &'a str {
        let head = format!("(func ${name} ");
        let start = wat
            .find(&head)
            .unwrap_or_else(|| panic!("no function `{name}` in the WAT"));
        let rest = &wat[start + head.len()..];
        let end = rest.find("(func $").unwrap_or(rest.len());
        &wat[start..start + head.len() + end]
    }

    #[test]
    fn cast_test() {
        let actual = wasm_codegen(&source());
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("conversion module is invalid: {e}"));
        validate_as_wasm_1_0(&actual, "the cast fixture");
        let expected_path = get_test_wasm_path(module_path!(), TEST_NAME);
        let expected = std::fs::read(&expected_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", expected_path.display()));
        assert_wasms_modules_equivalence(&expected, &actual);
        assert_wat_equivalence(&actual, module_path!(), TEST_NAME);
    }

    #[test]
    fn the_checked_golden_validates_as_wasm_1_0() {
        // The checked-in bytes, not only a fresh build: the corpus sweep in
        // `validation.rs` reads the same file, and this states it locally.
        let path = get_test_wasm_path(module_path!(), TEST_NAME);
        let golden =
            std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        validate_as_wasm_1_0(&golden, &path.display().to_string());
        assert!(
            crate::corpus::golden_wasm_artifacts().contains(&path),
            "the Wasm 1.0 corpus sweep must reach {}",
            path.display()
        );
    }

    #[test]
    fn proof_and_compile_builds_of_the_conversions_are_byte_identical() {
        let text = source();
        let compile =
            codegen_with_full_config(&text, Target::Wasm32, CompilationMode::Compile, OptLevel::O3)
                .expect("compile-mode codegen failed");
        let proof =
            codegen_with_full_config(&text, Target::Wasm32, CompilationMode::Proof, OptLevel::O3)
                .expect("proof-mode codegen failed");
        assert_wasms_modules_equivalence(compile.wasm(), proof.wasm());
    }

    #[test]
    fn the_checked_section_lists_exactly_the_guarded_functions() {
        let wasm = wasm_codegen(&source());
        let listed: FxHashSet<u32> = checked_indices(&wasm)
            .expect("a module with a conversion guard carries `inference.checked`")
            .into_iter()
            .collect();
        for name in GUARDED {
            assert!(
                listed.contains(&export_index(&wasm, name)),
                "`{name}` carries a guard but is not listed in `inference.checked`"
            );
        }
        for name in UNGUARDED {
            assert!(
                !listed.contains(&export_index(&wasm, name)),
                "`{name}` carries no guard but is listed in `inference.checked`"
            );
        }
    }

    #[test]
    fn only_the_guarded_functions_trap_in_their_wat() {
        let wasm = wasm_codegen(&source());
        let wat = wasmprinter::print_bytes(&wasm).expect("printable module");
        for name in UNGUARDED {
            let body = function_wat(&wat, name);
            assert_eq!(guard_trap_shapes(body), 0, "`{name}` must carry no guard:\n{body}");
        }
        for name in GUARDED {
            let body = function_wat(&wat, name);
            assert!(guard_trap_shapes(body) >= 1, "`{name}` must carry a guard:\n{body}");
        }
        assert_eq!(guard_trap_shapes(function_wat(&wat, "nested_guards")), 3);
        assert_eq!(guard_trap_shapes(function_wat(&wat, "nested_lossless")), 1);
        assert_eq!(guard_trap_shapes(function_wat(&wat, "checked_inside_wrapping")), 1);
        assert_eq!(guard_trap_shapes(function_wat(&wat, "arithmetic_then_convert")), 2);
        assert_eq!(guard_trap_shapes(function_wat(&wat, "in_branch")), 1);
    }

    #[test]
    fn a_guard_compares_only_the_bounds_its_source_can_cross() {
        // An unsigned source never falls below a target's minimum, so its row
        // is one comparison; a signed source wider than its target crosses
        // both bounds, and one narrower than an unsigned target only the lower.
        let wasm = wasm_codegen(&source());
        let wat = wasmprinter::print_bytes(&wasm).expect("printable module");
        let count = |name: &str, op: &str| {
            function_wat(&wat, name)
                .lines()
                .filter(|line| line.trim() == op)
                .count()
        };
        assert_eq!(count("u32_to_i32", "i32.gt_u"), 1);
        assert_eq!(count("u32_to_i32", "i32.lt_s"), 0);
        assert_eq!(count("u64_to_u32", "i64.gt_u"), 1);
        assert_eq!(count("u64_to_u32", "i64.lt_s"), 0);
        assert_eq!(count("i64_to_i32", "i64.lt_s"), 1);
        assert_eq!(count("i64_to_i32", "i64.gt_s"), 1);
        assert_eq!(count("i32_to_u32", "i32.lt_s"), 1);
        assert_eq!(count("i32_to_u32", "i32.gt_s"), 0);
        assert_eq!(count("i8_to_u64", "i32.lt_s"), 1);
        assert_eq!(count("i8_to_u64", "i32.gt_s"), 0);
        assert_eq!(count("i64_to_u64", "i64.lt_s"), 1);
        assert_eq!(count("u64_to_i64", "i64.gt_u"), 1);
    }

    #[test]
    fn the_extension_follows_the_source_signedness() {
        let wasm = wasm_codegen(&source());
        let wat = wasmprinter::print_bytes(&wasm).expect("printable module");
        for (name, extend) in [
            ("i8_to_i64", "i64.extend_i32_s"),
            ("i8_to_u64", "i64.extend_i32_s"),
            ("i8_to_u64_wrapping", "i64.extend_i32_s"),
            ("i32_to_u64_wrapping", "i64.extend_i32_s"),
            ("u16_to_i64", "i64.extend_i32_u"),
            ("u32_to_i64", "i64.extend_i32_u"),
            ("u32_to_u64", "i64.extend_i32_u"),
        ] {
            let body = function_wat(&wat, name);
            assert!(
                body.lines().any(|line| line.trim() == extend),
                "`{name}` must extend with `{extend}`:\n{body}"
            );
        }
    }

    #[test]
    fn cov_marks_name_each_conversion_class() {
        {
            cov_mark::check_count!(wasm_codegen_cast_extend, 1);
            wasm_codegen("pub fn f(x: u32) -> u64 { return x as u64; }");
        }
        {
            cov_mark::check_count!(wasm_codegen_cast_wrap, 1);
            wasm_codegen("pub fn f(x: i64) -> i32 { return wrapping(x as i32); }");
        }
        {
            cov_mark::check_count!(wasm_codegen_cast_renarrow, 1);
            wasm_codegen("pub fn f(x: i32) -> u8 { return wrapping(x as u8); }");
        }
        {
            cov_mark::check_count!(wasm_codegen_cast_renarrow, 0);
            cov_mark::check_count!(wasm_codegen_overflow_guard_cast, 1);
            wasm_codegen("pub fn f(x: i32) -> u8 { return x as u8; }");
        }
        {
            cov_mark::check_count!(wasm_codegen_overflow_guard_cast, 0);
            cov_mark::check_count!(wasm_codegen_cast_extend, 0);
            cov_mark::check_count!(wasm_codegen_cast_wrap, 0);
            cov_mark::check_count!(wasm_codegen_emit_cast_expression, 1);
            wasm_codegen("pub fn f(x: u8) -> i16 { return x as i16; }");
        }
        {
            cov_mark::check_count!(wasm_codegen_overflow_guard_cast, 3);
            cov_mark::check_count!(wasm_codegen_emit_cast_expression, 3);
            wasm_codegen("pub fn f(x: i64) -> i8 { return x as i32 as i16 as i8; }");
        }
    }

    #[test]
    fn the_extension_sign_comes_from_the_source_not_the_target() {
        let mut fx = Fixture::new();
        fx.value("i8_to_u64_wrapping", -1i32, -1i64);
        fx.value("i8_to_u64_wrapping", -128i32, -128i64);
        fx.value("i8_to_u64_wrapping", 127i32, 127i64);
        fx.value("i32_to_u64_wrapping", -1i32, -1i64);
        fx.value("i32_to_u64_wrapping", i32::MIN, i64::from(i32::MIN));
        fx.value("u32_to_i64", -1i32, i64::from(u32::MAX));
        fx.value("u32_to_i64", i32::MIN, 1i64 << 31);
        fx.value("u32_to_u64", -1i32, i64::from(u32::MAX));
        fx.value("u16_to_i64", 65_535i32, 65_535i64);
        fx.value("i8_to_i64", -1i32, -1i64);
        fx.value("i8_to_i64", -128i32, -128i64);
        fx.value("i8_to_u32_wrapping", -1i32, -1i32);
        fx.value("i8_to_u64", 0i32, 0i64);
        fx.value("i8_to_u64", 127i32, 127i64);
        fx.traps::<i32, i64>("i8_to_u64", -1);
        fx.traps::<i32, i64>("i8_to_u64", -128);
    }

    #[test]
    fn a_wrapping_conversion_to_a_sub_word_type_re_narrows() {
        let mut fx = Fixture::new();
        fx.value("i32_to_u8_wrapping", 300i32, 44i32);
        fx.value("i32_to_u8_wrapping", -1i32, 255i32);
        fx.value("i32_to_u8_wrapping", 256i32, 0i32);
        fx.value("u8_to_i8_wrapping", 200i32, -56i32);
        fx.value("u8_to_i8_wrapping", 128i32, -128i32);
        fx.value("u8_to_i8_wrapping", 127i32, 127i32);
        fx.value("i64_to_i16_wrapping", 40_000i64, -25_536i32);
        fx.value("i64_to_i16_wrapping", 1i64 << 40, 0i32);
        fx.value("i64_to_i16_wrapping", -32_769i64, 32_767i32);
        fx.value("i16_to_u8_wrapping", -1i32, 255i32);
        fx.value("i16_to_u8_wrapping", 511i32, 255i32);
        fx.value("u32_to_i16_wrapping", -1i32, -1i32);
        fx.value("u32_to_i16_wrapping", 0x0001_8000i32, -32_768i32);
        fx.value("u32_to_i32_wrapping", i32::MIN, i32::MIN);
        fx.value("u64_to_i64_wrapping", i64::MIN, i64::MIN);
    }

    #[test]
    fn a_guard_traps_exactly_outside_the_target_bounds() {
        let mut fx = Fixture::new();
        fx.traps::<i32, i32>("i32_to_i8", -129);
        fx.value("i32_to_i8", -128i32, -128i32);
        fx.value("i32_to_i8", 127i32, 127i32);
        fx.traps::<i32, i32>("i32_to_i8", 128);
        fx.traps::<i32, i32>("i32_to_i8", i32::MIN);
        fx.traps::<i32, i32>("i32_to_i8", i32::MAX);
        fx.traps::<i32, i32>("i32_to_u8", -1);
        fx.value("i32_to_u8", 0i32, 0i32);
        fx.value("i32_to_u8", 255i32, 255i32);
        fx.traps::<i32, i32>("i32_to_u8", 256);
        fx.traps::<i32, i32>("i16_to_i8", -129);
        fx.value("i16_to_i8", -128i32, -128i32);
        fx.traps::<i32, i32>("i16_to_i8", 128);
        fx.value("u16_to_i8", 127i32, 127i32);
        fx.traps::<i32, i32>("u16_to_i8", 128);
        fx.traps::<i32, i32>("u16_to_i8", 65_535);
        fx.value("i8_to_u8", 0i32, 0i32);
        fx.value("i8_to_u8", 127i32, 127i32);
        fx.traps::<i32, i32>("i8_to_u8", -1);
        fx.value("u8_to_i8", 127i32, 127i32);
        fx.traps::<i32, i32>("u8_to_i8", 128);
        fx.traps::<i32, i32>("u8_to_i8", 255);
        fx.value("u32_to_u16", 65_535i32, 65_535i32);
        fx.traps::<i32, i32>("u32_to_u16", 65_536);
        fx.traps::<i32, i32>("u32_to_u16", -1);
        fx.value("i8_to_u32", 127i32, 127i32);
        fx.traps::<i32, i32>("i8_to_u32", -1);
        fx.value("i64_to_i32", i64::from(i32::MIN), i32::MIN);
        fx.value("i64_to_i32", i64::from(i32::MAX), i32::MAX);
        fx.traps::<i64, i32>("i64_to_i32", i64::from(i32::MIN) - 1);
        fx.traps::<i64, i32>("i64_to_i32", i64::from(i32::MAX) + 1);
        fx.value("i64_to_u8", 255i64, 255i32);
        fx.traps::<i64, i32>("i64_to_u8", 256);
        fx.traps::<i64, i32>("i64_to_u8", -1);
        fx.value("i64_to_u64", i64::MAX, i64::MAX);
        fx.value("i64_to_u64", 0i64, 0i64);
        fx.traps::<i64, i64>("i64_to_u64", -1);
        fx.traps::<i64, i64>("i64_to_u64", i64::MIN);
    }

    #[test]
    fn an_unsigned_source_is_compared_unsigned_whatever_the_target() {
        // The operand's bit pattern at 2^31 (or 2^63) is the signed minimum, so
        // an upper comparison read at the signed target's signedness would let
        // it through.
        let mut fx = Fixture::new();
        fx.value("u32_to_i32", i32::MAX, i32::MAX);
        fx.traps::<i32, i32>("u32_to_i32", i32::MIN);
        fx.traps::<i32, i32>("u32_to_i32", -1);
        fx.value("u64_to_i64", i64::MAX, i64::MAX);
        fx.traps::<i64, i64>("u64_to_i64", i64::MIN);
        fx.traps::<i64, i64>("u64_to_i64", -1);
        fx.value("u64_to_u32", i64::from(u32::MAX), -1i32);
        fx.traps::<i64, i32>("u64_to_u32", 1i64 << 32);
        fx.traps::<i64, i32>("u64_to_u32", -1);
        fx.traps::<i64, i32>("u64_to_u32", i64::MIN);
        fx.value("i32_to_u32", i32::MAX, i32::MAX);
        fx.traps::<i32, i32>("i32_to_u32", -1);
        fx.traps::<i32, i32>("i32_to_u32", i32::MIN);
    }

    #[test]
    fn a_checked_conversion_inside_wrapping_is_guarded_and_the_rest_wraps() {
        let mut fx = Fixture::new();
        fx.value("checked_inside_wrapping", (200i32, 100i32), 244i32);
        fx.value("checked_inside_wrapping", (255i32, 1i32), 255i32);
        fx.value("checked_inside_wrapping", (0i32, i32::MAX), 255i32);
        fx.value("checked_inside_wrapping", (1i32, i32::MAX), 1i32);
        fx.traps::<(i32, i32), i32>("checked_inside_wrapping", (i32::MAX, 1));
        fx.traps::<(i32, i32), i32>("checked_inside_wrapping", (256, 0));
        fx.traps::<(i32, i32), i32>("checked_inside_wrapping", (-1, 1));
    }

    #[test]
    fn conversions_in_argument_index_and_condition_positions() {
        let mut fx = Fixture::new();
        fx.value("as_argument", 255i32, 255i32);
        fx.traps::<i32, i32>("as_argument", 256);
        fx.value("as_index", 0i64, 10i32);
        fx.value("as_index", 3i64, 40i32);
        fx.value("as_index", 4i64, -1i32);
        fx.value("as_index", 1i64 << 32, -1i32);
        fx.value("as_index", -1i64, -1i32);
        fx.value("in_condition", 5i64, 1i32);
        fx.value("in_condition", 0i64, 0i32);
        fx.value("in_condition", i64::from(i32::MIN), 0i32);
        fx.traps::<i64, i32>("in_condition", 1i64 << 32);
        fx.traps::<i64, i32>("in_condition", i64::from(i32::MIN) - 1);
    }

    #[test]
    fn nested_conversions_guard_each_step() {
        let mut fx = Fixture::new();
        fx.value("nested_lossless", 255i32, 255i64);
        fx.value("nested_lossless", 0i32, 0i64);
        fx.traps::<i32, i64>("nested_lossless", 256);
        fx.traps::<i32, i64>("nested_lossless", -1);
        fx.value("nested_guards", 127i64, 127i32);
        fx.value("nested_guards", -128i64, -128i32);
        fx.traps::<i64, i32>("nested_guards", 128);
        fx.traps::<i64, i32>("nested_guards", -129);
        fx.traps::<i64, i32>("nested_guards", 40_000);
        fx.traps::<i64, i32>("nested_guards", 1i64 << 31);
        fx.traps::<i64, i32>("nested_guards", i64::MIN);
    }

    #[test]
    fn conversions_inside_arithmetic_respect_precedence() {
        let mut fx = Fixture::new();
        fx.value("precedence", (2i32, 1i64), 7i64);
        fx.value("precedence", (i32::MAX, 0i64), 3 * i64::from(i32::MAX));
        fx.value("precedence", (-1i32, 0i64), -3i64);
        fx.traps::<(i32, i64), i64>("precedence", (1, i64::MAX));
        fx.value("negate_then_convert", -5i32, 5i32);
        fx.value("negate_then_convert", 0i32, 0i32);
        fx.value("negate_then_convert", -127i32, 127i32);
        fx.traps::<i32, i32>("negate_then_convert", 1);
        fx.traps::<i32, i32>("negate_then_convert", -128);
    }

    #[test]
    fn an_operator_guard_and_a_conversion_guard_share_one_function() {
        let mut fx = Fixture::new();
        fx.value("arithmetic_then_convert", (100i32, 50i32), 150i32);
        fx.value("arithmetic_then_convert", (200i32, 55i32), 255i32);
        fx.traps::<(i32, i32), i32>("arithmetic_then_convert", (200, 56));
        fx.traps::<(i32, i32), i32>("arithmetic_then_convert", (i32::MAX, 1));
        fx.traps::<(i32, i32), i32>("arithmetic_then_convert", (0, -1));
        fx.value("product_then_convert", (46_340i64, 46_340i64), 2_147_395_600i32);
        fx.traps::<(i64, i64), i32>("product_then_convert", (46_341, 46_341));
        fx.traps::<(i64, i64), i32>("product_then_convert", (i64::MAX, 2));
        fx.value("product_then_convert", (-1i64, i64::from(i32::MAX)), -i32::MAX);
    }

    #[test]
    fn conversions_of_fields_and_elements() {
        let mut fx = Fixture::new();
        fx.value("on_field", (100i64, 100i32), 200i32);
        fx.traps::<(i64, i32), i32>("on_field", (256, 0));
        fx.traps::<(i64, i32), i32>("on_field", (0, -1));
        fx.traps::<(i64, i32), i32>("on_field", (200, 100));
        fx.value("on_element", (7i64, -7i64, 0i32), 7i32);
        fx.value("on_element", (7i64, -7i64, 1i32), -7i32);
        fx.value("on_element", (7i64, -7i64, 2i32), -1i32);
        fx.traps::<(i64, i64, i32), i32>("on_element", (1i64 << 31, 0, 0));
        fx.value("on_element", (1i64 << 31, 0i64, 1i32), 0i32);
    }

    #[test]
    fn a_conversion_guard_inside_a_loop_and_a_branch() {
        let mut fx = Fixture::new();
        fx.value("in_loop", (4i32, -1i32), 6i32);
        fx.value("in_loop", (10i32, 3i32), 6i32);
        fx.value("in_loop", (256i32, -1i32), 32_640i32);
        fx.value("in_loop", (300i32, 255i32), 32_640i32);
        fx.traps::<(i32, i32), i32>("in_loop", (257, -1));
        fx.traps::<(i32, i32), i32>("in_loop", (300, 256));
        fx.value("in_branch", (5i64, 1i32), 5i32);
        fx.value("in_branch", (5i64, 0i32), 5i32);
        fx.traps::<(i64, i32), i32>("in_branch", (1i64 << 32, 1));
        fx.value("in_branch", ((1i64 << 32) + 9, 0i32), 9i32);
    }

    #[test]
    fn a_non_canonical_narrow_argument_is_normalized_before_the_guard() {
        // A host can hand an `i8` parameter any i32. The entry normalization
        // makes it the value of its type, so the guard measures that value and
        // not the raw word.
        let mut fx = Fixture::new();
        fx.value("u8_to_i8", 0x17Fi32, 127i32);
        fx.traps::<i32, i32>("u8_to_i8", 0x180);
        fx.value("i8_to_u8", 0x105i32, 5i32);
        fx.traps::<i32, i32>("i8_to_u8", 0x1FF);
    }

    #[test]
    fn a_function_whose_only_guard_is_a_conversion_runs_at_either_scratch_width() {
        // A guard's scratch is reserved by the pre-body scan at the width the
        // row compares at, which for a conversion is the source's. A function
        // with no other guard is the one whose pool holds nothing but that.
        for (source, name, ok, bad) in [
            (
                "pub fn f(x: i64) -> u16 { return x as u16; }",
                "64-bit source",
                (65_535i64, 65_535i32),
                65_536i64,
            ),
            (
                "pub fn f(x: u64) -> i8 { return x as i8; }",
                "64-bit unsigned source",
                (127i64, 127i32),
                -1i64,
            ),
        ] {
            let wasm = wasm_codegen(source);
            inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("{name}: {e}"));
            validate_as_wasm_1_0(&wasm, name);
            let engine = Engine::default();
            let module = Module::new(&engine, &wasm).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[]).expect("instantiate");
            let f: TypedFunc<i64, i32> = instance.get_typed_func(&mut store, "f").expect("f");
            assert_eq!(f.call(&mut store, ok.0).expect("fits"), ok.1, "{name}");
            let error = f.call(&mut store, bad).expect_err("must trap");
            assert_guard_trap(&error, name);
        }
        for (source, name, ok, bad) in [
            ("pub fn f(x: i32) -> u16 { return x as u16; }", "32-bit source", (65_535, 65_535), -1),
            ("pub fn f(x: u16) -> i8 { return x as i8; }", "sub-word source", (127, 127), 128),
            ("pub fn f(x: u32) -> i32 { return x as i32; }", "32-bit unsigned", (7, 7), i32::MIN),
        ] {
            let wasm = wasm_codegen(source);
            inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("{name}: {e}"));
            validate_as_wasm_1_0(&wasm, name);
            let engine = Engine::default();
            let module = Module::new(&engine, &wasm).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[]).expect("instantiate");
            let f: TypedFunc<i32, i32> = instance.get_typed_func(&mut store, "f").expect("f");
            assert_eq!(f.call(&mut store, ok.0).expect("fits"), ok.1, "{name}");
            let error = f.call(&mut store, bad).expect_err("must trap");
            assert_guard_trap(&error, name);
        }
    }

    #[test]
    fn guards_of_both_widths_in_one_function_each_read_their_own_scratch() {
        // A 64-bit conversion guard, a 32-bit conversion guard and a 32-bit
        // operator guard in one body: the scan must reserve both pools.
        let wasm = wasm_codegen(
            "pub fn f(a: i64, b: i32) -> u8 { let x: i32 = a as i32; return (x + b) as u8; }",
        );
        validate_as_wasm_1_0(&wasm, "mixed widths");
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm).expect("module");
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).expect("instantiate");
        let f: TypedFunc<(i64, i32), i32> = instance.get_typed_func(&mut store, "f").expect("f");
        assert_eq!(f.call(&mut store, (200, 55)).expect("fits"), 255);
        assert_eq!(f.call(&mut store, (-5, 5)).expect("fits"), 0);
        for args in [(1i64 << 31, 0), (200, 56), (i64::from(i32::MAX), 1), (0, -1)] {
            let error = f.call(&mut store, args).expect_err("must trap");
            assert_guard_trap(&error, &format!("f{args:?}"));
        }
    }
}

/// Every ordered pair of the eight executable integer types, checked against
/// Rust's own integers.
#[cfg(test)]
mod cast_matrix {
    use super::cast_tests::{
        checked_indices, export_index, guard_trap_shapes, validate_as_wasm_1_0,
    };
    use crate::utils::wasm_codegen;
    use inference_type_checker::type_info::{CastKind, NumberType};
    use wasmtime::{Engine, Instance, Module, Store, Trap, Val};

    /// One integer type, described by Rust's own type of the same name.
    #[derive(Clone, Copy)]
    struct Int {
        name: &'static str,
        bits: u32,
        min: i128,
        max: i128,
        /// Rust's `as` into this type, applied to an `i128` holding the value.
        /// For a value of any of the eight types, truncating from `i128` keeps
        /// the same low bits `as` from that type would.
        convert: fn(i128) -> i128,
    }

    impl Int {
        fn holds(self, v: i128) -> bool {
            (self.min..=self.max).contains(&v)
        }

        /// `v`, a value of this type, as the wasm value the host passes.
        fn to_val(self, v: i128) -> Val {
            if self.bits == 64 {
                Val::I64(v as i64)
            } else {
                Val::I32(v as i32)
            }
        }

        /// `v`, a value of this type, as the wasm value it must come back as:
        /// the machine word holding it, unsigned values as their bit pattern.
        fn expected_raw(self, v: i128) -> i128 {
            if self.bits == 64 {
                i128::from(v as i64)
            } else {
                i128::from(v as i32)
            }
        }
    }

    /// The [`Int`] for the Rust integer type `$t`, every field read off it.
    macro_rules! int {
        ($t:ident) => {
            Int {
                name: stringify!($t),
                bits: <$t>::BITS,
                min: <$t>::MIN as i128,
                max: <$t>::MAX as i128,
                convert: |v| (v as $t) as i128,
            }
        };
    }

    const TYPES: [Int; 8] = [
        int!(i8),
        int!(i16),
        int!(i32),
        int!(i64),
        int!(u8),
        int!(u16),
        int!(u32),
        int!(u64),
    ];

    /// The boundary values of a pair: both types' bounds and their
    /// neighbours, the small values, and each power of two a bound of some
    /// type sits next to, with its neighbours and negation — restricted to the
    /// values of `from`.
    fn boundary_values(from: Int, to: Int) -> Vec<i128> {
        let mut values = vec![0, 1, -1, 2, -2];
        for bound in [from.min, from.max, to.min, to.max] {
            values.extend([bound - 1, bound, bound + 1]);
        }
        for k in [7, 8, 15, 16, 31, 32, 63] {
            let p = 1i128 << k;
            values.extend([p - 1, p, p + 1, -p - 1, -p, -p + 1]);
        }
        values.retain(|v| from.holds(*v));
        values.sort_unstable();
        values.dedup();
        values
    }

    /// A deterministic stream of values of `from`: xorshift64 bits, read at
    /// `from` by Rust's `as`.
    fn stream_values(from: Int, seed: u64, count: usize) -> Vec<i128> {
        let mut state = seed;
        (0..count)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (from.convert)(i128::from(state))
            })
            .collect()
    }

    fn read(val: &Val) -> i128 {
        match val {
            Val::I32(v) => i128::from(*v),
            Val::I64(v) => i128::from(*v),
            other => panic!("an integer result, found {other:?}"),
        }
    }

    /// Calls `name` with one argument and returns its result or the trap.
    fn call(
        store: &mut Store<()>,
        instance: &Instance,
        name: &str,
        to: Int,
        arg: Val,
    ) -> Result<i128, Trap> {
        let f = instance
            .get_func(&mut *store, name)
            .unwrap_or_else(|| panic!("the module exports `{name}`"));
        let mut out = [if to.bits == 64 { Val::I64(0) } else { Val::I32(0) }];
        match f.call(&mut *store, &[arg], &mut out) {
            Ok(()) => Ok(read(&out[0])),
            Err(error) => Err(*error
                .downcast_ref::<Trap>()
                .unwrap_or_else(|| panic!("`{name}` failed without a wasm trap: {error}"))),
        }
    }

    #[test]
    fn every_ordered_pair_converts_traps_and_wraps_like_rust() {
        let engine = Engine::default();
        let mut narrowing = 0usize;
        let mut lossless = 0usize;
        let mut vectors = 0usize;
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
                let (f, t) = (from.name, to.name);
                let mut source = format!("pub fn c(x: {f}) -> {t} {{ return x as {t}; }}\n");
                if lossy {
                    narrowing += 1;
                    source += &format!("pub fn w(x: {f}) -> {t} {{ return wrapping(x as {t}); }}\n");
                } else {
                    lossless += 1;
                }
                let wasm = wasm_codegen(&source);
                inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("{f} -> {t}: {e}"));
                validate_as_wasm_1_0(&wasm, &format!("{f} -> {t}"));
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

                let module = Module::new(&engine, &wasm).unwrap_or_else(|e| panic!("{f} -> {t}: {e}"));
                let mut store = Store::new(&engine, ());
                let instance = Instance::new(&mut store, &module, &[])
                    .unwrap_or_else(|e| panic!("{f} -> {t}: {e}"));
                let seed = 0x9E37_79B9_7F4A_7C15u64 ^ ((i as u64) << 8 | j as u64);
                let mut values = boundary_values(from, to);
                values.extend(stream_values(from, seed, 64));
                for v in values {
                    assert!(from.holds(v), "{f} -> {t}: test value {v} is not a `{f}`");
                    let arg = from.to_val(v);
                    let got = call(&mut store, &instance, "c", to, arg);
                    if to.holds(v) {
                        assert_eq!(
                            got,
                            Ok(to.expected_raw(v)),
                            "{f} -> {t}: `{v} as {t}` fits and must return it"
                        );
                    } else {
                        assert_eq!(
                            got,
                            Err(Trap::UnreachableCodeReached),
                            "{f} -> {t}: `{v} as {t}` does not fit and must trap in the guard"
                        );
                    }
                    if lossy {
                        let rust = (to.convert)(v);
                        assert_eq!(
                            call(&mut store, &instance, "w", to, arg),
                            Ok(to.expected_raw(rust)),
                            "{f} -> {t}: `wrapping({v} as {t})` must be Rust's {rust}"
                        );
                    }
                    vectors += 1;
                }
            }
        }
        assert_eq!(narrowing, 38, "the number of pairs that can lose a value");
        assert_eq!(lossless, 18, "the number of pairs that cannot");
        assert!(vectors > 56 * 64, "only {vectors} vectors ran");
    }

    #[test]
    fn a_lossless_conversion_inside_wrapping_is_refused_by_analysis_not_compiled_differently() {
        // `wrapping(...)` around a conversion that cannot lose a value governs
        // nothing, which A053 reports; the module the conversion compiles to
        // without the annotation is the one a caller gets.
        let attempt = crate::utils::codegen_attempt(
            "pub fn f(x: u32) -> u64 { return wrapping(x as u64); }",
            crate::utils::AnalysisMode::Run,
        );
        match attempt {
            crate::utils::CodegenAttempt::Ok(_) => panic!("A053 must reject the annotation"),
            crate::utils::CodegenAttempt::Rejected(message) => {
                assert!(message.contains("A053"), "{message}");
            }
            crate::utils::CodegenAttempt::Panicked(payload) => panic!("panicked: {payload}"),
        }
        assert_eq!(
            crate::utils::wasm_codegen_no_analysis(
                "pub fn f(x: u32) -> u64 { return wrapping(x as u64); }"
            ),
            wasm_codegen("pub fn f(x: u32) -> u64 { return x as u64; }")
        );
    }
}

/// Regenerates the cast golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::cast::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    fn test_dir() -> std::path::PathBuf {
        get_test_data_path().join("codegen").join("wasm").join("cast")
    }

    #[test]
    #[ignore]
    fn regenerate_cast_wasm() {
        let dir = test_dir();
        let source_code =
            std::fs::read_to_string(dir.join("cast.inf")).expect("failed to read cast.inf");
        let actual = wasm_codegen(&source_code);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("cast.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!(
            "Regenerated: {} ({} bytes)",
            wasm_path.display(),
            actual.len()
        );
        regenerate_wat(&actual, &dir, "cast");
    }
}
