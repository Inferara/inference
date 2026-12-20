/// Integration tests for analysis rules A012-A022.
///
/// These rules were migrated from the type checker to the analysis phase:
/// - A012: CompoundLiteralAsArgument (array and struct)
/// - A014: ArrayUzumakiAsArgument
/// - A015: CompoundLiteralInUnsupportedPosition
/// - A016: CompoundReturnCallInExpressionPosition
/// - A017: CompoundReturnCallInAssignment
/// - A018: MethodCallChainOnCompoundReturn
/// - A019: ArrayIndex64Bit
/// - A022: LiteralOutOfRange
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

    fn expect_errors(source: &str) -> Vec<AnalysisDiagnostic> {
        analyze(source)
            .expect_err("expected analysis errors but got Ok")
            .errors()
            .to_vec()
    }

    // A012: CompoundLiteralAsArgument ---

    #[test]
    fn a012_array_literal_as_argument_rejected() {
        let source = r#"
            fn sum(arr: [i32; 3]) -> i32 { return arr[0]; }
            fn test() -> i32 { return sum([1, 2, 3]); }
        "#;
        let errors = expect_errors(source);
        let has_a012 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Array", .. }));
        assert!(
            has_a012,
            "expected CompoundLiteralAsArgument(Array), got: {errors:?}"
        );
    }

    #[test]
    fn a012_array_variable_as_argument_accepted() {
        let source = r#"
            fn sum(arr: [i32; 3]) -> i32 { return arr[0]; }
            fn test() -> i32 {
                let a: [i32; 3] = [1, 2, 3];
                return sum(a);
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a012 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Array", .. }));
            assert!(
                !has_a012,
                "array variable as argument should NOT trigger A012, got: {errors}"
            );
        }
    }

    #[test]
    fn a013_struct_literal_as_argument_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn takes_point(p: Point) -> i32 { return p.x; }
            fn test() -> i32 { return takes_point(Point { x: 1, y: 2 }); }
        "#;
        let errors = expect_errors(source);
        let has_a013 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Struct", .. }));
        assert!(
            has_a013,
            "expected CompoundLiteralAsArgument(Struct), got: {errors:?}"
        );
    }

    #[test]
    fn a013_struct_variable_as_argument_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn takes_point(p: Point) -> i32 { return p.x; }
            fn test() -> i32 {
                let p: Point = Point { x: 1, y: 2 };
                return takes_point(p);
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a013 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Struct", .. }));
            assert!(
                !has_a013,
                "struct variable as argument should NOT trigger A012, got: {errors}"
            );
        }
    }

    // A014: ArrayUzumakiAsArgument ---

    #[test]
    fn a014_array_uzumaki_as_argument_rejected() {
        let source = r#"
            fn process(arr: [i32; 5]) -> i32 { return arr[0]; }
            pub fn spec() -> i32 { return process(@); }
        "#;
        let errors = expect_errors(source);
        let has_a014 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayUzumakiAsArgument { .. }));
        assert!(
            has_a014,
            "expected ArrayUzumakiAsArgument, got: {errors:?}"
        );
    }

    #[test]
    fn a014_scalar_uzumaki_as_argument_accepted() {
        let source = r#"
            fn identity(x: i32) -> i32 { return x; }
            pub fn spec() -> i32 { return identity(@); }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a014 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::ArrayUzumakiAsArgument { .. }));
            assert!(
                !has_a014,
                "scalar uzumaki as argument should NOT trigger A014, got: {errors}"
            );
        }
    }

    // A015: CompoundLiteralInUnsupportedPosition ---

    #[test]
    fn a015_struct_literal_as_standalone_expression_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn test() { Point { x: 1, y: 2 }; }
        "#;
        let errors = expect_errors(source);
        let has_a015 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. }));
        assert!(
            has_a015,
            "expected CompoundLiteralInUnsupportedPosition, got: {errors:?}"
        );
    }

    #[test]
    fn a015_struct_literal_as_method_receiver_rejected() {
        // A struct literal used directly as a method receiver is an unsupported
        // compound-literal position, so it defers to A015 rather than producing a
        // spurious "method not found" — the method `sum` does exist. The supported
        // form binds the literal to a local first (see
        // `reexport_qualified_struct_literal_method_call_executes` in the codegen
        // multi-file suite).
        let source = r#"
            struct Point {
                x: i32;
                y: i32;
                pub fn sum(self) -> i32 { return self.x + self.y; }
            }
            fn test() -> i32 { return Point { x: 30, y: 12 }.sum(); }
        "#;
        let errors = expect_errors(source);
        let has_a015 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. }));
        assert!(
            has_a015,
            "a struct-literal method receiver must defer to A015, got: {errors:?}"
        );
    }

    #[test]
    fn a015_struct_literal_in_let_binding_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn test() { let p: Point = Point { x: 1, y: 2 }; }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a015 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. })
                });
            assert!(
                !has_a015,
                "struct literal in let binding should NOT trigger A015, got: {errors}"
            );
        }
    }

    #[test]
    fn a015_array_literal_in_const_initializer_accepted() {
        let source = r#"
            fn test() -> i32 {
                const ARR: [i32; 3] = [1, 2, 3];
                return ARR[0];
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a015 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. })
                });
            assert!(
                !has_a015,
                "array literal in const initializer should NOT trigger A015, got: {errors}"
            );
        }
    }

    #[test]
    fn a015_compound_literal_in_forbidden_subposition_of_const_initializer_rejected() {
        // The outer array literal is the const's initializer (allowed position),
        // but the inner `[1, 2, 3]` literals sit as operands of a binary `==`,
        // which the rule treats as a forbidden sub-position. Confirms the
        // ConstDef arm does not accidentally mark *every* nested compound
        // literal as allowed. Mirrors `a015_compound_literal_in_if_condition_rejected`.
        let source = r#"
            fn test() -> bool {
                const R: [bool; 1] = [[1, 2, 3] == [1, 2, 3]];
                return R[0];
            }
        "#;
        let errors = expect_errors(source);
        let has_a015 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. }));
        assert!(
            has_a015,
            "expected CompoundLiteralInUnsupportedPosition for array literal in \
             binary `==` sub-position of a const initializer, got: {errors:?}"
        );
    }

    #[test]
    fn a015_struct_literal_in_const_initializer_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn test() -> i32 {
                const P: Point = Point { x: 1, y: 2 };
                return P.x;
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a015 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. })
                });
            assert!(
                !has_a015,
                "struct literal in const initializer should NOT trigger A015, got: {errors}"
            );
        }
    }

    // A016: CompoundReturnCallInExpressionPosition ---

    #[test]
    fn a016_array_returning_call_as_standalone_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 { make(); return 0; }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition, got: {errors:?}"
        );
    }

    #[test]
    fn a016_array_returning_call_as_argument_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn sum(a: [i32; 3]) -> i32 { return a[0]; }
            fn test() -> i32 { return sum(make()); }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for nested call, got: {errors:?}"
        );
    }

    #[test]
    fn a016_struct_returning_call_as_argument_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn make() -> Point { return Point { x: 1, y: 2 }; }
            fn takes_point(p: Point) -> i32 { return p.x; }
            fn test() -> i32 { return takes_point(make()); }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for struct, got: {errors:?}"
        );
    }

    #[test]
    fn a016_struct_returning_call_as_standalone_rejected() {
        let source = r#"
            struct Point {
                x: i32; y: i32;
                fn new(x: i32, y: i32) -> Point {
                    let p: Point = Point { x: x, y: y };
                    return p;
                }
            }
            fn test() { Point::new(1, 2); }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for standalone, got: {errors:?}"
        );
    }

    #[test]
    fn a016_compound_returning_call_in_let_binding_accepted() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 { let a: [i32; 3] = make(); return a[0]; }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a016 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
                });
            assert!(
                !has_a016,
                "compound call in let binding should NOT trigger A016, got: {errors}"
            );
        }
    }

    #[test]
    fn a016_compound_returning_call_in_return_accepted() {
        let source = r#"
            fn inner() -> [i32; 3] { return [1, 2, 3]; }
            fn outer() -> [i32; 3] { return inner(); }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a016 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
                });
            assert!(
                !has_a016,
                "compound call in return should NOT trigger A016, got: {errors}"
            );
        }
    }

    #[test]
    fn a016_non_compound_returning_call_standalone_accepted() {
        let source = r#"
            fn make() -> i32 { return 42; }
            fn test() -> i32 { make(); return 0; }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a016 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
                });
            assert!(
                !has_a016,
                "non-compound returning standalone call should NOT trigger A016, got: {errors}"
            );
        }
    }

    // A017: CompoundReturnCallInAssignment ---

    #[test]
    fn a017_compound_returning_call_in_assignment_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 {
                let mut a: [i32; 3] = [0, 0, 0];
                a = make();
                return a[0];
            }
        "#;
        let errors = expect_errors(source);
        let has_a017 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundReturnCallInAssignment { .. }));
        assert!(
            has_a017,
            "expected CompoundReturnCallInAssignment, got: {errors:?}"
        );
    }

    #[test]
    fn a017_struct_returning_call_in_assignment_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn make_point(x: i32, y: i32) -> Point {
                return Point { x: x, y: y };
            }
            fn test() {
                let mut p: Point = Point { x: 0, y: 0 };
                p = make_point(1, 2);
            }
        "#;
        let errors = expect_errors(source);
        let has_a017 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundReturnCallInAssignment { .. }));
        assert!(
            has_a017,
            "expected CompoundReturnCallInAssignment for struct, got: {errors:?}"
        );
    }

    #[test]
    fn a017_instance_method_returning_struct_in_assignment_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn translate(self, dx: i32, dy: i32) -> Point {
                    return Point { x: self.x + dx, y: self.y + dy };
                }
            }
            fn test() {
                let mut p: Point = Point { x: 1, y: 2 };
                p = p.translate(5, 3);
            }
        "#;
        let errors = expect_errors(source);
        let has_a017 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundReturnCallInAssignment { .. }));
        assert!(
            has_a017,
            "expected CompoundReturnCallInAssignment for method, got: {errors:?}"
        );
    }

    #[test]
    fn a017_associated_function_returning_struct_in_assignment_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn new(x: i32, y: i32) -> Point {
                    return Point { x: x, y: y };
                }
            }
            fn test() {
                let mut p: Point = Point { x: 0, y: 0 };
                p = Point::new(1, 2);
            }
        "#;
        let errors = expect_errors(source);
        let has_a017 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundReturnCallInAssignment { .. }));
        assert!(
            has_a017,
            "expected CompoundReturnCallInAssignment for assoc fn, got: {errors:?}"
        );
    }

    // A018: MethodCallChainOnCompoundReturn ---

    #[test]
    fn a018_method_chain_on_compound_return_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn translate(self, dx: i32, dy: i32) -> Point {
                    return Point { x: self.x + dx, y: self.y + dy };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                let p: Point = Point { x: 10, y: 20 };
                return p.translate(5, 3).get_x();
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn, got: {errors:?}"
        );
    }

    #[test]
    fn a018_method_chain_on_associated_function_return_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn new(x: i32, y: i32) -> Point {
                    return Point { x: x, y: y };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                return Point::new(1, 2).get_x();
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn for assoc fn, got: {errors:?}"
        );
    }

    /// The rule sees a chain under a conversion: converting the chained
    /// call's result does not hide the chain.
    #[test]
    fn a018_method_chain_under_a_conversion_rejected() {
        let source = "struct Point { x: i32; y: i32; \
                      fn moved(self, dx: i32) -> Point { return Point { x: self.x + dx, y: self.y }; } \
                      fn get_x(self) -> i32 { return self.x; } } \
                      fn test() -> i64 { let p: Point = Point { x: 10, y: 20 }; \
                      return p.moved(5).get_x() as i64; }";
        let errors = expect_errors(source);
        assert!(
            errors.iter().any(|e| matches!(
                e,
                AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }
            )),
            "expected MethodCallChainOnCompoundReturn under the conversion, got: {errors:?}"
        );
    }

    /// A015 sees a struct-literal receiver under a conversion.
    #[test]
    fn a015_struct_literal_receiver_under_a_conversion_rejected() {
        let source = "struct Point { x: i32; y: i32; \
                      pub fn sum(self) -> i32 { return self.x + self.y; } } \
                      fn test() -> i64 { return Point { x: 30, y: 12 }.sum() as i64; }";
        let errors = expect_errors(source);
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. })),
            "expected CompoundLiteralInUnsupportedPosition under the conversion, got: {errors:?}"
        );
    }

    /// A016 sees a compound-returning call passed as an argument to a call
    /// whose result is converted.
    #[test]
    fn a016_compound_returning_call_under_a_conversion_rejected() {
        let source = "struct Point { x: i32; y: i32; } \
                      fn make() -> Point { return Point { x: 1, y: 2 }; } \
                      fn takes_point(p: Point) -> i32 { return p.x; } \
                      fn test() -> i64 { return takes_point(make()) as i64; }";
        let errors = expect_errors(source);
        assert!(
            errors.iter().any(|e| matches!(
                e,
                AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. }
            )),
            "expected CompoundReturnCallInExpressionPosition under the conversion, got: {errors:?}"
        );
    }

    /// A019 reads the index's own type: a 64-bit value converted to `u32` is a
    /// 32-bit index.
    #[test]
    fn a019_a_converted_wide_index_is_accepted() {
        let source = "fn test(i: u64) -> i32 { let a: [i32; 4] = [1, 2, 3, 4]; \
                      let mut r: i32 = 0; if i < 4 { r = a[i as u32]; } return r; }";
        assert!(analyze(source).is_ok(), "{:?}", analyze(source).err());
    }

    // A019: ArrayIndex64Bit ---

    #[test]
    fn a019_i64_array_index_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                let idx: i64 = 0;
                return arr[idx];
            }
        "#;
        let errors = expect_errors(source);
        let has_a019 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayIndex64Bit { .. }));
        assert!(
            has_a019,
            "expected ArrayIndex64Bit for i64, got: {errors:?}"
        );
    }

    #[test]
    fn a019_u64_array_index_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                let idx: u64 = 0;
                return arr[idx];
            }
        "#;
        let errors = expect_errors(source);
        let has_a019 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayIndex64Bit { .. }));
        assert!(
            has_a019,
            "expected ArrayIndex64Bit for u64, got: {errors:?}"
        );
    }

    /// Both 128-bit types are refused as an index in every position an index
    /// is written, reported once per access, as A019 alone: A056 does not
    /// measure an index A019 refuses (#559).
    #[test]
    fn a019_128_bit_array_index_rejected() {
        for ty in ["u128", "i128"] {
            for (position, body) in [
                ("read", "return a[i];"),
                ("store", "a[i] = 7; return 0;"),
                ("nested", "let g: [[i32; 2]; 2] = [[1, 2], [3, 4]]; return g[0][i];"),
                ("condition", "if a[i] > 0 { return 1; } return 0;"),
            ] {
                let source = format!(
                    "fn test(i: {ty}) -> i32 {{ let mut a: [i32; 3] = [1, 2, 3]; {body} }}"
                );
                let errors = expect_errors(&source);
                let ids: Vec<&str> = errors.iter().map(AnalysisDiagnostic::rule_id).collect();
                assert_eq!(ids, ["A019"], "{ty} index, {position}: {errors:?}");
                assert_eq!(
                    errors[0].to_string(),
                    format!("array index must be a 32-bit integer type, found `{ty}`"),
                    "{ty} index, {position}"
                );
            }
        }
    }

    /// A 128-bit value converted to an index type is an ordinary index.
    #[test]
    fn a019_a_converted_128_bit_index_is_accepted() {
        for ty in ["u128", "i128"] {
            let source = format!(
                "fn test(i: {ty}) -> i32 {{ let a: [i32; 4] = [1, 2, 3, 4]; \
                 let j: u32 = wrapping(i as u32); let mut r: i32 = 0; \
                 if j < 4 {{ r = a[j]; }} return r; }}"
            );
            assert!(analyze(&source).is_ok(), "{ty}: {:?}", analyze(&source).err());
        }
    }

    #[test]
    fn a019_i32_array_index_accepted() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                let idx: i32 = 0;
                return arr[idx];
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a019 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::ArrayIndex64Bit { .. }));
            assert!(
                !has_a019,
                "i32 index should NOT trigger A019, got: {errors}"
            );
        }
    }

    // A022: LiteralOutOfRange ---

    /// The A022 findings for a binding of type `ty` initialized with
    /// `literal`, as `(type, min, max)`.
    fn a022_at(ty: &str, literal: &str) -> Vec<(String, String, String)> {
        let source = format!("fn test() {{ let x: {ty} = {literal}; }}");
        match analyze(&source) {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .errors()
                .iter()
                .filter_map(|e| match e {
                    AnalysisDiagnostic::LiteralOutOfRange {
                        type_name, min, max, ..
                    } => Some((type_name.clone(), min.to_string(), max.to_string())),
                    _ => None,
                })
                .collect(),
        }
    }

    const U128_MAX: &str = "340282366920938463463374607431768211455";
    const I128_MAX: &str = "170141183460469231731687303715884105727";
    const I128_MIN: &str = "-170141183460469231731687303715884105728";

    /// The accepted `u128` literals reach its maximum, through the values
    /// past `u64` and past `i128`, and stop exactly there; a negative one is
    /// out of range, glued sign and all.
    #[test]
    fn a022_u128_literals_are_exactly_its_range() {
        for literal in [
            "0",
            "1",
            "18446744073709551615",
            "18446744073709551616",
            I128_MAX,
            "170141183460469231731687303715884105728",
            "340282366920938463463374607431768211454",
            U128_MAX,
        ] {
            assert_eq!(a022_at("u128", literal), vec![], "u128 = {literal}");
        }
        let range = ("u128".to_string(), "0".to_string(), U128_MAX.to_string());
        for literal in [
            "340282366920938463463374607431768211456",
            "999999999999999999999999999999999999999999",
            "-1",
            I128_MIN,
        ] {
            assert_eq!(a022_at("u128", literal), vec![range.clone()], "u128 = {literal}");
        }
    }

    /// `i128` accepts its glued minimum and its maximum and nothing past
    /// either; `2^127`, which `u128` accepts, is one past it.
    #[test]
    fn a022_i128_literals_are_exactly_its_range() {
        for literal in [
            "0",
            "-1",
            "18446744073709551616",
            "-18446744073709551616",
            I128_MAX,
            I128_MIN,
            "-170141183460469231731687303715884105727",
        ] {
            assert_eq!(a022_at("i128", literal), vec![], "i128 = {literal}");
        }
        let range = ("i128".to_string(), I128_MIN.to_string(), I128_MAX.to_string());
        for literal in [
            "170141183460469231731687303715884105728",
            "-170141183460469231731687303715884105729",
            U128_MAX,
            "340282366920938463463374607431768211456",
        ] {
            assert_eq!(a022_at("i128", literal), vec![range.clone()], "i128 = {literal}");
        }
    }

    /// The message states the 128-bit range in full.
    #[test]
    fn a022_128_bit_message_states_the_range() {
        let errors = expect_errors(
            "fn test() { let x: u128 = 340282366920938463463374607431768211456; }",
        );
        let text = errors[0].to_string();
        assert!(
            text.contains(&format!("out of range for type `u128` (valid range: 0..={U128_MAX})")),
            "{text}"
        );
        let errors = expect_errors(
            "fn test() { let x: i128 = -170141183460469231731687303715884105729; }",
        );
        let text = errors[0].to_string();
        assert!(
            text.contains(&format!(
                "out of range for type `i128` (valid range: {I128_MIN}..={I128_MAX})"
            )),
            "{text}"
        );
    }

    /// A literal typed at a narrower width by its position is still measured
    /// at that width when a 128-bit operand is nearby only through a
    /// conversion.
    #[test]
    fn a022_a_literal_beside_a_conversion_to_128_bits_is_measured_at_its_own_type() {
        assert_eq!(
            a022_at("u128", "18446744073709551616"),
            vec![],
            "a value past `u64` is a `u128`"
        );
        let source = "fn test(a: u64) -> u128 { return (a + 18446744073709551616) as u128; }";
        let errors = expect_errors(source);
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { type_name, .. }
                    if type_name == "u64")),
            "the literal is typed by `a`, a `u64`: {errors:?}"
        );
    }

    #[test]
    fn a022_i8_out_of_range() {
        let source = r#"fn test() -> i32 { let x: i8 = 200; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(has_a022, "expected LiteralOutOfRange for i8, got: {errors:?}");
    }

    #[test]
    fn a022_u8_out_of_range() {
        let source = r#"fn test() -> i32 { let x: u8 = 256; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(has_a022, "expected LiteralOutOfRange for u8, got: {errors:?}");
    }

    #[test]
    fn a022_i16_out_of_range() {
        let source = r#"fn test() -> i32 { let x: i16 = 40000; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for i16, got: {errors:?}"
        );
    }

    #[test]
    fn a022_u16_out_of_range() {
        let source = r#"fn test() -> i32 { let x: u16 = 70000; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for u16, got: {errors:?}"
        );
    }

    #[test]
    fn a022_i32_overflow() {
        let source = r#"fn test() -> i32 { let x: i32 = 2147483648; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for i32 overflow, got: {errors:?}"
        );
    }

    #[test]
    fn a022_array_element_out_of_range() {
        let source = r#"fn test() -> i32 { let arr: [u8; 3] = [255, 256, 0]; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for array element, got: {errors:?}"
        );
    }

    #[test]
    fn a022_struct_field_literal_out_of_range() {
        // A struct-literal field is a position where a literal takes the
        // declared field type, so the range check must follow it there too.
        let source =
            r#"struct P { x: u8; } fn test() -> i32 { let p: P = P { x: 300 }; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for struct-literal field, got: {errors:?}"
        );
    }

    #[test]
    fn a022_assign_literal_out_of_range() {
        let source = r#"fn test() -> i32 { let mut x: u8 = 0; x = 256; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for assignment, got: {errors:?}"
        );
    }

    /// The declared return type is what a bare literal operand denotes, so the
    /// range check follows it into the `return` position.
    #[test]
    fn a022_return_literal_out_of_range() {
        let source = r#"fn test() -> u8 { return 300; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for return operand, got: {errors:?}"
        );
    }

    /// A literal operand takes its type from its peer, so a value that does not
    /// fit the peer's width is out of range even though nothing declared the
    /// literal's type.
    #[test]
    fn a022_peer_typed_operand_out_of_range() {
        let source = r#"fn test(x: u8) -> u8 { return x + 300; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for peer-typed operand, got: {errors:?}"
        );
    }

    /// A call argument takes the parameter's declared type, so the range check
    /// follows it there as well.
    #[test]
    fn a022_call_argument_out_of_range() {
        let source = r#"fn take(v: u8) -> u8 { return v; } fn test() -> u8 { return take(300); }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for call argument, got: {errors:?}"
        );
    }

    /// The widened type is equally load-bearing in the accepting direction: a
    /// value that overflows `i32` is in range once the position types it `i64`.
    #[test]
    fn a022_accepts_a_wide_literal_the_position_types_i64() {
        let source = r#"fn test() -> i64 { return 4294967296; }"#;
        let has_a022 = match analyze(source) {
            Ok(_) => false,
            Err(errors) => errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. })),
        };
        assert!(
            !has_a022,
            "a literal typed `i64` by its position is in range"
        );
    }

    /// Every position that fixes a literal's type also decides whether its
    /// value fits, so the range check must reach all of them. One row per
    /// position, each carrying a value that is out of range for `u8`.
    #[test]
    fn a022_fires_in_every_contextual_position() {
        let cases: &[(&str, &str)] = &[
            (
                "member assignment",
                "struct P { x: u8; } fn test() -> i32 { let mut p: P = P { x: 0 }; p.x = 300; return 0; }",
            ),
            (
                "index assignment",
                "fn test() -> i32 { let mut a: [u8; 2] = [0, 0]; a[0] = 300; return 0; }",
            ),
            (
                "nested array element",
                "fn test() -> i32 { let g: [[u8; 2]; 2] = [[300, 0], [0, 0]]; return 0; }",
            ),
            (
                "parenthesized",
                "fn test() -> i32 { let x: u8 = (300); return 0; }",
            ),
            (
                "bitwise complement",
                "fn test() -> i32 { let x: u8 = ~300; return 0; }",
            ),
            (
                "both operands literal",
                "fn test() -> i32 { let x: u8 = 300 + 1; return 0; }",
            ),
            (
                "peer on the left",
                "fn test(v: u8) -> i32 { let x: u8 = 300 + v; return 0; }",
            ),
            (
                "method argument",
                "struct P { x: u8; fn keep(self, v: u8) -> u8 { return v; } } \
                 fn test() -> i32 { let p: P = P { x: 0 }; let y: u8 = p.keep(300); return 0; }",
            ),
            (
                "associated function argument",
                "struct P { x: u8; fn make(v: u8) -> P { return P { x: v }; } } \
                 fn test() -> i32 { let p: P = P::make(300); return 0; }",
            ),
        ];
        for (position, source) in cases {
            let errors = expect_errors(source);
            let has_a022 = errors
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
            assert!(
                has_a022,
                "expected LiteralOutOfRange in {position} position, got: {errors:?}"
            );
        }
    }

    #[test]
    fn a022_constant_out_of_range() {
        let source = r#"fn test() -> i32 { const x: u8 = 300; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for constant, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_i32() {
        let source =
            r#"fn test() -> i32 { let x: i32 = 99999999999999999999999999999999; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for a huge literal, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_u64() {
        let source = r#"fn test() -> i32 { let x: u64 = 999999999999999999999999999999999999999999; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for u64 huge literal, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_i8() {
        let source =
            r#"fn test() -> i32 { let x: i8 = 99999999999999999999999999999999; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for i8 huge literal, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_array_element() {
        let source =
            r#"fn test() -> i32 { let arr: [u8; 2] = [1, 99999999999999999999999999999999]; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for array huge literal, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_constant() {
        let source =
            r#"fn test() -> i32 { const X: i32 = 99999999999999999999999999999999; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for constant huge literal, got: {errors:?}"
        );
    }

    #[test]
    fn a022_huge_literal_assignment() {
        let source =
            r#"fn test() -> i32 { let mut x: i32 = 0; x = 99999999999999999999999999999999; return 0; }"#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange for assignment huge literal, got: {errors:?}"
        );
    }

    // A022 provenance notes ---
    //
    // A literal takes its type from the position it appears in, and that
    // position is usually not where the literal is written — without a note
    // saying so, the range error names a type the reader cannot find on the
    // line. One case per position that can supply a type, plus the literals
    // that were never given one.

    /// The rendered text of the one A022 diagnostic `source` produces.
    fn a022_message(source: &str) -> String {
        let errors = expect_errors(source);
        let messages: Vec<String> = errors
            .iter()
            .filter(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }))
            .map(std::string::ToString::to_string)
            .collect();
        assert_eq!(
            messages.len(),
            1,
            "expected exactly one A022 diagnostic for `{source}`, got: {errors:?}"
        );
        messages.into_iter().next().expect("one A022 diagnostic")
    }

    /// Asserts the A022 diagnostic for `source` ends with exactly `note`, so a
    /// note that gained trailing text fails rather than passing on a prefix.
    fn assert_a022_note(source: &str, note: &str) {
        let message = a022_message(source);
        assert!(
            message.ends_with(&format!("\nnote: {note}")),
            "unexpected A022 note for `{source}`: {message}"
        );
    }

    /// Asserts the A022 diagnostic for `source` carries no note at all —
    /// nothing typed the literal, so there is nothing true to say about why.
    fn assert_a022_has_no_note(source: &str) {
        let message = a022_message(source);
        assert!(
            !message.contains("note:"),
            "expected no provenance note for `{source}`: {message}"
        );
    }

    #[test]
    fn a022_note_names_the_annotated_binding() {
        assert_a022_note(
            "fn test() -> i32 { let x: u8 = 300; return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
    }

    #[test]
    fn a022_note_names_the_assignment() {
        assert_a022_note(
            "fn test() -> i32 { let mut x: u8 = 0; x = 300; return 0; }",
            "the literal is typed `u8` by the type expected in assignment",
        );
    }

    #[test]
    fn a022_note_names_the_return_position() {
        assert_a022_note(
            "fn test() -> u8 { return 300; }",
            "the literal is typed `u8` by the type expected in return statement",
        );
    }

    #[test]
    fn a022_note_names_the_struct_field() {
        assert_a022_note(
            "struct P { x: u8; } fn test() -> i32 { let p: P = P { x: 300 }; return 0; }",
            "the literal is typed `u8` by the type expected in field `x` of struct `P`",
        );
    }

    #[test]
    fn a022_note_names_the_array_element() {
        assert_a022_note(
            "fn test() -> i32 { let a: [u8; 2] = [300, 0]; return 0; }",
            "the literal is typed `u8` by the type expected in array element",
        );
    }

    #[test]
    fn a022_note_names_the_free_function_parameter() {
        assert_a022_note(
            "fn take(v: u8) -> u8 { return v; } fn test() -> u8 { return take(300); }",
            "the literal is typed `u8` by the type expected in argument 0 of function `take`",
        );
    }

    #[test]
    fn a022_note_names_the_method_parameter() {
        assert_a022_note(
            "struct P { x: u8; fn keep(self, v: u8) -> u8 { return self.x + v; } } \
             fn test() -> u8 { let p: P = P { x: 0 }; return p.keep(300); }",
            "the literal is typed `u8` by the type expected in argument 0 of method `P::keep`",
        );
    }

    /// FIXME: `make` takes no `self`, so calling it a method is imprecise —
    /// the vocabulary has one argument position for both, and the mismatch
    /// message has always said "method" here. Splitting the two belongs with
    /// the deferred parameter-name work on the same enum, not here.
    #[test]
    fn a022_note_names_the_associated_function_parameter() {
        assert_a022_note(
            "struct P { x: u8; fn make(v: u8) -> P { return P { x: v }; } } \
             fn test() -> i32 { let p: P = P::make(300); return 0; }",
            "the literal is typed `u8` by the type expected in argument 0 of method `P::make`",
        );
    }

    /// A peer-typed operand was not required to be anything by its
    /// surroundings — it copied the type its neighbour already had, and the
    /// note has to say that instead of naming a position.
    #[test]
    fn a022_note_names_the_peer_operand() {
        assert_a022_note(
            "fn test(x: u8) -> u8 { return x + 300; }",
            "the literal is typed `u8` to match the other operand of `Add`",
        );
    }

    /// Both sides of a shift are peer-typed, so the count position is
    /// explained the same way the base position is.
    #[test]
    fn a022_note_names_the_peer_operand_of_a_shift() {
        assert_a022_note(
            "fn test(x: u8) -> u8 { return 300 << x; }",
            "the literal is typed `u8` to match the other operand of `Shl`",
        );
        assert_a022_note(
            "fn test(x: u8) -> u8 { return x << 300; }",
            "the literal is typed `u8` to match the other operand of `Shl`",
        );
    }

    /// Peer typing reaches comparison operands too, even though the
    /// comparison's own result is never an integer.
    #[test]
    fn a022_note_names_the_peer_operand_of_a_comparison() {
        assert_a022_note(
            "fn test(x: u8) -> bool { return x < 300; }",
            "the literal is typed `u8` to match the other operand of `Lt`",
        );
    }

    /// Where both operands are literal-built, the type came from outside the
    /// operation, so the note names that outer position rather than the
    /// operator.
    #[test]
    fn a022_note_reuses_the_outer_position_for_a_literal_only_operation() {
        assert_a022_note(
            "fn test() -> i32 { let x: u8 = 300 + 1; return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
    }

    /// The transparent forms pass the position along with the type, so the
    /// note still names the binding rather than the operator in between.
    #[test]
    fn a022_note_survives_descent_through_parentheses() {
        assert_a022_note(
            "fn test() -> i32 { let x: u8 = (300); return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
    }

    #[test]
    fn a022_note_survives_descent_through_a_complement() {
        assert_a022_note(
            "fn test() -> i32 { let x: u8 = ~300; return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
    }

    #[test]
    fn a022_note_names_a_local_const() {
        assert_a022_note(
            "fn test() -> i32 { const C: u8 = 300; return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
    }

    /// The innermost position wins: the element position typed the literal, so
    /// that is what the note names — the enclosing field is not mentioned, and
    /// a reader chasing an array-typed field has to find it themselves. Naming
    /// both would need the table to hold a chain rather than a position.
    #[test]
    fn a022_note_names_the_element_not_the_enclosing_field() {
        assert_a022_note(
            "struct P { a: [u8; 2]; } \
             fn test() -> i32 { let p: P = P { a: [300, 0] }; return 0; }",
            "the literal is typed `u8` by the type expected in array element",
        );
    }

    /// A spec body is type-checked by the same pass as any other body, so a
    /// literal in a proof obligation is typed — and explained — the same way,
    /// in every position.
    #[test]
    fn a022_note_reaches_a_spec_body() {
        assert_a022_note(
            "spec S { fn obligation() -> u8 { return 300; } } fn test() -> i32 { return 0; }",
            "the literal is typed `u8` by the type expected in return statement",
        );
        assert_a022_note(
            "spec S { fn obligation() -> i32 { let x: u8 = 300; return 0; } } \
             fn test() -> i32 { return 0; }",
            "the literal is typed `u8` by the type expected in variable definition",
        );
        assert_a022_note(
            "spec S { fn take(v: u8) -> u8 { return v; } \
                      fn obligation() -> u8 { return take(300); } } \
             fn test() -> i32 { return 0; }",
            "the literal is typed `u8` by the type expected in argument 0 of function `take`",
        );
    }

    /// Nothing typed this literal, so there is no position to name and the
    /// message stays as it was. A confidently wrong "why" would be worse than
    /// none, which is what these controls exist to prevent.
    #[test]
    fn a022_has_no_note_for_a_literal_left_at_the_default() {
        let message = a022_message("fn test() -> i32 { 3000000000; return 0; }");
        assert!(
            message.contains("literal `3000000000` is out of range for type `i32`"),
            "unexpected message: {message}"
        );
        assert!(
            !message.contains("note:"),
            "a literal nothing typed has no note: {message}"
        );
    }

    /// A comparison's operands are peer-typed, but a non-numeric peer refuses
    /// to type its neighbour and nothing else reaches into a condition — so
    /// this literal is left at the default and stays unexplained.
    #[test]
    fn a022_has_no_note_for_a_comparison_operand_with_a_non_numeric_peer() {
        assert_a022_has_no_note("fn test() -> i32 { let b: bool = 3000000000 == 1; return 0; }");
    }

    /// The parameter here is generic; the type came from the literal's own
    /// default via the type-parameter pre-pass, not from the parameter. Naming
    /// the parameter would assert a cause that is not there.
    #[test]
    fn a022_has_no_note_for_a_literal_at_an_inferred_parameter() {
        assert_a022_has_no_note(
            "fn id T'(x: T) -> T { return x; } fn test() -> i32 { return id(3000000000); }",
        );
    }

    /// An array index is on the stop list, so an out-of-range index literal is
    /// reported without a note as well.
    #[test]
    fn a022_has_no_note_for_an_array_index() {
        let source =
            "fn test() -> i32 { let a: [i32; 2] = [0, 0]; let v: i32 = a[3000000000]; return v; }";
        let message = a022_message(source);
        assert!(
            !message.contains("note:"),
            "an index literal has no typing position: {message}"
        );
    }

    #[test]
    fn a022_boundary_values_accepted() {
        let source = r#"
            fn test() -> i32 {
                let a: i8 = 127;
                let b: u8 = 255;
                let c: u8 = 0;
                let d: i32 = 2147483647;
                return 0;
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a022 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
            assert!(
                !has_a022,
                "boundary values should NOT trigger A022, got: {errors}"
            );
        }
    }

    // Condition expression coverage tests ---
    // These tests verify that analysis rules scan expressions inside
    // loop conditions and if conditions (not just statement-level expressions).

    #[test]
    fn a012_array_literal_in_if_condition_rejected() {
        let source = r#"
            fn check(arr: [i32; 3]) -> bool { return true; }
            fn test() -> i32 {
                if check([1, 2, 3]) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a012 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Array", .. }));
        assert!(
            has_a012,
            "expected CompoundLiteralAsArgument(Array) in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a012_array_literal_in_loop_condition_rejected() {
        let source = r#"
            fn check(arr: [i32; 3]) -> bool { return true; }
            fn test() -> i32 {
                loop check([1, 2, 3]) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a012 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Array", .. }));
        assert!(
            has_a012,
            "expected CompoundLiteralAsArgument(Array) in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a013_struct_literal_in_if_condition_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn check(p: Point) -> bool { return true; }
            fn test() -> i32 {
                if check(Point { x: 1, y: 2 }) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a013 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Struct", .. }));
        assert!(
            has_a013,
            "expected CompoundLiteralAsArgument(Struct) in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a013_struct_literal_in_loop_condition_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32; }
            fn check(p: Point) -> bool { return true; }
            fn test() -> i32 {
                loop check(Point { x: 1, y: 2 }) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a013 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Struct", .. }));
        assert!(
            has_a013,
            "expected CompoundLiteralAsArgument(Struct) in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a014_array_uzumaki_in_if_condition_rejected() {
        let source = r#"
            fn check(arr: [i32; 5]) -> bool { return true; }
            pub fn spec() -> i32 {
                if check(@) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a014 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayUzumakiAsArgument { .. }));
        assert!(
            has_a014,
            "expected ArrayUzumakiAsArgument in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a014_array_uzumaki_in_loop_condition_rejected() {
        let source = r#"
            fn check(arr: [i32; 5]) -> bool { return true; }
            pub fn spec() -> i32 {
                loop check(@) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a014 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayUzumakiAsArgument { .. }));
        assert!(
            has_a014,
            "expected ArrayUzumakiAsArgument in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a015_compound_literal_in_if_condition_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                if arr == [1, 2, 3] { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a015 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. }));
        assert!(
            has_a015,
            "expected CompoundLiteralInUnsupportedPosition in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a015_compound_literal_in_loop_condition_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                loop arr == [1, 2, 3] { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a015 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { .. }));
        assert!(
            has_a015,
            "expected CompoundLiteralInUnsupportedPosition in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a016_compound_return_call_in_if_condition_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn check(arr: [i32; 3]) -> bool { return true; }
            fn test() -> i32 {
                if check(make()) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a016_compound_return_call_in_loop_condition_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn check(arr: [i32; 3]) -> bool { return true; }
            fn test() -> i32 {
                loop check(make()) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a018_method_chain_in_if_condition_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn translate(self, dx: i32, dy: i32) -> Point {
                    return Point { x: self.x + dx, y: self.y + dy };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                let p: Point = Point { x: 10, y: 20 };
                if p.translate(5, 3).get_x() == 15 { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a018_method_chain_in_loop_condition_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn translate(self, dx: i32, dy: i32) -> Point {
                    return Point { x: self.x + dx, y: self.y + dy };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                let p: Point = Point { x: 10, y: 20 };
                loop p.translate(5, 3).get_x() == 15 { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a019_64bit_index_in_if_condition_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                let idx: i64 = 0;
                if arr[idx] == 1 { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a019 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayIndex64Bit { .. }));
        assert!(
            has_a019,
            "expected ArrayIndex64Bit in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a019_64bit_index_in_loop_condition_rejected() {
        let source = r#"
            fn test() -> i32 {
                let arr: [i32; 3] = [1, 2, 3];
                let idx: i64 = 0;
                loop arr[idx] == 1 { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a019 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::ArrayIndex64Bit { .. }));
        assert!(
            has_a019,
            "expected ArrayIndex64Bit in loop condition, got: {errors:?}"
        );
    }

    #[test]
    fn a022_literal_out_of_range_in_if_condition_rejected() {
        let source = r#"
            fn id(x: i32) -> bool { return x == 0; }
            fn test() -> i32 {
                if id(2147483648) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange in if condition, got: {errors:?}"
        );
    }

    #[test]
    fn a022_literal_out_of_range_in_loop_condition_rejected() {
        let source = r#"
            fn id(x: i32) -> bool { return x == 0; }
            fn test() -> i32 {
                loop id(2147483648) { return 1; }
                return 0;
            }
        "#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "expected LiteralOutOfRange in loop condition, got: {errors:?}"
        );
    }

    // A016: CompoundReturnCallInExpressionPosition in const initializers ---

    #[test]
    fn a016_compound_return_call_indexed_in_const_initializer_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 {
                const X: i32 = make()[0];
                return X;
            }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for indexed compound call in const init, got: {errors:?}"
        );
    }

    #[test]
    fn a016_compound_return_call_as_arg_in_const_initializer_rejected() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn consume(a: [i32; 3]) -> i32 { return a[0]; }
            fn test() -> i32 {
                const X: i32 = consume(make());
                return X;
            }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for nested compound call in const init, got: {errors:?}"
        );
    }

    #[test]
    fn a016_compound_return_call_directly_in_const_initializer_accepted() {
        let source = r#"
            fn make() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 {
                const ARR: [i32; 3] = make();
                return ARR[0];
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a016 = errors
                .errors()
                .iter()
                .any(|e| {
                    matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
                });
            assert!(
                !has_a016,
                "direct compound-returning call in const initializer should NOT trigger A016 (sret destination), got: {errors}"
            );
        }
    }

    // A018: MethodCallChainOnCompoundReturn in const initializers ---

    #[test]
    fn a018_method_chain_on_compound_return_in_const_initializer_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn translate(self, dx: i32, dy: i32) -> Point {
                    return Point { x: self.x + dx, y: self.y + dy };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                let p: Point = Point { x: 10, y: 20 };
                const X: i32 = p.translate(5, 3).get_x();
                return X;
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn for method chain in const init, got: {errors:?}"
        );
    }

    /// Positive const-analogue mirroring the VarDef `p.translate(5, 3).get_x()` chain,
    /// but with the chain rooted at an associated-function call that returns a struct.
    /// Covers the `Call` -> `MethodCall` chain shape (as distinct from the
    /// `MethodCall` -> `MethodCall` shape above) inside a `ConstDef` initializer.
    #[test]
    fn a018_method_chain_on_assoc_fn_compound_return_in_const_initializer_rejected() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn new(x: i32, y: i32) -> Point {
                    return Point { x: x, y: y };
                }
                fn get_x(self) -> i32 { return self.x; }
            }
            fn test() -> i32 {
                const R: i32 = Point::new(1, 2).get_x();
                return R;
            }
        "#;
        let errors = expect_errors(source);
        let has_a018 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
        assert!(
            has_a018,
            "expected MethodCallChainOnCompoundReturn for assoc-fn -> method chain in const init, got: {errors:?}"
        );
        let diag = errors
            .iter()
            .find(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }))
            .expect("expected MethodCallChainOnCompoundReturn");
        let msg = diag.to_string();
        assert!(
            msg.to_lowercase().contains("method")
                || msg.to_lowercase().contains("chain")
                || msg.to_lowercase().contains("compound"),
            "diagnostic message should reference the method/chain/compound concept, got: {msg}"
        );
    }

    /// Negative sanity for A018 in const initializers: a const with a single
    /// non-chained call (no method chained on top of a compound-returning call)
    /// must NOT fire A018. Prevents false positives on innocuous const inits
    /// after the rule was extended from VarDef to ConstDef.
    #[test]
    fn a018_single_compound_return_call_in_const_initializer_accepted() {
        let source = r#"
            struct Point { x: i32; y: i32;
                fn new(x: i32, y: i32) -> Point {
                    return Point { x: x, y: y };
                }
            }
            fn test() -> i32 {
                const P: Point = Point::new(1, 2);
                return P.x;
            }
        "#;
        let result = analyze(source);
        if let Err(errors) = &result {
            let has_a018 = errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::MethodCallChainOnCompoundReturn { .. }));
            assert!(
                !has_a018,
                "single unchained compound-returning call in const init should NOT trigger A018, got: {errors}"
            );
        }
    }

    /// Positive const-analogue for A016: a compound-returning call used in a
    /// sub-expression position (operand of `+`) inside a const initializer.
    /// Confirms that extending A016 to `ConstDef` does not stop at the top-level
    /// RHS — it must recurse into operands. Mirrors the `make()[0]` and
    /// `consume(make())` cases above but for a binary-op shape.
    #[test]
    fn a016_compound_return_call_in_binary_op_in_const_initializer_rejected() {
        let source = r#"
            fn make_arr() -> [i32; 3] { return [1, 2, 3]; }
            fn test() -> i32 {
                const X: i32 = make_arr()[0] + make_arr()[1];
                return X;
            }
        "#;
        let errors = expect_errors(source);
        let has_a016 = errors
            .iter()
            .any(|e| {
                matches!(e, AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { .. })
            });
        assert!(
            has_a016,
            "expected CompoundReturnCallInExpressionPosition for compound call in binary-op sub-position of const init, got: {errors:?}"
        );
    }

    // A022: LiteralOutOfRange in const initializer inside function ---

    #[test]
    fn a022_literal_out_of_range_in_const_inside_function() {
        let source = r#"
            fn main() {
                const X: u8 = 256;
            }
        "#;
        let errors = expect_errors(source);
        let has_a022 = errors
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::LiteralOutOfRange { .. }));
        assert!(
            has_a022,
            "literal out of range in const inside function should trigger A022, got: {errors:?}"
        );
    }

    /// The rule ids of every error the analysis reports for `source`.
    fn wide_rule_ids(source: &str) -> Vec<&'static str> {
        match analyze(source) {
            Ok(_) => Vec::new(),
            Err(errors) => errors.errors().iter().map(AnalysisDiagnostic::rule_id).collect(),
        }
    }

    /// The A016 and A017 rows of the test below, as `(rule, program over a
    /// 128-bit-returning call, compound control)`: `f` is `x == x` in both
    /// scalar programs.
    fn wide_call_programs(ty: &str) -> [(&'static str, String, String); 2] {
        [
            (
                "A016",
                format!("fn g(x: {ty}) -> {ty} {{ return x; }} fn h(a: {ty}) -> bool {{ return a == a; }} pub fn f(x: {ty}) -> bool {{ g(x); if h(g(x)) {{ return g(x) == x; }} return false; }}"),
                format!("fn g(x: {ty}) -> [{ty}; 2] {{ let r: [{ty}; 2] = [x, x]; return r; }} fn h(a: [{ty}; 2]) -> bool {{ return true; }} pub fn f(x: {ty}) -> bool {{ return h(g(x)); }}"),
            ),
            (
                "A017",
                format!("fn g(x: {ty}) -> {ty} {{ return x; }} pub fn f(x: {ty}) -> bool {{ let mut y: {ty} = 0; y = g(x); return y == x; }}"),
                format!("fn g(x: {ty}) -> [{ty}; 2] {{ let r: [{ty}; 2] = [x, x]; return r; }} pub fn f(x: {ty}) -> bool {{ let mut y: [{ty}; 2] = [0, 0]; y = g(x); return true; }}"),
            ),
        ]
    }

    /// The programs A016 and A017 leave alone for a 128-bit-returning call are
    /// accepted by the whole pipeline, not only by analysis: they compile and
    /// return true at every value, while the compound controls are still
    /// refused, by their rule.
    #[test]
    fn a_128_bit_returning_call_where_a016_and_a017_do_not_fire_compiles_and_runs() {
        use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt};

        for ty in ["u128", "i128"] {
            for (rule, scalar, control) in wide_call_programs(ty) {
                let output = match codegen_attempt(&scalar, AnalysisMode::Run) {
                    CodegenAttempt::Ok(output) => output,
                    CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                        panic!("{rule}: `{scalar}` must compile: {m}")
                    }
                };
                let engine = wasmtime::Engine::default();
                let module = wasmtime::Module::new(&engine, output.wasm()).expect("a module");
                let mut store = wasmtime::Store::new(&engine, ());
                let instance =
                    wasmtime::Instance::new(&mut store, &module, &[]).expect("an instance");
                let f = instance
                    .get_typed_func::<(i64, i64), i32>(&mut store, "f")
                    .expect("`f` takes the two words of its 128-bit parameter");
                for x in [
                    0,
                    1,
                    u128::from(u64::MAX),
                    1 << 64,
                    1 << 127,
                    u128::MAX,
                    0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210,
                ] {
                    let words = (x as u64 as i64, (x >> 64) as u64 as i64);
                    let result = f.call(&mut store, words).expect("no trap");
                    assert_eq!(result, 1, "{rule}: f({x:#x}) in `{scalar}`");
                }
                match codegen_attempt(&control, AnalysisMode::Run) {
                    CodegenAttempt::Rejected(message) => {
                        assert!(message.contains(rule), "{rule} refuses `{control}`: {message}");
                    }
                    CodegenAttempt::Ok(_) => panic!("{rule}: `{control}` must be refused"),
                    CodegenAttempt::Panicked(payload) => panic!("`{control}` panicked: {payload}"),
                }
            }
        }
    }

    /// A 128-bit value is a scalar to the rules that police compound values in
    /// argument and expression positions, even though it is two machine words:
    /// a wide literal argument is not A012, a wide `@` argument is not A014, and
    /// a call returning one is neither A016 as an argument or an operand nor
    /// A017 as an assignment's value (#559). Each case has a compound control
    /// that does fire.
    #[test]
    fn compound_position_rules_treat_a_128_bit_integer_as_a_scalar() {
        for ty in ["u128", "i128"] {
            let wide = [
                (
                    "A012",
                    format!("fn take(x: {ty}) -> bool {{ return x == x; }} pub fn f() -> bool {{ return take(18446744073709551621); }}"),
                    format!("fn take(x: [{ty}; 2]) -> bool {{ return true; }} pub fn f() -> bool {{ return take([1, 2]); }}"),
                ),
                (
                    "A014",
                    format!("fn take(x: {ty}) -> bool {{ return x == x; }} pub fn f() -> bool {{ return take(@); }}"),
                    format!("fn take(x: [{ty}; 2]) -> bool {{ return true; }} pub fn f() -> bool {{ return take(@); }}"),
                ),
            ];
            for (rule, scalar, control) in wide.into_iter().chain(wide_call_programs(ty)) {
                let ids = wide_rule_ids(&scalar);
                assert!(!ids.contains(&rule), "{rule} must not fire on `{ty}`: {ids:?}\n{scalar}");
                let ids = wide_rule_ids(&control);
                assert!(ids.contains(&rule), "{rule} control must fire: {ids:?}\n{control}");
            }
        }
    }
}
