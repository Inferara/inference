// `u128` arithmetic inside a function (#559).
//
// Four tiers over one fixture — the fork's validator and an upstream one at
// WebAssembly 1.0, the committed bytes, the committed WAT, and execution under
// wasmtime — at the default instruction level and at the opt-in `bulk-memory`
// one, which the fixture's struct and array copies reach.
//
// Every export is run against Rust's own `u128`: a checked operator must
// return what `checked_*` returns and trap through `unreachable` exactly where
// that is `None`, a wrapping one must return what `wrapping_*` returns, and a
// shift moves by its count's low word modulo 128. Results come back through
// the result pointer, read by the host from exported memory, and some also as
// one `u64` word.
//
// The operator-by-operator differential over an edge-value cross product and
// a pseudo-random stream, at both types, is `wide_arith.rs`; this file is the
// fixture's own exports — the operators reached from fields, elements, calls,
// constants, loops and each other.

#[cfg(test)]
mod u128_arith_tests {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, W},
        Runner, assert_bulk_memory_build, assert_golden_in_corpus, assert_golden_tiers,
        assert_proof_build_identical, bulk_memory_build, fixture_source, high_word, low,
        shift_distance,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    const TEST_NAME: &str = "u128_arith";

    const MAX: u128 = u128::MAX;
    const BIG: u128 = 1 << 64;
    const MIXED: u128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;

    /// Values whose two words vary independently: zero and all-ones in either
    /// word, the boundaries around 2^32, 2^63, 2^64 and 2^127, and the maximum.
    const VALUES: &[u128] = &[
        0,
        1,
        2,
        (1 << 32) - 1,
        (1 << 32) + 1,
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
        0xFFFF_FFFF_FFFF_FFFF_0000_0000_0000_0001,
        0x0000_0000_0000_0005_FFFF_FFFF_FFFF_FFFF,
    ];

    /// A smaller set for the three- and four-operand exports.
    const FEW: &[u128] = &[0, 1, (1 << 64) - 1, 1 << 64, MIXED, 1 << 127, MAX - 1, MAX];

    /// Shift counts: within a word, across the word boundary, at and past
    /// 128, and with a non-zero high word, which is ignored.
    const COUNTS: &[u128] = &[
        0,
        1,
        2,
        63,
        64,
        65,
        100,
        127,
        128,
        129,
        255,
        1 << 64,
        (1 << 64) | 63,
        (5 << 70) | 65,
        MAX,
    ];

    /// The exported functions that carry a guard.
    const GUARDED: &[&str] = &[
        "add",
        "sub",
        "add_low",
        "add_high",
        "add_literal",
        "sub_from_constant",
        "add_constant",
        "nested",
        "nested_both",
        "nested_right",
        "wrapping_inside_checked",
        "checked_inside_wrapping",
        "with_shifts",
        "shift_by_sum",
        "with_bitwise",
        "sum_equals",
        "difference_below",
        "discarded",
        "field_sum",
        "field_methods",
        "field_update",
        "field_by_value",
        "nested_fields",
        "element_sum",
        "element_write",
        "call_results",
        "call_arguments",
        "accumulate",
        "doublings",
    ];

    /// The exported functions that carry none: the wrapping rows, the shifts,
    /// and calls to guarded helpers that guard nothing of their own.
    const UNGUARDED: &[&str] = &[
        "add_wrapping",
        "sub_wrapping",
        "shl",
        "shr",
        "shl_65",
        "shr_3",
        "array_by_value",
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

    fn shl(v: u128, n: u128) -> u128 {
        v << shift_distance(n)
    }

    fn shr(v: u128, n: u128) -> u128 {
        v >> shift_distance(n)
    }

    #[test]
    fn u128_arith_test() {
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
            .expect("a module with a 128-bit guard carries `inference.checked`")
            .into_iter()
            .collect();
        let index = |name: &str| export_index(&wasm, name);
        for name in GUARDED {
            assert!(
                listed.contains(&index(name)),
                "`{name}` carries a guard but is not listed"
            );
        }
        for name in UNGUARDED {
            assert!(
                !listed.contains(&index(name)),
                "`{name}` carries no guard but is listed"
            );
        }
    }

    #[test]
    fn sums_and_differences_match_rust() {
        at_both_levels(|run| {
            for &a in VALUES {
                for &b in VALUES {
                    let args = [W(a), W(b)];
                    run.expect_wide("add", &args, a.checked_add(b));
                    run.expect_wide("add_wrapping", &args, Some(a.wrapping_add(b)));
                    run.expect_wide("sub", &args, a.checked_sub(b));
                    run.expect_wide("sub_wrapping", &args, Some(a.wrapping_sub(b)));
                    run.expect_value("add_low", &args, a.checked_add(b).map(low));
                    run.expect_value("add_high", &args, a.checked_add(b).map(high_word));
                    run.expect_value(
                        "sub_wrapping_high",
                        &args,
                        Some(high_word(a.wrapping_sub(b))),
                    );
                }
            }
        });
    }

    #[test]
    fn shifts_move_by_the_count_modulo_128() {
        at_both_levels(|run| {
            for &v in VALUES {
                for &n in COUNTS {
                    run.expect_wide("shl", &[W(v), W(n)], Some(shl(v, n)));
                    run.expect_wide("shr", &[W(v), W(n)], Some(shr(v, n)));
                }
                run.expect_wide("shl_65", &[W(v)], Some(v << 65));
                run.expect_wide("shr_3", &[W(v)], Some(v >> 3));
            }
        });
    }

    #[test]
    fn literal_and_constant_operands_take_both_words() {
        at_both_levels(|run| {
            for &v in VALUES {
                run.expect_wide("add_literal", &[W(v)], v.checked_add(u128::from(u64::MAX)));
                run.expect_wide("sub_from_constant", &[W(v)], Some(MAX - v));
                run.expect_wide("add_constant", &[W(v)], v.checked_add(BIG));
            }
        });
    }

    #[test]
    fn a_guard_inside_an_operand_of_another_guard_traps_at_its_own_overflow() {
        at_both_levels(|run| {
            for &a in FEW {
                for &b in FEW {
                    for &c in FEW {
                        let args = [W(a), W(b), W(c)];
                        run.expect_wide(
                            "nested",
                            &args,
                            a.checked_add(b).and_then(|s| s.checked_sub(c)),
                        );
                        run.expect_wide(
                            "nested_right",
                            &args,
                            b.checked_sub(c).and_then(|d| a.checked_sub(d)),
                        );
                        run.expect_wide(
                            "wrapping_inside_checked",
                            &args,
                            a.wrapping_sub(b).checked_add(c),
                        );
                        run.expect_wide(
                            "checked_inside_wrapping",
                            &args,
                            b.checked_sub(c).map(|d| a.wrapping_add(d)),
                        );
                        run.expect_wide("with_shifts", &args, shl(a, c).checked_add(shr(b, c)));
                        run.expect_wide("shift_by_sum", &args, b.checked_add(c).map(|n| shl(a, n)));
                        run.expect_wide(
                            "with_bitwise",
                            &args,
                            (a & b).checked_add(a | c).map(|s| s ^ (b >> 1)),
                        );
                        let sum = a.checked_add(b);
                        run.expect_value("sum_equals", &args, sum.map(|s| i128::from(s == c)));
                        let difference = a.checked_sub(b);
                        run.expect_value(
                            "difference_below",
                            &args,
                            difference.map(|d| i128::from(d < c)),
                        );
                        for &d in FEW {
                            let want = a
                                .checked_add(b)
                                .zip(c.checked_sub(d))
                                .and_then(|(x, y)| x.checked_add(y));
                            run.expect_wide("nested_both", &[W(a), W(b), W(c), W(d)], want);
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn a_discarded_sum_still_traps_on_overflow() {
        at_both_levels(|run| {
            for &a in VALUES {
                for &b in VALUES {
                    run.expect_value("discarded", &[W(a), W(b)], a.checked_add(b).map(|_| 7));
                }
            }
        });
    }

    #[test]
    fn fields_elements_and_calls_are_operands_like_any_other() {
        at_both_levels(|run| {
            for &x in FEW {
                for &y in FEW {
                    let args = [W(x), W(y)];
                    let sum = x.checked_add(y);
                    let difference = x.checked_sub(y);
                    run.expect_wide("field_sum", &args, sum);
                    run.expect_wide(
                        "field_methods",
                        &args,
                        sum.zip(difference).and_then(|(s, d)| s.checked_sub(d)),
                    );
                    run.expect_wide(
                        "field_update",
                        &args,
                        difference.and_then(|d| d.checked_add(y)),
                    );
                    run.expect_wide(
                        "field_by_value",
                        &args,
                        difference.and_then(|d| d.checked_add(x)),
                    );
                    run.expect_wide("nested_fields", &args, sum.map(|_| y));
                    run.expect_wide(
                        "call_arguments",
                        &args,
                        sum.zip(difference).and_then(|(s, d)| s.checked_add(d)),
                    );
                    for &z in FEW {
                        let three = [W(x), W(y), W(z)];
                        run.expect_wide(
                            "array_by_value",
                            &three,
                            x.checked_add(y).and_then(|s| s.checked_add(z)),
                        );
                        run.expect_wide(
                            "call_results",
                            &three,
                            sum.zip(z.checked_sub(x))
                                .and_then(|(s, d)| s.checked_sub(d)),
                        );
                        let elements = [x, y, z];
                        for i in 0..4u32 {
                            let want = match elements.get(i as usize) {
                                Some(&e) => e.checked_add(x),
                                None => Some(0),
                            };
                            run.expect_wide(
                                "element_sum",
                                &[W(x), W(y), W(z), I32(i as i32)],
                                want,
                            );
                        }
                    }
                    for i in 0..4u32 {
                        let mut arr = [Some(x); 3];
                        if let Some(slot) = arr.get_mut(i as usize) {
                            *slot = x.checked_sub(y);
                        }
                        let want = match arr {
                            [Some(first), Some(second), Some(_)] => first.checked_add(second >> 1),
                            _ => None,
                        };
                        run.expect_wide("element_write", &[W(x), W(y), I32(i as i32)], want);
                    }
                }
            }
        });
    }

    #[test]
    fn loops_accumulate_until_the_sum_leaves_u128() {
        at_both_levels(|run| {
            for &x in VALUES {
                for n in [0u32, 1, 2, 3, 5] {
                    let want = (0..n).try_fold(0u128, |acc, _| acc.checked_add(x));
                    run.expect_wide("accumulate", &[W(x), I32(n as i32)], want);
                    run.expect_wide("doublings", &[W(x), I32(n as i32)], Some(x));
                }
            }
            run.expect_wide("accumulate", &[W(MAX / 3), I32(3)], Some(MAX));
            run.expect_wide("accumulate", &[W(MAX / 3 + 1), I32(3)], None);
            run.expect_wide("accumulate", &[W(1 << 126), I32(3)], Some(3 << 126));
            run.expect_wide("accumulate", &[W(1 << 126), I32(4)], None);
        });
    }
}

/// Regenerates the `u128_arith` golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::u128_arith::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    #[test]
    #[ignore]
    fn regenerate_u128_arith_wasm() {
        let dir = get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("u128_arith");
        let source = std::fs::read_to_string(dir.join("u128_arith.inf"))
            .expect("failed to read u128_arith.inf");
        let actual = wasm_codegen(&source);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("u128_arith.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!(
            "Regenerated: {} ({} bytes)",
            wasm_path.display(),
            actual.len()
        );
        regenerate_wat(&actual, &dir, "u128_arith");
    }
}
