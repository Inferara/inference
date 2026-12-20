//! Array type annotation tests
//!
//! Tests verifying that array type annotations correctly preserve size information.

use crate::utils::build_ast;
use inference_type_checker::TypeCheckerBuilder;

fn try_type_check(
    source: &str,
) -> anyhow::Result<inference_type_checker::typed_context::TypedContext> {
    let arena = build_ast(source.to_string());
    Ok(TypeCheckerBuilder::build_typed_context(arena)?.typed_context())
}

mod edge_cases {
    use super::*;

    #[test]
    fn test_empty_array_annotation_rejected() {
        let source = r#"fn test() -> i32 { let arr: [i32; 0] = []; return 42; }"#;
        let result = try_type_check(source);
        assert!(result.is_err(), "Array with size 0 should be rejected");
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_large_array_annotation() {
        let source = r#"fn test(arr: [i32; 1000]) -> i32 { return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Large array (size 1000) annotation should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_very_large_array_annotation() {
        let source = r#"fn test(arr: [i32; 65535]) -> i32 { return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Very large array (size 65535) annotation should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_nested_array_annotation() {
        let source =
            r#"fn test() -> i32 { let arr: [[i32; 2]; 3] = [[1, 2], [3, 4], [5, 6]]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Nested array [[i32; 2]; 3] annotation should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_deeply_nested_array_annotation() {
        let source = r#"fn test(arr: [[[i32; 2]; 3]; 4]) -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Deeply nested array [[[i32; 2]; 3]; 4] annotation should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_of_bool_annotation() {
        let source = r#"fn test() -> bool { let arr: [bool; 5] = [true, false, true, false, true]; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array of bool with size should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_of_different_number_types() {
        let source = r#"
            fn test() -> i32 {
                let arr_i8: [i8; 2] = [1, 2];
                let arr_i16: [i16; 2] = [1, 2];
                let arr_i32: [i32; 2] = [1, 2];
                let arr_i64: [i64; 2] = [1, 2];
                let arr_u8: [u8; 2] = [1, 2];
                let arr_u16: [u16; 2] = [1, 2];
                let arr_u32: [u32; 2] = [1, 2];
                let arr_u64: [u64; 2] = [1, 2];
                return 42;
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Arrays of all number types with sizes should work, got: {:?}",
            result.err()
        );
    }
}

mod element_type_propagation {
    use super::*;

    #[test]
    fn test_i64_array_literal() {
        let source = r#"fn test() -> i64 { let arr: [i64; 2] = [100, 200]; return arr[1]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i64 array with number literal elements should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_u64_array_literal() {
        let source = r#"fn test() -> u64 { let arr: [u64; 3] = [10, 20, 30]; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u64 array with number literal elements should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i8_array_literal() {
        let source = r#"fn test() -> i8 { let arr: [i8; 2] = [1, 2]; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i8 array with number literal elements should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_u32_array_literal() {
        let source = r#"fn test() -> u32 { let arr: [u32; 2] = [42, 84]; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u32 array with number literal elements should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i32_array_literal_still_works() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i32 array should still work after fix, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i64_array_literal_declaration_only() {
        let source = r#"fn test() -> i32 { let arr: [i64; 2] = [100, 200]; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i64 array literal declaration should pass type checking, got: {:?}",
            result.err()
        );
    }
}

mod function_parameters {
    use super::*;

    #[test]
    fn test_function_param_sized_array() {
        let source = r#"fn process(arr: [i32; 5]) -> i32 { return arr[0]; } fn test() -> i32 { let arr: [i32; 5] = [1, 2, 3, 4, 5]; return process(arr); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function with sized array parameter should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_function_return_sized_array_accepted() {
        let source = r#"fn create_array() -> [i32; 3] { return [1, 2, 3]; } fn test() -> i32 { let arr: [i32; 3] = create_array(); return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function returning array should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_function_nested_array_param() {
        let source = r#"fn process(matrix: [[i32; 2]; 3]) -> i32 { return matrix[0][0]; } fn test() -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function with nested array parameter should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_multiple_array_params_different_sizes() {
        let source = r#"fn process(a: [i32; 2], b: [i32; 3], c: [i32; 5]) -> i32 { return a[0] + b[0] + c[0]; } fn test() -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function with multiple differently-sized array parameters should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_function_param_and_return_sized_arrays_accepted() {
        let source = r#"fn transform(input: [i32; 3]) -> [i32; 3] { return input; } fn test() -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function with array param and return should be accepted, got: {:?}",
            result.err()
        );
    }
}

mod type_mismatches {
    use super::*;

    #[test]
    fn test_array_size_mismatch_too_few_elements() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array with fewer elements than size annotation should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_size_mismatch_too_many_elements() {
        let source = r#"fn test() -> i32 { let arr: [i32; 2] = [1, 2, 3]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array with more elements than size annotation should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_element_type_mismatch() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, true]; return 42; }"#;
        let result = try_type_check(source);
        assert!(result.is_err(), "Array with wrong element type should fail");
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_nested_array_size_mismatch() {
        let source =
            r#"fn test() -> i32 { let arr: [[i32; 2]; 3] = [[1, 2], [3, 4]]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Nested array with size mismatch should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_nested_array_inner_size_mismatch() {
        let source =
            r#"fn test() -> i32 { let arr: [[i32; 2]; 2] = [[1, 2], [3, 4, 5]]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Nested array with inner array size mismatch should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_wrong_element_type_all_same() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [true, false, true]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array with all wrong element types should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch")
                    || error_msg.contains("bool")
                    || error_msg.contains("i32"),
                "Error should mention type mismatch with types: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_function_param_array_size_mismatch() {
        let source = r#"fn process(arr: [i32; 5]) -> i32 { return arr[0]; } fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; return process(arr); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array size mismatch in function args should be detected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch"),
                "Error should mention type mismatch: {}",
                error_msg
            );
            assert!(
                error_msg.contains("[i32; 5]") && error_msg.contains("[i32; 3]"),
                "Error should mention both array types: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_function_param_array_size_mismatch_larger() {
        let source = r#"fn process(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { let arr: [i32; 5] = [1, 2, 3, 4, 5]; return process(arr); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Passing larger array to smaller parameter should be detected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("[i32; 3]") && error_msg.contains("[i32; 5]"),
                "Error should mention both array sizes: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_function_param_array_element_type_mismatch() {
        let source = r#"fn process(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { let arr: [i64; 3] = [1, 2, 3]; return process(arr); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Passing array with wrong element type should be detected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch"),
                "Error should mention type mismatch: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_function_param_array_correct_size() {
        let source = r#"fn process(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; return process(arr); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Passing array with matching size should succeed, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_function_multiple_array_params_size_mismatch() {
        let source = r#"fn process(a: [i32; 2], b: [i32; 3]) -> i32 { return a[0] + b[0]; } fn test() -> i32 { let x: [i32; 2] = [1, 2]; let y: [i32; 2] = [3, 4]; return process(x, y); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Second array arg with wrong size should be detected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("[i32; 3]") && error_msg.contains("[i32; 2]"),
                "Error should mention mismatched array sizes: {}",
                error_msg
            );
            assert!(
                error_msg.contains("argument 1"),
                "Error should indicate it is the second argument: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_function_param_scalar_instead_of_array() {
        let source = r#"fn process(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { let x: i32 = 42; return process(x); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Passing scalar where array expected should be detected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch"),
                "Error should mention type mismatch: {}",
                error_msg
            );
        }
    }
}

mod array_indexing {
    use super::*;

    #[test]
    fn test_array_index_returns_element_type() {
        let source = r#"fn test() -> i32 { let arr: [i32; 5] = [1, 2, 3, 4, 5]; let elem: i32 = arr[0]; return elem; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array indexing should return correct element type, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_nested_array_index_returns_inner_array_type() {
        let source = r#"fn test() -> i32 { let arr: [[i32; 2]; 3] = [[1, 2], [3, 4], [5, 6]]; let inner: [i32; 2] = arr[0]; return inner[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Nested array indexing should return correct inner array type, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_nested_array_double_index() {
        let source = r#"fn test() -> i32 { let arr: [[i32; 2]; 3] = [[1, 2], [3, 4], [5, 6]]; let elem: i32 = arr[0][0]; return elem; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Double indexing nested array should return element type, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_index_with_different_numeric_indices() {
        let source = r#"fn test(arr: [i32; 10]) -> i32 { let idx: i32 = 0; let elem: i32 = arr[idx]; return elem; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array indexing with numeric index should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_index_wrong_type_assignment() {
        let source = r#"fn test() -> i32 { let arr: [i32; 5] = [1, 2, 3, 4, 5]; let elem: bool = arr[0]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assigning array element to wrong type should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch")
                    || error_msg.contains("bool")
                    || error_msg.contains("i32"),
                "Error should mention type mismatch: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_nested_array_index_wrong_inner_type() {
        let source = r#"fn test() -> i32 { let arr: [[i32; 2]; 3]; let inner: [bool; 2] = arr[0]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assigning nested array inner to wrong type should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch")
                    || error_msg.contains("bool")
                    || error_msg.contains("i32"),
                "Error should mention type mismatch: {}",
                error_msg
            );
        }
    }
}

mod comprehensive_scenarios {
    use super::*;

    #[test]
    fn test_multiple_arrays_different_sizes_same_type() {
        let source = r#"
            fn test() -> i32 {
                let arr1: [i32; 2] = [1, 2];
                let arr2: [i32; 3] = [3, 4, 5];
                let arr3: [i32; 5] = [6, 7, 8, 9, 10];
                return arr1[0] + arr2[0] + arr3[0];
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Multiple arrays with different sizes should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_in_struct_field() {
        let source = r#"
            struct Point {
                coords: [i32; 3];
            }
            fn test() -> i32 {
                let p: Point = Point { coords: [1, 2, 3] };
                return 42;
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Struct with sized array field should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_assignment_preserves_size() {
        let source = r#"
            fn test() -> i32 {
                let arr1: [i32; 5] = [1, 2, 3, 4, 5];
                let mut arr2: [i32; 5] = [0, 0, 0, 0, 0];
                arr2 = arr1;
                return arr2[0];
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array assignment should preserve size, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_assignment_size_mismatch() {
        let source = r#"
            fn test() -> i32 {
                let arr1: [i32; 5] = [1, 2, 3, 4, 5];
                let arr2: [i32; 3];
                arr2 = arr1;
                return 42;
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array assignment with size mismatch should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("type mismatch") || error_msg.contains("array"),
                "Error should mention type mismatch or array: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_empty_array_with_bool_type_rejected() {
        let source = r#"fn test() -> i32 { let arr: [bool; 0] = []; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array with size 0 should be rejected even for bool element type"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_size_one_vs_element() {
        let source = r#"
            fn test() -> i32 {
                let single: [i32; 1] = [42];
                let scalar: i32 = 42;
                return scalar;
            }
        "#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array of size 1 and scalar should be distinct types, got: {:?}",
            result.err()
        );
    }
}

mod mutability {
    use super::*;

    #[test]
    fn test_array_index_assign_immutable_variable() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; arr[0] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assignment to immutable array element should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("cannot assign to immutable variable"),
                "Error should mention immutable variable: {}",
                error_msg
            );
            assert!(
                error_msg.contains("arr"),
                "Error should mention the array variable name: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_index_assign_mutable_variable() {
        let source = r#"fn test() -> i32 { let mut arr: [i32; 3] = [1, 2, 3]; arr[0] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Assignment to mutable array element should succeed, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_index_assign_immutable_parameter() {
        let source = r#"fn test(arr: [i32; 3]) -> i32 { arr[0] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assignment to immutable parameter array element should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("cannot assign to immutable variable"),
                "Error should mention immutable variable: {}",
                error_msg
            );
            assert!(
                error_msg.contains("arr"),
                "Error should mention the array parameter name: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_index_assign_mutable_parameter() {
        let source = r#"fn test(mut arr: [i32; 3]) -> i32 { arr[0] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Assignment to mutable parameter array element should succeed, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_index_assign_with_variable_index() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let i: i32 = 0; arr[i] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assignment via variable index to immutable array should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("cannot assign to immutable variable"),
                "Error should mention immutable variable: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_array_index_assign_mutable_with_variable_index() {
        let source = r#"fn test() -> i32 { let mut arr: [i32; 3] = [1, 2, 3]; let i: i32 = 0; arr[i] = 42; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Assignment via variable index to mutable array should succeed, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_nested_array_index_assign_immutable() {
        let source = r#"fn test() -> i32 { let arr: [[i32; 2]; 2] = [[1, 2], [3, 4]]; arr[0][1] = 42; return arr[0][1]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Assignment to nested immutable array element should fail"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("cannot assign to immutable variable"),
                "Error should mention immutable variable: {}",
                error_msg
            );
            assert!(
                error_msg.contains("arr"),
                "Error should mention the root array variable name: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_nested_array_index_assign_mutable() {
        let source = r#"fn test() -> i32 { let mut arr: [[i32; 2]; 2] = [[1, 2], [3, 4]]; arr[0][1] = 42; return arr[0][1]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Assignment to nested mutable array element should succeed, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_multiple_array_index_assignments_mutable() {
        let source = r#"fn test() -> i32 { let mut arr: [i32; 3] = [1, 2, 3]; arr[0] = 10; arr[1] = 20; arr[2] = 30; return arr[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Multiple assignments to mutable array elements should succeed, got: {:?}",
            result.err()
        );
    }
}

mod literal_range_validation {
    //! Literal range validation has been migrated to analysis rule A022.
    //! These tests verify the type checker accepts these programs, deferring
    //! range checks to the analysis pass.
    use super::*;

    #[test]
    fn test_out_of_range_i8_200_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: i8 = 200; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_out_of_range_u8_256_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: u8 = 256; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_boundary_i8_127_accepted() {
        let source = r#"fn test() -> i32 { let x: i8 = 127; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i8 = 127 should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_boundary_u8_255_accepted() {
        let source = r#"fn test() -> i32 { let x: u8 = 255; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u8 = 255 should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_boundary_u8_0_accepted() {
        let source = r#"fn test() -> i32 { let x: u8 = 0; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u8 = 0 should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_out_of_range_i16_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: i16 = 40000; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_out_of_range_u16_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: u16 = 70000; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i32_max_accepted() {
        let source = r#"fn test() -> i32 { let x: i32 = 2147483647; return x; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i32 max should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i32_overflow_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: i32 = 2147483648; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_element_out_of_range_passes_type_checker() {
        let source = r#"fn test() -> i32 { let arr: [u8; 3] = [255, 256, 0]; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_elements_in_range() {
        let source = r#"fn test() -> i32 { let arr: [u8; 3] = [0, 127, 255]; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "All elements in range should pass, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_assign_literal_out_of_range_passes_type_checker() {
        let source = r#"fn test() -> i32 { let mut x: u8 = 0; x = 256; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_assign_literal_in_range() {
        let source = r#"fn test() -> i32 { let mut x: u8 = 0; x = 255; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Assigning 255 to u8 should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_constant_out_of_range_passes_type_checker() {
        let source = r#"fn test() -> i32 { const x: u8 = 300; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_constant_in_range() {
        let source = r#"fn test() -> i32 { const x: u8 = 200; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Constant u8 = 200 should be in range, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_huge_literal_in_i32_passes_type_checker() {
        let source =
            r#"fn test() -> i32 { let x: i32 = 99999999999999999999999999999999; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_huge_literal_in_u64_passes_type_checker() {
        let source = r#"fn test() -> i32 { let x: u64 = 999999999999999999999999999999999999999999; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_huge_literal_in_i8_passes_type_checker() {
        let source =
            r#"fn test() -> i32 { let x: i8 = 99999999999999999999999999999999; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_huge_literal_in_array_element_passes_type_checker() {
        let source = r#"fn test() -> i32 { let arr: [u8; 2] = [1, 99999999999999999999999999999999]; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_huge_literal_in_constant_passes_type_checker() {
        let source =
            r#"fn test() -> i32 { const X: i32 = 99999999999999999999999999999999; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }

    /// The widest types are no exception: a literal past `u128::MAX` or below
    /// `i128::MIN` is the analysis rule's to refuse, not the type checker's.
    #[test]
    fn test_literal_past_the_128_bit_range_passes_type_checker() {
        for source in [
            "fn test() { let x: u128 = 340282366920938463463374607431768211456; }",
            "fn test() { let x: i128 = 170141183460469231731687303715884105728; }",
            "fn test() { let x: i128 = -170141183460469231731687303715884105729; }",
            "fn test() { let x: u128 = 999999999999999999999999999999999999999999; }",
            "fn test() { let a: [u128; 2] = [1, 340282366920938463463374607431768211456]; }",
        ] {
            let result = try_type_check(source);
            assert!(
                result.is_ok(),
                "range validation belongs to analysis (A022): {source}: {:?}",
                result.err()
            );
        }
    }

    #[test]
    fn test_huge_literal_in_assignment_passes_type_checker() {
        let source = r#"fn test() -> i32 { let mut x: i32 = 0; x = 99999999999999999999999999999999; return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "range validation migrated to analysis (A022), got: {:?}",
            result.err()
        );
    }
}

mod array_return_type_validation {
    use super::*;

    #[test]
    fn test_array_return_accepted() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function returning array should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_scalar_return_accepted() {
        let source = r#"fn id(x: i32) -> i32 { return x; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Function returning scalar should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_method_array_return_accepted() {
        let source =
            r#"struct Foo { x: i32; fn get_array(self) -> [i32; 2] { let a: [i32; 2] = [self.x, 2]; return a; } }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Method returning array should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_void_function_accepted() {
        let source = r#"fn noop() { }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Void function should work, got: {:?}",
            result.err()
        );
    }
}

mod array_literal_as_argument {
    use super::*;

    #[test]
    fn test_array_literal_as_arg_passes_type_checker() {
        let source = r#"fn sum(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { return sum([1, 2, 3]); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "array literal as argument check migrated to analysis (A012), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_array_variable_as_arg_accepted() {
        let source = r#"fn sum(arr: [i32; 3]) -> i32 { return arr[0]; } fn test() -> i32 { let a: [i32; 3] = [1, 2, 3]; return sum(a); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array variable as argument should work, got: {:?}",
            result.err()
        );
    }
}

mod array_uzumaki_as_argument {
    use super::*;

    #[test]
    fn test_array_uzumaki_as_arg_passes_type_checker() {
        let source = r#"fn process(arr: [i32; 5]) -> i32 { return arr[0]; } pub fn spec() -> i32 { return process(@); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "array uzumaki as argument check migrated to analysis (A014), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_scalar_uzumaki_as_arg_accepted() {
        let source = r#"fn identity(x: i32) -> i32 { return x; } pub fn spec() -> i32 { return identity(@); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Scalar uzumaki as argument should work, got: {:?}",
            result.err()
        );
    }
}

mod array_index_64bit {
    use super::*;

    #[test]
    fn test_i64_index_passes_type_checker() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let idx: i64 = 0; return arr[idx]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "64-bit index check migrated to analysis (A019), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_u64_index_passes_type_checker() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let idx: u64 = 0; return arr[idx]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "64-bit index check migrated to analysis (A019), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_i32_index_accepted() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let idx: i32 = 0; return arr[idx]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "i32 array index should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_u8_index_accepted() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let idx: u8 = 0; return arr[idx]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u8 array index should work, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_u16_index_accepted() {
        let source = r#"fn test() -> i32 { let arr: [i32; 3] = [1, 2, 3]; let idx: u16 = 0; return arr[idx]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "u16 array index should work, got: {:?}",
            result.err()
        );
    }
}

mod invalid_array_size {
    use super::*;

    #[test]
    fn test_overflow_u32_in_array_size() {
        let source =
            r#"fn test() -> i32 { let arr: [i32; 999999999999999999] = [1]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array size exceeding u32 should be rejected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
            assert!(
                error_msg.contains("999999999999999999"),
                "Error should include the original size literal: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_u32_max_plus_one_in_array_size() {
        let source = r#"fn test() -> i32 { let arr: [i32; 4294967296] = [1]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Array size 4294967296 (u32::MAX + 1) should be rejected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_u32_max_in_array_size_accepted() {
        let source = r#"fn test(arr: [i32; 4294967295]) -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Array size 4294967295 (u32::MAX) should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_zero_array_size_rejected() {
        let source = r#"fn test() -> i32 { let arr: [i32; 0] = []; return 42; }"#;
        let result = try_type_check(source);
        assert!(result.is_err(), "Array size 0 should be rejected");
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_very_large_overflow_in_array_size() {
        let source = r#"fn test() -> i32 { let arr: [i32; 99999999999999999999999999999999] = [1]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Extremely large array size should be rejected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_overflow_in_function_param_array_size() {
        let source = r#"fn process(arr: [i32; 999999999999999999]) -> i32 { return arr[0]; } fn test() -> i32 { return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_err(),
            "Function param with overflowing array size should be rejected"
        );
        if let Err(error) = result {
            let error_msg = error.to_string();
            assert!(
                error_msg.contains("invalid array size"),
                "Error should mention invalid array size: {}",
                error_msg
            );
        }
    }

    #[test]
    fn test_valid_array_sizes_still_work() {
        let source = r#"fn test(c: [i32; 100]) -> i32 { let a: [i32; 1] = [1]; let b: [i32; 3] = [1, 2, 3]; return 42; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "Valid array sizes should still work, got: {:?}",
            result.err()
        );
    }
}

mod array_return_call_position {
    use super::*;

    #[test]
    fn let_binding_accepted() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; } fn test() -> i32 { let a: [i32; 3] = make(); return a[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "let binding should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn return_forwarding_accepted() {
        let source = r#"fn inner() -> [i32; 3] { return [1, 2, 3]; } fn outer() -> [i32; 3] { return inner(); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "return forwarding should be accepted, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn standalone_call_passes_type_checker() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; } fn test() -> i32 { make(); return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "compound return call position check migrated to analysis (A016), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn as_argument_passes_type_checker() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; } fn sum(a: [i32; 3]) -> i32 { return a[0]; } fn test() -> i32 { return sum(make()); }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "compound return call position check migrated to analysis (A016), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn index_access_passes_type_checker() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; } fn test() -> i32 { return make()[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "compound return call position check migrated to analysis (A016), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn assignment_passes_type_checker() {
        let source = r#"fn make() -> [i32; 3] { return [1, 2, 3]; } fn test() -> i32 { let mut a: [i32; 3] = [0, 0, 0]; a = make(); return a[0]; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "compound return call assignment check migrated to analysis (A017), got: {:?}",
            result.err()
        );
    }

    #[test]
    fn non_array_return_standalone_accepted() {
        let source =
            r#"fn make() -> i32 { return 42; } fn test() -> i32 { make(); return 0; }"#;
        let result = try_type_check(source);
        assert!(
            result.is_ok(),
            "standalone call to non-array-returning function should be accepted, got: {:?}",
            result.err()
        );
    }
}

/// A named constant used as an array size (`[i32; N]`) once hit a `todo!` deep in
/// the type checker and aborted the compiler and the IDE analysis (#240). It must
/// now surface as an ordinary diagnostic on both the fail-fast and the lossless
/// entry points — never a panic — while compile-time constant evaluation of array
/// sizes remains future work (#79).
mod non_literal_array_size {
    use super::*;
    use inference_type_checker::check_with_diagnostics;
    use inference_type_checker::errors::TypeCheckError;

    /// The issue's exact reproduction.
    const REPRO: &str = "const N: i32 = 3;\n\
fn main() -> i32 {\n\
    let arr: [i32; N] = [1, 2, 3];\n\
    let i: i32 = 0;\n\
    return arr[i];\n\
}";

    /// Type-checks `source` through the lossless entry point, returning the
    /// structured diagnostics. Reaching this return at all proves the checker did
    /// not unwind on the input.
    fn diagnostics(source: &str) -> Vec<TypeCheckError> {
        let arena = build_ast(source.to_string());
        check_with_diagnostics(arena)
            .errors
            .into_iter()
            .map(|d| d.error)
            .collect()
    }

    /// Asserts `source` yields exactly one `NonLiteralArraySize` naming `name`, and
    /// returns its `(start_line, start_column)` so the caller can pin the span.
    fn single_non_literal_size(source: &str, name: &str) -> (u32, u32) {
        let errors = diagnostics(source);
        assert_eq!(
            errors.len(),
            1,
            "expected exactly one diagnostic, got: {errors:?}"
        );
        match &errors[0] {
            TypeCheckError::NonLiteralArraySize { name: got, location } => {
                assert_eq!(got, name, "diagnostic names the size identifier");
                (location.start_line, location.start_column)
            }
            other => panic!("expected NonLiteralArraySize, got {other:?}"),
        }
    }

    #[test]
    fn repro_reports_one_diagnostic_and_never_panics() {
        // The whole point of #240: the lossless path returns rather than unwinding.
        let (line, column) = single_non_literal_size(REPRO, "N");
        // The span points at the `N` in `[i32; N]` on line 3 (the `\`-continued
        // string literal strips each line's leading indentation, so `N` sits at
        // column 16 of `let arr: [i32; N] = [1, 2, 3];`).
        assert_eq!((line, column), (3, 16), "span points at the size identifier");
    }

    #[test]
    fn repro_fail_fast_path_is_an_error_not_a_panic() {
        let arena = build_ast(REPRO.to_string());
        let result = inference_type_checker::TypeCheckerBuilder::build_typed_context(arena);
        let message = result
            .err()
            .expect("named-constant array size is rejected")
            .to_string();
        assert!(
            message.contains("array size must be an integer literal"),
            "fail-fast error carries the diagnostic: {message}"
        );
        assert!(
            message.contains('N'),
            "fail-fast error names the constant: {message}"
        );
        assert!(
            !message.contains("type mismatch"),
            "no cascading size-0 mismatch is reported: {message}"
        );
    }

    #[test]
    fn lossless_path_returns_a_partial_context() {
        // The context is still handed back (populated as far as recovery allowed) so
        // the IDE can keep answering queries on the parts that did check, rather than
        // getting nothing. Returning here at all proves the checker did not unwind.
        let arena = build_ast(REPRO.to_string());
        let outcome = check_with_diagnostics(arena);
        assert_eq!(outcome.errors.len(), 1, "one diagnostic on the lossless path");
        assert!(
            !outcome.typed_context.function_def_ids().is_empty(),
            "the whole-program tables are still built in the partial context"
        );
    }

    #[test]
    fn named_constant_in_let_binding() {
        let source = "const N: i32 = 3;\nfn f() -> i32 { let a: [i32; N] = [1, 2, 3]; return a[0]; }";
        let (line, _column) = single_non_literal_size(source, "N");
        assert_eq!(line, 2, "the diagnostic sits on the let binding's type");
    }

    #[test]
    fn named_constant_in_parameter_position() {
        let source = "const N: i32 = 3;\nfn f(a: [i32; N]) -> i32 { return a[0]; }";
        let (line, _column) = single_non_literal_size(source, "N");
        assert_eq!(line, 2, "the diagnostic sits on the parameter's type");
    }

    #[test]
    fn named_constant_in_return_position() {
        let source = "const N: i32 = 3;\n\
fn f() -> [i32; N] { let a: [i32; 3] = [1, 2, 3]; return a; }";
        // Exactly one diagnostic: the size rejection, with no cascading return-type
        // mismatch against the size-0 sentinel.
        single_non_literal_size(source, "N");
    }

    #[test]
    fn undefined_identifier_as_size_is_reported_as_a_size_error() {
        // An identifier in size position is diagnosed as an unsupported size, not as
        // an undeclared variable — the size expression is never inferred as a value.
        let source = "fn f() -> i32 { let a: [i32; UNDEF] = [1, 2, 3]; return a[0]; }";
        single_non_literal_size(source, "UNDEF");
    }

    #[test]
    fn out_of_range_literal_size_is_invalid_array_size_not_a_panic() {
        // The sibling defect the issue flagged: an out-of-range literal must report a
        // real diagnostic rather than silently becoming a zero-sized array.
        let source = "fn f() -> i32 { let a: [i32; 5000000000] = [1]; return a[0]; }";
        let errors = diagnostics(source);
        assert_eq!(errors.len(), 1, "one diagnostic, got: {errors:?}");
        assert!(
            matches!(errors[0], TypeCheckError::InvalidArraySize { .. }),
            "an out-of-range literal is InvalidArraySize, got {:?}",
            errors[0]
        );
    }

    #[test]
    fn zero_literal_size_still_reports_invalid_array_size() {
        // Regression guard: the size-0 sentinel suppression must not swallow the
        // genuine zero-size rejection.
        let source = "fn f() -> i32 { let a: [i32; 0] = []; return 0; }";
        let errors = diagnostics(source);
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, TypeCheckError::InvalidArraySize { .. })),
            "a literal-zero size is still rejected, got: {errors:?}"
        );
    }
}

/// `[value; N]`: an array whose every element is `value` (#218).
mod array_repeat {
    use super::*;
    use inference_type_checker::errors::TypeCheckError;
    use inference_type_checker::type_info::{NumberType, TypeInfoKind};
    use inference_type_checker::check_with_diagnostics;

    fn diagnostics(source: &str) -> Vec<TypeCheckError> {
        let arena = build_ast(source.to_string());
        check_with_diagnostics(arena)
            .errors
            .into_iter()
            .map(|d| d.error)
            .collect()
    }

    /// Asserts `source` type-checks with no diagnostic.
    fn clean(source: &str) {
        let errors = diagnostics(source);
        assert!(errors.is_empty(), "`{source}` must type-check, got: {errors:?}");
    }

    /// The repeat takes the element type its position expects, at every width,
    /// and the declared length — so it is accepted wherever a list of the same
    /// length would be.
    #[test]
    fn a_repeat_has_the_declared_array_type() {
        for source in [
            "fn f() -> i64 { let a: [i64; 3] = [5; 3]; return a[0]; }",
            "fn f() -> u8 { let a: [u8; 16] = [255; 16]; return a[0]; }",
            "fn f() -> bool { let a: [bool; 2] = [true; 2]; return a[1]; }",
            "fn f() -> i32 { let mut a: [i32; 4] = [1, 2, 3, 4]; a = [0; 4]; return a[0]; }",
            "fn f() -> [i32; 4] { return [7; 4]; }",
            "const A: [i32; 8] = [0; 8];",
        ] {
            clean(source);
        }
    }

    /// The literal records `[T; N]`, with `T` taken from the declared element
    /// type rather than the `i32` a bare literal would default to.
    #[test]
    fn the_repeat_records_its_array_type() {
        let source = "fn f() -> i64 { let a: [i64; 3] = [5; 3]; return a[0]; }";
        let arena = build_ast(source.to_string());
        let ctx = TypeCheckerBuilder::build_typed_context(arena)
            .expect("type-checks")
            .typed_context();
        let repeat = ctx
            .arena()
            .exprs
            .iter()
            .find(|(_, data)| matches!(data.kind, inference_ast::nodes::Expr::ArrayRepeat { .. }))
            .map(|(id, _)| id)
            .expect("the source holds a repeat");
        let ty = ctx
            .get_node_typeinfo(inference_ast::ids::NodeId::Expr(repeat))
            .expect("the repeat is typed");
        match ty.kind {
            TypeInfoKind::Array(element, 3) => {
                assert_eq!(element.kind, TypeInfoKind::Number(NumberType::I64));
            }
            other => panic!("expected `[i64; 3]`, got {other:?}"),
        }
    }

    /// Repeats nest, and the value may be a struct literal or a binding.
    #[test]
    fn repeats_nest_and_repeat_compound_values() {
        clean("fn f() -> i32 { let g: [[i32; 3]; 2] = [[1; 3]; 2]; return g[1][2]; }");
        clean(
            "struct P { x: i32; y: i32; }\n\
             fn f() -> i32 { let ps: [P; 4] = [P { x: 1, y: 2 }; 4]; return ps[3].y; }",
        );
        clean(
            "fn f() -> i32 { let row: [i32; 2] = [1, 2]; let g: [[i32; 2]; 3] = [row; 3]; \
             return g[2][1]; }",
        );
    }

    /// A count that disagrees with the declared length is a type mismatch,
    /// naming both array types.
    #[test]
    fn a_count_other_than_the_declared_length_is_a_mismatch() {
        let errors = diagnostics("fn f() -> i32 { let a: [i32; 3] = [0; 4]; return a[0]; }");
        assert_eq!(errors.len(), 1, "{errors:?}");
        let rendered = errors[0].to_string();
        assert!(
            rendered.contains("[i32; 3]") && rendered.contains("[i32; 4]"),
            "{rendered}"
        );
    }

    /// The count follows the rule an array type's size follows, with the same
    /// diagnostics: zero and out-of-range literals are invalid sizes, and a
    /// name is a non-literal size.
    #[test]
    fn the_count_is_held_to_the_array_size_rule() {
        for (source, expected) in [
            ("fn f() { let a: [i32; 1] = [0; 0]; }", "InvalidArraySize"),
            ("fn f() { let a: [i32; 1] = [0; 5000000000]; }", "InvalidArraySize"),
            ("fn f() { let a: [i32; 1] = [0; -1]; }", "InvalidArraySize"),
            ("fn f() { let n: i32 = 1; let a: [i32; 1] = [0; n]; }", "NonLiteralArraySize"),
            ("fn f() { let a: [i32; 2] = [0; 1 + 1]; }", "RepeatCountNotLiteral"),
        ] {
            let errors = diagnostics(source);
            assert!(
                errors.iter().any(|e| format!("{e:?}").starts_with(expected)),
                "`{source}` must report {expected}, got: {errors:?}"
            );
        }
    }

    /// The value is evaluated once, so `@` in it would draw once for every
    /// element; it is refused, wherever in the value it sits, with the remedy.
    #[test]
    fn an_uzumaki_in_the_value_is_refused() {
        for source in [
            "fn f() { forall { let a: [i32; 4] = [@; 4]; } }",
            "fn f() { forall { let g: [[i32; 2]; 2] = [[0, @]; 2]; } }",
        ] {
            let errors = diagnostics(source);
            assert!(
                errors
                    .iter()
                    .any(|e| matches!(e, TypeCheckError::RepeatedUzumaki { .. })),
                "`{source}` must refuse the repeated `@`, got: {errors:?}"
            );
        }
        clean("fn f() { forall { let a: [i32; 4] = @; } }");
    }
}
