// `i128` arithmetic inside a function (#559).
//
// Four tiers over one fixture — the fork's validator and an upstream one at
// WebAssembly 1.0, the committed bytes, the committed WAT, and execution under
// wasmtime — at the default instruction level and at the opt-in `bulk-memory`
// one, which the fixture's struct and array copies reach.
//
// Every export is run against Rust's own `i128`: a checked operator must
// return what `checked_*` returns and trap through `unreachable` exactly where
// that is `None`, a wrapping one must return what `wrapping_*` returns, `>>`
// copies the sign in, and a shift moves by its count's low word modulo 128.
// Results come back through the result pointer, read by the host from
// exported memory, and some also as one `u64` word.
//
// The operator-by-operator differential over an edge-value cross product and
// a pseudo-random stream, at both types, is `wide_arith.rs`; this file is the
// fixture's own exports — the operators reached from fields, elements, calls,
// constants, loops and each other.

#[cfg(test)]
mod i128_arith_tests {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, S},
        Runner, assert_bulk_memory_build, assert_golden_in_corpus, assert_golden_tiers,
        assert_proof_build_identical, bulk_memory_build, fixture_source, high_word, low,
        shift_distance,
    };
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    const TEST_NAME: &str = "i128_arith";

    const MIN: i128 = i128::MIN;
    const MAX: i128 = i128::MAX;
    const MIXED: i128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;

    /// Values whose two words vary independently, on both sides of zero: the
    /// extremes and their neighbours, the boundaries around 2^32, 2^63 and
    /// 2^64 and their negations, and a high word of all ones over a low word
    /// whose top bit is clear or set.
    const VALUES: &[i128] = &[
        0,
        1,
        -1,
        2,
        -2,
        (1 << 32) + 1,
        -(1 << 32) - 1,
        (1 << 63) - 1,
        1 << 63,
        -(1 << 63),
        (1 << 64) - 1,
        1 << 64,
        -(1 << 64),
        -(1 << 64) - 1,
        MIXED,
        -MIXED,
        MAX,
        MAX - 1,
        MIN,
        MIN + 1,
        MIN + (1 << 64),
        -0x7FFF_FFFF_FFFF_FFFF,
    ];

    /// A smaller set for the three- and four-operand exports.
    const FEW: &[i128] = &[0, 1, -1, 1 << 64, -(1 << 64), MIXED, MAX, MIN, MIN + 1];

    /// Shift counts: within a word, across the word boundary, at and past
    /// 128, with a non-zero high word, which is ignored, and negative ones,
    /// whose low word is all that is read.
    const COUNTS: &[i128] = &[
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
        -1,
        -64,
        MIN,
    ];

    /// The exported functions that carry a guard.
    const GUARDED: &[&str] = &[
        "add",
        "sub",
        "neg",
        "neg_low",
        "neg_high",
        "sub_high",
        "add_negative_literal",
        "sub_from_min",
        "add_max",
        "neg_of_sum",
        "double_neg",
        "neg_minus",
        "nested_both",
        "wrapping_inside_checked",
        "checked_inside_wrapping",
        "shifted_difference",
        "with_bitwise",
        "sum_negative",
        "discarded",
        "field_balance",
        "field_methods",
        "field_update",
        "field_by_value",
        "nested_fields",
        "element_difference",
        "element_negate",
        "call_results",
        "call_arguments",
        "countdown",
    ];

    /// The exported functions that carry none: the wrapping rows, the shifts,
    /// and a call to a guarded helper that guards nothing of its own.
    const UNGUARDED: &[&str] = &[
        "add_wrapping",
        "sub_wrapping",
        "neg_wrapping",
        "shl",
        "shr",
        "shl_100",
        "shr_70",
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

    /// The bits of a signed result, as the host reads them back.
    fn bits(v: Option<i128>) -> Option<u128> {
        v.map(|v| v as u128)
    }

    fn shl(v: i128, n: i128) -> i128 {
        v << shift_distance(n as u128)
    }

    fn shr(v: i128, n: i128) -> i128 {
        v >> shift_distance(n as u128)
    }

    #[test]
    fn i128_arith_test() {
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
    fn sums_differences_and_negations_match_rust() {
        at_both_levels(|run| {
            for &a in VALUES {
                for &b in VALUES {
                    let args = [S(a), S(b)];
                    run.expect_wide("add", &args, bits(a.checked_add(b)));
                    run.expect_wide("add_wrapping", &args, bits(Some(a.wrapping_add(b))));
                    run.expect_wide("sub", &args, bits(a.checked_sub(b)));
                    run.expect_wide("sub_wrapping", &args, bits(Some(a.wrapping_sub(b))));
                    let difference = bits(a.checked_sub(b));
                    run.expect_value("sub_high", &args, difference.map(high_word));
                }
                let negation = bits(a.checked_neg());
                run.expect_wide("neg", &[S(a)], negation);
                run.expect_wide("neg_wrapping", &[S(a)], bits(Some(a.wrapping_neg())));
                run.expect_value("neg_low", &[S(a)], negation.map(low));
                run.expect_value("neg_high", &[S(a)], negation.map(high_word));
            }
        });
    }

    #[test]
    fn shifts_move_by_the_count_modulo_128_and_copy_the_sign_in() {
        at_both_levels(|run| {
            for &v in VALUES {
                for &n in COUNTS {
                    run.expect_wide("shl", &[S(v), S(n)], bits(Some(shl(v, n))));
                    run.expect_wide("shr", &[S(v), S(n)], bits(Some(shr(v, n))));
                }
                run.expect_wide("shl_100", &[S(v)], bits(Some(v << 100)));
                run.expect_wide("shr_70", &[S(v)], bits(Some(v >> 70)));
            }
            run.expect_wide("shr", &[S(MIN), S(127)], Some(u128::MAX));
            run.expect_wide("shr", &[S(MIN), S(64)], bits(Some(i128::from(i64::MIN))));
            run.expect_wide("shr", &[S(MAX), S(127)], Some(0));
        });
    }

    #[test]
    fn literal_and_constant_operands_take_both_words() {
        at_both_levels(|run| {
            for &v in VALUES {
                run.expect_wide(
                    "add_negative_literal",
                    &[S(v)],
                    bits(v.checked_add(-(1 << 64))),
                );
                run.expect_wide("sub_from_min", &[S(v)], bits(MIN.checked_sub(v)));
                run.expect_wide("add_max", &[S(v)], bits(v.checked_add(MAX)));
            }
        });
    }

    #[test]
    fn a_guard_inside_an_operand_of_another_guard_traps_at_its_own_overflow() {
        at_both_levels(|run| {
            for &a in VALUES {
                run.expect_wide(
                    "double_neg",
                    &[S(a)],
                    bits(a.checked_neg().and_then(i128::checked_neg)),
                );
                run.expect_value("discarded", &[S(a)], a.checked_neg().map(|_| 7));
            }
            for &a in FEW {
                for &b in FEW {
                    let args = [S(a), S(b)];
                    let sum = a.checked_add(b);
                    let difference = a.checked_sub(b);
                    run.expect_wide("neg_of_sum", &args, bits(sum.and_then(i128::checked_neg)));
                    run.expect_wide(
                        "neg_minus",
                        &args,
                        bits(a.checked_neg().and_then(|n| n.checked_sub(b))),
                    );
                    run.expect_wide(
                        "wrapping_inside_checked",
                        &args,
                        bits(a.wrapping_add(b).checked_neg()),
                    );
                    run.expect_wide(
                        "checked_inside_wrapping",
                        &args,
                        bits(difference.map(i128::wrapping_neg)),
                    );
                    run.expect_wide("with_bitwise", &args, bits((a ^ b).checked_add(!(a & b))));
                    run.expect_value("sum_negative", &args, sum.map(|s| i128::from(s < 0)));
                    for &c in FEW {
                        run.expect_wide(
                            "shifted_difference",
                            &[S(a), S(b), S(c)],
                            bits(difference.map(|d| shr(d, c))),
                        );
                        for &d in FEW {
                            let want = difference
                                .zip(c.checked_sub(d))
                                .and_then(|(x, y)| x.checked_add(y));
                            run.expect_wide("nested_both", &[S(a), S(b), S(c), S(d)], bits(want));
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn fields_elements_and_calls_are_operands_like_any_other() {
        at_both_levels(|run| {
            for &c in FEW {
                for &d in FEW {
                    let args = [S(c), S(d)];
                    let balance = c.checked_sub(d);
                    run.expect_wide("field_balance", &args, bits(balance));
                    run.expect_wide(
                        "field_methods",
                        &args,
                        bits(balance.and_then(|b| b.checked_neg()?.checked_add(b))),
                    );
                    run.expect_wide(
                        "field_update",
                        &args,
                        bits(d.checked_neg().and_then(|n| c.checked_add(n))),
                    );
                    run.expect_wide(
                        "field_by_value",
                        &args,
                        bits(balance.and_then(|b| b.checked_sub(c))),
                    );
                    run.expect_wide(
                        "nested_fields",
                        &args,
                        bits(
                            d.checked_neg()
                                .zip(balance)
                                .and_then(|(_, b)| b.checked_sub(c)),
                        ),
                    );
                    run.expect_wide(
                        "call_results",
                        &args,
                        bits(
                            c.checked_add(d)
                                .zip(c.checked_neg())
                                .and_then(|(s, n)| s.checked_sub(n)),
                        ),
                    );
                    run.expect_wide(
                        "call_arguments",
                        &args,
                        bits(balance.and_then(i128::checked_neg)),
                    );
                    for i in 0..3i32 {
                        let mut arr = [Some(c), Some(c)];
                        if let Some(slot) = arr.get_mut(i as usize) {
                            *slot = c.checked_neg();
                        }
                        let want = match arr {
                            [Some(first), Some(second)] => first.checked_add(second >> 1),
                            _ => None,
                        };
                        run.expect_wide("element_negate", &[S(c), I32(i)], bits(want));
                    }
                    for &e in FEW {
                        let three = [S(c), S(d), S(e)];
                        run.expect_wide(
                            "array_by_value",
                            &three,
                            bits(c.checked_add(d).and_then(|s| s.checked_add(e))),
                        );
                        let elements = [c, d, e];
                        for i in 0..4i32 {
                            let want = match elements.get(i as usize) {
                                Some(&element) => element.checked_sub(c),
                                None => Some(0),
                            };
                            run.expect_wide(
                                "element_difference",
                                &[S(c), S(d), S(e), I32(i)],
                                bits(want),
                            );
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn a_loop_counts_down_until_the_difference_leaves_i128() {
        at_both_levels(|run| {
            for &x in VALUES {
                for &step in &[1, -1, 1 << 64, MAX, MIN] {
                    for n in [0, 1, 2, 3] {
                        let want = (0..n).try_fold(x, |acc, _| acc.checked_sub(step));
                        run.expect_wide("countdown", &[S(x), S(step), I32(n)], bits(want));
                    }
                }
            }
            run.expect_wide("countdown", &[S(MIN + 3), S(1), I32(3)], bits(Some(MIN)));
            run.expect_wide("countdown", &[S(MIN + 3), S(1), I32(4)], None);
            run.expect_wide("countdown", &[S(MAX - 2), S(-1), I32(2)], bits(Some(MAX)));
            run.expect_wide("countdown", &[S(MAX - 2), S(-1), I32(3)], None);
        });
    }
}

/// Regenerates the `i128_arith` golden artifacts.
///
/// ```bash
/// cargo test -p inference-tests codegen::wasm::i128_arith::regenerate -- --ignored
/// ```
#[cfg(test)]
mod regenerate {
    use crate::utils::{get_test_data_path, regenerate_wat, wasm_codegen};

    #[test]
    #[ignore]
    fn regenerate_i128_arith_wasm() {
        let dir = get_test_data_path()
            .join("codegen")
            .join("wasm")
            .join("i128_arith");
        let source = std::fs::read_to_string(dir.join("i128_arith.inf"))
            .expect("failed to read i128_arith.inf");
        let actual = wasm_codegen(&source);
        inf_wasmparser::validate(&actual)
            .unwrap_or_else(|e| panic!("generated wasm module is invalid: {e}"));
        let wasm_path = dir.join("i128_arith.wasm");
        std::fs::write(&wasm_path, &actual)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wasm_path.display()));
        println!(
            "Regenerated: {} ({} bytes)",
            wasm_path.display(),
            actual.len()
        );
        regenerate_wat(&actual, &dir, "i128_arith");
    }
}
