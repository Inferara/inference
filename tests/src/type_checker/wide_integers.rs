//! `u128` and `i128` at type check (#559).
//!
//! The two 128-bit types are ordinary integer types to the type checker:
//! a literal takes either from its position, every operator their narrower
//! kin have applies to them, `as` converts to and from them, and a module
//! constant of either is computed exactly and laid out as sixteen
//! little-endian bytes, low word first, aligned at eight. Whether a literal
//! fits is the analysis rule A022's question and is tested there; code
//! generation refusing the types is tested with the pipeline.

use crate::utils::build_ast;
use inference_ast::ids::NodeId;
use inference_ast::nodes::Expr;
use inference_type_checker::check_with_diagnostics;
use inference_type_checker::module_consts::ConstValue;
use inference_type_checker::type_info::{CastKind, NumberType, TypeInfo, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;

const U128_MAX: &str = "340282366920938463463374607431768211455";
const I128_MAX: &str = "170141183460469231731687303715884105727";
const I128_MIN: &str = "-170141183460469231731687303715884105728";

const WIDE: [(&str, NumberType); 2] = [("u128", NumberType::U128), ("i128", NumberType::I128)];

fn check(source: &str) -> (TypedContext, Vec<String>) {
    let outcome = check_with_diagnostics(build_ast(source.to_string()));
    let errors = outcome
        .errors
        .into_iter()
        .map(|d| d.error.to_string())
        .collect();
    (outcome.typed_context, errors)
}

fn accepted(source: &str) -> TypedContext {
    let (ctx, errors) = check(source);
    assert!(errors.is_empty(), "{source}: {errors:?}");
    ctx
}

fn number(number: NumberType) -> TypeInfo {
    TypeInfo {
        kind: TypeInfoKind::Number(number),
        type_params: vec![],
    }
}

/// The type recorded for every number literal in `ctx`, in allocation order.
fn literal_types(ctx: &TypedContext) -> Vec<(String, Option<TypeInfo>)> {
    ctx.arena()
        .exprs
        .iter()
        .filter_map(|(id, data)| match &data.kind {
            Expr::NumberLiteral { value } => {
                Some((value.clone(), ctx.get_node_typeinfo(NodeId::Expr(id))))
            }
            _ => None,
        })
        .collect()
}

/// The value of the module constant named `name` in a program that checks.
fn value_of(ctx: &TypedContext, name: &str) -> ConstValue {
    let def_id = ctx
        .source_files()
        .flat_map(|file| file.defs.iter().copied())
        .find(|&def| ctx.arena().def_name(def) == name)
        .unwrap_or_else(|| panic!("no definition `{name}`"));
    ctx.module_const_value(def_id)
        .unwrap_or_else(|| panic!("`{name}` has no value"))
        .clone()
}

/// A literal takes a 128-bit type from every position that fixes one, at the
/// values that matter at that width: zero, one past `u64`, the `i128` ends and
/// the `u128` maximum.
#[test]
fn a_literal_takes_a_128_bit_type_from_its_position() {
    let cases = [
        ("u128", "0"),
        ("u128", "18446744073709551616"),
        ("u128", I128_MAX),
        ("u128", "170141183460469231731687303715884105728"),
        ("u128", U128_MAX),
        ("i128", "0"),
        ("i128", "18446744073709551616"),
        ("i128", I128_MAX),
        ("i128", I128_MIN),
    ];
    for (ty, literal) in cases {
        let expected = if ty == "u128" {
            NumberType::U128
        } else {
            NumberType::I128
        };
        for source in [
            format!("fn f() {{ let x: {ty} = {literal}; }}"),
            format!("fn f() -> {ty} {{ return {literal}; }}"),
            format!("fn g(v: {ty}) {{ }} fn f() {{ g({literal}); }}"),
            format!("fn f() {{ let a: [{ty}; 2] = [{literal}, 0]; }}"),
            format!("struct S {{ v: {ty}; }} fn f() {{ let s: S = S {{ v: {literal} }}; }}"),
            format!("fn f(y: {ty}) -> bool {{ return y == {literal}; }}"),
            format!("const K: {ty} = {literal};"),
        ] {
            let ctx = accepted(&source);
            let typed: Vec<_> = literal_types(&ctx)
                .into_iter()
                .filter(|(value, _)| value == literal)
                .collect();
            assert!(!typed.is_empty(), "{source}: the literal was not found");
            for (_, ty_info) in typed {
                assert_eq!(ty_info, Some(number(expected)), "{source}");
            }
        }
    }
}

/// Every binary operator the narrower integers have applies at both 128-bit
/// types, with the result type each operator gives at any width.
#[test]
fn every_binary_operator_type_checks_at_128_bits() {
    for (ty, _) in WIDE {
        for op in ["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>"] {
            accepted(&format!(
                "fn f(a: {ty}, b: {ty}) -> {ty} {{ return a {op} b; }}"
            ));
            accepted(&format!(
                "fn f(a: {ty}) -> {ty} {{ return wrapping(a {op} 3); }}"
            ));
        }
        for op in ["==", "!=", "<", "<=", ">", ">="] {
            accepted(&format!(
                "fn f(a: {ty}, b: {ty}) -> bool {{ return a {op} b; }}"
            ));
        }
    }
}

/// `~` applies to both 128-bit types and unary `-` to the signed one only;
/// the refusal at `u128` lists `i128` among the signed types. The return
/// mismatch that follows a refused operand is the usual cascade and is not
/// pinned here.
#[test]
fn unary_operators_at_128_bits() {
    accepted("fn f(a: u128) -> u128 { return ~a; }");
    accepted("fn f(a: i128) -> i128 { return ~a; }");
    accepted("fn f(a: i128) -> i128 { return -a; }");
    let source = "fn f(a: u128) -> u128 { return -a; }";
    let (_, errors) = check(source);
    assert_eq!(
        errors[..1],
        [
            "1:32: unary operator `Neg` can only be applied to signed integers (i8, i16, i32, \
             i64, i128), found `u128`"
        ],
        "{source}"
    );
    let source = "fn f(a: bool) -> bool { return ~a; }";
    let (_, errors) = check(source);
    assert_eq!(
        errors[..1],
        [
            "1:32: unary operator `BitNot` can only be applied to integers (i8, i16, i32, i64, \
             i128, u8, u16, u32, u64, u128), found `bool`"
        ],
        "{source}"
    );
}

/// The two 128-bit types are distinct types, and no type holds both, so a
/// mix of the two is refused, as is a mix of either with a narrower type.
#[test]
fn a_128_bit_operand_does_not_combine_with_another_type() {
    for (a, b) in [
        ("u128", "i128"),
        ("i128", "u128"),
        ("u128", "u64"),
        ("i128", "i64"),
        ("u128", "i8"),
    ] {
        let source = format!("fn f(x: {a}, y: {b}) -> bool {{ return x == y; }}");
        let (_, errors) = check(&source);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(
            errors[0].contains(&format!(
                "cannot apply operator `Eq` to operands of different types: `{a}` and `{b}`"
            )),
            "{source}: {errors:?}"
        );
    }
}

/// Every conversion to and from a 128-bit type type-checks and is classified;
/// `as u128` on a `u128` is redundant and `5 as u128` is a literal conversion,
/// each refused once, as at any other width.
#[test]
fn conversions_to_and_from_128_bits() {
    for (ty, wide) in WIDE {
        for &other in NumberType::ALL {
            if other == wide {
                continue;
            }
            let name = other.as_str();
            for source in [
                format!("fn f(x: {name}) -> {ty} {{ return x as {ty}; }}"),
                format!("fn f(x: {ty}) -> {name} {{ return x as {name}; }}"),
            ] {
                let ctx = accepted(&source);
                let kinds: Vec<Option<CastKind>> = ctx
                    .arena()
                    .exprs
                    .iter()
                    .filter(|(_, data)| matches!(data.kind, Expr::Cast { .. }))
                    .map(|(id, _)| ctx.cast_kind(id))
                    .collect();
                assert_eq!(kinds.len(), 1, "{source}");
                assert!(kinds[0].is_some(), "{source}");
            }
        }
        let source = format!("fn f(x: {ty}) -> {ty} {{ return x as {ty}; }}");
        let (_, errors) = check(&source);
        assert_eq!(
            errors,
            [format!(
                "1:{}: the operand already has type `{ty}`, so `as {ty}` converts nothing; \
                 remove it",
                source.find("x as").expect("operand") + 1
            )],
            "{source}"
        );
        let source = format!("fn f() -> {ty} {{ return 5 as {ty}; }}");
        let (_, errors) = check(&source);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(
            errors[0].contains("`as` cannot be applied to the literal `5`")
                && errors[0].contains(&format!("`let x: {ty} = 5;`")),
            "{source}: {errors:?}"
        );
    }
    let ctx = accepted("fn f(x: u64) -> u64 { return x as u128 as u64; }");
    let kinds: Vec<Option<CastKind>> = ctx
        .arena()
        .exprs
        .iter()
        .filter(|(_, data)| matches!(data.kind, Expr::Cast { .. }))
        .map(|(id, _)| ctx.cast_kind(id))
        .collect();
    assert_eq!(kinds, [Some(CastKind::Lossless), Some(CastKind::Narrowing)]);
}

/// A 128-bit module constant is computed exactly at both ends of its range,
/// through arithmetic past 64 bits, and through a wrap.
#[test]
fn a_128_bit_module_constant_is_computed_exactly() {
    let ctx = accepted(&format!(
        "const UMAX: u128 = {U128_MAX};\n\
         const IMIN: i128 = {I128_MIN};\n\
         const IMAX: i128 = {I128_MAX};\n\
         const TWO_64: u128 = 18446744073709551615 + 1;\n\
         const SHIFTED: u128 = 1 << 127;\n\
         const WRAPPED: u128 = wrapping(UMAX + 2);\n\
         const NEGATED: i128 = -IMAX;\n\
         const WIDENED: u128 = UMAX_64 as u128 * UMAX_64 as u128;\n\
         const UMAX_64: u64 = 18446744073709551615;"
    ));
    let int = |value: u128, number| ConstValue::Int {
        value: value.into(),
        number,
    };
    assert_eq!(value_of(&ctx, "UMAX"), int(u128::MAX, NumberType::U128));
    assert_eq!(
        value_of(&ctx, "IMIN"),
        ConstValue::Int {
            value: i128::MIN.into(),
            number: NumberType::I128
        }
    );
    assert_eq!(value_of(&ctx, "TWO_64"), int(1 << 64, NumberType::U128));
    assert_eq!(value_of(&ctx, "SHIFTED"), int(1 << 127, NumberType::U128));
    assert_eq!(value_of(&ctx, "WRAPPED"), int(1, NumberType::U128));
    assert_eq!(
        value_of(&ctx, "NEGATED"),
        ConstValue::Int {
            value: (-i128::MAX).into(),
            number: NumberType::I128
        }
    );
    assert_eq!(
        value_of(&ctx, "WIDENED"),
        int(u128::from(u64::MAX) * u128::from(u64::MAX), NumberType::U128)
    );
}

/// A checked 128-bit constant that overflows is refused at the operation, as
/// at any other width.
#[test]
fn a_128_bit_constant_that_overflows_is_refused() {
    for source in [
        format!("const X: u128 = {U128_MAX} + 1;"),
        format!("const X: i128 = {I128_MIN} - 1;"),
        format!("const M: i128 = {I128_MIN};\nconst X: i128 = -M;"),
        format!("const X: u128 = {U128_MAX} * {U128_MAX};"),
    ] {
        let (_, errors) = check(&source);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(errors[0].contains("cannot be computed"), "{source}: {errors:?}");
    }
}

/// A 128-bit constant a body reads is placed as sixteen little-endian bytes,
/// low word first, and aligned at eight: a `u8` before it leaves seven bytes
/// of padding, not fifteen.
#[test]
fn a_128_bit_constant_is_sixteen_little_endian_bytes_aligned_at_eight() {
    let ctx = accepted(
        "struct S { tag: u8; v: u128; }\n\
         const BYTES: [u8; 3] = [1, 2, 3];\n\
         const WIDE: [u128; 2] = [340282366920938463463374607431768211455, 18446744073709551617];\n\
         const SIGNED: [i128; 1] = [-2];\n\
         const REC: S = S { tag: 9, v: 18446744073709551616 };\n\
         pub fn f() -> u8 { return BYTES[0]; }\n\
         pub fn g() -> u128 { return WIDE[1]; }\n\
         pub fn h() -> i128 { return SIGNED[0]; }\n\
         pub fn k() -> u8 { return REC.tag; }",
    );
    let data = ctx.static_data();
    let placed: Vec<(&str, u64, u64)> = data
        .entries()
        .iter()
        .map(|entry| (entry.name.as_str(), entry.offset, entry.size))
        .collect();
    assert_eq!(
        placed,
        [("BYTES", 0, 3), ("WIDE", 8, 32), ("SIGNED", 40, 16), ("REC", 56, 24)]
    );
    let image = data.image(&ctx);
    assert_eq!(&image[3..8], &[0; 5], "padding is zero");
    assert_eq!(&image[8..24], &u128::MAX.to_le_bytes());
    assert_eq!(&image[24..32], &1_u64.to_le_bytes(), "the low word comes first");
    assert_eq!(&image[32..40], &1_u64.to_le_bytes(), "then the high word");
    assert_eq!(&image[40..56], &(-2_i128).to_le_bytes());
    assert_eq!(image[56], 9);
    assert_eq!(&image[57..64], &[0; 7], "a `u128` field after a `u8` starts at eight");
    assert_eq!(&image[64..72], &0_u64.to_le_bytes());
    assert_eq!(&image[72..80], &1_u64.to_le_bytes());

    let rec = value_of(&ctx, "REC");
    assert_eq!(rec.alignment(), 8);
    assert_eq!(rec.byte_size(), 24);
    let wide = value_of(&ctx, "WIDE");
    assert_eq!(wide.alignment(), 8);
    assert_eq!(wide.byte_size(), 32);
}
