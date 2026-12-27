/// A module-scope `const` initializer is an expression context every analysis
/// expression rule visits (#529).
///
/// Each case writes one expression twice — in a function body and as a module
/// constant's initializer — and asserts the same rule reports both, at the
/// expression itself. Before #529 only A046, A053 and A054 visited an
/// initializer, so the others accepted there what they refused in a body.
#[cfg(test)]
mod const_initializer_rules_tests {
    use crate::utils::build_ast;
    use inference_analysis::errors::AnalysisDiagnostic;

    /// Every finding of `source`: its rule, and the line and column it is at.
    fn findings(source: &str) -> Vec<(&'static str, u32, u32)> {
        let ctx = inference_type_checker::TypeCheckerBuilder::build_typed_context(build_ast(
            source.to_string(),
        ))
        .unwrap_or_else(|e| panic!("type checking should succeed for {source:?}: {e:?}"))
        .typed_context();
        match inference_analysis::analyze(&ctx) {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .errors()
                .iter()
                .map(|e: &AnalysisDiagnostic| {
                    let location = e.location();
                    (e.rule_id(), location.start_line, location.start_column)
                })
                .collect(),
        }
    }

    /// Asserts `rule` reports `expr` both as the value of a `let` in a body and
    /// as a module constant's initializer, at the column `expr` starts at plus
    /// `offset`, and that it reports it exactly once in each.
    fn assert_same_rule_in_both(rule: &str, prelude: &str, ty: &str, expr: &str, offset: u32) {
        let lead = format!("const X: {ty} = ");
        let prelude = if prelude.is_empty() {
            String::new()
        } else {
            format!("{prelude}\n")
        };
        let in_initializer = format!("{prelude}{lead}{expr};");
        let body_lead = format!("pub fn f() {{ let x: {ty} = ");
        let in_body = format!("{prelude}{body_lead}{expr}; }}");
        let line = u32::try_from(prelude.lines().count()).expect("a short prelude") + 1;
        for (source, lead) in [(&in_body, &body_lead), (&in_initializer, &lead)] {
            let column = u32::try_from(lead.len()).expect("a short line") + 1 + offset;
            let of_rule: Vec<_> = findings(source)
                .into_iter()
                .filter(|(id, ..)| *id == rule)
                .collect();
            assert_eq!(
                of_rule,
                [(rule, line, column)],
                "{rule} must report `{expr}` once, at the expression, in: {source}"
            );
        }
    }

    const TABLE: &str = "const T: [i32; 4] = [1, 2, 3, 4];\nconst K: i64 = 2;";

    #[test]
    fn a033_combined_unary_operators() {
        assert_same_rule_in_both("A033", "", "i32", "- -42", 0);
    }

    #[test]
    fn a019_a_64_bit_array_index() {
        assert_same_rule_in_both("A019", TABLE, "i32", "T[K]", 0);
    }

    #[test]
    fn a022_a_literal_out_of_range() {
        assert_same_rule_in_both("A022", "", "u8", "300", 0);
        assert_same_rule_in_both("A022", "", "i8", "1 + 200", 4);
    }

    /// Not a regression test for this fix: A046 reported a detached minus in an
    /// initializer before it, and this passes with the fix reverted. It is here
    /// so the table of rules in both positions is complete, and so the two
    /// positions keep agreeing if A046's own reach changes.
    #[test]
    fn a046_a_detached_minus() {
        assert_same_rule_in_both("A046", "", "i32", "- 5", 0);
    }

    /// A detached minus over a literal out of range is A046's alone in an
    /// initializer too: A022 steps aside for it, and the evaluator no longer
    /// adds a message of its own.
    #[test]
    fn a046_owns_a_detached_minimum_in_an_initializer() {
        let found = findings("const X: i8 = - 128;");
        assert_eq!(found, [("A046", 1, 15)]);
    }

    /// A clean initializer draws nothing from the rules that now visit it.
    #[test]
    fn a_constant_expression_draws_no_finding() {
        let source = "const T: [i32; 4] = [1, 2, 3, 4];\n\
                      const A: i32 = T[2] + (1 << 3) - -4;\n\
                      const B: u8 = 255;\n\
                      pub fn f() -> i32 { return A + T[0]; }\n\
                      pub fn g() -> u8 { return B; }";
        assert_eq!(findings(source), []);
    }
}
