//! Where an `@` gets its type from.
//!
//! An `@` has no type of its own: it takes the type its position expects, or
//! the type of its neighbour under a binary operator, exactly as an integer
//! literal does. Unlike a literal it has no default, so where neither exists it
//! is refused here and never reaches code generation (#577).

use crate::utils::build_ast;
use inference_ast::ids::NodeId;
use inference_ast::nodes::Expr;
use inference_type_checker::check_with_diagnostics;

const PRELUDE: &str = "struct P { x: i64; ok: bool; } enum E { A, B } \
                       fn id(x: i64) -> i64 { return x; } \
                       fn keep T'(v: T) -> T { return v; } \
                       fn first T'(a: T, b: T) -> T { return a; } ";

/// The recorded type of every `@` in a specification body, in source order, and
/// the diagnostics.
fn check(body: &str) -> (Vec<Option<String>>, Vec<String>) {
    let source = format!("{PRELUDE}spec Draws {{ fn f() forall {{ {body} }} }}");
    let outcome = check_with_diagnostics(build_ast(source));
    let ctx = &outcome.typed_context;
    let mut draws: Vec<_> = ctx
        .arena()
        .exprs
        .iter()
        .filter(|(_, data)| matches!(data.kind, Expr::Uzumaki))
        .map(|(id, data)| {
            let ty = ctx.get_node_typeinfo(NodeId::Expr(id)).map(|t| t.to_string());
            (data.location.start_column, ty)
        })
        .collect();
    draws.sort_by_key(|(column, _)| *column);
    let errors = outcome.errors.into_iter().map(|d| d.error.to_string()).collect();
    (draws.into_iter().map(|(_, ty)| ty).collect(), errors)
}

#[test]
fn an_uzumaki_takes_the_type_its_position_expects() {
    for (body, types) in [
        ("let n: i64 = @;", &["i64"][..]),
        ("let n: i64 = (@);", &["i64"]),
        ("let n: i8 = -@;", &["i8"]),
        ("let n: u16 = ~@;", &["u16"]),
        ("let n: i128 = -(~(@));", &["i128"]),
        ("let n: u32 = wrapping(@ + 1);", &["u32"]),
        ("let n: u8 = 1 + @;", &["u8"]),
        ("let n: i64 = @ * @ - @;", &["i64", "i64", "i64"]),
        ("let n: u128 = 7 << @;", &["u128"]),
        ("let n: bool = !@;", &["bool"]),
        ("let n: bool = (@);", &["bool"]),
        ("let e: E = (@);", &["E"]),
        ("let n: i64 = id(-@);", &["i64"]),
        ("let n: i64 = id(@ + 1);", &["i64"]),
        ("let p: P = P { x: -@, ok: !@ };", &["i64", "bool"]),
        ("let a: [u8; 2] = [@, ~@];", &["u8", "u8"]),
        ("const N: i32 = @;", &["i32"]),
        ("assert(@);", &["bool"]),
        ("if (@) { assert(true); }", &["bool"]),
    ] {
        let (drawn, errors) = check(body);
        assert!(errors.is_empty(), "{body}: {errors:?}");
        let expected: Vec<_> = types.iter().map(|t| Some((*t).to_string())).collect();
        assert_eq!(drawn, expected, "{body}");
    }
}

#[test]
fn an_uzumaki_takes_the_type_of_its_neighbour() {
    for (body, types) in [
        ("let m: u64 = 1; assert(m == @);", &["u64"][..]),
        ("let m: u64 = 1; assert(@ < m);", &["u64"]),
        ("let m: i8 = 1; assert(m + 1 != -@);", &["i8"]),
        ("let m: i8 = 1; assert(m >= (@ + 1));", &["i8"]),
        ("let m: u16 = 1; let n: u16 = m + @;", &["u16"]),
        ("let b: bool = true; assert(b == @);", &["bool"]),
        ("let e: E = E::A; assert(@ == e);", &["E"]),
        ("let b: bool = true; assert(b && @);", &["bool"]),
        ("assert(@ || !@);", &["bool", "bool"]),
        ("assert(@ && (@));", &["bool", "bool"]),
        ("assert(@ || @);", &["bool", "bool"]),
        ("let m: i32 = 1; assert((@ + m) as i64 > 0);", &["i32"]),
    ] {
        let (drawn, errors) = check(body);
        assert!(errors.is_empty(), "{body}: {errors:?}");
        let expected: Vec<_> = types.iter().map(|t| Some((*t).to_string())).collect();
        assert_eq!(drawn, expected, "{body}");
    }
}

/// A literal's default type is not evidence about its neighbour, and a struct
/// or array can be drawn only where the `@` is written directly.
///
/// A generic call looks at its arguments twice, once to infer the type
/// arguments and once to check them, and the `@` is still reported once.
#[test]
fn an_uzumaki_nothing_gives_a_type_is_refused_once() {
    for body in [
        "assert(@ == 1);",
        "assert(@ == @);",
        "assert(0 < -@);",
        "let a: [i32; 2] = [1, 2]; assert(a[@] == 1);",
        "let a: [i32; 2] = (@);",
        "let p: P = (@);",
        "let p: P = @; assert(p == @);",
        "let m: i64 = 1; let n: i64 = first(m, -@);",
        "@ + 1;",
        "(@);",
    ] {
        cov_mark::check!(type_checker_untyped_uzumaki_reported);
        let (_, errors) = check(body);
        assert!(!errors.is_empty(), "{body}: accepted");
        let expected = "cannot infer a type for this `@`: it takes its type from where it is \
                        written\nnote: draw the value into a variable first, as in \
                        `let x: i32 = @;`";
        for error in &errors {
            assert!(error.ends_with(expected), "{body}: {errors:?}");
        }
        let untyped = check(body).0.iter().filter(|t| t.is_none()).count();
        assert_eq!(errors.len(), untyped, "{body}: {errors:?}");
    }
}

/// The type an `@` takes is checked like any other operand's, and an expression
/// refused for another reason says nothing more about the `@` in it.
#[test]
fn an_operator_that_rejects_the_drawn_type_reports_itself_alone() {
    for (body, expected) in [
        ("let n: u32 = -@;", "unary operator `Neg` can only be applied to signed integers"),
        ("let n: bool = ~@;", "unary operator `BitNot` can only be applied to integers"),
        ("let n: i64 = !@;", "type mismatch in variable definition"),
        ("let n: i64 = @ ** 2;", "the power operator `**` is not yet supported"),
        ("let n: i64 = (@ + 1) as i64;", "`as` cannot be applied to an operand with no type"),
    ] {
        let (_, errors) = check(body);
        assert_eq!(errors.len(), 1, "{body}: {errors:?}");
        assert!(errors[0].contains(expected), "{body}: {errors:?}");
    }
}

/// Type arguments are inferred from the arguments' own types, and an `@` has
/// none to offer.
#[test]
fn a_type_parameter_is_not_inferred_from_an_uzumaki() {
    let (_, errors) = check("let n: i64 = keep(-@);");
    assert!(!errors.is_empty());
}
