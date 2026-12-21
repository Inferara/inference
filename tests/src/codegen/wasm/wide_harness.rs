//! Shared harness for the 128-bit integer test families (#559).
//!
//! A `u128` or `i128` crosses an exported signature as two `i64` parameters,
//! low word first, and a 128-bit result through a leading result pointer the
//! callee stores both words through, low word first. The harness passes a
//! 128-bit argument as that pair, reads a narrower result as the machine word
//! the export declares, and reads a 128-bit one out of exported memory, so a
//! test speaks in Rust's own `u128`/`i128` and the two-word ABI is stated
//! once, here.
//!
//! It also holds the golden checks the `u128_plumbing` and `i128_plumbing`
//! families share: the four tiers over one fixture, at both instruction levels.

#[cfg(test)]
pub(crate) mod wide_harness_support {
    use crate::utils::{
        AnalysisMode, assert_wasms_modules_equivalence, assert_wat_equivalence,
        codegen_impl_with_features, codegen_with_full_config, get_test_file_path,
        get_test_wasm_path, get_test_wat_path, wasm_codegen, wasm_codegen_with_features,
    };
    use inference_wasm_codegen::{CompilationMode, EmitFeatures, OptLevel, Target};
    use wasmtime::{Engine, Instance, Module, Store, Trap, Val, ValType};

    /// One argument of an exported call.
    #[derive(Clone, Copy, Debug)]
    pub(crate) enum Arg {
        /// A 128-bit value, by its bits: passed as two `i64` words, low first.
        W(u128),
        /// A signed 128-bit value, passed as its two's-complement words.
        S(i128),
        /// Any type lowered to one `i32`.
        I32(i32),
        /// Any type lowered to one `i64`.
        I64(i64),
    }

    /// The low word of `v`, as the `i64` bit pattern a `u64` result comes back as.
    pub(crate) fn low(v: u128) -> i128 {
        i128::from(v as u64 as i64)
    }

    /// The two `i64` words of the 128-bit pattern `v`, low first.
    pub(crate) fn halves(v: u128) -> [i64; 2] {
        [v as u64 as i64, (v >> 64) as u64 as i64]
    }

    /// The Wasm values the arguments are passed as, in order.
    pub(crate) fn lower_args(args: &[Arg]) -> Vec<Val> {
        let mut vals = Vec::new();
        for arg in args {
            match *arg {
                Arg::W(v) => vals.extend(halves(v).map(Val::I64)),
                Arg::S(v) => vals.extend(halves(v as u128).map(Val::I64)),
                Arg::I32(v) => vals.push(Val::I32(v)),
                Arg::I64(v) => vals.push(Val::I64(v)),
            }
        }
        vals
    }

    /// An instantiated module whose exports take 128-bit arguments as pairs.
    pub(crate) struct Runner {
        store: Store<()>,
        instance: Instance,
    }

    impl Runner {
        pub(crate) fn new(wasm: &[u8]) -> Self {
            let engine = Engine::default();
            let module = Module::new(&engine, wasm).unwrap_or_else(|e| panic!("module build: {e}"));
            let mut store = Store::new(&engine, ());
            let instance =
                Instance::new(&mut store, &module, &[]).unwrap_or_else(|e| panic!("instantiate: {e}"));
            Self { store, instance }
        }

        /// Calls `name`; its one integer result widened to `i128`, or the trap.
        ///
        /// A call whose arguments do not match the export's parameter list, or
        /// that fails for any reason other than a Wasm trap, panics: the two-word
        /// parameter count is part of what every call checks.
        pub(crate) fn call(&mut self, name: &str, args: &[Arg]) -> Result<i128, Trap> {
            let f = self
                .instance
                .get_func(&mut self.store, name)
                .unwrap_or_else(|| panic!("the module exports no function `{name}`"));
            let ty = f.ty(&self.store);
            let params = lower_args(args);
            assert_eq!(ty.params().len(), params.len(), "`{name}` parameter count for {args:?}");
            let mut out: Vec<Val> = ty
                .results()
                .map(|t| match t {
                    ValType::I64 => Val::I64(0),
                    _ => Val::I32(0),
                })
                .collect();
            assert_eq!(out.len(), 1, "`{name}` returns one value");
            let before = self.saved_stack_pointer();
            match f.call(&mut self.store, &params, &mut out) {
                Ok(()) => {
                    assert_eq!(
                        self.saved_stack_pointer(),
                        before,
                        "`{name}{args:?}` restores `__stack_pointer`"
                    );
                    Ok(match out[0] {
                        Val::I32(v) => i128::from(v),
                        Val::I64(v) => i128::from(v),
                        ref other => panic!("`{name}`: an integer result, found {other:?}"),
                    })
                }
                Err(error) => {
                    self.restore_stack_pointer(before);
                    Err(*error.downcast_ref::<Trap>().unwrap_or_else(|| {
                        panic!("`{name}{args:?}` failed without a wasm trap: {error}")
                    }))
                }
            }
        }

        /// The `__stack_pointer` value before a call, when the module has one.
        fn saved_stack_pointer(&mut self) -> Option<i32> {
            let global = self
                .instance
                .get_global(&mut self.store, "__stack_pointer")?;
            global.get(&mut self.store).i32()
        }

        /// Puts `__stack_pointer` back after a trap.
        ///
        /// A trap abandons the frames it unwinds without running their
        /// epilogues, so the shadow stack keeps whatever they reserved. A host
        /// that goes on calling the instance resets it, as this does; without
        /// that, a matrix with many trapping vectors walks the stack down into
        /// the result region and the data below it, and a later call fails with
        /// an out-of-bounds access that is the harness's, not the program's.
        fn restore_stack_pointer(&mut self, before: Option<i32>) {
            if let Some(value) = before {
                self.instance
                    .get_global(&mut self.store, "__stack_pointer")
                    .expect("the module exported `__stack_pointer` before the call")
                    .set(&mut self.store, Val::I32(value))
                    .expect("`__stack_pointer` is a mutable `i32` global");
            }
        }

        /// Calls `name` and returns its result, which it must produce.
        pub(crate) fn value(&mut self, name: &str, args: &[Arg]) -> i128 {
            self.call(name, args)
                .unwrap_or_else(|trap| panic!("`{name}{args:?}` must not trap: {trap:?}"))
        }

        /// Calls a `bool` export and returns its truth value, which must be a
        /// canonical 0 or 1.
        pub(crate) fn truth(&mut self, name: &str, args: &[Arg]) -> bool {
            match self.value(name, args) {
                0 => false,
                1 => true,
                other => panic!("`{name}{args:?}` returned the non-canonical bool {other}"),
            }
        }

        /// Asserts that calling `name` traps through a guard's `unreachable`.
        pub(crate) fn traps(&mut self, name: &str, args: &[Arg]) {
            assert_eq!(
                self.call(name, args),
                Err(Trap::UnreachableCodeReached),
                "`{name}{args:?}` must trap through the guard's `unreachable`"
            );
        }

        /// The current value of the exported `__stack_pointer` global.
        pub(crate) fn stack_pointer(&mut self) -> i32 {
            self.instance
                .get_global(&mut self.store, "__stack_pointer")
                .expect("the module exports `__stack_pointer`")
                .get(&mut self.store)
                .i32()
                .expect("`__stack_pointer` is an `i32` global")
        }

        /// Calls `name`, which returns a 128-bit value through a result
        /// pointer, the way a host does: the export declares no result and a
        /// leading `i32` parameter ahead of the declared ones, and the host
        /// passes [`RESULT_ADDR`], an address in exported memory below the
        /// shadow stack, and reads 16 little-endian bytes back from it.
        ///
        /// Every call also checks what the convention promises around those
        /// 16 bytes: the [`GUARD_BYTES`] on either side keep the pattern the
        /// host wrote, and `__stack_pointer` is back where it was.
        pub(crate) fn wide_call(&mut self, name: &str, args: &[Arg]) -> Result<u128, Trap> {
            let f = self
                .instance
                .get_func(&mut self.store, name)
                .unwrap_or_else(|| panic!("the module exports no function `{name}`"));
            let ty = f.ty(&self.store);
            let mut params = vec![Val::I32(i32::try_from(RESULT_ADDR).expect("a low address"))];
            params.extend(lower_args(args));
            assert_eq!(ty.params().len(), params.len(), "`{name}` parameter count for {args:?}");
            assert!(
                matches!(ty.params().next(), Some(ValType::I32)),
                "`{name}` takes the result pointer as its leading `i32`"
            );
            assert_eq!(ty.results().len(), 0, "`{name}` returns through its pointer alone");
            let memory = self
                .instance
                .get_memory(&mut self.store, "memory")
                .expect("the module exports `memory`");
            let start = RESULT_ADDR - GUARD_BYTES;
            let region = GUARD_BYTES + 16 + GUARD_BYTES;
            let pattern: Vec<u8> = (0..region).map(|i| (i * 7 + 3) as u8 | 0x80).collect();
            memory
                .write(&mut self.store, start, &pattern)
                .expect("the result region is in bounds");
            let before = self.stack_pointer();
            if let Err(error) = f.call(&mut self.store, &params, &mut []) {
                self.restore_stack_pointer(Some(before));
                return Err(*error.downcast_ref::<Trap>().unwrap_or_else(|| {
                    panic!("`{name}{args:?}` failed without a wasm trap: {error}")
                }));
            }
            assert_eq!(self.stack_pointer(), before, "`{name}{args:?}` restores `__stack_pointer`");
            let mut bytes = vec![0u8; region];
            memory
                .read(&self.store, start, &mut bytes)
                .expect("the result region is in bounds");
            assert_eq!(
                bytes[..GUARD_BYTES],
                pattern[..GUARD_BYTES],
                "`{name}{args:?}` wrote below its result pointer"
            );
            assert_eq!(
                bytes[GUARD_BYTES + 16..],
                pattern[GUARD_BYTES + 16..],
                "`{name}{args:?}` wrote past the 16 bytes of its result"
            );
            let word: [u8; 16] = bytes[GUARD_BYTES..GUARD_BYTES + 16]
                .try_into()
                .expect("sixteen bytes");
            Ok(u128::from_le_bytes(word))
        }

        /// Calls a 128-bit-returning `name`, which must not trap, and returns
        /// its value's bits.
        pub(crate) fn wide(&mut self, name: &str, args: &[Arg]) -> u128 {
            self.wide_call(name, args)
                .unwrap_or_else(|trap| panic!("`{name}{args:?}` must not trap: {trap:?}"))
        }

        /// Asserts that the 128-bit-returning `name` returns the bits of
        /// `want`, or, when `want` is `None`, that it traps through a guard's
        /// `unreachable` — a trap of any other kind fails.
        pub(crate) fn expect_wide(&mut self, name: &str, args: &[Arg], want: Option<u128>) {
            let got = self.wide_call(name, args);
            match want {
                Some(want) => assert_eq!(got, Ok(want), "`{name}{args:?}` must return {want:#x}"),
                None => assert_eq!(
                    got,
                    Err(Trap::UnreachableCodeReached),
                    "`{name}{args:?}` must trap through the guard's `unreachable`"
                ),
            }
        }

        /// Asserts that `name`, which returns one machine word, returns `want`
        /// widened to `i128`, or, when `want` is `None`, that it traps through
        /// a guard's `unreachable`.
        pub(crate) fn expect_value(&mut self, name: &str, args: &[Arg], want: Option<i128>) {
            match want {
                Some(want) => assert_eq!(self.call(name, args), Ok(want), "`{name}{args:?}`"),
                None => self.traps(name, args),
            }
        }
    }

    /// The high word of the 128-bit pattern `v`, as the `i64` bit pattern a
    /// `u64` projection of it comes back as.
    pub(crate) fn high_word(v: u128) -> i128 {
        low(v >> 64)
    }

    /// The distance a 128-bit shift by the count `c` moves its operand: the
    /// count's low word modulo 128, its high word ignored.
    pub(crate) fn shift_distance(c: u128) -> u32 {
        (c as u64 & 127) as u32
    }

    /// The address a host passes as a 128-bit result pointer: 8-aligned, low
    /// in the one page of memory, far below the shadow stack at its top.
    pub(crate) const RESULT_ADDR: usize = 1024;

    /// The bytes on each side of the result that a call must leave alone.
    pub(crate) const GUARD_BYTES: usize = 16;

    /// A fixture's source, read through the module-path convention.
    pub(crate) fn fixture_source(module_path: &str, name: &str) -> String {
        let path = get_test_file_path(module_path, name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    }

    /// The fixture compiled at the opt-in `bulk-memory` level, analysis run.
    pub(crate) fn bulk_memory_build(source: &str) -> Vec<u8> {
        wasm_codegen_with_features(source, EmitFeatures { bulk_memory: true })
    }

    /// Validates `wasm` with an unmodified upstream validator at the
    /// WebAssembly 1.0 level, or at that level plus bulk memory.
    pub(crate) fn validate_upstream(wasm: &[u8], bulk_memory: bool, label: &str) {
        use wasmparser::{Validator, WasmFeatures};

        let features = if bulk_memory {
            WasmFeatures::WASM1 | WasmFeatures::BULK_MEMORY
        } else {
            WasmFeatures::WASM1
        };
        Validator::new_with_features(features)
            .validate_all(wasm)
            .unwrap_or_else(|e| panic!("{label} does not validate at {features:?}: {e}"));
    }

    /// Whether any function body of `wasm` holds a `memory.fill` or `memory.copy`.
    pub(crate) fn has_bulk_memory_operator(wasm: &[u8]) -> bool {
        use inf_wasmparser::{Operator, Parser, Payload};

        Parser::new(0).parse_all(wasm).any(|payload| {
            let Ok(Payload::CodeSectionEntry(body)) = payload else {
                return false;
            };
            body.get_operators_reader()
                .expect("a body's operators")
                .into_iter()
                .any(|op| matches!(op, Ok(Operator::MemoryFill { .. } | Operator::MemoryCopy { .. })))
        })
    }

    /// The four tiers over one golden fixture: the fork's validator and an
    /// upstream one at Wasm 1.0, the committed bytes, and the committed WAT,
    /// which must exist so the WAT tier is never skipped.
    pub(crate) fn assert_golden_tiers(module_path: &str, name: &str) {
        let actual = wasm_codegen(&fixture_source(module_path, name));
        inf_wasmparser::validate(&actual).unwrap_or_else(|e| panic!("{name} is invalid: {e}"));
        validate_upstream(&actual, false, name);
        assert!(!has_bulk_memory_operator(&actual), "{name}: the default level emits no bulk memory");
        let expected_path = get_test_wasm_path(module_path, name);
        let expected = std::fs::read(&expected_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", expected_path.display()));
        assert_wasms_modules_equivalence(&expected, &actual);
        assert!(
            get_test_wat_path(module_path, name).exists(),
            "{name}: the WAT golden must exist, or the WAT tier is skipped"
        );
        assert_wat_equivalence(&actual, module_path, name);
    }

    /// The committed golden validates at Wasm 1.0 and is reached by the corpus
    /// sweeps.
    pub(crate) fn assert_golden_in_corpus(module_path: &str, name: &str) {
        let path = get_test_wasm_path(module_path, name);
        let golden =
            std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        validate_upstream(&golden, false, &path.display().to_string());
        assert!(
            crate::corpus::golden_wasm_artifacts().contains(&path),
            "the corpus sweep must reach {}",
            path.display()
        );
    }

    /// A proof build of the fixture is byte-identical to a compile build: it
    /// holds no specification for the proof mode to translate.
    pub(crate) fn assert_proof_build_identical(module_path: &str, name: &str) {
        let text = fixture_source(module_path, name);
        let compile = codegen_with_full_config(&text, Target::Wasm32, CompilationMode::Compile, OptLevel::O3)
            .expect("compile-mode codegen failed");
        let proof = codegen_with_full_config(&text, Target::Wasm32, CompilationMode::Proof, OptLevel::O3)
            .expect("proof-mode codegen failed");
        assert_wasms_modules_equivalence(compile.wasm(), proof.wasm());
    }

    /// The opt-in build validates at Wasm 1.0 plus bulk memory, uses the bulk
    /// instructions in place of the default level's loops, and is the module
    /// the bulk-memory golden family pins.
    pub(crate) fn assert_bulk_memory_build(module_path: &str, name: &str) {
        let text = fixture_source(module_path, name);
        let bulk = bulk_memory_build(&text);
        inf_wasmparser::validate(&bulk).unwrap_or_else(|e| panic!("{name} (bulk) is invalid: {e}"));
        validate_upstream(&bulk, true, name);
        assert!(has_bulk_memory_operator(&bulk), "{name}: the opt-in must reach a fill or a copy");
        let target = Target::default();
        let skipped = codegen_impl_with_features(
            &text,
            target,
            CompilationMode::Compile,
            target.default_opt_level(),
            AnalysisMode::Skip,
            EmitFeatures { bulk_memory: true },
        )
        .expect("bulk-memory codegen without analysis");
        assert_eq!(skipped.wasm(), bulk.as_slice(), "{name}: analysis changes no byte");
        let golden = crate::utils::get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("bulk_memory_golden")
            .join(name)
            .join(format!("{name}.wasm"));
        let expected = std::fs::read(&golden)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden.display()));
        assert_wasms_modules_equivalence(&expected, &bulk);
    }
}
