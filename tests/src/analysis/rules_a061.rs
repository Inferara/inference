/// Integration tests for analysis rule A061.
///
/// - A061: `CallInCompoundComparison` — the right operand of a struct or array
///   `==`/`!=` contains no call, because the call would run after the left
///   operand is named and before its bytes are compared.
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::build_ast;
    use inference_type_checker::TypeCheckerBuilder;

    const PRELUDE: &str = "\
struct Pair { x: i32; y: i32; }
enum Color { Red, Blue }
fn pick(xs: [i32; 2]) -> i32 { return xs[0]; }
fn zero() -> i32 { return 0; }
";

    /// Every error the analysis reports for a function body: the rule and the
    /// source text it points at.
    fn findings(body: &str) -> Vec<(&'static str, String)> {
        let source = format!("{PRELUDE}pub fn f() -> bool {{ {body} }}");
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
                    (e.rule_id(), text.to_string())
                })
                .collect(),
        }
    }

    const ARRAYS: &str = "let a: [i32; 2] = [1, 2]; let rows: [[i32; 2]; 2] = [[1, 2], [7, 2]];";
    const PAIRS: &str = "let p: Pair = Pair { x: 1, y: 2 }; let ps: [Pair; 2] = [p, p];";

    /// The shape of the report: the index of the right operand calls a
    /// function that is handed the left operand.
    #[test]
    fn a061_refuses_a_call_in_the_right_operand_of_a_compound_comparison() {
        for (body, at) in [
            (format!("{ARRAYS} return a == rows[pick(a) & 1];"), "pick(a)"),
            (format!("{ARRAYS} return a != rows[pick(a) & 1];"), "pick(a)"),
            (format!("{ARRAYS} return a == rows[(zero() + 1) & 1];"), "zero()"),
            (format!("{PAIRS} return p == ps[zero() & 1];"), "zero()"),
            (format!("{PAIRS} return p != ps[zero() & 1];"), "zero()"),
            (format!("{ARRAYS} let same: bool = a == rows[zero() & 1]; return same;"), "zero()"),
            (format!("{ARRAYS} if a == rows[zero() & 1] {{ return true; }} return false;"), "zero()"),
        ] {
            assert_eq!(findings(&body), [("A061", at.to_string())], "{body}");
        }
    }

    #[test]
    fn a061_names_the_operator_and_the_repair() {
        let source = format!(
            "{PRELUDE}pub fn f() -> bool {{ {ARRAYS} return a != rows[zero() & 1]; }}"
        );
        let ctx = TypeCheckerBuilder::build_typed_context(build_ast(source))
            .unwrap()
            .typed_context();
        let errors = inference_analysis::analyze(&ctx).unwrap_err();
        let message = errors.errors()[0].to_string();
        assert!(message.contains("struct or array `!=`"), "{message}");
        assert!(message.contains("bind the call's result with `let`"), "{message}");
    }

    /// What the message asks for is accepted, and so is everything that has no
    /// window between naming the left operand and comparing it.
    #[test]
    fn a061_accepts_comparisons_with_no_call_in_the_right_operand() {
        for body in [
            // The repair: the call runs before the comparison names anything.
            format!("{ARRAYS} let row: i32 = pick(a) & 1; return a == rows[row];"),
            // No call at all.
            format!("{ARRAYS} return a == rows[1];"),
            format!("{PAIRS} return p == ps[0] && p != ps[1];"),
            // A call in the left operand runs before either operand is read.
            format!("{ARRAYS} return rows[pick(a) & 1] == a;"),
            // A scalar comparison holds its left operand as a value already.
            format!("{ARRAYS} return a[0] == pick(a) + 1;"),
            format!("{ARRAYS} return a[0] != zero();"),
            // An enum is its tag, a scalar.
            "let c: Color = Color::Red; let cs: [Color; 2] = [Color::Red, Color::Blue]; \
             return c == cs[zero() & 1];"
                .to_string(),
            // A call beside the comparison is not inside its right operand.
            format!("{ARRAYS} return a == rows[0] && zero() == 0;"),
        ] {
            assert_eq!(findings(&body), [], "{body}");
        }
    }
}
