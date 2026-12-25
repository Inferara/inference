/// Integration tests for analysis rule A031.
///
/// - A031: UnsupportedCompoundReturnExpression -- compound-returning functions must use simple return forms
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::build_ast;
    use inference_analysis::errors::{AnalysisDiagnostic, AnalysisErrors, AnalysisResult};
    use inference_type_checker::typed_context::TypedContext;

    fn type_check(source: &str) -> TypedContext {
        let arena = build_ast(source.to_string());
        inference_type_checker::TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed for analysis test input")
            .typed_context()
    }

    fn analyze(source: &str) -> Result<AnalysisResult, AnalysisErrors> {
        let ctx = type_check(source);
        inference_analysis::analyze(&ctx)
    }

    #[allow(dead_code)]
    fn expect_errors(source: &str) -> Vec<AnalysisDiagnostic> {
        analyze(source)
            .expect_err("expected analysis errors but got Ok")
            .errors()
            .to_vec()
    }

    // --- A031: Unsupported compound return expression ---

    #[test]
    fn a031_identifier_return_accepted() {
        let source = r#"
            fn make_arr() -> [i32; 3] {
                let arr: [i32; 3] = [1, 2, 3];
                return arr;
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "identifier return should be accepted: {result:?}");
    }

    #[test]
    fn a031_array_literal_return_accepted() {
        let source = r#"
            fn make_arr() -> [i32; 3] {
                return [1, 2, 3];
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "literal return should be accepted: {result:?}");
    }

    #[test]
    fn a031_struct_literal_return_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn make() -> Point {
                return Point { x: 1, y: 2 };
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "struct literal return should be accepted: {result:?}");
    }

    #[test]
    fn a031_function_call_return_accepted() {
        let source = r#"
            fn inner() -> [i32; 3] {
                return [1, 2, 3];
            }
            fn outer() -> [i32; 3] {
                return inner();
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "function call return should be accepted: {result:?}");
    }

    #[test]
    fn a031_member_access_return_accepted() {
        let source = r#"
            struct HasArr { arr: [i32; 3]; val: i32; }
            fn get_arr(s: HasArr) -> [i32; 3] {
                return s.arr;
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "member access return should be accepted: {result:?}");
    }

    #[test]
    fn a031_array_index_return_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn get_first(pts: [Point; 3]) -> Point {
                return pts[0];
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "array index return should be accepted: {result:?}");
    }

    #[test]
    fn a031_struct_identifier_return_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn make() -> Point {
                let a: Point = Point { x: 1, y: 2 };
                return a;
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "identifier struct return should be accepted: {result:?}");
    }

    #[test]
    fn a031_scalar_return_not_checked() {
        let source = r#"
            fn add(a: i32, b: i32) -> i32 {
                return a + b;
            }
            fn main() -> i32 { return add(1, 2); }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "scalar return should not be checked by A031: {result:?}");
    }

    #[test]
    fn a031_rule_id_is_a031() {
        let diag = AnalysisDiagnostic::UnsupportedCompoundReturnExpression {
            location: inference_ast::nodes::Location {
                offset_start: 0,
                offset_end: 0,
                start_line: 1,
                start_column: 1,
                end_line: 1,
                end_column: 1,
            },
        };
        assert_eq!(diag.rule_id(), "A031");
    }

    #[test]
    fn a031_error_message() {
        let diag = AnalysisDiagnostic::UnsupportedCompoundReturnExpression {
            location: inference_ast::nodes::Location {
                offset_start: 0,
                offset_end: 0,
                start_line: 1,
                start_column: 1,
                end_line: 1,
                end_column: 1,
            },
        };
        let msg = diag.to_string();
        assert!(msg.contains("compound-returning function"), "message should mention compound-returning: {msg}");
        assert!(msg.contains("temporary variable"), "message should suggest temporary: {msg}");
    }

    #[test]
    fn a031_return_in_if_else_checked() {
        let source = r#"
            fn pick(flag: bool) -> [i32; 3] {
                let a: [i32; 3] = [1, 2, 3];
                let b: [i32; 3] = [4, 5, 6];
                if flag {
                    return a;
                } else {
                    return b;
                }
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "identifier returns in if/else should be accepted: {result:?}");
    }

    #[test]
    fn a031_void_function_not_checked() {
        let source = r#"
            fn noop() {
                return;
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "void function should not be checked by A031: {result:?}");
    }

    #[test]
    fn a031_method_compound_return_checked() {
        let source = r#"
            struct Point {
                x: i32;
                y: i32;
                fn origin() -> Point {
                    return Point { x: 0, y: 0 };
                }
            }
            fn main() -> i32 { return 0; }
        "#;
        let result = analyze(source);
        assert!(result.is_ok(), "method with compound return literal should be accepted: {result:?}");
    }

    #[test]
    fn a031_uzumaki_return_in_compound_function_rejected() {
        let source = r#"
            fn make() -> [i32; 3] {
                forall {
                    return @;
                }
                return [0, 0, 0];
            }
            fn main() -> i32 { return 0; }
        "#;
        let errors = expect_errors(source);
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::UnsupportedCompoundReturnExpression { .. })),
            "uzumaki as return expr in compound-returning function should be rejected by A031, got: {errors:?}"
        );
    }

    fn analyze_files(files: &[(Vec<&str>, &str)]) -> Result<AnalysisResult, AnalysisErrors> {
        let ctx = crate::utils::try_type_check_multi_file(files)
            .expect("type checking should succeed for analysis test input");
        inference_analysis::analyze(&ctx)
    }

    /// The A031 findings for a multi-file program, each as the text it points
    /// at in `reported_in`, the source of the file the findings belong to.
    fn a031_in(files: &[(Vec<&str>, &str)], reported_in: &str) -> Vec<String> {
        match analyze_files(files) {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .errors()
                .iter()
                .filter(|e| e.rule_id() == "A031")
                .map(|e| {
                    let at = e.location();
                    reported_in[at.offset_start as usize..at.offset_end as usize].to_string()
                })
                .collect(),
        }
    }

    const MAIN: &str = "use lib::geom::{Point, passthrough}; \
                        pub fn main() -> i32 { let p: Point = Point { x: 7 }; \
                        let q: Point = passthrough(p); return q.x; }";

    /// A struct declared in an imported file is a compound return type there as
    /// it is in the entry file, so the unsupported return form is refused by
    /// A031 and never reaches code generation (#391).
    #[test]
    fn a031_sees_a_struct_return_type_in_an_imported_file() {
        let geom = "pub struct Point { x: i32; } \
                    pub fn passthrough(p: Point) -> Point { return (p); }";
        let found = a031_in(&[(vec![], MAIN), (vec!["lib", "geom"], geom)], geom);
        assert_eq!(found, ["(p)"]);
    }

    /// The same for a method of the imported file's struct, and for a return
    /// type written as a `::`-qualified path.
    #[test]
    fn a031_sees_a_struct_return_type_in_a_method_and_through_a_path() {
        let geom = "pub struct Point { x: i32; fn same(self) -> Point { return (self); } } \
                    pub fn passthrough(p: Point) -> Point { return p; }";
        let found = a031_in(&[(vec![], MAIN), (vec!["lib", "geom"], geom)], geom);
        assert_eq!(found, ["(self)"]);

        let entry = "use lib::geom; \
                     fn relay(p: geom::Point) -> geom::Point { return (p); } \
                     pub fn main() -> i32 { return 0; }";
        let geom = "pub struct Point { x: i32; }";
        let found = a031_in(&[(vec![], entry), (vec!["lib", "geom"], geom)], entry);
        assert_eq!(found, ["(p)"]);
    }

    /// The supported forms stay accepted in an imported file.
    #[test]
    fn a031_accepts_a_supported_return_in_an_imported_file() {
        let geom = "pub struct Point { x: i32; } \
                    pub fn passthrough(p: Point) -> Point { return p; }";
        let result = analyze_files(&[(vec![], MAIN), (vec!["lib", "geom"], geom)]);
        assert!(result.is_ok(), "{result:?}");
    }
}
