//! Module-scope constants at type check: what an initializer may contain, what
//! its value is, and where a compound one is placed in the static data region
//! (#211).
//!
//! The type checker computes every module constant itself, under the program's
//! own arithmetic, so a refusal here is either an initializer that is not a
//! constant expression or one whose operation would trap if the program ran it.
//! Each is reported once, at the expression that fails, against the file the
//! constant is declared in.

use crate::utils::{build_ast, build_multi_file_ast, try_type_check_multi_file};
use inference_type_checker::errors::{ConstEvalFailure, TypeCheckError};
use inference_type_checker::module_consts::ConstValue;
use inference_type_checker::type_info::NumberType;
use inference_type_checker::typed_context::TypedContext;
use inference_type_checker::{TypeCheckDiagnostic, check_with_diagnostics};

fn check(source: &str) -> (TypedContext, Vec<TypeCheckDiagnostic>) {
    let outcome = check_with_diagnostics(build_ast(source.to_string()));
    (outcome.typed_context, outcome.errors)
}

/// The errors of `source`, which must have some.
fn errors(source: &str) -> Vec<TypeCheckError> {
    let (_, errors) = check(source);
    assert!(!errors.is_empty(), "expected a type error for: {source}");
    errors.into_iter().map(|d| d.error).collect()
}

/// The single evaluation failure `source` reports.
fn failure(source: &str) -> ConstEvalFailure {
    let failures: Vec<ConstEvalFailure> = errors(source)
        .into_iter()
        .filter_map(|e| match e {
            TypeCheckError::ConstEvaluationFailed { reason, .. } => Some(reason),
            _ => None,
        })
        .collect();
    let [only] = failures.as_slice() else {
        panic!("expected exactly one evaluation failure, got {failures:?}");
    };
    only.clone()
}

/// The value of the module constant named `name` in a program that checks.
fn value_of(source: &str, name: &str) -> ConstValue {
    let (ctx, errors) = check(source);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let def_id = ctx
        .source_files()
        .flat_map(|file| file.defs.iter().copied())
        .find(|&def| ctx.arena().def_name(def) == name)
        .unwrap_or_else(|| panic!("no definition `{name}`"));
    ctx.module_const_value(def_id)
        .unwrap_or_else(|| panic!("`{name}` has no value"))
        .clone()
}

fn int(value: i128, number: NumberType) -> ConstValue {
    ConstValue::Int {
        value: value.into(),
        number,
    }
}

#[test]
fn a_function_call_is_not_a_constant_expression() {
    let errs = errors("fn f() -> i32 { return 1; }\nconst X: i32 = f() + 1;");
    let [
        TypeCheckError::NonConstantInitializer {
            name,
            construct,
            location,
        },
    ] = errs.as_slice()
    else {
        panic!("expected one NonConstantInitializer, got {errs:?}");
    };
    assert_eq!(name, "X");
    assert_eq!(*construct, "a function call");
    assert_eq!((location.start_line, location.start_column), (2, 16));
    let text = errs[0].to_string();
    assert!(
        text.contains("the initializer of `const X` must be a constant expression"),
        "{text}"
    );
}

#[test]
fn a_non_deterministic_value_is_not_a_constant_expression() {
    let errs = errors("const X: i32 = @;");
    assert!(
        errs.iter().any(
            |e| matches!(e, TypeCheckError::NonConstantInitializer { construct, .. }
            if construct.starts_with("`@`"))
        ),
        "{errs:?}"
    );
}

/// A checked operator whose exact result leaves the type has no value: the
/// program would trap. `wrapping` asks for the wrap and gets it.
#[test]
fn a_checked_overflow_is_refused_and_a_wrapping_one_wraps() {
    assert_eq!(
        failure("const X: i8 = 100 + 100;"),
        ConstEvalFailure::Overflow {
            op: "+",
            exact: Some(200.into()),
            number: NumberType::I8
        }
    );
    assert_eq!(
        failure("const M: i64 = -9223372036854775808;\nconst X: i64 = -M;"),
        ConstEvalFailure::Overflow {
            op: "-",
            exact: Some(9_223_372_036_854_775_808_u64.into()),
            number: NumberType::I64
        }
    );
    assert_eq!(
        value_of("const X: i8 = wrapping(100 + 100);", "X"),
        int(-56, NumberType::I8)
    );
    let text = errors("const X: u16 = 65535 * 2;")[0].to_string();
    assert!(
        text.contains(
            "`const X` cannot be computed: `*` produces 131070, which does not fit `u16`"
        ),
        "{text}"
    );
    assert!(text.contains("wrapping(...)"), "{text}");
}

/// Division by a constant that is zero is refused at the operation; a literal
/// zero divisor is the type checker's existing error and is not reported twice.
#[test]
fn division_by_zero_is_refused_once() {
    assert_eq!(
        failure("const Z: i32 = 0;\nconst X: i32 = 7 % Z;"),
        ConstEvalFailure::DivisionByZero { op: "%" }
    );
    let errs = errors("const X: i32 = 7 / 0;");
    assert_eq!(errs.len(), 1, "one error for one mistake: {errs:?}");
    assert!(
        matches!(errs[0], TypeCheckError::DivisionByZero { .. }),
        "{errs:?}"
    );
}

#[test]
fn the_smallest_signed_value_divided_by_minus_one_is_refused() {
    assert_eq!(
        failure("const M: i32 = -2147483648;\nconst X: i32 = M / -1;"),
        ConstEvalFailure::DivisionOverflow {
            number: NumberType::I32
        }
    );
    assert_eq!(
        value_of("const M: i32 = -2147483648;\nconst X: i32 = M % -1;", "X"),
        int(0, NumberType::I32),
        "the remainder has a value: zero"
    );
}

#[test]
fn a_shift_by_the_width_or_more_is_refused() {
    assert_eq!(
        failure("const S: u8 = 8;\nconst X: u8 = 1 << S;"),
        ConstEvalFailure::ShiftCountOutOfRange {
            op: "<<",
            count: 8.into(),
            number: NumberType::U8
        }
    );
    assert_eq!(
        failure("const S: i32 = -1;\nconst X: i32 = 8 >> S;"),
        ConstEvalFailure::ShiftCountOutOfRange {
            op: ">>",
            count: (-1).into(),
            number: NumberType::I32
        },
        "a negative count is refused too, though the instruction would mask it"
    );
    assert_eq!(
        value_of("const X: u8 = 1 << 7;", "X"),
        int(128, NumberType::U8)
    );
    assert_eq!(
        value_of("const X: i32 = 1 << 31;", "X"),
        int(i128::from(i32::MIN), NumberType::I32),
        "a shift wraps as the instruction does"
    );
}

#[test]
fn an_index_past_the_end_of_a_constant_is_refused() {
    assert_eq!(
        failure("const T: [i32; 2] = [1, 2];\nconst X: i32 = T[2];"),
        ConstEvalFailure::IndexOutOfBounds {
            index: 2.into(),
            length: 2
        }
    );
}

/// A literal outside its type's range is analysis rule A022's to report, in an
/// initializer as in a body (#529), so the evaluator says nothing of its own:
/// the constant is left without a value and the type check is otherwise clean.
#[test]
fn a_literal_that_does_not_fit_its_type_leaves_the_constant_without_a_value() {
    let (ctx, errors) = check("const X: u8 = 256;");
    assert!(errors.is_empty(), "A022 reports this, not the evaluator: {errors:?}");
    let x = ctx
        .source_files()
        .flat_map(|file| file.defs.iter().copied())
        .find(|&def| ctx.arena().def_name(def) == "X")
        .expect("X is declared");
    assert!(ctx.module_const_value(x).is_none());
}

/// Whether an initializer is a constant expression depends on what is written
/// in it, not on its values: a call or an `@` in an operand evaluation would
/// skip is refused all the same, at that operand (#529).
#[test]
fn a_call_or_uzumaki_evaluation_would_not_reach_is_still_refused() {
    let cases = [
        (
            "fn g() -> i32 { return 1; }\nconst Z: bool = false && g() > 0;",
            "a function call",
            (2, 26),
        ),
        (
            "fn g() -> i32 { return 1; }\nconst Z: bool = true || g() > 0;",
            "a function call",
            (2, 25),
        ),
        ("const Z: bool = true || @;", "`@`, a non-deterministic value,", (1, 25)),
        ("const Z: bool = false && @;", "`@`, a non-deterministic value,", (1, 26)),
    ];
    for (source, expected, at) in cases {
        let errs = errors(source);
        let refusals: Vec<_> = errs
            .iter()
            .filter_map(|e| match e {
                TypeCheckError::NonConstantInitializer {
                    construct,
                    location,
                    ..
                } => Some((*construct, (location.start_line, location.start_column))),
                _ => None,
            })
            .collect();
        assert_eq!(refusals, [(expected, at)], "{source}: {errs:?}");
    }
}

/// Changing the value that decides a short circuit does not change whether the
/// initializer is refused: both spellings are, for the same call.
#[test]
fn constness_does_not_change_with_the_value_of_a_literal() {
    for left in ["false", "true"] {
        let source =
            format!("fn g() -> i32 {{ return 1; }}\nconst Z: bool = {left} && g() > 0;");
        let errs = errors(&source);
        assert!(
            errs.iter()
                .any(|e| matches!(e, TypeCheckError::NonConstantInitializer { .. })),
            "{source}: {errs:?}"
        );
    }
}

/// The same holds for `==` and `!=` between arrays or structs, which no
/// initializer may hold: the operator is refused whether or not the short
/// circuit before it lets evaluation reach it, and it is refused once.
#[test]
fn a_compound_comparison_is_refused_on_either_side_of_a_short_circuit() {
    for prelude_and_operand in [
        ("const A: [i32; 2] = [1, 2];", "A == [1, 2]"),
        ("const A: [i32; 2] = [1, 2];", "A != [1, 2]"),
        (
            "struct P { x: i32; }\nconst A: P = P { x: 1 };",
            "A == P { x: 1 }",
        ),
    ] {
        let (prelude, operand) = prelude_and_operand;
        for left in ["false", "true"] {
            let source = format!("{prelude}\nconst B: bool = {left} && {operand};");
            let errs = errors(&source);
            let refusals: Vec<String> = errs
                .iter()
                .filter(|e| matches!(e, TypeCheckError::NonConstantInitializer { .. }))
                .map(ToString::to_string)
                .collect();
            assert_eq!(refusals.len(), 1, "{source}: {errs:?}");
            assert!(
                refusals[0].contains("an operator applied to an array or a struct"),
                "{source}: {refusals:?}"
            );
        }
    }
}

/// Every call and `@` in an initializer is reported, each once, in source
/// order; a call's arguments are not searched, since the call is already not
/// constant.
#[test]
fn each_non_constant_construct_is_reported_once() {
    let errs = errors("fn g(x: i32) -> i32 { return x; }\nconst Z: i32 = g(g(1)) + g(2);");
    let columns: Vec<u32> = errs
        .iter()
        .filter_map(|e| match e {
            TypeCheckError::NonConstantInitializer { location, .. } => Some(location.start_column),
            _ => None,
        })
        .collect();
    assert_eq!(columns, [16, 26], "{errs:?}");
}

/// `&&` and `||` evaluate their right operand only when the left one does not
/// decide, as the program does, so an operand that would trap is not reached.
#[test]
fn short_circuit_operators_skip_an_operand_they_do_not_need() {
    let source = "const Z: i32 = 0;\nconst X: bool = Z != 0 && 10 / Z > 1;";
    assert_eq!(value_of(source, "X"), ConstValue::Bool(false));
}

/// A struct literal's fields are values the cycle check reads, so two struct
/// constants built from each other are a cycle rather than an evaluation that
/// recurses.
#[test]
fn a_value_cycle_through_struct_literals_is_reported() {
    let errs =
        errors("struct P { x: i32; }\nconst A: P = P { x: B.x };\nconst B: P = P { x: A.x };");
    assert!(
        errs.iter()
            .any(|e| matches!(e, TypeCheckError::CircularDefinition { .. })),
        "{errs:?}"
    );
    assert!(
        !errs
            .iter()
            .any(|e| matches!(e, TypeCheckError::ConstEvaluationFailed { .. })),
        "the cycle is reported once, as a cycle: {errs:?}"
    );
}

/// A struct constant's fields are held in declaration order whatever order the
/// literal wrote them in, which is the order the static data lays them out.
#[test]
fn struct_values_hold_their_fields_in_declaration_order() {
    let value = value_of(
        "struct P { a: u8; b: i64; }\nconst X: P = P { b: -1, a: 2 };",
        "X",
    );
    assert_eq!(
        value,
        ConstValue::Struct(
            vec![
                ("a".to_string(), int(2, NumberType::U8)),
                ("b".to_string(), int(-1, NumberType::I64)),
            ]
            .into()
        )
    );
}

/// Only compound constants a body reads are placed, in source order, each at
/// its natural alignment; a scalar and a constant only another initializer
/// reads take no bytes.
#[test]
fn the_static_data_region_holds_what_bodies_read_at_natural_alignment() {
    let (ctx, errors) = check(
        "const K: i64 = 3;\n\
         const BYTE: [u8; 3] = [1, 2, 3];\n\
         const UNREAD: [i64; 4] = [1, 2, 3, 4];\n\
         const WIDE: [i64; 2] = [UNREAD[0], K];\n\
         pub fn f() -> i64 { return WIDE[1]; }\n\
         pub fn g() -> u8 { return BYTE[2]; }",
    );
    assert!(errors.is_empty(), "{errors:?}");
    let data = ctx.static_data();
    let placed: Vec<(&str, u64, u64)> = data
        .entries()
        .iter()
        .map(|entry| (entry.name.as_str(), entry.offset, entry.size))
        .collect();
    assert_eq!(placed, [("BYTE", 0, 3), ("WIDE", 8, 16)]);
    assert_eq!(data.size(), 24);
    let image = data.image(&ctx);
    assert_eq!(&image[..3], &[1, 2, 3]);
    assert_eq!(&image[3..8], &[0; 5], "padding is zero");
    assert_eq!(&image[8..16], &1i64.to_le_bytes());
    assert_eq!(&image[16..24], &3i64.to_le_bytes());
}

/// A constant reached through an item import is a `const` like any other: a
/// write to it, or into it, is refused.
#[test]
fn a_write_to_an_imported_constant_is_refused() {
    let entry = "use lib::t::{C};\npub fn f() { C[0] = 1; }";
    let lib = "pub const C: [i32; 2] = [1, 2];";
    let err = try_type_check_multi_file(&[(vec![], entry), (vec!["lib", "t"], lib)])
        .err()
        .expect("the write must be refused")
        .to_string();
    assert!(
        err.contains("cannot assign to immutable variable `C`"),
        "{err}"
    );
}

/// An evaluation failure in another file names that file.
#[test]
fn a_failure_in_another_file_names_that_file() {
    let entry = "use lib::t::{C};\npub fn f() -> i32 { return C; }";
    let lib = "pub const C: i32 = 2147483647 + 1;";
    let outcome = check_with_diagnostics(build_multi_file_ast(&[
        (vec![], entry),
        (vec!["lib", "t"], lib),
    ]));
    let failed = outcome
        .errors
        .iter()
        .find(|d| matches!(d.error, TypeCheckError::ConstEvaluationFailed { .. }))
        .expect("the overflow is reported");
    assert_eq!(failed.file_label.as_deref(), Some("lib::t"));
}

/// The value of a conversion in a constant initializer: the operand's value
/// whenever the target holds it, lossless or not.
#[test]
fn a_conversion_keeps_a_value_the_target_holds() {
    for (source, expected) in [
        (
            "const A: u32 = 7;\nconst B: u64 = A as u64;",
            int(7, NumberType::U64),
        ),
        (
            "const A: i32 = 5;\nconst B: u8 = A as u8;",
            int(5, NumberType::U8),
        ),
        (
            "const A: u16 = 255;\nconst B: u8 = A as u8;",
            int(255, NumberType::U8),
        ),
        (
            "const A: i32 = -128;\nconst B: i8 = A as i8;",
            int(-128, NumberType::I8),
        ),
        (
            "const A: i8 = -1;\nconst B: i64 = A as i64;",
            int(-1, NumberType::I64),
        ),
        (
            "const A: u64 = 9223372036854775807;\nconst B: i64 = A as i64;",
            int(i128::from(i64::MAX), NumberType::I64),
        ),
        (
            "const A: i64 = 0;\nconst B: u64 = A as u64;",
            int(0, NumberType::U64),
        ),
        (
            "const A: u8 = 200;\nconst B: u16 = A as u16 + A as u16;",
            int(400, NumberType::U16),
        ),
        (
            "const A: u32 = 7;\nconst B: u64 = A as u64 * 2;",
            int(14, NumberType::U64),
        ),
    ] {
        assert_eq!(value_of(source, "B"), expected, "{source}");
    }
}

/// A checked conversion of a value the target does not hold would trap, so the
/// constant has no value; the refusal is at the conversion and names the value
/// and the target.
#[test]
fn a_checked_conversion_of_a_value_the_target_lacks_is_refused() {
    for (source, value, to) in [
        (
            "const A: u16 = 256;\nconst B: u8 = A as u8;",
            256,
            NumberType::U8,
        ),
        (
            "const A: i32 = -1;\nconst B: u64 = A as u64;",
            -1,
            NumberType::U64,
        ),
        (
            "const A: u32 = 2147483648;\nconst B: i32 = A as i32;",
            2_147_483_648,
            NumberType::I32,
        ),
        (
            "const A: i32 = 128;\nconst B: i8 = A as i8;",
            128,
            NumberType::I8,
        ),
        (
            "const A: i32 = -129;\nconst B: i8 = A as i8;",
            -129,
            NumberType::I8,
        ),
        (
            "const A: i64 = -9223372036854775808;\nconst B: i32 = A as i32;",
            i128::from(i64::MIN),
            NumberType::I32,
        ),
        (
            "const A: u64 = 18446744073709551615;\nconst B: i64 = A as i64;",
            i128::from(u64::MAX),
            NumberType::I64,
        ),
        (
            "const A: u16 = 300;\nconst B: u64 = A as u8 as u64;",
            300,
            NumberType::U8,
        ),
        (
            "const A: u16 = 300;\nconst B: u8 = checked(A as u8);",
            300,
            NumberType::U8,
        ),
    ] {
        assert_eq!(
            failure(source),
            ConstEvalFailure::CastOutOfRange {
                value: value.into(),
                to
            },
            "{source}"
        );
    }
    let errs = errors("const A: u16 = 256;\nconst B: u8 = A as u8;");
    let [TypeCheckError::ConstEvaluationFailed { name, location, .. }] = errs.as_slice() else {
        panic!("expected one evaluation failure, got {errs:?}");
    };
    assert_eq!(name, "B");
    assert_eq!((location.start_line, location.start_column), (2, 15));
    assert_eq!(
        errs[0].to_string(),
        "2:15: `const B` cannot be computed: `as u8` receives 256, which does not fit `u8` \
         (0..=255); write `wrapping(... as u8)` to keep the low 8 bits (`0`) if that is the \
         value you mean"
    );
}

/// Under `wrapping` a conversion of a value the target does not hold keeps
/// its low bits, read at the target's signedness: Rust's `as`.
#[test]
fn a_wrapping_conversion_keeps_the_low_bits() {
    for (source, expected) in [
        (
            "const A: u16 = 300;\nconst B: u8 = wrapping(A as u8);",
            int((300u16 as u8).into(), NumberType::U8),
        ),
        (
            "const A: i32 = -1;\nconst B: u32 = wrapping(A as u32);",
            int(((-1i32) as u32).into(), NumberType::U32),
        ),
        (
            "const A: u64 = 18446744073709551615;\nconst B: i64 = wrapping(A as i64);",
            int((u64::MAX as i64).into(), NumberType::I64),
        ),
        (
            "const A: i32 = 128;\nconst B: i8 = wrapping(A as i8);",
            int((128i32 as i8).into(), NumberType::I8),
        ),
        (
            "const A: i32 = -129;\nconst B: i8 = wrapping(A as i8);",
            int(((-129i32) as i8).into(), NumberType::I8),
        ),
        (
            "const A: i64 = -9223372036854775808;\nconst B: u8 = wrapping(A as u8);",
            int((i64::MIN as u8).into(), NumberType::U8),
        ),
        (
            "const A: u32 = 65535;\nconst B: i16 = wrapping(A as i16);",
            int((65535u32 as i16).into(), NumberType::I16),
        ),
        (
            "const A: i8 = -1;\nconst B: u64 = wrapping(A as u64);",
            int(((-1i8) as u64).into(), NumberType::U64),
        ),
        (
            "const A: u64 = 4294967296;\nconst B: u32 = wrapping(A as u32);",
            int((4_294_967_296u64 as u32).into(), NumberType::U32),
        ),
        (
            "const A: i32 = -1;\nconst B: u64 = wrapping(A as u32 as u64);",
            int(((-1i32) as u32 as u64).into(), NumberType::U64),
        ),
        (
            "const A: u16 = 300;\nconst B: u8 = wrapping(A as u8 + 1);",
            int((300u16 as u8 + 1).into(), NumberType::U8),
        ),
    ] {
        assert_eq!(value_of(source, "B"), expected, "{source}");
    }
    assert_eq!(300u16 as u8, 44);
    assert_eq!(128i32 as i8, -128);
    assert_eq!(u64::MAX as i64, -1);
}

/// A conversion the type checker refused has no value to compute; the
/// constant stops there, reporting only the type error.
#[test]
fn an_ill_typed_conversion_stops_evaluation_quietly() {
    for source in [
        "const A: bool = true;\nconst B: u64 = A as u64;",
        "const A: u64 = 1;\nconst B: u64 = A as u64;",
        "const B: u64 = 5 as u64;",
        "const A: u64 = 1;\nconst B: u64 = A as u64 + 1;",
    ] {
        let errs = errors(source);
        assert_eq!(errs.len(), 1, "{source}: {errs:?}");
        assert!(
            matches!(
                errs[0],
                TypeCheckError::InvalidCast { .. }
                    | TypeCheckError::RedundantCast { .. }
                    | TypeCheckError::CastOfLiteral { .. }
            ),
            "{source}: {errs:?}"
        );
    }
    // A refused conversion still has its target as its type, so the outer
    // conversion is from `bool` and is refused for that, and evaluation stops
    // without a third diagnostic.
    let source = "const A: u64 = 1;\nconst B: u64 = (A as bool) as u64;";
    let errs = errors(source);
    assert_eq!(errs.len(), 2, "{source}: {errs:?}");
    assert!(
        errs.iter()
            .all(|e| matches!(e, TypeCheckError::InvalidCast { .. })),
        "{source}: {errs:?}"
    );
}

/// A constant converted from one declared after it is evaluated after it:
/// the conversion's operand is a dependency like any other read.
#[test]
fn a_conversion_orders_its_operand_first() {
    let source = "const B: u64 = A as u64;\nconst A: u32 = 7;";
    assert_eq!(value_of(source, "B"), int(7, NumberType::U64));
    let (ctx, _) = check(source);
    let order: Vec<String> = ctx
        .definition_order()
        .iter()
        .map(|&id| ctx.arena().def_name(id).to_string())
        .collect();
    let pos = |name: &str| order.iter().position(|n| n == name).unwrap();
    assert!(pos("A") < pos("B"), "{order:?}");

    let source =
        "const C: i64 = wrapping(B as i64) * 2;\nconst B: u64 = A as u64;\nconst A: u8 = 3;";
    assert_eq!(value_of(source, "C"), int(6, NumberType::I64));
}

/// Two constants converted from each other are a cycle, reported as one.
#[test]
fn a_value_cycle_through_conversions_is_reported() {
    let errs = errors("const A: u32 = B as u32;\nconst B: u64 = A as u64;");
    let cycles: Vec<String> = errs
        .iter()
        .filter(|e| matches!(e, TypeCheckError::CircularDefinition { .. }))
        .map(ToString::to_string)
        .collect();
    assert_eq!(cycles.len(), 1, "{errs:?}");
    assert!(
        cycles[0].contains("circular definition detected"),
        "{cycles:?}"
    );
    assert!(
        !errs
            .iter()
            .any(|e| matches!(e, TypeCheckError::ConstEvaluationFailed { .. })),
        "the cycle is reported once, as a cycle: {errs:?}"
    );
}

/// A constant's declared type is held to the rule a `let`'s is: an array of
/// length zero is refused, at module scope and in a body, so no read of one
/// reaches code generation with no memory to load from (#528).
#[test]
fn a_zero_length_constant_type_is_refused() {
    for source in [
        "const S: [i32; 0] = [];\npub fn f(i: i32) -> i32 { return S[i]; }",
        "pub fn f() -> i32 { const S: [i32; 0] = []; return 0; }",
    ] {
        let errs = errors(source);
        assert!(
            errs.iter().any(|e| matches!(
                e,
                TypeCheckError::InvalidArraySize { size, .. } if size == "0"
            )),
            "expected an invalid array size for `{source}`, got {errs:?}"
        );
    }
}

/// A `wrapping` product of two `u64`s whose exact value is past the 128-bit
/// signed range is the low 64 bits, in every build profile (#528).
#[test]
fn a_wrapping_product_past_the_evaluators_own_width_wraps() {
    let source = "const A: u64 = 18446744073709551615;\nconst B: u64 = wrapping(A * A);";
    assert_eq!(value_of(source, "B"), int(1, NumberType::U64));
}

/// A constant of more bytes than the largest linear memory holds has no value,
/// and its size is never computed past what `u64` counts (#528).
#[test]
fn a_constant_larger_than_any_memory_is_refused() {
    let just_over = "const B: [[u8; 65536]; 65537] = [[0; 65536]; 65537];";
    assert_eq!(
        failure(just_over),
        ConstEvalFailure::TooLarge {
            bytes: (1 << 32) + 65536
        }
    );
    for uncountable in [
        "const B: [[[u64; 4000000000]; 4000000000]; 2] = [[[0; 4000000000]; 4000000000]; 2];",
        "const B: [[u64; 2147483648]; 1073741824] = [[7; 2147483648]; 1073741824];",
    ] {
        assert_eq!(
            failure(uncountable),
            ConstEvalFailure::TooLarge { bytes: u64::MAX },
            "{uncountable}"
        );
    }
    let whole_memory = "const B: [[u8; 65536]; 65536] = [[0; 65536]; 65536];";
    assert_eq!(value_of(whole_memory, "B").byte_size(), 1 << 32);
}

/// A constant built from two copies of another shares the other's value, so a
/// chain of them costs what its source does. Thirty links copied element by
/// element would be a billion values (#528).
#[test]
fn a_constant_built_from_constants_shares_their_values() {
    let mut source = String::from("const A0: [u8; 2] = [1, 2];\n");
    let mut ty = String::from("[u8; 2]");
    for level in 1..=30 {
        ty = format!("[{ty}; 2]");
        let below = level - 1;
        source.push_str(&format!("const A{level}: {ty} = [A{below}, A{below}];\n"));
    }
    assert_eq!(value_of(&source, "A30").byte_size(), 1 << 31);
}

/// The same holds for structs, whose size is the sum of their fields': each
/// constant of the chain is measured from the two it names, not by walking the
/// billions of fields beneath them, so the chain is checked in the time its
/// source takes and the first link past the largest memory is the one refused
/// (#528).
#[test]
fn a_struct_constant_built_from_constants_is_measured_once() {
    let mut source = String::from("struct S0 { a: bool; }\nconst A0: S0 = S0 { a: true };\n");
    for level in 1..=40 {
        let below = level - 1;
        source.push_str(&format!(
            "struct S{level} {{ a: S{below}; b: S{below}; }}\n\
             const A{level}: S{level} = S{level} {{ a: A{below}, b: A{below} }};\n"
        ));
    }
    let failures: Vec<(String, ConstEvalFailure)> = errors(&source)
        .into_iter()
        .filter_map(|e| match e {
            TypeCheckError::ConstEvaluationFailed { name, reason, .. } => Some((name, reason)),
            _ => None,
        })
        .collect();
    assert_eq!(
        failures.first(),
        Some(&("A33".to_string(), ConstEvalFailure::TooLarge { bytes: 1 << 33 })),
        "{failures:?}"
    );
}

/// Constants are computed dependencies first, so a long chain declared with
/// each constant ahead of the one it reads is no deeper to evaluate than the
/// same chain declared in order (#528).
#[test]
fn a_long_chain_declared_dependents_first_is_evaluated_without_recursion() {
    const LINKS: usize = 20_000;
    let mut source = String::new();
    for link in (1..=LINKS).rev() {
        let below = link - 1;
        source.push_str(&format!("const C{link}: i64 = C{below} + 1;\n"));
    }
    source.push_str("const C0: i64 = 0;\n");
    assert_eq!(
        value_of(&source, &format!("C{LINKS}")),
        int(LINKS as i128, NumberType::I64)
    );
}

/// An operator over two arrays or two structs has no constant value, and says
/// so at the operator instead of leaving the constant silently without one
/// (#528).
#[test]
fn an_operator_over_compound_operands_is_refused_by_name() {
    let errs = errors("const A: [i32; 2] = [1, 2];\nconst B: bool = A == [1, 2];");
    assert!(
        errs.iter().any(|e| matches!(
            e,
            TypeCheckError::NonConstantInitializer { name, construct, .. }
                if name == "B" && construct.contains("array")
        )),
        "expected a refusal naming `B`, got {errs:?}"
    );
}
