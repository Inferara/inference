//! A060: A unary operator applied to an `@` changes nothing.
//!
//! `@` is one arbitrary value of its type. Each unary operator maps the values
//! of the type it applies to onto themselves, one to one: `!` swaps the two
//! `bool`s, `~` pairs every integer with its complement, and the wrapping `-`
//! pairs `x` with `-x` and the type's minimum with itself. So `-@`, `~@` and
//! `!@` can be exactly the values `@` can be.
//!
//! They do not read that way. `-@` looks like "some negative number", which is
//! a restriction, and a restriction is what `assume` states. A specification
//! written on that reading claims something other than what its author meant,
//! and nothing later would say so. An operator that has no effect is refused,
//! as A008 refuses an `@;` that has none.
//!
//! ## What stays legal
//!
//! - `-x` where `x` was drawn. The operator relates two values the program
//!   names, `x` and its negation, so it says something.
//! - `@ + 1`, `m == @`, `-1 * @` and every other binary operator over an `@`.
//!   Some of these also cover the whole type, but none reads as a restriction.
//! - `-(@ + m)`, whose operand is a computed value rather than the draw.
//!
//! Parentheses and `checked(...)` / `wrapping(...)` are looked through, so
//! `-(@)` is the same finding as `-@`. In `-(~@)` only the inner operator is
//! applied to the draw and only it is reported here; the pair is A033's.

use inference_ast::arena::AstArena;
use inference_ast::ids::ExprId;
use inference_ast::nodes::{Expr, UnaryOperatorKind};

use crate::{
    errors::{AnalysisDiagnostic, LabeledDiagnostic},
    walker,
};

crate::rule! {
    /// A unary operator applied to an `@` draws the same values as the `@`.
    #[id = "A060"]
    #[name = "Negated uzumaki"]
    #[severity = error]
    pub struct NegatedUzumaki;
    fn check(ctx: &TypedContext) -> Vec<LabeledDiagnostic> {
        let mut errors = Vec::new();
        let arena = ctx.arena();
        walker::walk_function_bodies(ctx, &mut |stmt_id, walk_ctx| {
            let module_path = walk_ctx.module_path.clone();
            walker::for_each_stmt_expr(&arena[stmt_id].kind, arena, &mut |expr_id| {
                walker::walk_expr(arena, expr_id, &mut |sub_id| {
                    check_prefix_unary(arena, &module_path, sub_id, &mut errors);
                });
            });
        });
        errors
    }
}

fn check_prefix_unary(
    arena: &AstArena,
    module_path: &[String],
    expr_id: ExprId,
    errors: &mut Vec<LabeledDiagnostic>,
) {
    let Expr::PrefixUnary { expr, op } = &arena[expr_id].kind else {
        return;
    };
    if !matches!(arena[arena.peel_transparent(*expr)].kind, Expr::Uzumaki) {
        return;
    }
    let (op, restriction) = match op {
        UnaryOperatorKind::Neg => ("-", "x < 0"),
        UnaryOperatorKind::BitNot => ("~", "x > 0"),
        UnaryOperatorKind::Not => ("!", "x"),
    };
    errors.push(LabeledDiagnostic::new(
        module_path.to_vec(),
        AnalysisDiagnostic::NegatedUzumaki {
            op,
            restriction,
            location: arena[expr_id].location,
        },
    ));
}
