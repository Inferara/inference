// `i128` as a two-word scalar inside a function (#559).
//
// The signed twin of `u128_plumbing.rs`: the same four tiers at both
// instruction levels, over a fixture whose values are negative where the
// unsigned one's are large, so a high word that is all ones — and a low word
// whose top bit is set while the value is positive — reaches every site.
// Conversions here extend by the source's sign and check a narrowing result
// against both of a signed target's bounds.

#[cfg(test)]
mod i128_plumbing_tests {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, I64, S, W},
        Runner, assert_bulk_memory_build, assert_golden_in_corpus, assert_golden_tiers,
        assert_proof_build_identical, bulk_memory_build, fixture_source, low,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    const TEST_NAME: &str = "i128_plumbing";

    const MIXED: i128 = -0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;
    const MINUS_TWO_64_MINUS_5: i128 = -(1 << 64) - 5;

    /// Values across the sign: both bounds and their neighbours, minus one, and
    /// the values whose high word is all ones or zero while the low word's own
    /// top bit is set or clear.
    const VALUES: &[i128] = &[
        0,
        1,
        -1,
        -2,
        (1 << 32) - 1,
        -(1 << 32),
        (1 << 63) - 1,
        1 << 63,
        -(1 << 63),
        -(1 << 63) - 1,
        (1 << 64) - 1,
        1 << 64,
        -(1 << 64),
        -(1 << 64) - 1,
        MIXED,
        -MIXED,
        i128::MAX,
        i128::MAX - 1,
        i128::MIN,
        i128::MIN + 1,
    ];

    /// `v` with one bit flipped in its low word, one in its high word, and its
    /// sign flipped.
    fn neighbours(v: i128) -> [i128; 3] {
        [v ^ 1, v ^ (1 << 64), v ^ i128::MIN]
    }

    /// The exported functions that carry a guard.
    const GUARDED: &[&str] = &[
        "to_i64",
        "to_u8",
        "from_u128",
        "param_first",
        "param_middle",
        "param_last",
        "param_unnamed",
        "reassign_in_loop",
    ];

    /// The exported functions that carry no guard: every conversion here that
    /// cannot lose a value, and every wrapping one.
    const UNGUARDED: &[&str] = &[
        "local_round_trip",
        "local_low_word",
        "discarded",
        "min_constant",
        "call_free",
        "field_write",
        "nested_struct",
        "array_repeat",
        "lt",
        "ge",
        "xor_is",
        "not_low",
        "from_i32",
        "from_i64",
        "from_u64",
        "to_u128_wrapping",
        "to_i32_wrapping",
    ];

    fn source() -> String {
        fixture_source(module_path!(), TEST_NAME)
    }

    fn at_both_levels(check: impl Fn(&mut Runner)) {
        let text = source();
        check(&mut Runner::new(&wasm_codegen(&text)));
        check(&mut Runner::new(&bulk_memory_build(&text)));
    }

    #[test]
    fn i128_plumbing_test() {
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
                assert!(run.truth("local_round_trip", &[S(v), S(v)]), "{v}");
                for n in neighbours(v) {
                    assert!(!run.truth("local_round_trip", &[S(v), S(n)]), "{v} vs {n}");
                }
                assert_eq!(run.value("local_low_word", &[S(v)]), low(v as u128), "{v}");
            }
            assert_eq!(run.value("literal_low_word", &[]), -5);
            assert!(run.truth("literal_equals", &[S(MINUS_TWO_64_MINUS_5)]));
            for other in [-5, (1 << 64) + 5, (1 << 64) - 5, MINUS_TWO_64_MINUS_5 ^ i128::MIN] {
                assert!(!run.truth("literal_equals", &[S(other)]), "{other}");
            }
        });
    }

    #[test]
    fn reassignment_replaces_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                for &y in VALUES {
                    assert!(run.truth("reassign", &[S(x), S(y), S(y)]), "{x} := {y}");
                    assert_eq!(run.truth("reassign", &[S(x), S(y), S(x)]), x == y, "{x} := {y}");
                }
            }
        });
    }

    #[test]
    fn reassignment_in_a_loop_keeps_both_words() {
        at_both_levels(|run| {
            for &x in &[MIXED, -1, i128::MIN, 1 << 64] {
                for n in [0, 1, 2, 5] {
                    let mut acc = 0i128;
                    for _ in 0..n {
                        acc = !(acc ^ x);
                    }
                    assert!(run.truth("reassign_in_loop", &[S(x), I32(n), S(acc)]), "{x} x{n}");
                    for wrong in neighbours(acc) {
                        assert!(!run.truth("reassign_in_loop", &[S(x), I32(n), S(wrong)]), "{x} x{n}");
                    }
                }
            }
        });
    }

    #[test]
    fn a_discarded_128_bit_expression_statement_leaves_nothing_behind() {
        at_both_levels(|run| {
            for &v in VALUES {
                assert!(run.truth("discarded", &[S(v), S(v)]), "{v}");
                assert!(!run.truth("discarded", &[S(v), S(v ^ i128::MIN)]), "{v}");
            }
        });
    }

    #[test]
    fn module_constants_are_read_as_both_words() {
        at_both_levels(|run| {
            assert!(run.truth("min_constant", &[S(i128::MIN)]));
            for n in neighbours(i128::MIN) {
                assert!(!run.truth("min_constant", &[S(n)]), "{n}");
            }
            assert_eq!(run.value("mixed_constant_low", &[]), low(MIXED as u128));
            assert!(run.truth("mixed_constant", &[S(MIXED)]));
            for n in neighbours(MIXED) {
                assert!(!run.truth("mixed_constant", &[S(n)]), "{n}");
            }
            assert!(run.truth("table_element", &[I32(0), S(MINUS_TWO_64_MINUS_5)]));
            assert!(run.truth("table_element", &[I32(1), S(i128::MAX)]));
            assert!(!run.truth("table_element", &[I32(0), S(-5)]));
            assert!(!run.truth("table_element", &[I32(1), S(i128::MIN)]));
            assert!(!run.truth("table_element", &[I32(2), S(0)]));
        });
    }

    #[test]
    fn a_128_bit_parameter_is_two_words_and_its_neighbours_keep_their_slots() {
        at_both_levels(|run| {
            for &x in VALUES {
                for (a, b) in [(3i32, 1000i64), (-7, -(1 << 40)), (i32::MIN, 12)] {
                    let want = i128::from(b) - i128::from(a);
                    assert_eq!(run.value("param_first", &[S(x), I32(a), I64(b), S(x)]), want, "{x}");
                    assert_eq!(run.value("param_middle", &[I32(a), S(x), I64(b), S(x)]), want, "{x}");
                    assert_eq!(run.value("param_last", &[I32(a), I64(b), S(x), S(x)]), want, "{x}");
                    assert_eq!(run.value("param_unnamed", &[I32(a), S(x), I64(b)]), want, "{x}");
                    for n in neighbours(x) {
                        assert_eq!(run.value("param_first", &[S(x), I32(a), I64(b), S(n)]), 0);
                        assert_eq!(run.value("param_middle", &[I32(a), S(x), I64(b), S(n)]), 0);
                        assert_eq!(run.value("param_last", &[I32(a), I64(b), S(n), S(x)]), 0);
                    }
                }
            }
        });
    }

    #[test]
    fn calls_pass_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                assert!(run.truth("call_free", &[S(x), S(x)]), "{x}");
                assert!(run.truth("call_method", &[S(x), S(x)]), "{x}");
                assert!(run.truth("call_associated", &[S(x), S(x)]), "{x}");
                for n in neighbours(x) {
                    assert!(!run.truth("call_free", &[S(x), S(n)]), "{x}");
                    assert!(!run.truth("call_method", &[S(x), S(n)]), "{x}");
                    assert!(!run.truth("call_associated", &[S(x), S(n)]), "{x}");
                }
            }
            assert!(run.truth("call_with_literal", &[S(MINUS_TWO_64_MINUS_5)]));
            assert!(!run.truth("call_with_literal", &[S(-5)]));
        });
    }

    #[test]
    fn a_mut_receiver_and_a_mut_struct_parameter_are_copied_on_entry() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, 1 << 64), (1, i128::MIN), (-(1 << 64), (1 << 64) - 1)] {
                assert_ne!(x | y, x, "the test needs `y` to change `x`");
                assert_eq!(run.value("call_mut_method", &[S(x), S(y), S(x | y)]), 1, "{x} | {y}");
                assert_eq!(run.value("call_mut_method", &[S(x), S(y), S(x)]), 0, "{x} | {y}");
                assert_eq!(run.value("struct_copied_on_entry", &[S(x), S(y)]), 1, "{x} {y}");
            }
        });
    }

    #[test]
    fn struct_fields_hold_both_words() {
        at_both_levels(|run| {
            for &x in VALUES {
                assert_eq!(run.value("field_round_trip", &[S(x), S(x)]), 7, "{x}");
                assert!(run.truth("struct_copy", &[S(x), S(x)]), "{x}");
                assert!(run.truth("struct_by_value", &[S(x), S(x)]), "{x}");
                assert_eq!(run.value("struct_returned", &[S(x), S(x)]), 5, "{x}");
                for n in neighbours(x) {
                    assert_eq!(run.value("field_round_trip", &[S(x), S(n)]), 0, "{x}");
                    assert!(!run.truth("struct_copy", &[S(x), S(n)]), "{x}");
                    assert!(!run.truth("struct_by_value", &[S(x), S(n)]), "{x}");
                    assert_eq!(run.value("struct_returned", &[S(x), S(n)]), 0, "{x}");
                    assert_eq!(run.value("field_write", &[S(n), S(x), S(x)]), 7, "{x}");
                    assert_eq!(run.value("field_write", &[S(n), S(x), S(n)]), 0, "{x}");
                }
            }
        });
    }

    #[test]
    fn nested_compounds_hold_both_words() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, i128::MAX), (-1, 1 << 64), (i128::MIN, -(1 << 63))] {
                assert_eq!(run.value("nested_struct", &[S(x), S(y), S(y), S(x)]), 3, "{x} {y}");
                assert_eq!(run.value("nested_struct", &[S(x), S(y), S(x), S(x)]), 0, "{x} {y}");
                assert_eq!(run.value("nested_struct", &[S(x), S(y), S(y), S(y)]), 0, "{x} {y}");
                assert_eq!(run.value("array_of_structs", &[S(x), S(y), S(y)]), 2, "{x} {y}");
                assert_eq!(run.value("array_of_structs", &[S(x), S(y), S(x)]), 0, "{x} {y}");
            }
        });
    }

    #[test]
    fn array_elements_are_sixteen_bytes_apart() {
        at_both_levels(|run| {
            let (x, y) = (MIXED, -(1 << 64) + 3);
            let elements = [x, 0, y];
            for (i, &e) in elements.iter().enumerate() {
                let i = i32::try_from(i).expect("a small index");
                assert!(run.truth("array_literal", &[S(x), S(y), I32(i), S(e)]), "[{i}]");
                for n in neighbours(e) {
                    assert!(!run.truth("array_literal", &[S(x), S(y), I32(i), S(n)]), "[{i}]");
                }
                assert!(run.truth("array_write", &[S(y), I32(i), S(y)]), "[{i}]");
                assert!(!run.truth("array_write", &[S(y), I32(i), S(y ^ 1)]), "[{i}]");
            }
            assert!(!run.truth("array_literal", &[S(x), S(y), I32(3), S(0)]));
            for i in 0..4 {
                assert!(run.truth("array_repeat", &[S(x), I32(i), S(x)]), "[{i}]");
                assert!(!run.truth("array_repeat", &[S(x), I32(i), S(x ^ (1 << 64))]), "[{i}]");
            }
            assert!(!run.truth("array_repeat", &[S(x), I32(4), S(x)]));
            assert!(run.truth("array_copy", &[S(x), S(y), S(y)]));
            assert!(!run.truth("array_copy", &[S(x), S(y), S(x)]));
            assert!(run.truth("array_returned", &[S(x), S(y), S(x)]));
            assert!(!run.truth("array_returned", &[S(x), S(y), S(y)]));
        });
    }

    #[test]
    fn arrays_cross_calls_by_value() {
        at_both_levels(|run| {
            for (x, y) in [(MIXED, MIXED ^ i128::MIN), (-1, -2), (i128::MIN, 0)] {
                assert!(run.truth("array_by_value", &[S(x), S(y), I32(0)]));
                assert!(!run.truth("array_by_value", &[S(x), S(y), I32(1)]), "{x} {y}");
                assert!(run.truth("array_by_value", &[S(x), S(y), I32(2)]));
                assert!(!run.truth("array_by_value", &[S(x), S(y), I32(3)]));
                assert!(run.truth("array_copied_on_entry", &[S(x), S(y), S(x)]), "{x} {y}");
                assert!(!run.truth("array_copied_on_entry", &[S(x), S(y), S(y)]), "{x} {y}");
            }
        });
    }

    #[test]
    fn narrowing_conversions_trap_exactly_outside_the_target() {
        at_both_levels(|run| {
            for &v in VALUES {
                if let Ok(t) = i64::try_from(v) {
                    assert_eq!(run.value("to_i64", &[S(v)]), i128::from(t), "{v}");
                } else {
                    run.traps("to_i64", &[S(v)]);
                }
                if let Ok(t) = u8::try_from(v) {
                    assert_eq!(run.value("to_u8", &[S(v)]), i128::from(t), "{v}");
                } else {
                    run.traps("to_u8", &[S(v)]);
                }
                assert!(run.truth("to_u128_wrapping", &[S(v), W(v as u128)]), "{v}");
                assert!(!run.truth("to_u128_wrapping", &[S(v), W(v as u128 ^ 1 << 64)]), "{v}");
                assert_eq!(run.value("to_i32_wrapping", &[S(v)]), i128::from(v as i32), "{v}");
            }
            for (v, fits) in [
                (i128::from(i64::MIN), true),
                (i128::from(i64::MIN) - 1, false),
                (i128::from(i64::MAX), true),
                (i128::from(i64::MAX) + 1, false),
                (-(1 << 64) + 5, false),
                ((1 << 64) - 1, false),
            ] {
                if fits {
                    assert_eq!(run.value("to_i64", &[S(v)]), v, "{v}");
                } else {
                    run.traps("to_i64", &[S(v)]);
                }
            }
            run.traps("to_u8", &[S((1 << 64) + 5)]);
            run.traps("to_u8", &[S(-(1 << 64) + 5)]);
            assert_eq!(run.value("to_u8", &[S(255)]), 255);
            run.traps("to_u8", &[S(256)]);
        });
    }

    #[test]
    fn widening_conversions_extend_by_the_source_signedness() {
        at_both_levels(|run| {
            for x in [0i32, 1, -1, i32::MIN, i32::MAX] {
                assert!(run.truth("from_i32", &[I32(x), S(i128::from(x))]), "{x}");
                assert!(!run.truth("from_i32", &[I32(x), S(i128::from(x) ^ (1 << 64))]), "{x}");
            }
            for x in [0i64, -1, i64::MIN, i64::MAX] {
                assert!(run.truth("from_i64", &[I64(x), S(i128::from(x))]), "{x}");
                assert!(!run.truth("from_i64", &[I64(x), S(i128::from(x) ^ i128::MIN)]), "{x}");
            }
            for x in [0u64, 1 << 63, u64::MAX] {
                assert!(run.truth("from_u64", &[I64(x as i64), S(i128::from(x))]), "{x}");
                if x >= 1 << 63 {
                    assert!(
                        !run.truth("from_u64", &[I64(x as i64), S(i128::from(x as i64))]),
                        "`{x}` zero-extends, never sign-extends"
                    );
                }
            }
            for v in [0u128, 1, (1 << 127) - 1, 1 << 64] {
                assert!(run.truth("from_u128", &[W(v), S(v as i128)]), "{v:#x}");
            }
            for v in [1u128 << 127, u128::MAX, (1 << 127) + (1 << 64)] {
                run.traps("from_u128", &[W(v), S(v as i128)]);
            }
        });
    }
}

/// Regenerates the `i128_plumbing` golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::i128_plumbing::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    #[test]
    #[ignore]
    fn regenerate_i128_plumbing_wasm() {
        let dir = get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("i128_plumbing");
        let source = std::fs::read_to_string(dir.join("i128_plumbing.inf"))
            .expect("failed to read i128_plumbing.inf");
        let actual = wasm_codegen(&source);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("i128_plumbing.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!("Regenerated: {} ({} bytes)", wasm_path.display(), actual.len());
        regenerate_wat(&actual, &dir, "i128_plumbing");
    }
}
