/// Integration tests for analysis rule A056.
///
/// - A056: ArrayIndexNotProvenInBounds — every array access whose index is not
///   a bare literal must be proven, from the code the programmer wrote, to index
///   within `0..length` on every run that reaches it, so an out-of-range index
///   is a path the program handles, never an implicit trap. Under the
///   `omit-proven` bounds-check policy the accesses it proves are handed to
///   code generation, which omits their runtime guard.
///
/// Each test runs the real parse -> type-check -> analyze pipeline and compares
/// the A056 findings against the accesses expected to be unproven.
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::build_ast;
    use inference_analysis::errors::AnalysisDiagnostic;
    use inference_ast::ids::NodeId;

    /// One A056 finding: the index's local name, when it is one, and the
    /// interval the analysis established for it.
    #[derive(Debug, PartialEq, Eq)]
    struct Unproven {
        index: Option<String>,
        lo: i128,
        hi: i128,
    }

    fn unproven(index: Option<&str>, lo: i128, hi: i128) -> Unproven {
        Unproven {
            index: index.map(str::to_string),
            lo,
            hi,
        }
    }

    const I32_MIN: i128 = i32::MIN as i128;
    const I32_MAX: i128 = i32::MAX as i128;
    const U32_MAX: i128 = u32::MAX as i128;

    fn a056_findings(source: &str) -> Vec<Unproven> {
        let arena = build_ast(source.to_string());
        let ctx = inference_type_checker::TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed for analysis test input")
            .typed_context();
        let Err(errors) = inference_analysis::analyze(&ctx) else {
            return Vec::new();
        };
        errors
            .errors()
            .iter()
            .filter_map(|diagnostic| match diagnostic {
                AnalysisDiagnostic::ArrayIndexNotProvenInBounds { index, lo, hi, .. } => {
                    Some(Unproven {
                        index: index.clone(),
                        lo: *lo,
                        hi: *hi,
                    })
                }
                _ => None,
            })
            .collect()
    }

    fn assert_proven(source: &str) {
        let findings = a056_findings(source);
        assert!(
            findings.is_empty(),
            "expected every access proven, got {findings:?}"
        );
    }

    #[test]
    fn a056_unsigned_index_under_upper_guard_is_proven() {
        assert_proven(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i < 4 { r = a[i]; } else { r = 0; } return r; }",
        );
    }

    /// A signed index can be negative, which the upper bound alone does not rule
    /// out; the runtime guard's unsigned compare would trap on it.
    #[test]
    fn a056_signed_index_under_upper_guard_alone_is_unproven() {
        let findings = a056_findings(
            "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i < 4 { r = a[i]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), I32_MIN, 3)]);
    }

    #[test]
    fn a056_signed_index_under_both_bounds_is_proven() {
        assert_proven(
            "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i >= 0 && i < 4 { r = a[i]; } return r; }",
        );
    }

    #[test]
    fn a056_negated_and_parenthesized_guard_is_proven() {
        assert_proven(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if !((i >= 4)) { r = a[i]; } return r; }",
        );
    }

    #[test]
    fn a056_early_return_proves_the_rest_of_the_body() {
        assert_proven(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
             if i >= 4 { return 0; } return a[i]; }",
        );
    }

    /// The failing branch of a guard is where the index is out of range, so an
    /// access there is always out of bounds.
    #[test]
    fn a056_access_in_the_failing_branch_is_rejected() {
        let findings = a056_findings(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i < 4 { r = 0; } else { r = a[i]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), 4, U32_MAX)]);
    }

    #[test]
    fn a056_unguarded_parameter_index_is_rejected() {
        let findings = a056_findings(
            "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[i]; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), I32_MIN, I32_MAX)]);
    }

    /// The write half: an unguarded store is reported like a load.
    #[test]
    fn a056_unguarded_store_is_rejected() {
        let findings =
            a056_findings("pub fn f(i: u32) { let mut a: [i32; 4] = [1, 2, 3, 4]; a[i] = 7; }");
        assert_eq!(findings, vec![unproven(Some("i"), 0, U32_MAX)]);
    }

    /// The canonical counting loop: `i` starts at 0, only grows, and the loop
    /// condition caps it — no `i >= 0` needs to be written for a signed counter.
    #[test]
    fn a056_counting_loop_is_proven() {
        assert_proven(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut s: i32 = 0; \
             let mut i: i32 = 0; loop i < 4 { s = s + a[i]; i = i + 1; } return s; }",
        );
    }

    #[test]
    fn a056_loop_exited_by_a_guarded_break_is_proven() {
        assert_proven(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut s: i32 = 0; \
             let mut i: i32 = 0; loop { if i >= 4 { break; } s = s + a[i]; i = i + 1; } \
             return s; }",
        );
    }

    /// Advancing the counter before the access moves it past the bound the
    /// condition established.
    #[test]
    fn a056_counter_advanced_before_the_access_is_rejected() {
        let findings = a056_findings(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut s: i32 = 0; \
             let mut i: i32 = 0; loop i < 4 { i = i + 1; s = s + a[i]; } return s; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), 1, 4)]);
    }

    #[test]
    fn a056_reassignment_between_guard_and_use_is_rejected() {
        let findings = a056_findings(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut j: u32 = i; \
             let mut r: i32 = 0; if j < 4 { j = j + 1; r = a[j]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(Some("j"), 1, 4)]);
    }

    /// `&&` evaluates its right operand only where the left one held.
    #[test]
    fn a056_short_circuit_and_guards_its_right_operand() {
        assert_proven(
            "pub fn f(i: u32) -> bool { let a: [i32; 4] = [1, 2, 3, 4]; \
             return i < 4 && a[i] > 0; }",
        );
    }

    #[test]
    fn a056_access_before_its_guard_in_a_conjunction_is_rejected() {
        let findings = a056_findings(
            "pub fn f(i: u32) -> bool { let a: [i32; 4] = [1, 2, 3, 4]; \
             return a[i] > 0 && i < 4; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), 0, U32_MAX)]);
    }

    /// `||` evaluates its right operand only where the left one failed.
    #[test]
    fn a056_short_circuit_or_guards_its_right_operand() {
        assert_proven(
            "pub fn f(i: u32) -> bool { let a: [i32; 4] = [1, 2, 3, 4]; \
             return i >= 4 || a[i] > 0; }",
        );
    }

    /// An `assert` establishes its condition only by halting when it is false,
    /// which is not a handled path.
    #[test]
    fn a056_assert_is_not_a_guard() {
        let findings = a056_findings(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; assert(i < 4); \
             return a[i]; }",
        );
        assert_eq!(findings, vec![unproven(Some("i"), 0, U32_MAX)]);
    }

    #[test]
    fn a056_in_range_const_index_is_proven() {
        assert_proven(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; const K: i32 = 3; \
             return a[K]; }",
        );
    }

    /// A named constant out of range is caught here; A037 sees only a literal
    /// written directly under the access.
    #[test]
    fn a056_out_of_range_const_index_is_rejected() {
        let findings = a056_findings(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; const K: i32 = 4; \
             return a[K]; }",
        );
        assert_eq!(findings, vec![unproven(Some("K"), 4, 4)]);
    }

    #[test]
    fn a056_parenthesized_literal_index_out_of_range_is_rejected() {
        let findings =
            a056_findings("pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[(4)]; }");
        assert_eq!(findings, vec![unproven(None, 4, 4)]);
    }

    /// A bare literal index is A037's, which already reports it.
    #[test]
    fn a056_bare_literal_index_is_left_to_a037() {
        assert_proven("pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[4]; }");
    }

    /// Only a plain local is narrowed by a condition; a field read twice may not
    /// read the same value, so the guard proves nothing about the access.
    #[test]
    fn a056_guarded_field_index_is_rejected() {
        let findings = a056_findings(
            "struct S { i: u32; } pub fn f(s: S) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
             let mut r: i32 = 0; if s.i < 4 { r = a[s.i]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(None, 0, U32_MAX)]);
    }

    #[test]
    fn a056_field_bound_to_a_local_then_guarded_is_proven() {
        assert_proven(
            "struct S { i: u32; } pub fn f(s: S) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
             let k: u32 = s.i; let mut r: i32 = 0; if k < 4 { r = a[k]; } return r; }",
        );
    }

    #[test]
    fn a056_guard_on_an_offset_index_is_proven() {
        assert_proven(
            "pub fn f(j: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = 0; \
             if j + 1 < 4 { r = a[j + 1]; } return r; }",
        );
    }

    #[test]
    fn a056_remainder_and_mask_indices_are_proven() {
        assert_proven(
            "pub fn f(i: u32, k: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
             return a[i % 4] + a[k & 3]; }",
        );
    }

    /// A wrapping subtraction that can leave the type can wrap to any value.
    #[test]
    fn a056_wrapping_arithmetic_that_can_wrap_is_rejected() {
        let findings = a056_findings(
            "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = 0; \
             if i < 4 { r = a[wrapping(i - 1)]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(None, 0, U32_MAX)]);
    }

    #[test]
    fn a056_index_type_that_cannot_leave_the_array_is_proven() {
        let elements = vec!["0"; 256].join(", ");
        assert_proven(&format!(
            "pub fn f(k: u8) -> i32 {{ let a: [i32; 256] = [{elements}]; return a[k]; }}"
        ));
    }

    #[test]
    fn a056_each_dimension_of_a_nested_access_is_checked() {
        let findings = a056_findings(
            "pub fn f(i: u32, j: u32) -> i32 { let m: [[i32; 2]; 3] = [[1, 2], [3, 4], [5, 6]]; \
             let mut r: i32 = 0; if i < 3 { r = m[i][j]; } return r; }",
        );
        assert_eq!(findings, vec![unproven(Some("j"), 0, U32_MAX)]);
    }

    #[test]
    fn a056_binary_search_is_proven() {
        assert_proven(
            "pub fn f(t: i32) -> i32 { let a: [i32; 8] = [2, 5, 8, 12, 16, 23, 38, 56]; \
             let mut r: i32 = 8; let mut lo: i32 = 0; let mut hi: i32 = 7; \
             loop lo <= hi { let mid: i32 = (lo + hi) / 2; let v: i32 = a[mid]; \
             if v == t { r = mid; break; } if v < t { lo = mid + 1; } else { hi = mid - 1; } } \
             return r; }",
        );
    }

    #[test]
    fn a056_nested_counting_loops_are_proven() {
        assert_proven(
            "pub fn f() -> i32 { let mut a: [i32; 6] = [5, 3, 8, 1, 9, 2]; let mut i: i32 = 0; \
             loop i < 6 { let mut j: i32 = 0; loop j < 5 { let k: i32 = j + 1; \
             if a[j] > a[k] { let t: i32 = a[j]; a[j] = a[k]; a[k] = t; } j = j + 1; } \
             i = i + 1; } return a[0]; }",
        );
    }

    #[test]
    fn a056_method_guarding_its_index_is_proven() {
        assert_proven(
            "struct T { a: [i32; 4]; fn get(self, i: u32) -> i32 { let mut r: i32 = 0; \
             if i < 4 { r = self.a[i]; } return r; } }",
        );
    }

    /// A `forall` body is never lowered, so there is no runtime access to prove.
    #[test]
    fn a056_forall_specification_body_is_not_examined() {
        assert_proven(
            "spec S { fn p() forall { let a: [i32; 4] = @; let i: i32 = @; \
             assert(a[i] == a[i]); } }",
        );
    }

    /// No run reaches a loop behind `if false`, so nothing in it is reported.
    #[test]
    fn a056_access_in_an_unreachable_loop_is_not_reported() {
        assert_proven(
            "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = 0; \
             if false { loop i < 100 { r = a[i]; } } return r; }",
        );
    }

    /// `depth` counting loops nested in one another, each over a counter of type
    /// `ty`, with the innermost counter indexing a `[i32; 4]`.
    fn nested_counting_loops(depth: usize, ty: &str) -> String {
        let mut source = String::from(
            "pub fn f() -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut s: i32 = 0; ",
        );
        for d in 0..depth {
            source.push_str(&format!("let mut c{d}: {ty} = 0; loop c{d} < 4 {{ "));
        }
        source.push_str(&format!("s = wrapping(s + a[c{}]); ", depth - 1));
        for d in (0..depth).rev() {
            source.push_str(&format!("c{d} = c{d} + 1; }} "));
        }
        source.push_str("return s; }");
        source
    }

    /// Re-analyzing a nested loop for every pass of the one around it multiplies
    /// with the depth, so past a statement budget each remaining loop is
    /// analyzed in one pass that forgets every local its body writes. The
    /// fallback keeps what a loop condition establishes: an unsigned counter
    /// is still proven by `c < 4` alone, even this deep.
    #[test]
    fn a056_budget_fallback_keeps_the_loop_condition() {
        assert_proven(&nested_counting_loops(16, "u32"));
    }

    /// What the fallback forgets is the lower bound a signed counter's
    /// initializer established, so the access is reported — never accepted on
    /// a range narrower than the counter can take.
    #[test]
    fn a056_budget_fallback_reports_conservatively() {
        assert_eq!(
            a056_findings(&nested_counting_loops(16, "i32")),
            vec![unproven(Some("c15"), I32_MIN, 3)]
        );
    }

    /// The source text of every access a passing analysis under the
    /// `omit-proven` policy hands to code generation as proven in bounds,
    /// sorted.
    fn proven_in_bounds(source: &str) -> Vec<String> {
        proven_in_bounds_under(source, inference_analysis::BoundsChecks::OmitProven)
    }

    /// [`proven_in_bounds`] under `policy`.
    fn proven_in_bounds_under(
        source: &str,
        policy: inference_analysis::BoundsChecks,
    ) -> Vec<String> {
        let arena = build_ast(source.to_string());
        let ctx = inference_type_checker::TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed for analysis test input")
            .typed_context();
        let options = inference_analysis::AnalysisOptions {
            bounds_checks: policy,
            ..Default::default()
        };
        let result = inference_analysis::analyze_with_options(&ctx, options)
            .unwrap_or_else(|errors| panic!("analysis should pass, got:\n{errors}"));
        let arena = ctx.arena();
        let mut accesses: Vec<String> = result
            .proven_in_bounds()
            .accesses()
            .iter()
            .map(|&access| {
                arena
                    .get_node_source(NodeId::Expr(access))
                    .expect("a proven access has source text")
                    .to_string()
            })
            .collect();
        accesses.sort();
        accesses
    }

    /// A build that keeps every guard is handed nothing, however much the
    /// analysis proved: the proofs are not computed for a build that would
    /// discard them.
    #[test]
    fn a056_hands_nothing_to_a_build_that_keeps_every_guard() {
        let source = "pub fn f(i: u32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
                      let mut r: i32 = 0; if i < 4 { r = a[i]; } return r; }";
        assert_eq!(proven_in_bounds(source), vec!["a[i]"]);
        assert!(proven_in_bounds_under(source, inference_analysis::BoundsChecks::All).is_empty());
        assert!(
            proven_in_bounds_under(source, inference_analysis::BoundsChecks::default()).is_empty()
        );
    }

    /// Every access A056 proves is handed on, and a literal index — which
    /// code generation folds and never guards — is not one A056 covers.
    #[test]
    fn a056_hands_every_proven_access_to_codegen() {
        assert_eq!(
            proven_in_bounds(
                "pub fn f(i: u32, j: i32) -> i32 { let mut a: [i32; 4] = [1, 2, 3, 4]; \
                 let mut r: i32 = a[0]; if i < 4 { r = r + a[i]; } \
                 if j >= 0 && j < 4 { a[j] = r; } return r; }",
            ),
            vec!["a[i]", "a[j]"]
        );
    }

    /// A named or computed constant takes the guarded path in code generation,
    /// and the analysis folds it, so its guard is omitted as well.
    #[test]
    fn a056_hands_a_folded_constant_index_to_codegen() {
        assert_eq!(
            proven_in_bounds(
                "pub fn f() -> i32 { const K: i32 = 2; let a: [i32; 4] = [1, 2, 3, 4]; \
                 return a[K] + a[1 + 1]; }",
            ),
            vec!["a[1 + 1]", "a[K]"]
        );
    }

    /// Each level of a nested access is its own access, with its own length.
    #[test]
    fn a056_hands_both_levels_of_a_nested_access_to_codegen() {
        assert_eq!(
            proven_in_bounds(
                "pub fn f(i: u32, j: u32) -> i32 { let g: [[i32; 3]; 2] = [[1, 2, 3], [4, 5, 6]]; \
                 let mut r: i32 = 0; if i < 2 && j < 3 { r = g[i][j]; } return r; }",
            ),
            vec!["g[i]", "g[i][j]"]
        );
    }

    /// An access no run reaches passes A056 without an interval to stand on.
    /// It is not handed on: its guard costs nothing at run time, and keeping
    /// it means no elided guard rests on a contradiction alone.
    #[test]
    fn a056_does_not_hand_an_unreached_access_to_codegen() {
        assert_eq!(
            proven_in_bounds(
                "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = 0; \
                 if i < 0 && i > 3 { r = a[i]; } if i >= 0 && i < 4 { r = a[i]; } return r; }",
            )
            .len(),
            1
        );
    }

    /// A 64-bit index converted to `u32` under a guard on the 64-bit value:
    /// the conversion keeps the guarded interval, so the access is proven.
    #[test]
    fn a056_converted_wide_index_under_a_guard_is_proven() {
        for guard in ["i < 4", "i <= 3", "!(i >= 4)"] {
            assert_proven(&format!(
                "pub fn f(i: u64) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if {guard} {{ r = a[i as u32]; }} return r; }}"
            ));
        }
    }

    /// Unguarded, a checked conversion still bounds its result to the target:
    /// every run that continues past it holds a `u32`.
    #[test]
    fn a056_converted_wide_index_without_a_guard_is_unproven_at_the_target_range() {
        assert_eq!(
            a056_findings(
                "pub fn f(i: u64) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[i as u32]; }"
            ),
            vec![unproven(None, 0, U32_MAX)]
        );
        assert_eq!(
            a056_findings(
                "pub fn f(i: u64) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if i < 5 { r = a[i as u32]; } return r; }"
            ),
            vec![unproven(None, 0, 4)]
        );
    }

    /// A checked conversion from a signed source with only an upper-bound
    /// guard is proven: the conversion traps on every negative value, so a run
    /// that reaches the access holds a non-negative one. The same index used
    /// directly, without the conversion, is not.
    #[test]
    fn a056_checked_conversion_from_signed_drops_the_negative_values() {
        for width in ["i128", "i64", "i32", "i16", "i8"] {
            assert_proven(&format!(
                "pub fn f(i: {width}) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if i < 4 {{ r = a[i as u32]; }} return r; }}"
            ));
        }
        assert_eq!(
            a056_findings(
                "pub fn f(i: i32) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if i < 4 { r = a[i]; } return r; }"
            ),
            vec![unproven(Some("i"), I32_MIN, 3)]
        );
    }

    /// A wrapping conversion of an operand that does not fit can be any value
    /// of the target, so the guard on the source proves nothing; one whose
    /// operand fits keeps it.
    #[test]
    fn a056_wrapping_conversion_that_may_not_fit_is_unproven() {
        for width in ["i128", "i64"] {
            assert_eq!(
                a056_findings(&format!(
                    "pub fn f(i: {width}) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                     let mut r: i32 = -1; if i < 4 {{ r = a[wrapping(i as u32)]; }} return r; }}"
                )),
                vec![unproven(None, 0, U32_MAX)],
                "{width}"
            );
        }
        for width in ["u128", "u64"] {
            assert_proven(&format!(
                "pub fn f(i: {width}) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                 let mut r: i32 = -1; if i < 4 {{ r = a[wrapping(i as u32)]; }} return r; }}"
            ));
        }
    }

    /// A lossless conversion keeps its operand's interval: an unguarded `u8`
    /// widened to `u32` is reported over `0..=255`, not over the whole of the
    /// target.
    #[test]
    fn a056_lossless_conversion_keeps_the_source_interval() {
        assert_eq!(
            a056_findings(
                "pub fn f(i: u8) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[i as u32]; }"
            ),
            vec![unproven(None, 0, 255)]
        );
        assert_eq!(
            a056_findings(
                "pub fn f(i: u16) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[i as u32]; }"
            ),
            vec![unproven(None, 0, 65_535)]
        );
        assert_eq!(
            a056_findings(
                "pub fn f(i: i8) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; return a[i as i32]; }"
            ),
            vec![unproven(None, -128, 127)]
        );
        assert_proven(
            "pub fn f(i: u8) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i < 4 { r = a[i as u32]; } return r; }",
        );
    }

    /// An unguarded 128-bit parameter can be any value of its type, so a
    /// conversion from one can be any value of its target, whether it traps on
    /// what does not fit or wraps it: the access it indexes is reported over the
    /// whole target (#559).
    #[test]
    fn a056_a_conversion_from_an_unguarded_128_bit_value_is_the_whole_target() {
        for mode in ["", "wrapping"] {
            assert_eq!(
                a056_findings(&format!(
                    "pub fn f(i: u128) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                     return a[{mode}(i as u32)]; }}"
                )),
                vec![unproven(None, 0, U32_MAX)],
                "u128 to u32 under `{mode}`"
            );
            assert_eq!(
                a056_findings(&format!(
                    "pub fn f(i: i128) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                     return a[{mode}(i as i32)]; }}"
                )),
                vec![unproven(None, I32_MIN, I32_MAX)],
                "i128 to i32 under `{mode}`"
            );
            assert_eq!(
                a056_findings(&format!(
                    "pub fn f(i: u128) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                     return a[{mode}(i as u8) as u32]; }}"
                )),
                vec![unproven(None, 0, 255)],
                "u128 to u8, widened to u32, under `{mode}`"
            );
        }
    }

    /// A guard on the 128-bit value bounds its conversion, just as a guard on
    /// the converted local bounds that local (#571).
    #[test]
    fn a056_a_guard_proves_the_128_bit_source_and_the_converted_local() {
        for guard in ["i < 4", "i <= 3", "!(i >= 4)"] {
            assert_proven(&format!(
                "pub fn f(i: u128) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if {guard} {{ r = a[i as u32]; }} return r; }}"
            ));
        }
        assert_proven(
            "pub fn f(i: i128) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             if i >= 0 && i < 4 { r = a[i as u32]; } return r; }",
        );
        assert_eq!(
            a056_findings(
                "pub fn f(i: u128) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
                 if i < 5 { r = a[i as u32]; } return r; }"
            ),
            vec![unproven(None, 0, 4)],
            "a guard one past the last element bounds the index without proving it"
        );
        assert_proven(
            "pub fn f(i: u128) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             let j: u32 = i as u32; if j < 4 { r = a[j]; } return r; }",
        );
        assert_proven(
            "pub fn f(i: i128) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; let mut r: i32 = -1; \
             let j: i32 = wrapping(i as i32); if j >= 0 && j < 4 { r = a[j]; } return r; }",
        );
    }

    /// `body` in a function whose only parameter is `param`, with an array `a` of
    /// `length` elements to index and an `r` to read them into.
    fn indexing(param: &str, length: usize, body: &str) -> String {
        let elements = vec!["1"; length].join(", ");
        format!(
            "pub fn f({param}) -> i32 {{ let a: [i32; {length}] = [{elements}]; \
             let mut r: i32 = -1; {body} return r; }}"
        )
    }

    /// An `i128` guarded only from above may be negative, which a conversion to
    /// a signed index keeps; guarded at both ends it is proven.
    #[test]
    fn a056_an_i128_converted_to_a_signed_index_needs_both_bounds() {
        assert_eq!(
            a056_findings(&indexing("x: i128", 4, "if x < 4 { r = a[x as i32]; }")),
            vec![unproven(None, I32_MIN, 3)]
        );
        assert_proven(&indexing(
            "x: i128",
            4,
            "if x >= 0 && x < 4 { r = a[x as i32]; }",
        ));
    }

    /// The operand of a 128-bit remainder, mask or shift needs no guard: the
    /// constant alone bounds the result, which is reported exactly when the array
    /// is too short for it.
    #[test]
    fn a056_128_bit_remainder_mask_and_shift_indices_are_proven() {
        for index in ["n % 8", "n & 7", "n >> 125"] {
            assert_proven(&indexing(
                "n: u128",
                8,
                &format!("r = a[({index}) as u32];"),
            ));
        }
        for (index, hi) in [("n % 9", 8), ("n & 8", 8), ("n >> 124", 15)] {
            assert_eq!(
                a056_findings(&indexing(
                    "n: u128",
                    8,
                    &format!("r = a[({index}) as u32];")
                )),
                vec![unproven(None, 0, hi)],
                "{index}"
            );
        }
    }

    /// A shift by 64 leaves the high word and one by 127 the top bit alone.
    #[test]
    fn a056_a_128_bit_shift_by_a_word_or_to_the_top_bit_keeps_its_exact_bounds() {
        let top_bit = "r = a[(n >> 127) as u32];";
        assert_proven(&indexing("n: u128", 2, top_bit));
        assert_eq!(
            a056_findings(&indexing("n: u128", 1, top_bit)),
            vec![unproven(None, 0, 1)]
        );
        assert_eq!(
            a056_findings(&indexing("n: u128", 4, "r = a[(n >> 64) as u32];")),
            vec![unproven(None, 0, U32_MAX)],
            "the high word holds any `u64`"
        );
        for ty in ["u128", "i128"] {
            let guarded = |length| {
                indexing(
                    &format!("n: {ty}"),
                    length,
                    &format!("if n >= 0 && n < {} {{ r = a[(n >> 64) as u32]; }}", 1_u128 << 66),
                )
            };
            assert_proven(&guarded(4));
            assert_eq!(
                a056_findings(&guarded(3)),
                vec![unproven(None, 0, 3)],
                "{ty}"
            );
        }
    }

    #[test]
    fn a056_a_128_bit_counting_loop_is_proven() {
        for ty in ["u128", "i128"] {
            assert_proven(&indexing(
                "",
                4,
                &format!("let mut i: {ty} = 0; loop i < 4 {{ r = a[i as u32]; i = i + 1; }}"),
            ));
            assert_eq!(
                a056_findings(&indexing(
                    "",
                    4,
                    &format!("let mut i: {ty} = 0; loop i < 4 {{ i = i + 1; r = a[i as u32]; }}"),
                )),
                vec![unproven(None, 1, 4)],
                "{ty}"
            );
        }
    }

    /// A bound that moves in a loop is widened to its type's limit, so an index
    /// that enters the loop below the bound the loop settles at is unproven,
    /// while one that enters at it is proven. A 128-bit source behaves as a `u64`
    /// one does; a guard at the use proves either.
    #[test]
    fn a056_an_index_a_loop_moves_past_its_entry_bound_is_unproven() {
        for ty in ["u64", "u128"] {
            let source = |entry: u32, read: &str| {
                indexing(
                    &format!("n: {ty}"),
                    8,
                    &format!(
                        "let mut slot: u32 = ((n % {entry}) as u32) % 8; let mut left: i32 = 9; \
                         loop left > 0 {{ {read} slot = (slot + 3) % 8; left = left - 1; }}"
                    ),
                )
            };
            assert_eq!(
                a056_findings(&source(4, "r = a[slot];")),
                vec![unproven(Some("slot"), 0, U32_MAX)],
                "{ty}"
            );
            assert_proven(&source(8, "r = a[slot];"));
            assert_proven(&source(4, "if slot < 8 { r = a[slot]; }"));
        }
    }

    /// No condition narrows a field, at 128 bits either; a local bound to it is
    /// narrowed.
    #[test]
    fn a056_a_guarded_128_bit_field_is_rejected_until_bound_to_a_local() {
        for ty in ["u128", "i128"] {
            let with_field = |body: &str| {
                format!("struct S {{ f: {ty}; }} {}", indexing("s: S", 4, body))
            };
            assert_eq!(
                a056_findings(&with_field(
                    "if s.f >= 0 && s.f < 4 { r = a[s.f as u32]; }"
                )),
                vec![unproven(None, 0, U32_MAX)],
                "{ty}"
            );
            assert_proven(&with_field(&format!(
                "let k: {ty} = s.f; if k >= 0 && k < 4 {{ r = a[k as u32]; }}"
            )));
        }
    }

    /// `x >= 10` puts no lower bound on `wrapping(x + 1)` or `wrapping(x * 2)`:
    /// both are zero for some large `x`. A guard that only a wrapped result
    /// passes is therefore passed on some run, and the access under it is not
    /// dead code.
    #[test]
    fn a056_a_128_bit_result_that_may_wrap_keeps_no_lower_bound() {
        for (sum, limit) in [("x + 1", 11), ("x * 2", 20)] {
            let source = |length| {
                indexing(
                    "x: u128",
                    length,
                    &format!(
                        "if x >= 10 {{ let j: u128 = wrapping({sum}); \
                         if j < {limit} {{ r = a[j as u32]; }} }}"
                    ),
                )
            };
            assert_eq!(
                a056_findings(&source(4)),
                vec![unproven(None, 0, limit - 1)],
                "wrapping({sum})"
            );
            assert_proven(&source(20));
        }
    }

    /// Offsetting a possibly wrapped result back down must not prove the index
    /// from the bound the operand had before it wrapped.
    #[test]
    fn a056_an_offset_from_a_wrapped_128_bit_result_is_unproven() {
        assert_eq!(
            a056_findings(&indexing(
                "x: u128",
                4,
                "if x >= 10 { let j: u128 = wrapping(x + 1); \
                 if j < 15 { r = a[wrapping(wrapping(j - 11) as u32)]; } }",
            )),
            vec![unproven(None, 0, U32_MAX)]
        );
    }

    /// A condition on a checked `x + c` or `c - x` bounds `x`, up to the last
    /// value a `u128` holds. The same condition on a wrapping sum does not.
    #[test]
    fn a056_a_condition_on_a_checked_128_bit_offset_bounds_the_operand() {
        let max = u128::MAX;
        for (guard, hi) in [
            ("x + 5 < 9".to_string(), 3),
            ("x + 5 < 10".to_string(), 4),
            (format!("x + {} > 0", max - 3), 3),
            (format!("x + {} > 0", max - 4), 4),
            (format!("{max} - x > {}", max - 4), 3),
            (format!("{max} - x >= {}", max - 4), 4),
        ] {
            let findings = a056_findings(&indexing(
                "x: u128",
                4,
                &format!("if {guard} {{ r = a[x as u32]; }}"),
            ));
            let expected = if hi < 4 {
                Vec::new()
            } else {
                vec![unproven(None, 0, hi)]
            };
            assert_eq!(findings, expected, "{guard}");
        }
        assert_eq!(
            a056_findings(&indexing(
                "x: u128",
                4,
                "if wrapping(x + 5) < 9 { r = a[x as u32]; }"
            )),
            vec![unproven(None, 0, U32_MAX)]
        );
    }

    /// A module constant no `i128` holds bounds a value from below, and the
    /// distance to it from above.
    #[test]
    fn a056_a_module_constant_past_i128_max_proves_an_index() {
        let from_the_end = |guard: &str| {
            format!(
                "const N: u128 = {}; {}",
                u128::MAX,
                indexing(
                    "x: u128",
                    4,
                    &format!("if {guard} {{ r = a[(N - x) as u32]; }}")
                )
            )
        };
        assert_proven(&from_the_end("x > N - 4"));
        assert_proven(&from_the_end("N - x < 4"));
        assert_eq!(
            a056_findings(&from_the_end("x >= N - 4")),
            vec![unproven(None, 0, 4)]
        );
    }

    /// Under `x >= 10` the branch `x < 10` is dead, although the converted
    /// local's own guard would bound the access in it, so that access keeps its
    /// runtime guard like any other no run reaches. The branch `x > 10` is live,
    /// and the same access in it is handed over as proven.
    #[test]
    fn a056_does_not_hand_an_access_a_128_bit_guard_makes_unreachable_to_codegen() {
        let source = |ty: &str, inner: &str| {
            indexing(
                &format!("x: {ty}"),
                4,
                &format!(
                    "if x >= 10 {{ if {inner} {{ let j: u32 = wrapping(x as u32); \
                     if j < 4 {{ r = a[j]; }} }} }}"
                ),
            )
        };
        for ty in ["u128", "i128"] {
            assert_eq!(proven_in_bounds(&source(ty, "x > 10")), vec!["a[j]"], "{ty}");
            assert!(proven_in_bounds(&source(ty, "x < 10")).is_empty(), "{ty}");
        }
    }

    /// A 128-bit index is A019's, and A056 neither reports it nor stops on it.
    #[test]
    fn a056_leaves_a_128_bit_index_to_a019() {
        for ty in ["u128", "i128"] {
            assert_eq!(
                a056_findings(&format!(
                    "pub fn f(i: {ty}) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; return a[i]; }}"
                )),
                Vec::<Unproven>::new(),
                "{ty}"
            );
        }
    }
}
