/// Integration tests for analysis rule A059.
///
/// - A059: `ConversionAlwaysTraps` — a checked `as` conversion that can lose a
///   value, whose operand folds to a constant outside the target, is rejected,
///   because such a conversion traps on every run that reaches it.
///
/// The rule shares A052's walk and fold, so the interplay cases matter as much
/// as the findings: one mistake must produce one diagnostic, from the rule
/// whose sentence describes it.
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::{AnalysisMode, CodegenAttempt, build_ast, codegen_attempt};
    use inference_analysis::errors::AnalysisDiagnostic;
    use inference_type_checker::type_info::NumberType;
    use inference_type_checker::typed_context::TypedContext;

    fn type_check(source: &str) -> TypedContext {
        let arena = build_ast(source.to_string());
        inference_type_checker::TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed for analysis test input")
            .typed_context()
    }

    /// Every diagnostic the analysis reports, as `(rule id, message)`.
    fn findings(source: &str) -> Vec<(&'static str, String)> {
        match inference_analysis::analyze(&type_check(source)) {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .errors()
                .iter()
                .map(|e: &AnalysisDiagnostic| (e.rule_id(), e.to_string()))
                .collect(),
        }
    }

    /// The rule ids of every error, in report order.
    fn rule_ids(source: &str) -> Vec<&'static str> {
        findings(source).into_iter().map(|(id, _)| id).collect()
    }

    /// One A059 finding's fields, with the source text its location covers.
    #[derive(Debug, PartialEq, Eq)]
    struct Finding {
        expression: String,
        operand_source: String,
        value: i128,
        from: NumberType,
        to: NumberType,
        wrapped: i128,
        located: String,
    }

    fn a059_findings(source: &str) -> Vec<Finding> {
        let Err(errors) = inference_analysis::analyze(&type_check(source)) else {
            return Vec::new();
        };
        errors
            .errors()
            .iter()
            .filter_map(|diagnostic| match diagnostic {
                AnalysisDiagnostic::ConversionAlwaysTraps {
                    expression,
                    operand_source,
                    value,
                    from,
                    to,
                    wrapped,
                    location,
                } => Some(Finding {
                    expression: expression.clone(),
                    operand_source: operand_source.clone(),
                    value: value.to_i128().expect("a folded value fits i128"),
                    from: *from,
                    to: *to,
                    wrapped: wrapped.to_i128().expect("a wrapped value fits i128"),
                    located: source
                        [location.offset_start as usize..location.offset_end as usize]
                        .to_string(),
                }),
                _ => None,
            })
            .collect()
    }

    fn number(name: &str) -> NumberType {
        name.parse().unwrap_or_else(|()| panic!("`{name}` is an integer type"))
    }

    #[test]
    fn a_checked_conversion_of_a_constant_outside_the_target_is_reported() {
        let found = findings("pub fn f() -> u8 { const A: u16 = 300; return A as u8; }");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "A059");
        assert!(
            found[0]
                .1
                .contains("`A as u8` cannot convert its operand to `u8` before the program runs"),
            "{found:?}"
        );
    }

    /// Every class of lossy pair: narrower targets of both signednesses, a
    /// sign change at one width, and a widening that is still lossy because a
    /// negative value has no unsigned counterpart. Each carries the value
    /// Rust's own `as` computes, which is what `wrapping(...)` would return.
    #[test]
    fn every_class_of_lossy_conversion_reports_its_fields() {
        let cases: &[(&str, &str, &str, i128, i128)] = &[
            ("u16", "u8", "300", 300, i128::from(300u16 as u8)),
            ("i32", "u8", "-1", -1, i128::from(-1i32 as u8)),
            ("i32", "i8", "128", 128, i128::from(128i32 as i8)),
            ("i32", "i8", "-129", -129, i128::from(-129i32 as i8)),
            ("u8", "i8", "200", 200, i128::from(200u8 as i8)),
            ("i16", "u16", "-32768", -32768, i128::from(-32768i16 as u16)),
            ("u32", "i32", "2147483648", 2_147_483_648, i128::from(2_147_483_648u32 as i32)),
            ("i64", "u32", "4294967296", 4_294_967_296, i128::from(4_294_967_296i64 as u32)),
            ("i64", "i32", "-2147483649", -2_147_483_649, i128::from(-2_147_483_649i64 as i32)),
            ("u64", "u16", "65536", 65_536, i128::from(65_536u64 as u16)),
            ("u64", "i64", "18446744073709551615", i128::from(u64::MAX), i128::from(u64::MAX as i64)),
            ("i64", "u64", "-1", -1, i128::from(-1i64 as u64)),
            ("i8", "u64", "-1", -1, i128::from(-1i8 as u64)),
            ("i8", "u32", "-128", -128, i128::from(-128i8 as u32)),
            ("i16", "u64", "-2", -2, i128::from(-2i16 as u64)),
            ("i32", "u64", "-2147483648", -2_147_483_648, i128::from(i32::MIN as u64)),
        ];
        for &(from, to, literal, value, wrapped) in cases {
            let source = format!(
                "pub fn f() -> {to} {{ const A: {from} = {literal}; return A as {to}; }}"
            );
            assert_eq!(
                a059_findings(&source),
                vec![Finding {
                    expression: format!("A as {to}"),
                    operand_source: "A".to_string(),
                    value,
                    from: number(from),
                    to: number(to),
                    wrapped,
                    located: format!("A as {to}"),
                }],
                "{source}"
            );
            assert_eq!(rule_ids(&source), vec!["A059"], "{source}");
        }
    }

    #[test]
    fn a_constant_on_the_target_bound_is_not_reported() {
        for (from, to, literal) in [
            ("u16", "u8", "255"),
            ("u16", "u8", "0"),
            ("i32", "i8", "-128"),
            ("i32", "i8", "127"),
            ("u32", "i32", "2147483647"),
            ("i64", "u64", "0"),
            ("i8", "u64", "127"),
            ("u64", "i64", "9223372036854775807"),
            ("i64", "u32", "4294967295"),
        ] {
            let source = format!(
                "pub fn f() -> {to} {{ const A: {from} = {literal}; return A as {to}; }}"
            );
            assert_eq!(findings(&source), Vec::new(), "{source}");
        }
    }

    #[test]
    fn the_message_names_the_value_its_type_the_target_range_and_the_wrapped_answer() {
        let found =
            findings("pub fn f() -> u64 { const A: i8 = -1; return A as u64; }");
        assert_eq!(found.len(), 1, "{found:?}");
        let message = &found[0].1;
        for fragment in [
            "`A as u64` cannot convert its operand to `u64` before the program runs",
            "the operand `A` folds to the constant `-1`, which is a value of `i8`",
            "but outside `0..=18446744073709551615`",
            "a trap it takes on every run that reaches it",
            "write `wrapping(A as u64)`, which computes `18446744073709551615` and does not trap",
        ] {
            assert!(message.contains(fragment), "missing {fragment:?} in {message}");
        }
    }

    #[test]
    fn a_conversion_inside_wrapping_or_of_a_constant_that_fits_is_not_reported() {
        for source in [
            "pub fn f() -> u8 { const A: u16 = 300; return wrapping(A as u8); }",
            "pub fn f() -> u8 { const A: u16 = 255; return A as u8; }",
        ] {
            assert_eq!(findings(source), Vec::new(), "{source}");
        }
    }

    #[test]
    fn a_wrapping_conversion_is_exempt_at_every_lossy_pair_shape() {
        for source in [
            "pub fn f() -> u64 { const A: i8 = -1; return wrapping(A as u64); }",
            "pub fn f() -> i32 { const A: u32 = 4294967295; return wrapping(A as i32); }",
            "pub fn f() -> i8 { const A: i64 = 1000; return wrapping(A as i8); }",
            "pub fn f(x: i32) -> i8 { const A: i64 = 1000; return wrapping(A as i8 + x as i8); }",
        ] {
            assert!(
                !rule_ids(source).contains(&"A059"),
                "{source}: {:?}",
                findings(source)
            );
        }
    }

    #[test]
    fn a_lossless_conversion_is_never_a_candidate() {
        for (from, to, literal) in [
            ("u8", "u16", "255"),
            ("i8", "i64", "-128"),
            ("u32", "u64", "4294967295"),
            ("u32", "i64", "4294967295"),
            ("i16", "i32", "-32768"),
            ("u8", "i16", "255"),
        ] {
            let source = format!(
                "pub fn f() -> {to} {{ const A: {from} = {literal}; return A as {to}; }}"
            );
            assert_eq!(findings(&source), Vec::new(), "{source}");
        }
    }

    #[test]
    fn a_runtime_operand_is_not_folded() {
        for source in [
            "pub fn f(x: u16) -> u8 { return x as u8; }",
            "pub fn f(x: i64) -> u64 { return x as u64; }",
            "pub fn f() -> u8 { let a: u16 = 300; return a as u8; }",
            "pub fn g() -> u16 { return 300; } pub fn f() -> u8 { return g() as u8; }",
            "pub fn f(x: u16) -> u8 { const A: u16 = 300; return (A + x) as u8; }",
        ] {
            assert_eq!(findings(source), Vec::new(), "{source}");
        }
    }

    #[test]
    fn a_conversion_in_a_let_initializer_argument_and_condition_is_reported() {
        for source in [
            "pub fn f() -> u8 { const A: i32 = 256; let b: u8 = A as u8; return b; }",
            "pub fn g(v: u8) -> u8 { return v; } \
             pub fn f() -> u8 { const A: i32 = -3; return g(A as u8); }",
            "pub fn f() -> i32 { const A: i64 = 9999999999; if A as i32 > 0 { return 1; } return 0; }",
            "pub fn f() -> i64 { const A: i32 = 300; return A as u8 as i64; }",
        ] {
            assert_eq!(rule_ids(source), vec!["A059"], "{source}: {:?}", findings(source));
        }
    }

    #[test]
    fn each_failing_step_of_a_conversion_chain_is_its_own_finding_only_once() {
        // `A as i32` holds 300, and `300 as u8` is the step that cannot: one
        // finding, at the outer conversion, measuring the folded inner value.
        let source = "pub fn f() -> u8 { const A: i64 = 300; return A as i32 as u8; }";
        let found = a059_findings(source);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].expression, "A as i32 as u8");
        assert_eq!(found[0].operand_source, "A as i32");
        assert_eq!(found[0].from, NumberType::I32);
        assert_eq!(found[0].value, 300);
        assert_eq!(found[0].wrapped, 44);
        // The inner step traps first; with no value to carry, the outer step is
        // not measured again. Wrapped, the inner step would hand the outer one
        // 300, which `u8` cannot hold either, so a fold that carried a value
        // past a checked trap would report the chain twice.
        let inner_first = "pub fn f() -> u8 { const A: i64 = 4294967596; return A as i32 as u8; }";
        let found = a059_findings(inner_first);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].expression, "A as i32");
    }

    #[test]
    fn a_body_level_constant_whose_initializer_converts_is_reported() {
        let source = "pub fn f() -> u8 { const A: i32 = 1000; const B: u8 = A as u8; return B; }";
        assert_eq!(rule_ids(source), vec!["A059"], "{:?}", findings(source));
    }

    #[test]
    fn an_overflowing_operand_is_a052s_finding_alone() {
        // The sum does not fold, so there is no operand for A059 to measure.
        let source = "pub fn f() -> u8 { const A: i32 = 2147483647; const B: i32 = 1; \
                      return (A + B) as u8; }";
        assert_eq!(rule_ids(source), vec!["A052"], "{:?}", findings(source));
    }

    #[test]
    fn a_wrapped_sum_outside_the_target_is_a059s_finding() {
        let source = "pub fn f() -> u8 { const A: i32 = 2147483647; const B: i32 = 1; \
                      return wrapping(A + B) as u8; }";
        let found = a059_findings(source);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].operand_source, "wrapping(A + B)");
        assert_eq!(found[0].value, i128::from(i32::MIN));
        assert_eq!(found[0].wrapped, 0);
        assert_eq!(rule_ids(source), vec!["A059"]);
        // The same conversion inside the annotation is exempt as a whole.
        let exempt = "pub fn f() -> u8 { const A: i32 = 2147483647; const B: i32 = 1; \
                      return wrapping((A + B) as u8); }";
        assert_eq!(findings(exempt), Vec::new());
    }

    #[test]
    fn an_operation_over_a_trapping_conversion_is_a059s_finding_alone() {
        // `A as u8` traps, so the sum has no folded operand to overflow with.
        let source = "pub fn f() -> u8 { const A: i32 = 300; return (A as u8) + 1; }";
        assert_eq!(rule_ids(source), vec!["A059"], "{:?}", findings(source));
        // Wrapped, `A as u8` is 44 and 44 + 212 overflows `u8`: a fold that
        // carried the wrapped value past the checked trap would add an A052.
        let source = "pub fn f() -> u8 { const A: i32 = 300; const B: u8 = 212; \
                      return (A as u8) + B; }";
        assert_eq!(rule_ids(source), vec!["A059"], "{:?}", findings(source));
    }

    #[test]
    fn a_checked_conversion_inside_wrapping_is_held_to_the_rule() {
        let source = "pub fn f() -> u8 { const A: i32 = 300; return wrapping(checked(A as u8) + 1); }";
        let found = a059_findings(source);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].expression, "A as u8");
        let inner_wrapping =
            "pub fn f() -> u8 { const A: i32 = 300; return checked(wrapping(A as u8) + 1); }";
        assert!(!rule_ids(inner_wrapping).contains(&"A059"), "{:?}", findings(inner_wrapping));
    }

    #[test]
    fn a_specification_body_that_becomes_a_term_is_skipped() {
        // A `forall` body and an unquantified one become obligation terms and
        // are never lowered, so a trap "on every run" is false of them, exactly
        // as for A052.
        for quantifier in ["forall", ""] {
            let source = format!(
                "pub fn main() -> i32 {{ return 0; }}
                 spec S {{
                   fn claim(x: u8) {quantifier} {{
                     const a: i32 = 300;
                     assert(a as u8 == x);
                   }}
                 }}"
            );
            assert!(
                !rule_ids(&source).contains(&"A059"),
                "{quantifier:?}: {:?}",
                findings(&source)
            );
        }
    }

    #[test]
    fn a_retained_specification_body_is_examined() {
        // An `exists` or `unique` body is compiled and run, so its checked
        // conversion traps like any other — the control that keeps the skip
        // above from being a rule that never looks inside a `spec`.
        for quantifier in ["exists", "unique"] {
            let source = format!(
                "pub fn main() -> i32 {{ return 0; }}
                 spec S {{
                   fn claim(lo: i32) {quantifier} {{
                     let n: i32 = @;
                     const a: i32 = 300;
                     assume {{ assert(n >= lo); }}
                     assert(a as u8 == 1);
                   }}
                 }}"
            );
            let found = a059_findings(&source);
            assert_eq!(found.len(), 1, "{quantifier}: {:?}", findings(&source));
            assert_eq!(found[0].expression, "a as u8");
        }
    }

    #[test]
    fn a_module_scope_constant_operand_is_not_folded() {
        // The fold reads the `const` bindings of the function body only, so a
        // module-scope constant operand out of range is not reported; the
        // conversion still traps at run time through its guard. This pins that
        // current behaviour.
        let source = "const A: i32 = 300;\npub fn f() -> u8 { return A as u8; }";
        assert_eq!(findings(source), Vec::new());
    }

    #[test]
    fn a_reported_conversion_is_rejected_before_code_generation() {
        match codegen_attempt(
            "pub fn f() -> u8 { const A: u16 = 300; return A as u8; }",
            AnalysisMode::Run,
        ) {
            CodegenAttempt::Rejected(message) => {
                assert!(message.contains("A059"), "{message}");
            }
            CodegenAttempt::Ok(_) => panic!("A059 is an error and must stop the build"),
            CodegenAttempt::Panicked(payload) => panic!("unexpected panic: {payload}"),
        }
    }

    #[test]
    fn the_diagnostic_carries_its_rule_id_and_location() {
        let source = "pub fn f() -> u8 {\n    const A: u16 = 300;\n    return A as u8;\n}";
        let Err(errors) = inference_analysis::analyze(&type_check(source)) else {
            panic!("A059 must be reported");
        };
        let diagnostic = &errors.errors()[0];
        assert_eq!(diagnostic.rule_id(), "A059");
        let location = diagnostic.location();
        assert_eq!((location.start_line, location.start_column), (3, 12));
        assert_eq!(
            &source[location.offset_start as usize..location.offset_end as usize],
            "A as u8"
        );
    }
}
