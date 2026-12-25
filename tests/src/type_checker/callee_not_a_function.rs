//! A call whose callee is not a function is a type error (#573).
//!
//! `0()` used to be given no type and no diagnostic: the program passed type
//! checking and analysis, and only a backstop in code generation refused it,
//! with a message about a different situation. Where an error did surface it
//! blamed the surrounding statement (`expected bool, found ()`). The call is
//! now reported itself, at the callee.

use crate::utils::build_ast;
use inference_type_checker::check_with_diagnostics;
use inference_type_checker::errors::TypeCheckError;

/// The type errors of a function body, and the source each points at.
fn errors_in(returns: &str, body: &str) -> Vec<(TypeCheckError, String)> {
    let source = format!(
        "fn one() -> i32 {{ return 1; }} pub fn f(a: i32) -> {returns} {{ {body} }}"
    );
    check_with_diagnostics(build_ast(source.clone()))
        .errors
        .into_iter()
        .map(|d| {
            let at = d.error.location();
            let text = source[at.offset_start as usize..at.offset_end as usize].to_string();
            (d.error, text)
        })
        .collect()
}

#[test]
fn a_call_of_a_literal_is_reported_at_the_callee() {
    cov_mark::check_count!(type_checker_callee_not_a_function, 9);
    for (returns, body, callee) in [
        // The program of the report.
        ("i32", "let mut i: i32 = 8; i = 0(); return i;", "0"),
        ("i32", "let mut i: i32 = 8; i = i + 0(); return i;", "0"),
        ("i32", "let mut i: i32 = 8; i = 0() + i; return i;", "0"),
        ("i32", "let i: i32 = 7(a, 1); return i;", "7"),
        ("bool", "let b: bool = true(); return b;", "true"),
        // A parenthesized name is an expression, not a name.
        ("i32", "let i: i32 = (one)(); return i;", "(one)"),
        // The result of a call is a value.
        ("i32", "let i: i32 = one()(); return i;", "one()"),
        ("i32", "let i: i32 = (a + 1)(); return i;", "(a + 1)"),
        // In a statement of its own.
        ("i32", "0(); return a;", "0"),
    ] {
        let found = errors_in(returns, body);
        let callees: Vec<&str> = found
            .iter()
            .filter(|(e, _)| matches!(e, TypeCheckError::CalleeNotAFunction { .. }))
            .map(|(_, at)| at.as_str())
            .collect();
        assert_eq!(callees, [callee], "{body}: {found:?}");
    }
}

/// The comparison that used to be blamed on the `return`: the call is what is
/// wrong, and it is what is reported first.
#[test]
fn the_call_is_reported_rather_than_the_statement_around_it() {
    let found = errors_in("bool", "return a < 0();");
    assert!(
        matches!(found.first(), Some((TypeCheckError::CalleeNotAFunction { .. }, at)) if at == "0"),
        "{found:?}"
    );
    let message = found[0].0.to_string();
    assert!(message.contains("this expression cannot be called"), "{message}");
}

/// A parenthesized callee can wrap a real function, so the message says the
/// expression cannot be called and how a call is written. It used to say
/// "this is not a function", which is false of `(one)()`.
#[test]
fn a_parenthesized_function_is_not_told_it_is_not_a_function() {
    let found = errors_in("i32", "return (one)();");
    assert!(
        matches!(found.first(), Some((TypeCheckError::CalleeNotAFunction { .. }, _))),
        "{found:?}"
    );
    let message = found[0].0.to_string();
    assert!(!message.contains("is not a function"), "{message}");
    assert!(message.contains("not through parentheses"), "{message}");
}

/// Its arguments are still checked, so a mistake inside them is not hidden
/// behind the callee's.
#[test]
fn the_arguments_of_a_refused_call_are_still_checked() {
    let found = errors_in("i32", "let i: i32 = 0(missing); return i;");
    assert!(
        found.iter().any(|(e, _)| matches!(e, TypeCheckError::CalleeNotAFunction { .. })),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(e, at)| matches!(e, TypeCheckError::UnknownIdentifier { .. }) && at == "missing"),
        "{found:?}"
    );
}

/// What a call may name is unchanged: a function, a method, an associated
/// function. A name that resolves to nothing keeps its own diagnostic.
#[test]
fn calls_of_functions_and_methods_are_unaffected() {
    let found = errors_in("i32", "return one() + a;");
    assert!(found.is_empty(), "{found:?}");
    let found = errors_in("i32", "return a();");
    assert!(
        found
            .iter()
            .any(|(e, _)| matches!(e, TypeCheckError::UndefinedFunction { name, .. } if name == "a"))
            && !found
                .iter()
                .any(|(e, _)| matches!(e, TypeCheckError::CalleeNotAFunction { .. })),
        "{found:?}"
    );
    let source = "struct P { x: i32; fn get(self) -> i32 { return self.x; } fn make() -> i32 { return 3; } } \
                  pub fn f(p: P) -> i32 { return p.get() + P::make(); }";
    assert_eq!(
        check_with_diagnostics(build_ast(source.to_string())).errors.len(),
        0
    );
}
