//! A006: Uzumaki (@) must appear inside a non-deterministic block.

use inference_ast::nodes::Expr;

use crate::{errors::{AnalysisDiagnostic, LabeledDiagnostic}, walker};

crate::rule! {
    /// Uzumaki (@) must appear inside a non-deterministic block.
    #[id = "A006"]
    #[name = "Uzumaki outside nondet block"]
    #[severity = error]
    pub struct UzumakiOutsideNonDetBlock;
    fn check(ctx: &TypedContext) -> Vec<LabeledDiagnostic> {
        let mut errors = Vec::new();
        let arena = ctx.arena();
        walker::walk_expression_roots(ctx, &mut |expr_id, walk_ctx| {
            if walk_ctx.nondet_depth > 0 {
                return;
            }
            let module_path = walk_ctx.module_path.clone();
            walker::walk_expr(arena, expr_id, &mut |sub_id| {
                if matches!(arena[sub_id].kind, Expr::Uzumaki) {
                    errors.push(LabeledDiagnostic::new(module_path.clone(), AnalysisDiagnostic::UzumakiOutsideNonDetBlock {
                        location: arena[sub_id].location,
                    }));
                }
            });
        });
        errors
    }
}
