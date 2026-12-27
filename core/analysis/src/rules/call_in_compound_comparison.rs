//! A061: The right operand of a struct or array comparison contains no call.
//!
//! `a == b` over two structs or two arrays compares the values they hold. Both
//! operands are places, and the comparison reads the left one's bytes after the
//! right operand has been evaluated. A call inside the right operand runs in
//! between, and a call can change a compound it is handed: an `external fn`
//! with a `mut` parameter writes through the address it receives. In
//!
//! ```text
//! return a == rows[pick(a)];
//! ```
//!
//! `pick` may write to `a`, and the comparison would then be of the `a` the
//! call left behind rather than of the `a` the expression names first. A
//! scalar comparison has no such window, because a scalar operand is a value
//! on the operand stack before the other operand is evaluated.
//!
//! The call is refused wherever it sits in the right operand, whatever it
//! calls: which calls can write is a property of code this rule does not see.
//! Bind the call's result first and the order is the one written:
//!
//! ```text
//! let row: i32 = pick(a);
//! return a == rows[row];
//! ```
//!
//! A call in the *left* operand is not refused. It runs before either operand
//! is read, so nothing it does falls between a read and the comparison.

use inference_ast::ids::{ExprId, NodeId};
use inference_ast::nodes::{Expr, OperatorKind};
use inference_type_checker::type_info::TypeInfoKind;
use inference_type_checker::typed_context::TypedContext;

use crate::{
    errors::{AnalysisDiagnostic, LabeledDiagnostic},
    walker,
};

crate::rule! {
    /// The right operand of a struct or array `==`/`!=` must not contain a call.
    #[id = "A061"]
    #[name = "Call in compound comparison"]
    #[severity = error]
    pub struct CallInCompoundComparison;
    fn check(ctx: &TypedContext) -> Vec<LabeledDiagnostic> {
        let mut errors = Vec::new();
        let arena = ctx.arena();
        walker::walk_function_bodies(ctx, &mut |stmt_id, walk_ctx| {
            let module_path = walk_ctx.module_path.clone();
            walker::for_each_stmt_expr(&arena[stmt_id].kind, arena, &mut |expr_id| {
                walker::walk_expr(arena, expr_id, &mut |sub_id| {
                    check_comparison(ctx, &module_path, sub_id, &mut errors);
                });
            });
        });
        errors
    }
}

fn check_comparison(
    ctx: &TypedContext,
    module_path: &[String],
    expr_id: ExprId,
    errors: &mut Vec<LabeledDiagnostic>,
) {
    let arena = ctx.arena();
    let Expr::Binary { left, right, op } = &arena[expr_id].kind else {
        return;
    };
    let operator = match op {
        OperatorKind::Eq => "==",
        OperatorKind::Ne => "!=",
        _ => return,
    };
    let compares_compounds = ctx
        .get_node_typeinfo(NodeId::Expr(*left))
        .is_some_and(|info| is_struct_or_array(ctx, &info.kind, module_path));
    if !compares_compounds {
        return;
    }
    walker::walk_expr(arena, *right, &mut |sub_id| {
        if matches!(arena[sub_id].kind, Expr::FunctionCall { .. }) {
            errors.push(LabeledDiagnostic::new(
                module_path.to_vec(),
                AnalysisDiagnostic::CallInCompoundComparison {
                    operator,
                    location: arena[sub_id].location,
                },
            ));
        }
    });
}

/// Whether a value of `kind` is a struct or an array, and so is compared
/// through its address. An enum is its tag, a scalar.
fn is_struct_or_array(ctx: &TypedContext, kind: &TypeInfoKind, module_path: &[String]) -> bool {
    match kind {
        TypeInfoKind::Array(_, _) => true,
        TypeInfoKind::Struct(_, key) => ctx.lookup_struct(key).is_some(),
        TypeInfoKind::Custom(name) => ctx.lookup_struct_in(name, module_path).is_some(),
        TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => ctx
            .resolve_struct_by_qualified_path(
                &path
                    .split("::")
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                module_path,
            )
            .is_some(),
        _ => false,
    }
}
