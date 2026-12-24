//! `as` conversions at type check (#559).
//!
//! A conversion is accepted only between two different integer types, and its
//! operand is inferred with nothing expected of it, so a bare literal operand
//! is refused rather than typed at `i32`. Every accepted conversion is
//! classified once, as lossless or narrowing, and the classification is
//! recorded for the later passes; a refused one records none.
//!
//! The classification is checked against an oracle that reads the integer
//! types structurally (bit width and signedness) rather than through
//! [`NumberType::range`], which is what the implementation compares.

use crate::utils::build_ast;
use inference_ast::ids::{ExprId, NodeId};
use inference_ast::nodes::{Expr, GuardedOp};
use inference_type_checker::check_with_diagnostics;
use inference_type_checker::type_info::{CastKind, NumberType, TypeInfo, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;

/// Type-checks `source` through the lossless entry point, keeping the recorded
/// types and kinds even when the program is rejected, with every diagnostic
/// rendered.
fn check(source: &str) -> (TypedContext, Vec<String>) {
    let outcome = check_with_diagnostics(build_ast(source.to_string()));
    let errors = outcome
        .errors
        .into_iter()
        .map(|d| d.error.to_string())
        .collect();
    (outcome.typed_context, errors)
}

fn diagnostics(source: &str) -> Vec<String> {
    check(source).1
}

/// Every conversion in the program, in allocation order (inner before outer).
fn casts(ctx: &TypedContext) -> Vec<ExprId> {
    ctx.arena()
        .exprs
        .iter()
        .filter_map(|(id, data)| matches!(data.kind, Expr::Cast { .. }).then_some(id))
        .collect()
}

/// The one conversion in the program.
fn the_cast(ctx: &TypedContext) -> ExprId {
    let all = casts(ctx);
    let [only] = all.as_slice() else {
        panic!("expected exactly one conversion, got {}", all.len());
    };
    *only
}

/// The 1-based column of the first occurrence of `needle` in the one-line
/// `source`, as a diagnostic prefix `1:<column>:`.
fn at(source: &str, needle: &str) -> String {
    let offset = source
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` is not in `{source}`"));
    format!("1:{}:", offset + 1)
}

fn number(number: NumberType) -> TypeInfo {
    TypeInfo {
        kind: TypeInfoKind::Number(number),
        type_params: vec![],
    }
}

/// Bit width and signedness, written out rather than derived from the range.
fn shape(number: NumberType) -> (u32, bool) {
    match number {
        NumberType::I8 => (8, true),
        NumberType::I16 => (16, true),
        NumberType::I32 => (32, true),
        NumberType::I64 => (64, true),
        NumberType::I128 => (128, true),
        NumberType::U8 => (8, false),
        NumberType::U16 => (16, false),
        NumberType::U32 => (32, false),
        NumberType::U64 => (64, false),
        NumberType::U128 => (128, false),
    }
}

/// Whether every value of `from` is a value of `to`: the same signedness at a
/// width no smaller, or an unsigned source into a strictly wider signed target.
fn holds(from: NumberType, to: NumberType) -> bool {
    let ((from_bits, from_signed), (to_bits, to_signed)) = (shape(from), shape(to));
    match (from_signed, to_signed) {
        (true, true) | (false, false) => from_bits <= to_bits,
        (false, true) => from_bits < to_bits,
        (true, false) => false,
    }
}

fn oracle_kind(from: NumberType, to: NumberType) -> CastKind {
    if holds(from, to) {
        CastKind::Lossless
    } else {
        CastKind::Narrowing
    }
}

/// The narrowest type that holds both, by bit width; the minimum must be
/// unique for the answer to be well defined.
fn oracle_common(a: NumberType, b: NumberType) -> Option<NumberType> {
    let candidates: Vec<NumberType> = NumberType::ALL
        .iter()
        .copied()
        .filter(|&c| holds(a, c) && holds(b, c))
        .collect();
    let narrowest = candidates.iter().map(|&c| shape(c).0).min()?;
    let at_narrowest: Vec<NumberType> = candidates
        .into_iter()
        .filter(|&c| shape(c).0 == narrowest)
        .collect();
    let [only] = at_narrowest.as_slice() else {
        panic!("{a:?} and {b:?} have several narrowest common types: {at_narrowest:?}");
    };
    Some(*only)
}

/// The oracle itself, checked against Rust's own conversions at the bounds: a
/// lossless pair takes both ends of the source's range, a narrowing pair loses
/// at least one.
///
/// A minimum is held as an `i128` and a maximum as a `u128`, which between
/// them hold every bound there is, `u128::MAX` and `i128::MIN` included.
#[test]
fn oracle_agrees_with_rust_conversions_at_the_bounds() {
    fn bounds(n: NumberType) -> (i128, u128) {
        match n {
            NumberType::I8 => (i8::MIN.into(), i8::MAX.unsigned_abs().into()),
            NumberType::I16 => (i16::MIN.into(), i16::MAX.unsigned_abs().into()),
            NumberType::I32 => (i32::MIN.into(), i32::MAX.unsigned_abs().into()),
            NumberType::I64 => (i64::MIN.into(), i64::MAX.unsigned_abs().into()),
            NumberType::I128 => (i128::MIN, i128::MAX.unsigned_abs()),
            NumberType::U8 => (u8::MIN.into(), u8::MAX.into()),
            NumberType::U16 => (u16::MIN.into(), u16::MAX.into()),
            NumberType::U32 => (u32::MIN.into(), u32::MAX.into()),
            NumberType::U64 => (u64::MIN.into(), u64::MAX.into()),
            NumberType::U128 => (0, u128::MAX),
        }
    }
    fn fits_min(value: i128, n: NumberType) -> bool {
        match n {
            NumberType::I8 => i8::try_from(value).is_ok(),
            NumberType::I16 => i16::try_from(value).is_ok(),
            NumberType::I32 => i32::try_from(value).is_ok(),
            NumberType::I64 => i64::try_from(value).is_ok(),
            NumberType::I128 => true,
            NumberType::U8 => u8::try_from(value).is_ok(),
            NumberType::U16 => u16::try_from(value).is_ok(),
            NumberType::U32 => u32::try_from(value).is_ok(),
            NumberType::U64 => u64::try_from(value).is_ok(),
            NumberType::U128 => u128::try_from(value).is_ok(),
        }
    }
    fn fits_max(value: u128, n: NumberType) -> bool {
        match n {
            NumberType::I8 => i8::try_from(value).is_ok(),
            NumberType::I16 => i16::try_from(value).is_ok(),
            NumberType::I32 => i32::try_from(value).is_ok(),
            NumberType::I64 => i64::try_from(value).is_ok(),
            NumberType::I128 => i128::try_from(value).is_ok(),
            NumberType::U8 => u8::try_from(value).is_ok(),
            NumberType::U16 => u16::try_from(value).is_ok(),
            NumberType::U32 => u32::try_from(value).is_ok(),
            NumberType::U64 => u64::try_from(value).is_ok(),
            NumberType::U128 => true,
        }
    }
    let mut pairs = 0;
    for &from in NumberType::ALL {
        for &to in NumberType::ALL {
            let (min, max) = bounds(from);
            assert_eq!(
                holds(from, to),
                fits_min(min, to) && fits_max(max, to),
                "{from:?} -> {to:?}"
            );
            pairs += 1;
        }
    }
    assert_eq!(pairs, 100, "every ordered pair of the ten integer types, identities included");
}

#[test]
fn cast_kind_matches_the_oracle_on_every_ordered_pair() {
    let mut lossless = 0;
    for &from in NumberType::ALL {
        for &to in NumberType::ALL {
            let kind = NumberType::cast_kind(from, to);
            assert_eq!(kind, oracle_kind(from, to), "{from:?} -> {to:?}");
            if kind == CastKind::Lossless {
                lossless += 1;
            }
        }
    }
    assert_eq!(NumberType::ALL.len(), 10);
    assert_eq!(
        lossless,
        10 + 10 + 10 + 10,
        "identities, signed widenings, unsigned widenings and unsigned-to-signed"
    );
}

#[test]
fn cast_kind_spot_checks() {
    use CastKind::{Lossless, Narrowing};
    use NumberType::{I8, I16, I32, I64, I128, U8, U16, U32, U64, U128};
    for (from, to, expected) in [
        (U64, I128, Lossless),
        (U8, I128, Lossless),
        (I64, I128, Lossless),
        (U64, U128, Lossless),
        (U8, U128, Lossless),
        (I8, U128, Narrowing),
        (I64, U128, Narrowing),
        (I128, U128, Narrowing),
        (U128, I128, Narrowing),
        (U128, U64, Narrowing),
        (U128, I8, Narrowing),
        (I128, I64, Narrowing),
        (I128, U8, Narrowing),
        (I32, U64, Narrowing),
        (U32, I32, Narrowing),
        (U64, I64, Narrowing),
        (U8, I16, Lossless),
        (I8, U8, Narrowing),
        (U8, I8, Narrowing),
        (U32, I64, Lossless),
        (U16, U64, Lossless),
        (I64, I8, Narrowing),
        (U64, U8, Narrowing),
        (I8, I64, Lossless),
        (I16, U16, Narrowing),
    ] {
        assert_eq!(
            NumberType::cast_kind(from, to),
            expected,
            "{from:?} -> {to:?}"
        );
    }
    for &same in NumberType::ALL {
        assert_eq!(NumberType::cast_kind(same, same), Lossless, "{same:?}");
    }
}

#[test]
fn narrowest_common_matches_the_oracle_on_every_pair() {
    for &a in NumberType::ALL {
        for &b in NumberType::ALL {
            assert_eq!(
                NumberType::narrowest_common(a, b),
                oracle_common(a, b),
                "{a:?} and {b:?}"
            );
            assert_eq!(
                NumberType::narrowest_common(a, b),
                NumberType::narrowest_common(b, a),
                "the answer must not depend on the order of {a:?} and {b:?}"
            );
        }
    }
}

#[test]
fn narrowest_common_spot_checks() {
    use NumberType::{I8, I16, I32, I64, I128, U8, U16, U32, U64, U128};
    for (a, b, expected) in [
        (I32, U32, Some(I64)),
        (U8, I8, Some(I16)),
        (U16, I8, Some(I32)),
        (U32, I8, Some(I64)),
        (U8, U64, Some(U64)),
        (I16, I64, Some(I64)),
        (U16, I32, Some(I32)),
        (I64, U64, Some(I128)),
        (U64, I8, Some(I128)),
        (U64, I32, Some(I128)),
        (U64, I128, Some(I128)),
        (I8, I128, Some(I128)),
        (U8, U128, Some(U128)),
        (U64, U128, Some(U128)),
        (U128, I8, None),
        (U128, I64, None),
        (I128, U128, None),
    ] {
        assert_eq!(
            NumberType::narrowest_common(a, b),
            expected,
            "{a:?} and {b:?}"
        );
    }
    for &same in NumberType::ALL {
        assert_eq!(NumberType::narrowest_common(same, same), Some(same));
    }
}

/// Every type converts with `as`; whether a particular conversion can fail is
/// its kind, not a property of the target.
#[test]
fn every_integer_type_has_the_conversion_operator() {
    for &n in NumberType::ALL {
        assert!(n.has_operator(GuardedOp::Cast), "{n:?}");
    }
}

/// All 90 conversions between two different integer types type-check, take the
/// target as their type, and record the oracle's kind.
#[test]
fn every_conversion_between_different_integer_types_is_accepted() {
    for &from in NumberType::ALL {
        for &to in NumberType::ALL {
            if from == to {
                continue;
            }
            let (from_name, to_name) = (from.as_str(), to.as_str());
            let source = format!("fn f(x: {from_name}) -> {to_name} {{ return x as {to_name}; }}");
            let (ctx, errors) = check(&source);
            assert!(errors.is_empty(), "{source}: {errors:?}");
            let cast = the_cast(&ctx);
            assert_eq!(
                ctx.get_node_typeinfo(NodeId::Expr(cast)),
                Some(number(to)),
                "{source}"
            );
            assert_eq!(ctx.cast_kind(cast), Some(oracle_kind(from, to)), "{source}");
        }
    }
}

/// A refused conversion records no kind, whichever refusal it was; its target
/// is still recorded as its type, so the expression around the conversion
/// does not report a second error.
#[test]
fn a_refused_conversion_records_no_kind() {
    for (source, recorded) in [
        (
            "fn f(x: u64) -> u64 { return x as u64; }",
            Some(NumberType::U64),
        ),
        (
            "fn f(x: bool) -> u64 { return x as u64; }",
            Some(NumberType::U64),
        ),
        ("fn f() -> u64 { return 5 as u64; }", Some(NumberType::U64)),
        ("fn f() -> i8 { return (-5) as i8; }", Some(NumberType::I8)),
        ("fn f(x: u64) { let b: bool = x as bool; }", None),
        ("fn f() -> u64 { return @ as u64; }", Some(NumberType::U64)),
        (
            "fn f T'(x: T) -> u64 { return x as u64; }",
            Some(NumberType::U64),
        ),
    ] {
        let (ctx, errors) = check(source);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        let cast = the_cast(&ctx);
        assert_eq!(ctx.cast_kind(cast), None, "{source}");
        assert_eq!(
            ctx.get_node_typeinfo(NodeId::Expr(cast)),
            Some(recorded.map_or_else(TypeInfo::boolean, number)),
            "{source}"
        );
    }
}

/// `cast_kind` answers only for conversions: any other expression is `None`.
#[test]
fn cast_kind_is_none_for_other_expressions() {
    let source = "fn f(x: u32) -> u64 { let y: u32 = x + 1; return y as u64; }";
    let (ctx, errors) = check(source);
    assert!(errors.is_empty(), "{errors:?}");
    let cast = the_cast(&ctx);
    assert_eq!(ctx.cast_kind(cast), Some(CastKind::Lossless));
    for (id, _) in ctx.arena().exprs.iter() {
        if id != cast {
            assert_eq!(ctx.cast_kind(id), None);
        }
    }
}

const HEAD: &str = "`as` converts only between the integer types (`i8`, `i16`, `i32`, `i64`, \
                    `i128`, `u8`, `u16`, `u32`, `u64`, `u128`)";
const BOOL_OPERAND_NOTE: &str =
    "note: a `bool` has no numeric value; choose the integer with an `if` on it";
const BOOL_TARGET_NOTE: &str = "note: to test an integer, compare it, as in `x != 0`";
const GENERIC_NOTE: &str = "note: `T` stands for any type at instantiation, so the conversion \
                            cannot be checked once for all of them; take the parameter at a \
                            concrete integer type";

/// An integer target types the conversion even when it is refused, so a
/// refused operand produces one diagnostic and nothing after it.
#[test]
fn invalid_conversion_from_a_non_integer_operand() {
    let source = "fn f(x: bool) -> u64 { return x as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `bool` to `u64` with `as`; {HEAD}\n{BOOL_OPERAND_NOTE}",
            at(source, "x as")
        )]
    );
    let source = "struct S { a: i32; } fn f(s: S) -> u64 { return s as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `S` to `u64` with `as`; {HEAD}",
            at(source, "s as")
        )]
    );
    let source = "enum E { A, B } fn f(e: E) -> u64 { return e as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `E` to `u64` with `as`; {HEAD}",
            at(source, "e as")
        )]
    );
    let source = "fn f(a: [i32; 2]) -> u64 { return a as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `[i32; 2]` to `u64` with `as`; {HEAD}",
            at(source, "a as")
        )]
    );
    let source = "fn g() {} fn f() -> u64 { return g() as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `()` to `u64` with `as`; {HEAD}",
            at(source, "g() as")
        )]
    );
    let source = "fn f T'(x: T) -> u64 { return x as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `T'` to `u64` with `as`; {HEAD}\n{GENERIC_NOTE}",
            at(source, "x as")
        )]
    );
}

/// A refused conversion to a type that is not an integer still has its target
/// as its type, so a position that expects that type reports nothing more:
/// the conversion's own diagnostic is the only one.
#[test]
fn invalid_conversion_to_a_non_integer_target() {
    let source = "fn f(x: u64) -> bool { return x as bool; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `bool` with `as`; {HEAD}\n{BOOL_TARGET_NOTE}",
            at(source, "x as")
        )]
    );
    let source = "struct S { a: i32; } fn f(x: u64) -> S { return x as S; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `S` with `as`; {HEAD}",
            at(source, "x as")
        )]
    );
    let source = "fn f T'(x: u64) -> T { return x as T; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `T'` with `as`; {HEAD}\n{GENERIC_NOTE}",
            at(source, "x as")
        )]
    );
    let source = "fn f(x: u64) { let y: [i32; 2] = x as [i32; 2]; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `[i32; 2]` with `as`; {HEAD}",
            at(source, "x as")
        )]
    );
    let source = "fn f(x: u64) { let y: () = x as (); }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `()` with `as`; {HEAD}",
            at(source, "x as")
        )]
    );
    let source = "fn f(x: u64) { if x as bool { } }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u64` to `bool` with `as`; {HEAD}\n{BOOL_TARGET_NOTE}",
            at(source, "x as")
        )]
    );
}

/// An unknown target is reported as an unknown type first, then as a
/// conversion to a type that is not an integer; the conversion's type is the
/// target as written, which the return position then compares as it would
/// any other value of an unknown type.
#[test]
fn conversion_to_an_unknown_type() {
    let source = "fn f(x: u64) -> u64 { return x as Foo; }";
    assert_eq!(
        diagnostics(source),
        [
            format!("{} unknown type `Foo`", at(source, "Foo")),
            format!(
                "{} cannot convert `u64` to `Foo` with `as`; {HEAD}",
                at(source, "x as")
            ),
            format!(
                "{} type mismatch in return statement: expected `u64`, found `Foo`",
                at(source, "return x")
            ),
        ]
    );
}

#[test]
fn redundant_conversion() {
    for (source, needle, ty) in [
        ("fn f(x: u64) -> u64 { return x as u64; }", "x as", "u64"),
        ("fn f(x: i8) -> i8 { return x as i8; }", "x as", "i8"),
        ("const A: u64 = 1; const B: u64 = A as u64;", "A as", "u64"),
        (
            "fn f(x: u16) -> u16 { return (x + x) as u16; }",
            "(x + x)",
            "u16",
        ),
    ] {
        assert_eq!(
            diagnostics(source),
            [format!(
                "{} the operand already has type `{ty}`, so `as {ty}` converts nothing; remove it",
                at(source, needle)
            )],
            "{source}"
        );
    }
}

/// Each conversion of a chain is checked on its own: the inner one changes
/// the type and the outer one converts back to it, or both repeat it.
#[test]
fn redundant_conversion_in_a_chain() {
    let source = "fn f(x: u32) -> u32 { return x as u64 as u32; }";
    let (ctx, errors) = check(source);
    assert!(errors.is_empty(), "{errors:?}");
    let kinds: Vec<Option<CastKind>> = casts(&ctx).iter().map(|&c| ctx.cast_kind(c)).collect();
    assert_eq!(kinds, [Some(CastKind::Lossless), Some(CastKind::Narrowing)]);

    let source = "fn f(x: u64) -> u64 { return x as u64 as u64; }";
    let redundant = format!(
        "{} the operand already has type `u64`, so `as u64` converts nothing; remove it",
        at(source, "x as")
    );
    assert_eq!(diagnostics(source), [redundant.clone(), redundant]);
}

fn literal_message(at: &str, literal: &str, ty: &str) -> String {
    format!(
        "{at} `as` cannot be applied to the literal `{literal}`: a literal takes its type from \
         where it is written, and `as` is not such a place (the literal would first default to \
         `i32`)\nnote: write the literal where the type `{ty}` is expected, as in \
         `let x: {ty} = {literal};`"
    )
}

#[test]
fn conversion_of_a_bare_literal() {
    for (source, needle, literal, ty) in [
        ("fn f() -> u64 { return 5 as u64; }", "5 as", "5", "u64"),
        ("fn f() -> u64 { return (7) as u64; }", "(7)", "7", "u64"),
        ("fn f() -> u8 { return ((5)) as u8; }", "((5))", "5", "u8"),
        ("fn f() -> i64 { return -5 as i64; }", "-5", "-5", "i64"),
        ("fn f() -> i64 { return - 5 as i64; }", "- 5", "-5", "i64"),
        (
            "fn f() -> i64 { return - -5 as i64; }",
            "- -5",
            "-(-5)",
            "i64",
        ),
        ("fn f() -> i64 { return (-5) as i64; }", "(-5)", "-5", "i64"),
        ("fn f() -> u64 { return 0 as u64; }", "0 as", "0", "u64"),
        ("const B: u64 = 5 as u64;", "5 as", "5", "u64"),
        (
            "fn f() -> u64 { return 99999999999 as u64; }",
            "99999999999",
            "99999999999",
            "u64",
        ),
    ] {
        assert_eq!(
            diagnostics(source),
            [literal_message(&at(source, needle), literal, ty)],
            "{source}"
        );
    }
}

/// A literal converted to a type that is not an integer is not refused as a
/// literal: no spelling of the literal would make that conversion legal, so
/// advice to write it where the target is expected would be nonsense. The
/// literal is inferred at its default `i32`, and the conversion is refused
/// for its target, once.
#[test]
fn conversion_of_a_bare_literal_to_a_non_integer() {
    let source = "fn f() { let b: bool = 1 as bool; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `i32` to `bool` with `as`; {HEAD}\n{BOOL_TARGET_NOTE}",
            at(source, "1 as")
        )]
    );
    let source = "struct S { a: i32; } fn f() -> S { return (-5) as S; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `i32` to `S` with `as`; {HEAD}",
            at(source, "(-5) as")
        )]
    );
}

/// An expression built from literals is not a literal: its operand is typed
/// with nothing expected, so at `i32`, and the conversion from `i32` checks.
#[test]
fn conversion_of_a_literal_expression_is_not_a_literal_conversion() {
    for (source, kind) in [
        (
            "fn f() -> u64 { return (1 + 2) as u64; }",
            CastKind::Narrowing,
        ),
        (
            "fn f() -> i64 { return (1 + 2) as i64; }",
            CastKind::Lossless,
        ),
        (
            "fn f() -> u64 { return wrapping(1) as u64; }",
            CastKind::Narrowing,
        ),
        ("fn f() -> u8 { return (~0) as u8; }", CastKind::Narrowing),
    ] {
        let (ctx, errors) = check(source);
        assert!(errors.is_empty(), "{source}: {errors:?}");
        let cast = the_cast(&ctx);
        assert_eq!(ctx.cast_kind(cast), Some(kind), "{source}");
        let Expr::Cast { expr: operand, .. } = &ctx.arena()[cast].kind else {
            unreachable!();
        };
        assert_eq!(
            ctx.get_node_typeinfo(NodeId::Expr(*operand)),
            Some(number(NumberType::I32)),
            "{source}"
        );
    }
}

fn uzumaki_message(at: &str, ty: &str) -> String {
    format!(
        "{at} `as` cannot be applied to an operand with no type of its own: an `@` takes its type \
         from where it is written, and `as` is not such a place\nnote: write `@` where the type \
         `{ty}` is expected, as in `let x: {ty} = @;`"
    )
}

/// `@` has no type of its own, and a conversion is not a position that gives
/// it one, so an operand that takes its type from an `@` is refused, whatever
/// the target, in executable code and in a specification alike, and the
/// conversion records no kind.
#[test]
fn conversion_of_uzumaki_is_refused() {
    for (source, needle, ty) in [
        ("fn f() -> u64 { return @ as u64; }", "@ as", "u64"),
        ("fn f() -> bool { return @ as bool; }", "@ as", "bool"),
        ("fn f() -> u64 { return (-@) as u64; }", "(-@) as", "u64"),
        (
            "fn f() -> u64 { return (@ + 1) as u64; }",
            "(@ + 1) as",
            "u64",
        ),
        ("fn f() -> u64 { return (~@) as u64; }", "(~@) as", "u64"),
        (
            "struct P { a: i32; } fn f() -> P { return (@ * 2) as P; }",
            "(@ * 2) as",
            "P",
        ),
        (
            "spec S { fn f() exists { let r: bool = @ as bool; } }",
            "@ as",
            "bool",
        ),
        (
            "spec S { fn f() exists { let s: u64 = (-@) as u64; } }",
            "(-@) as",
            "u64",
        ),
        ("fn f() -> u64 { return (@) as u64; }", "(@) as", "u64"),
        ("fn f() -> i8 { return ((@)) as i8; }", "((@)) as", "i8"),
        (
            "spec S { fn f() exists { let n: u64 = @ as u64; } }",
            "@ as",
            "u64",
        ),
        (
            "spec S { fn f() forall { let n: i32 = @; assert(@ as i64 > n as i64); } }",
            "@ as",
            "i64",
        ),
    ] {
        let (ctx, errors) = check(source);
        assert_eq!(
            errors,
            [uzumaki_message(&at(source, needle), ty)],
            "{source}"
        );
        let refused = casts(&ctx)
            .into_iter()
            .filter(|&cast| ctx.cast_kind(cast).is_none())
            .count();
        assert_eq!(refused, 1, "{source}");
    }
}

/// An operand left untyped because its own error was already reported is
/// not refused a second time as an operand with no type, even when the
/// repeat of that error is kept out of the report.
#[test]
fn an_untyped_operand_with_its_own_error_is_not_refused_again() {
    let source = "fn f() -> u64 { let a: u64 = y as u64; let b: u64 = y as u64; return a; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} use of undeclared variable `y`",
            at(source, "y as")
        )]
    );
    let source = "fn f() -> u64 { return (y + @) as u64; }";
    let errors = diagnostics(source);
    assert!(
        errors.iter().all(|e| !e.contains("no type of its own")),
        "{errors:?}"
    );
    assert!(!errors.is_empty());
}

/// The counterpart of [`every_conversion_in_an_accepted_program_has_a_kind`]:
/// a conversion without a kind never coexists with an accepted program,
/// whatever shape its operand takes.
#[test]
fn a_conversion_without_a_kind_is_never_accepted() {
    for source in [
        "fn f() -> u64 { return @ as u64; }",
        "fn f() -> bool { return @ as bool; }",
        "fn f() -> u64 { return (-@) as u64; }",
        "fn f() -> u64 { return (@ + 1) as u64; }",
        "fn f() -> u64 { return (1 + @) as u64; }",
        "fn f() -> u64 { return wrapping(@ * 3) as u64; }",
        "fn f() -> i64 { return (@ as i32) as i64; }",
        "fn f() -> u64 { return 5 as u64; }",
        "fn f() -> bool { return 5 as bool; }",
        "fn f(x: u64) -> u64 { return x as u64; }",
        "fn f(x: bool) -> u64 { return x as u64; }",
        "fn f(x: u64) -> u64 { return x as Foo; }",
        "spec S { fn f() exists { let r: bool = @ as bool; let s: u64 = (-@) as u64; } }",
    ] {
        let (ctx, errors) = check(source);
        let unclassified = casts(&ctx)
            .into_iter()
            .filter(|&cast| ctx.cast_kind(cast).is_none())
            .count();
        assert!(
            unclassified > 0,
            "{source}: every conversion was classified"
        );
        assert!(
            !errors.is_empty(),
            "{source}: accepted with {unclassified} unclassified"
        );
    }
}

/// In a program the type checker accepts, every conversion is classified:
/// the side table has an entry for exactly the conversions that type-checked,
/// so an accepted conversion without one would be a conversion that passed
/// silently.
#[test]
fn every_conversion_in_an_accepted_program_has_a_kind() {
    let mut sources: Vec<String> = Vec::new();
    for &from in NumberType::ALL {
        for &to in NumberType::ALL {
            if from != to {
                sources.push(format!(
                    "fn f(x: {from}) -> {to} {{ return x as {to}; }}",
                    from = from.as_str(),
                    to = to.as_str()
                ));
            }
        }
    }
    sources.extend(
        [
            "spec S { fn f() exists { let n: u32 = @; let m: u64 = n as u64; } }",
            "spec S { fn f() forall { let n: i32 = @; assert(n as i64 >= -2147483648); } }",
            "spec S { fn f() forall { let n: i32 = @; assert((@ + n) as i64 > 0); } }",
            "fn f(x: u64) -> u8 { return wrapping(x as u8 + 1); }",
            "fn f(x: i8) -> u64 { if x as i64 < 0 { return 0; } return x as u64; }",
            "fn h T'(v: T) -> T { return v; } fn f(x: u64) -> u32 { return h(x as u32); }",
            "const A: u32 = 7; const B: u64 = A as u64; fn f() -> u64 { return B; }",
        ]
        .map(String::from),
    );
    for source in &sources {
        let (ctx, errors) = check(source);
        assert!(errors.is_empty(), "{source}: {errors:?}");
        let all = casts(&ctx);
        assert!(!all.is_empty(), "{source}");
        for cast in all {
            assert!(ctx.cast_kind(cast).is_some(), "{source}");
        }
    }
}

/// The conversion's type is its target, whatever its position expects; the
/// position compares the two as it would any other expression's.
#[test]
fn conversion_type_is_its_target_in_every_position() {
    for source in [
        "fn f(x: u32) -> u64 { let y: u64 = x as u64; return y; }",
        "fn f(a: u64, b: u32) -> u64 { return a + b as u64; }",
        "fn f(a: u32, b: u64) -> u64 { return a as u64 + b; }",
        "fn f(a: u32, y: u64) -> bool { return (a as u64) < y; }",
        "fn f(a: u32, y: u64) -> bool { return a as u64 < y; }",
        "fn f(x: i64) -> i64 { return x as i32 as i64 - 1; }",
        "fn f(x: u64) -> u8 { return wrapping(x as u8); }",
        "fn f(x: u64) -> u8 { return checked(x as u8); }",
        "fn g(v: u16) -> u16 { return v; } fn f(x: u8) -> u16 { return g(x as u16); }",
        "struct P { a: u16; } fn f(x: u8) -> P { return P { a: x as u16 }; }",
        "fn f(x: u8) -> u16 { let a: [u16; 2] = [x as u16, 0]; return a[0]; }",
        "fn f(x: u8, a: [i32; 4]) -> i32 { return a[x as u32]; }",
        "fn f(x: u64) { let mut y: u8 = 0; y = x as u8; assert y as u64 <= x; }",
        "fn f(x: i8) -> u64 { if x as i64 < 0 { return 0; } return x as u64; }",
        "fn h T'(v: T) -> T { return v; } fn f(x: u64) -> u32 { return h(x as u32); }",
    ] {
        let (ctx, errors) = check(source);
        assert!(errors.is_empty(), "{source}: {errors:?}");
        for cast in casts(&ctx) {
            assert!(ctx.cast_kind(cast).is_some(), "{source}");
        }
    }
}

#[test]
fn conversion_type_mismatching_its_position_is_an_ordinary_mismatch() {
    let source = "fn f(x: u32) { let y: u32 = x as u64; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} type mismatch in variable definition: expected `u32`, found `u64`",
            at(source, "let")
        )]
    );
    let source = "fn f(a: u64, b: u8) -> u64 { return a + b as u32; }";
    let errors = diagnostics(source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with(&format!(
            "{} cannot apply operator `Add` to operands of different types: `u64` and `u32`\n",
            at(source, "a +")
        )),
        "{errors:?}"
    );
}

/// The annotation over a conversion accepts it and keeps its type; the
/// conversion is classified the same way inside it.
#[test]
fn arithmetic_mode_over_a_conversion() {
    for source in [
        "fn f(x: u64) -> u8 { return wrapping(x as u8); }",
        "fn f(x: u64) -> u8 { return checked(x as u8); }",
    ] {
        let (ctx, errors) = check(source);
        assert!(errors.is_empty(), "{source}: {errors:?}");
        assert_eq!(ctx.cast_kind(the_cast(&ctx)), Some(CastKind::Narrowing));
    }
}

/// A refused conversion is reported once wherever it is written, including
/// as an argument that fills a generic parameter slot, which the type checker
/// infers more than once.
#[test]
fn a_refused_conversion_is_reported_once_per_site() {
    let invalid = |source: &str| {
        format!(
            "{} cannot convert `u64` to `bool` with `as`; {HEAD}\n{BOOL_TARGET_NOTE}",
            at(source, "x as")
        )
    };
    let source =
        "fn h(b: bool) -> bool { return b; } fn f(x: u64) -> bool { return h(x as bool); }";
    assert_eq!(diagnostics(source), [invalid(source)]);

    let source = "struct P { a: bool; } fn f(x: u64) -> P { return P { a: x as bool }; }";
    assert_eq!(diagnostics(source), [invalid(source)]);

    let source = "fn f(x: u64) -> bool { let a: [bool; 1] = [x as bool]; return a[0]; }";
    assert_eq!(diagnostics(source), [invalid(source)]);

    let source = "fn h T'(v: T, w: T) -> T { return v; } fn f(x: u64) -> bool { return h(x as bool, true); }";
    assert_eq!(diagnostics(source), [invalid(source)]);

    // The refused conversion still has its target as its type, so it fixes
    // `T` like any other argument and the call reports nothing of its own.
    let source = "fn h T'(v: T) -> T { return v; } fn f(x: u64) -> bool { return h(x as bool); }";
    assert_eq!(diagnostics(source), [invalid(source)]);

    let source = "fn h T'(v: T) -> T { return v; } fn f(x: u64) -> u8 { return h(h(x as bool)); }";
    let errors = diagnostics(source);
    assert_eq!(
        errors
            .iter()
            .filter(|e| e.contains("cannot convert"))
            .count(),
        1,
        "{errors:?}"
    );
    assert_eq!(errors[0], invalid(source));

    let source = "struct S { a: u64; fn m T'(self, v: T) -> T { return v; } } fn f(s: S, x: u64) -> \
                  bool { return s.m(x as bool); }";
    let errors = diagnostics(source);
    assert_eq!(
        errors
            .iter()
            .filter(|e| e.contains("cannot convert"))
            .count(),
        1,
        "{errors:?}"
    );

    let source = "fn h T'(v: T) -> T { return v; } fn f() -> u64 { return h(5 as u64); }";
    let errors = diagnostics(source);
    assert_eq!(
        errors
            .iter()
            .filter(|e| e.contains("cannot be applied to the literal"))
            .count(),
        1,
        "{errors:?}"
    );

    let source = "fn h T'(v: T) -> T { return v; } fn f(x: u32) -> u32 { return h(x as u32); }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} the operand already has type `u32`, so `as u32` converts nothing; remove it",
            at(source, "x as")
        )]
    );
}

/// The note names the conversion that loses nothing: the narrower operand
/// converted, on whichever side it is; both converted to a third type; or,
/// when no type holds both, what the conversion does with a value that does
/// not fit.
#[test]
fn operand_mismatch_note_names_the_conversion() {
    let mismatch = |source: &str, left: &str, right: &str, note: &str| {
        format!(
            "{} cannot apply operator `Add` to operands of different types: `{left}` and \
             `{right}`\nnote: {note}",
            at(source, "a + b")
        )
    };
    let source = "fn f(a: i64, b: i32) -> i64 { return a + b; }";
    assert_eq!(
        diagnostics(source),
        [mismatch(
            source,
            "i64",
            "i32",
            "Inference has no implicit widening; convert the right operand with `as i64` — every \
             `i32` value fits `i64`, so this conversion cannot fail"
        )]
    );
    let source = "fn f(a: u16, b: u64) -> u64 { return a + b; }";
    let errors = diagnostics(source);
    assert_eq!(
        errors[0],
        mismatch(
            source,
            "u16",
            "u64",
            "Inference has no implicit widening; convert the left operand with `as u64` — every \
             `u16` value fits `u64`, so this conversion cannot fail"
        )
    );
    let source = "fn f(a: i32, b: u32) -> i32 { return a + b; }";
    assert_eq!(
        diagnostics(source),
        [mismatch(
            source,
            "i32",
            "u32",
            "Inference has no implicit widening, and neither `i32` nor `u32` holds every value of \
             the other; convert both operands with `as i64`, which holds every value of both"
        )]
    );
    let source = "fn f(a: i64, b: u64) -> i64 { return a + b; }";
    assert_eq!(
        diagnostics(source),
        [mismatch(
            source,
            "i64",
            "u64",
            "Inference has no implicit widening, and neither `i64` nor `u64` holds every value of \
             the other; convert both operands with `as i128`, which holds every value of both"
        )]
    );
    let source = "fn f(a: u64, b: i128) -> i128 { return a + b; }";
    let errors = diagnostics(source);
    assert_eq!(
        errors[0],
        mismatch(
            source,
            "u64",
            "i128",
            "Inference has no implicit widening; convert the left operand with `as i128` — every \
             `u64` value fits `i128`, so this conversion cannot fail"
        )
    );
    let source = "fn f(a: u128, b: i8) -> u128 { return a + b; }";
    assert_eq!(
        diagnostics(source),
        [mismatch(
            source,
            "u128",
            "i8",
            "Inference has no implicit widening, and no integer type holds every value of both \
             `u128` and `i8`; decide which type the operation belongs to and convert the other \
             operand with `as`, which traps if the value does not fit (write `wrapping(... as T)` \
             to keep the low bits instead)"
        )]
    );
    let source = "fn f(a: i128, b: u128) -> i128 { return a + b; }";
    assert_eq!(
        diagnostics(source),
        [mismatch(
            source,
            "i128",
            "u128",
            "Inference has no implicit widening, and no integer type holds every value of both \
             `i128` and `u128`; decide which type the operation belongs to and convert the other \
             operand with `as`, which traps if the value does not fit (write `wrapping(... as T)` \
             to keep the low bits instead)"
        )]
    );
    let source = "fn f(a: bool, b: u64) -> bool { return a + b; }";
    let errors = diagnostics(source);
    assert!(
        errors.contains(&mismatch(
            source,
            "bool",
            "u64",
            "`bool` and `u64` never combine; change one of the two declarations so both operands \
             have the same type"
        )),
        "{errors:?}"
    );
}

/// Following the note's advice makes each mismatched program check.
#[test]
fn operand_mismatch_advice_type_checks() {
    for source in [
        "fn f(a: i64, b: i32) -> i64 { return a + b as i64; }",
        "fn f(a: u16, b: u64) -> u64 { return a as u64 + b; }",
        "fn f(a: i32, b: u32) -> i64 { return a as i64 + b as i64; }",
        "fn f(a: i64, b: u64) -> i64 { return a + b as i64; }",
        "fn f(a: i64, b: u64) -> i128 { return a as i128 + b as i128; }",
        "fn f(a: u64, b: i128) -> i128 { return a as i128 + b; }",
        "fn f(a: u128, b: i8) -> u128 { return a + b as u128; }",
        "fn f(a: i128, b: u128) -> i128 { return a + b as i128; }",
    ] {
        assert_eq!(diagnostics(source), Vec::<String>::new(), "{source}");
    }
}

/// An enum is refused as a target as it is as an operand: a stored tag does
/// not come back as a variant, and an integer that is not a tag has none.
#[test]
fn invalid_conversion_to_an_enum() {
    let source = "enum Color { Red, Green } fn f(tag: u8) -> Color { return tag as Color; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `u8` to `Color` with `as`; {HEAD}",
            at(source, "tag as")
        )]
    );
    let source = "enum Color { Red, Green } fn f() -> i32 { return Color::Green as i32; }";
    assert_eq!(
        diagnostics(source),
        [format!(
            "{} cannot convert `Color` to `i32` with `as`; {HEAD}",
            at(source, "Color::Green as")
        )]
    );
}

/// The C idioms that count with a comparison: the operand is a `bool`
/// expression rather than a `bool` variable, and the refusal is the same.
#[test]
fn invalid_conversion_of_a_comparison() {
    for (source, needle, to) in [
        ("fn f(x: i32) -> i32 { return (x > 0) as i32 - (x < 0) as i32; }", "(x > 0)", "i32"),
        ("fn f(n: u8, x: u8) -> u8 { return n + (x == 7) as u8; }", "(x == 7)", "u8"),
        ("fn f(a: bool, b: bool) -> u64 { return (a && !b) as u64; }", "(a && !b)", "u64"),
    ] {
        let errors = diagnostics(source);
        assert_eq!(
            errors[0],
            format!(
                "{} cannot convert `bool` to `{to}` with `as`; {HEAD}\n{BOOL_OPERAND_NOTE}",
                at(source, needle)
            ),
            "{source}"
        );
        assert_eq!(errors.len(), source.matches(" as ").count(), "{source}: {errors:?}");
    }
}

/// A conversion is redundant against the type its operand was declared with,
/// wherever that declaration is: a field, an element, a callee's result, a
/// method's result.
#[test]
fn redundant_conversion_of_a_field_an_element_and_a_call() {
    for (source, needle, ty) in [
        ("struct P { a: u16; } fn f(p: P) -> u16 { return p.a as u16; }", "p.a as", "u16"),
        ("fn f(a: [u8; 4]) -> u8 { return a[1] as u8; }", "a[1] as", "u8"),
        ("fn g() -> i64 { return 3; } fn f() -> i64 { return g() as i64; }", "g() as", "i64"),
        (
            "struct P { a: i8; fn get(self) -> i8 { return self.a; } } \
             fn f(p: P) -> i8 { return p.get() as i8; }",
            "p.get() as",
            "i8",
        ),
    ] {
        assert_eq!(
            diagnostics(source),
            [format!(
                "{} the operand already has type `{ty}`, so `as {ty}` converts nothing; remove it",
                at(source, needle)
            )],
            "{source}"
        );
    }
}

/// `as` binds tighter than the arithmetic around it, so converting only the
/// last operand of a narrow sum widens that operand and leaves the sum mixed.
/// Widening after the addition or widening both operands is accepted.
#[test]
fn converting_only_the_last_operand_does_not_widen_the_expression() {
    for (source, symbol, operator, left, right) in [
        ("fn f(a: u32, b: u32) -> u64 { return a + b as u64; }", "+", "Add", "u32", "u64"),
        ("fn f(a: i16, b: i16) -> i32 { return a * b as i32; }", "*", "Mul", "i16", "i32"),
        ("fn f(a: u8, n: u32) -> u32 { return a << n as u16; }", "<<", "Shl", "u8", "u16"),
        ("fn f(a: u32, b: u32) -> bool { return a < b as u64; }", "<", "Lt", "u32", "u64"),
    ] {
        let errors = diagnostics(source);
        let expected = format!(
            "{} cannot apply operator `{operator}` to operands of different types: `{left}` and \
             `{right}`\n",
            at(source, &format!("a {symbol}"))
        );
        assert!(errors.iter().any(|e| e.starts_with(&expected)), "{expected}: {errors:?}");
    }
    for source in [
        "fn f(a: u32, b: u32) -> u64 { return (a + b) as u64; }",
        "fn f(a: u32, b: u32) -> u64 { return a as u64 + b as u64; }",
        "fn f(a: i16, b: i16) -> i32 { return a as i32 * b as i32; }",
        "fn f(a: u8, n: u32) -> u8 { return a << n as u8; }",
        "fn f(a: u32, b: u64) -> bool { return a as u64 < b; }",
    ] {
        assert_eq!(diagnostics(source), Vec::<String>::new(), "{source}");
    }
}

/// Without its conversion a value of another width is refused in each position
/// that names a type; the same program with the conversion checks.
#[test]
fn a_missing_conversion_is_a_mismatch_in_every_position() {
    for (source, converted, expected, found) in [
        (
            "fn g(v: u8) -> u8 { return v; } fn f(x: u32) -> u8 { return g(x); }",
            "g(x as u8)",
            "u8",
            "u32",
        ),
        ("fn f(x: u8) -> u64 { return (x); }", "(x as u64)", "u64", "u8"),
        ("fn f(x: i64) { let mut y: i32 = 0; y = (x); }", "(x as i32)", "i32", "i64"),
        ("struct P { a: u16; } fn f(x: i8) -> P { return P { a: (x) }; }", "(x as u16)", "u16", "i8"),
        ("fn f(x: u32) { let mut a: [u8; 2] = [0, 0]; a[0] = (x); }", "(x as u8)", "u8", "u32"),
    ] {
        let errors = diagnostics(source);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(
            errors[0].contains(&format!("expected `{expected}`, found `{found}`")),
            "{source}: {errors:?}"
        );
        let bare = if converted.starts_with('g') { "g(x)" } else { "(x)" };
        let fixed = source.replace(bare, converted);
        assert_ne!(fixed, source);
        assert_eq!(diagnostics(&fixed), Vec::<String>::new(), "{fixed}");
    }
}
