// `u128` as a two-word scalar inside a function (#559).
//
// Four tiers over one fixture — the fork's validator and an upstream one at
// WebAssembly 1.0, the committed bytes, the committed WAT, and execution under
// wasmtime — at the default instruction level and at the opt-in `bulk-memory`
// one, whose region copies and frame fill the fixture's compounds reach.
//
// Every export reports through a `bool`, a low word or a narrower value, since
// no function returns a `u128` yet, and receives the value it expects as a
// further `u128` argument. Each execution test varies both words of every
// 128-bit argument and flips one bit in each word of the expectation, so a
// word dropped, swapped or read from the wrong local cannot pass.
//
// The comparison and bitwise matrices against Rust's `u128`, the cast lattice,
// the value-arity site table and the refusals live in `wide_integer.rs`.

#[cfg(test)]
mod u128_plumbing_tests {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, I64, W},
        Runner, assert_bulk_memory_build, assert_golden_in_corpus, assert_golden_tiers,
        assert_proof_build_identical, bulk_memory_build, fixture_source, low,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    const TEST_NAME: &str = "u128_plumbing";

    const MAX: u128 = u128::MAX;
    const MIXED: u128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;
    const TWO_64_PLUS_5: u128 = (1 << 64) + 5;

    /// Values whose two words are varied independently: zero and all-ones in
    /// either word, each word's own top bit, and the boundaries around 2^32,
    /// 2^64 and 2^127.
    const VALUES: &[u128] = &[
        0,
        1,
        (1 << 32) - 1,
        1 << 32,
        (1 << 63) - 1,
        1 << 63,
        (1 << 64) - 1,
        1 << 64,
        (1 << 64) + 1,
        MIXED,
        (1 << 127) - 1,
        1 << 127,
        (1 << 127) + 1,
        MAX - 1,
        MAX,
        0xFFFF_FFFF_FFFF_FFFF_0000_0000_0000_0000,
        0x0000_0000_0000_0001_8000_0000_0000_0000,
    ];

    /// `v` with one bit flipped in its low word, then one in its high word,
    /// then the top bit: three values that differ from `v` in exactly one place.
    fn neighbours(v: u128) -> [u128; 3] {
        [v ^ 1, v ^ (1 << 64), v ^ (1 << 127)]
    }

    /// The exported functions that carry a guard: a checked conversion from or
    /// to `u128`, or a checked operator on a narrower type.
    const GUARDED: &[&str] = &[
        "to_u64",
        "to_i8",
        "from_i32",
        "from_i128",
        "param_first",
        "param_middle",
        "param_last",
        "param_unnamed",
        "reassign_in_loop",
    ];

    /// The exported functions that carry no guard.
    const UNGUARDED: &[&str] = &[
        "local_round_trip",
        "local_low_word",
        "literal_low_word",
        "discarded",
        "max_constant",
        "mixed_constant",
        "call_free",
        "field_write",
        "nested_struct",
        "array_repeat",
        "eq",
        "lt",
        "ge",
        "and_is",
        "not_is",
        "and_low",
        "from_u64",
        "to_i128_wrapping",
    ];

    fn source() -> String {
        fixture_source(module_path!(), TEST_NAME)
    }

    /// Runs `check` against the fixture built at both instruction levels.
    fn at_both_levels(check: impl Fn(&mut Runner)) {
        let text = source();
        check(&mut Runner::new(&wasm_codegen(&text)));
        check(&mut Runner::new(&bulk_memory_build(&text)));
    }

    #[test]
    fn u128_plumbing_test() {
        assert_golden_tiers(module_path!(), TEST_NAME);
    }

    #[test]
    fn the_checked_golden_validates_as_wasm_1_0() {
        assert_golden_in_corpus(module_path!(), TEST_NAME);
    }

    #[test]
    fn proof_and_compile_builds_are_byte_identical() {
        assert_proof_build_identical(module_path!(), TEST_NAME);
    }

    #[test]
    fn the_bulk_memory_build_is_pinned_and_valid() {
        assert_bulk_memory_build(module_path!(), TEST_NAME);
    }

    #[test]
    fn the_checked_section_lists_exactly_the_guarded_functions() {
        let wasm = wasm_codegen(&source());
        let listed: FxHashSet<u32> = checked_indices(&wasm)
            .expect("a module with a conversion guard carries `inference.checked`")
            .into_iter()
            .collect();
        let index = |name: &str| export_index(&wasm, name);
        for name in GUARDED {
            assert!(listed.contains(&index(name)), "`{name}` carries a guard but is not listed");
        }
        for name in UNGUARDED {
            assert!(!listed.contains(&index(name)), "`{name}` carries no guard but is listed");
        }
    }

    #[test]
    fn locals_hold_both_words() {
        at_both_levels(|run| {
            for &v in VALUES {
                assert!(run.truth("local_round_trip", &[W(v), W(v)]), "{v:#x}");
                for n in neighbours(v) {
                    assert!(!run.truth("local_round_trip", &[W(v), W(n)]), "{v:#x} vs {n:#x}");
                }
                assert_eq!(run.value("local_low_word", &[W(v)]), low(v), "{v:#x}");
            }
            assert_eq!(run.value("literal_low_word", &[]), 5);
            assert!(run.truth("literal_equals", &[W(TWO_64_PLUS_5)]));
            for other in [5, 1 << 64, (2 << 64) + 5, TWO_64_PLUS_5 | 1 << 127] {
                assert!(!run.truth("literal_equals", &[W(other)]), "{other:#x}");
            }
        });
    }

    #[test]
    fn reassignment_replaces_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                for &y in VALUES {
                    assert!(run.truth("reassign", &[W(x), W(y), W(y)]), "{x:#x} := {y:#x}");
                    assert_eq!(run.truth("reassign", &[W(x), W(y), W(x)]), x == y, "{x:#x} := {y:#x}");
                }
            }
        });
    }

    #[test]
    fn reassignment_in_a_loop_keeps_both_words() {
        at_both_levels(|run| {
            for &x in &[MIXED, 1 << 64, (1 << 64) - 1, MAX] {
                for n in [0, 1, 2, 3, 7] {
                    let mut acc = 0u128;
                    for _ in 0..n {
                        acc = !(acc ^ x);
                    }
                    assert!(run.truth("reassign_in_loop", &[W(x), I32(n), W(acc)]), "{x:#x} x{n}");
                    for wrong in neighbours(acc) {
                        assert!(!run.truth("reassign_in_loop", &[W(x), I32(n), W(wrong)]), "{x:#x} x{n}");
                    }
                }
            }
        });
    }

    #[test]
    fn a_discarded_128_bit_expression_statement_leaves_nothing_behind() {
        at_both_levels(|run| {
            for &v in VALUES {
                assert!(run.truth("discarded", &[W(v), W(v)]), "{v:#x}");
                assert!(!run.truth("discarded", &[W(v), W(v ^ (1 << 64))]), "{v:#x}");
            }
        });
    }

    #[test]
    fn module_constants_are_read_as_both_words() {
        at_both_levels(|run| {
            assert!(run.truth("max_constant", &[W(MAX)]));
            for n in neighbours(MAX) {
                assert!(!run.truth("max_constant", &[W(n)]), "{n:#x}");
            }
            assert_eq!(run.value("mixed_constant_low", &[]), low(MIXED));
            assert!(run.truth("mixed_constant", &[W(MIXED)]));
            for n in neighbours(MIXED) {
                assert!(!run.truth("mixed_constant", &[W(n)]), "{n:#x}");
            }
            assert!(run.truth("table_element", &[I32(0), W(TWO_64_PLUS_5)]));
            assert!(run.truth("table_element", &[I32(1), W(MAX)]));
            assert!(!run.truth("table_element", &[I32(0), W(5)]));
            assert!(!run.truth("table_element", &[I32(1), W(MAX ^ 1)]));
            assert!(!run.truth("table_element", &[I32(2), W(0)]));
        });
    }

    #[test]
    fn a_128_bit_parameter_is_two_words_and_its_neighbours_keep_their_slots() {
        at_both_levels(|run| {
            for &x in VALUES {
                for (a, b) in [(3i32, 1000i64), (-7, 1 << 40), (i32::MAX, i64::from(i32::MAX) + 9)] {
                    let want = i128::from(b) - i128::from(a);
                    assert_eq!(run.value("param_first", &[W(x), I32(a), I64(b), W(x)]), want, "{x:#x}");
                    assert_eq!(run.value("param_middle", &[I32(a), W(x), I64(b), W(x)]), want, "{x:#x}");
                    assert_eq!(run.value("param_last", &[I32(a), I64(b), W(x), W(x)]), want, "{x:#x}");
                    assert_eq!(run.value("param_unnamed", &[I32(a), W(x), I64(b)]), want, "{x:#x}");
                    for n in neighbours(x) {
                        assert_eq!(run.value("param_first", &[W(x), I32(a), I64(b), W(n)]), 0);
                        assert_eq!(run.value("param_middle", &[I32(a), W(x), I64(b), W(n)]), 0);
                        assert_eq!(run.value("param_last", &[I32(a), I64(b), W(n), W(x)]), 0);
                    }
                }
            }
        });
    }

    #[test]
    fn calls_pass_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                assert!(run.truth("call_free", &[W(x), W(x)]), "{x:#x}");
                assert!(run.truth("call_method", &[W(x), W(x)]), "{x:#x}");
                assert!(run.truth("call_associated", &[W(x), W(x)]), "{x:#x}");
                for n in neighbours(x) {
                    assert!(!run.truth("call_free", &[W(x), W(n)]), "{x:#x}");
                    assert!(!run.truth("call_method", &[W(x), W(n)]), "{x:#x}");
                    assert!(!run.truth("call_associated", &[W(x), W(n)]), "{x:#x}");
                }
            }
            assert!(run.truth("call_with_literal", &[W(TWO_64_PLUS_5)]));
            assert!(!run.truth("call_with_literal", &[W(5)]));
        });
    }

    #[test]
    fn a_mut_receiver_and_a_mut_struct_parameter_are_copied_on_entry() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, 1 << 127), (1, MAX ^ 1), (1 << 127, (1 << 64) - 1)] {
                assert_eq!(run.value("call_mut_method", &[W(x), W(y), W(x | y)]), 1, "{x:#x} | {y:#x}");
                assert_eq!(run.value("call_mut_method", &[W(x), W(y), W(x)]), 0, "{x:#x} | {y:#x}");
                assert_eq!(run.value("struct_copied_on_entry", &[W(x), W(y)]), 1, "{x:#x} {y:#x}");
            }
        });
    }

    #[test]
    fn struct_fields_hold_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                assert_eq!(run.value("field_round_trip", &[W(x), W(x)]), 7, "{x:#x}");
                assert!(run.truth("struct_copy", &[W(x), W(x)]), "{x:#x}");
                assert!(run.truth("struct_by_value", &[W(x), W(x)]), "{x:#x}");
                assert_eq!(run.value("struct_returned", &[W(x), W(x)]), 5, "{x:#x}");
                for n in neighbours(x) {
                    assert_eq!(run.value("field_round_trip", &[W(x), W(n)]), 0, "{x:#x}");
                    assert!(!run.truth("struct_copy", &[W(x), W(n)]), "{x:#x}");
                    assert!(!run.truth("struct_by_value", &[W(x), W(n)]), "{x:#x}");
                    assert_eq!(run.value("struct_returned", &[W(x), W(n)]), 0, "{x:#x}");
                    assert_eq!(run.value("field_write", &[W(n), W(x), W(x)]), 7, "{x:#x}");
                    assert_eq!(run.value("field_write", &[W(n), W(x), W(n)]), 0, "{x:#x}");
                }
            }
        });
    }

    #[test]
    fn nested_compounds_hold_both_words() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, MAX), (1 << 64, (1 << 64) - 1), (0, 1 << 127)] {
                assert_eq!(run.value("nested_struct", &[W(x), W(y), W(y), W(x)]), 3, "{x:#x} {y:#x}");
                assert_eq!(run.value("nested_struct", &[W(x), W(y), W(x), W(x)]), 0, "{x:#x} {y:#x}");
                assert_eq!(run.value("nested_struct", &[W(x), W(y), W(y), W(y)]), 0, "{x:#x} {y:#x}");
                assert_eq!(run.value("array_of_structs", &[W(x), W(y), W(y)]), 2, "{x:#x} {y:#x}");
                assert_eq!(run.value("array_of_structs", &[W(x), W(y), W(x)]), 0, "{x:#x} {y:#x}");
            }
        });
    }

    #[test]
    fn array_elements_are_sixteen_bytes_apart() {
        at_both_levels(|run| {
            let (x, y) = (MIXED, MAX ^ (1 << 64));
            let elements = [x, 0, y];
            for (i, &e) in elements.iter().enumerate() {
                let i = i32::try_from(i).expect("a small index");
                assert!(run.truth("array_literal", &[W(x), W(y), I32(i), W(e)]), "[{i}]");
                for n in neighbours(e) {
                    assert!(!run.truth("array_literal", &[W(x), W(y), I32(i), W(n)]), "[{i}]");
                }
                assert!(run.truth("array_write", &[W(x), I32(i), W(x)]), "[{i}]");
                assert!(!run.truth("array_write", &[W(x), I32(i), W(x ^ (1 << 64))]), "[{i}]");
            }
            assert!(!run.truth("array_literal", &[W(x), W(y), I32(3), W(0)]));
            for i in 0..4 {
                assert!(run.truth("array_repeat", &[W(y), I32(i), W(y)]), "[{i}]");
                assert!(!run.truth("array_repeat", &[W(y), I32(i), W(y ^ 1)]), "[{i}]");
            }
            assert!(!run.truth("array_repeat", &[W(y), I32(4), W(y)]));
            assert!(run.truth("array_copy", &[W(x), W(y), W(y)]));
            assert!(!run.truth("array_copy", &[W(x), W(y), W(x)]));
            assert!(run.truth("array_returned", &[W(x), W(y), W(x)]));
            assert!(!run.truth("array_returned", &[W(x), W(y), W(y)]));
        });
    }

    #[test]
    fn arrays_cross_calls_by_value() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, MIXED ^ (1 << 64)), (1, 1 << 64), (MAX, MAX ^ 1)] {
                assert!(run.truth("array_by_value", &[W(x), W(y), I32(0)]));
                assert!(!run.truth("array_by_value", &[W(x), W(y), I32(1)]), "{x:#x} {y:#x}");
                assert!(run.truth("array_by_value", &[W(x), W(y), I32(2)]));
                assert!(!run.truth("array_by_value", &[W(x), W(y), I32(3)]));
                assert!(run.truth("array_copied_on_entry", &[W(x), W(y), W(x)]), "{x:#x} {y:#x}");
                assert!(!run.truth("array_copied_on_entry", &[W(x), W(y), W(y)]), "{x:#x} {y:#x}");
            }
        });
    }

    #[test]
    fn conversions_trap_exactly_outside_the_target() {
        at_both_levels(|run| {
            for &v in VALUES {
                if v <= u128::from(u64::MAX) {
                    assert_eq!(run.value("to_u64", &[W(v)]), low(v), "{v:#x}");
                } else {
                    run.traps("to_u64", &[W(v)]);
                }
                if v <= 127 {
                    assert_eq!(run.value("to_i8", &[W(v)]), v as i128, "{v:#x}");
                } else {
                    run.traps("to_i8", &[W(v)]);
                }
                let signed = v as i128;
                if signed >= 0 {
                    assert!(run.truth("from_i128", &[W(v), W(v)]), "{v:#x}");
                    assert!(!run.truth("from_i128", &[W(v), W(v ^ (1 << 64))]), "{v:#x}");
                } else {
                    run.traps("from_i128", &[W(v), W(v)]);
                }
                assert!(run.truth("to_i128_wrapping", &[W(v), W(v)]), "{v:#x}");
            }
            run.traps("to_i8", &[W(5 | 1 << 64)]);
            run.traps("to_u64", &[W(5 | 1 << 127)]);
        });
    }

    #[test]
    fn narrower_sources_widen_by_their_own_signedness() {
        at_both_levels(|run| {
            for x in [0i32, 1, i32::MAX] {
                assert!(run.truth("from_i32", &[I32(x), W(x as u128)]), "{x}");
                assert!(!run.truth("from_i32", &[I32(x), W(x as u128 | 1 << 64)]), "{x}");
            }
            for x in [-1i32, i32::MIN] {
                run.traps("from_i32", &[I32(x), W(0)]);
            }
            for x in [0u64, 1, 1 << 63, u64::MAX] {
                assert!(run.truth("from_u64", &[I64(x as i64), W(u128::from(x))]), "{x}");
                assert!(!run.truth("from_u64", &[I64(x as i64), W(u128::from(x) | 1 << 64)]), "{x}");
                assert!(!run.truth("from_u64", &[I64(x as i64), W(MAX)]), "{x}");
            }
        });
    }
}

/// Regenerates the `u128_plumbing` golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::u128_plumbing::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    #[test]
    #[ignore]
    fn regenerate_u128_plumbing_wasm() {
        let dir = get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("u128_plumbing");
        let source = std::fs::read_to_string(dir.join("u128_plumbing.inf"))
            .expect("failed to read u128_plumbing.inf");
        let actual = wasm_codegen(&source);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("u128_plumbing.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!("Regenerated: {} ({} bytes)", wasm_path.display(), actual.len());
        regenerate_wat(&actual, &dir, "u128_plumbing");
    }
}
