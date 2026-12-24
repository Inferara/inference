/// Integration tests for analysis rule A060.
///
/// - A060: `NegatedUzumaki` — a unary operator applied to an `@` draws the same
///   values as the `@`, so `-@`, `~@` and `!@` are refused.
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::build_ast;
    use inference_type_checker::TypeCheckerBuilder;

    /// Every error the analysis reports for a specification body: the rule, the
    /// column it points at, and the message.
    fn findings(quantifier: &str, body: &str) -> Vec<(&'static str, String, String)> {
        let source = format!(
            "struct P {{ x: i64; ok: bool; }} fn id(x: i64) -> i64 {{ return x; }} \
             spec Draws {{ fn f() {quantifier} {{ {body} }} }}"
        );
        let ctx = TypeCheckerBuilder::build_typed_context(build_ast(source.clone()))
            .unwrap_or_else(|e| panic!("{body}: {e}"))
            .typed_context();
        match inference_analysis::analyze(&ctx) {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .errors()
                .iter()
                .map(|e| {
                    let at = e.location();
                    let text = &source[at.offset_start as usize..at.offset_end as usize];
                    (e.rule_id(), text.to_string(), e.to_string())
                })
                .collect(),
        }
    }

    #[test]
    fn a060_refuses_a_unary_operator_on_an_uzumaki_wherever_it_is_written() {
        for (body, at) in [
            ("let n: i64 = -@; assert(n == n);", "-@"),
            ("let n: u8 = ~@; assert(n == n);", "~@"),
            ("let b: bool = !@; assert(b || !b);", "!@"),
            ("let n: i128 = -@; assert(n == n);", "-@"),
            ("let n: i64 = -(@); assert(n == n);", "-(@)"),
            ("let n: i64 = -((@)); assert(n == n);", "-((@))"),
            ("assert(id(-@) == 1);", "-@"),
            ("let n: i64 = 1; assert(n == -@);", "-@"),
            ("let n: i64 = 1 + ~@; assert(n == n);", "~@"),
            ("let p: P = P { x: -@, ok: true }; assert(p.ok);", "-@"),
            ("let a: [i8; 2] = [1, -@]; assert(a[0] == 1);", "-@"),
            ("if !@ { assert(true); }", "!@"),
            ("assert(!@);", "!@"),
            ("assume { assert(!@); } assert(true);", "!@"),
            ("exists { let n: i64 = ~@; assert(n == 1); }", "~@"),
        ] {
            let found = findings("forall", body);
            assert_eq!(found.len(), 1, "{body}: {found:?}");
            assert_eq!((found[0].0, found[0].1.as_str()), ("A060", at), "{body}");
        }
        for quantifier in ["exists", "unique"] {
            let found = findings(quantifier, "let n: i64 = ~@; assert(n == 1);");
            assert_eq!(found.len(), 1, "{quantifier}: {found:?}");
            assert_eq!(found[0].0, "A060", "{quantifier}");
        }
    }

    #[test]
    fn a060_reports_each_occurrence() {
        let found = findings("forall", "assert(!@ || !@);");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|f| f.0 == "A060"), "{found:?}");
    }

    /// The pair of operators is A033's finding and the inner one this rule's.
    #[test]
    fn a060_reports_only_the_operator_applied_to_the_draw() {
        let found = findings("forall", "let n: i64 = -(~@); assert(n == n);");
        let of_a060: Vec<_> = found.iter().filter(|f| f.0 == "A060").collect();
        assert_eq!(of_a060.len(), 1, "{found:?}");
        assert_eq!(of_a060[0].1, "~@");
        assert!(found.iter().any(|f| f.0 == "A033"), "{found:?}");
    }

    #[test]
    fn a060_leaves_every_other_use_of_an_uzumaki_alone() {
        for body in [
            "let n: i64 = @; assert(n == n);",
            "let x: i64 = @; let n: i64 = -x; assert(n == -x);",
            "let b: bool = @; assert(b || !b);",
            "let n: i64 = (@); assert(n == n);",
            "let n: i64 = @ + 1; assert(n == n);",
            "let n: i64 = -1 * @; assert(n == n);",
            "let n: i64 = 0 - @; assert(n == n);",
            "let n: i64 = -(@ + 1); assert(n == n);",
            "let n: i64 = -id(@); assert(n == n);",
            "let m: i64 = 1; assert(!(m == @) || true);",
            "let x: i64 = @; assume { assert(x < 0); } assert(x < 0);",
        ] {
            let found = findings("forall", body);
            assert!(found.is_empty(), "{body}: {found:?}");
        }
    }

    /// The advice is a condition the operator's own type admits.
    #[test]
    fn a060_says_how_to_restrict_the_drawn_value() {
        for (body, op, advice) in [
            ("let n: i64 = -@; assert(n == n);", "-", "`assume { assert(x < 0); }`"),
            ("let n: u8 = ~@; assert(n == n);", "~", "`assume { assert(x > 0); }`"),
            ("assert(!@);", "!", "`assume { assert(x); }`"),
        ] {
            let message = findings("forall", body).remove(0).2;
            let lead = format!("`{op}@` draws the same values as `@`, so the `{op}` changes nothing");
            assert!(message.contains(&lead), "{message}");
            assert!(message.contains(advice), "{message}");
        }
    }
}
