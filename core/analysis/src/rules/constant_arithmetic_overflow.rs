//! A052: arithmetic whose operands are constants must fit the type it is
//! performed at.
//!
//! `+`, `-`, `*` and unary `-` trap when their result leaves the operand type,
//! so an operation whose operands are known before the program runs and whose
//! result does not fit is not a value at all — it is a trap taken on every run
//! that reaches it, and no `assume`, envelope or specification can recover a
//! result the type cannot hold. Reporting it at compile time is the difference
//! between a diagnostic naming the expression and a program that stops at a
//! machine instruction.
//!
//! An operator inside a `wrapping(...)` is exempt and folds modularly, because
//! there the wrapped value is the answer the author asked for. After this rule
//! `wrapping(2147483647 + 1)` is the only way to write a constant that wraps,
//! which is why the fold looks *through* the annotation rather than refusing to
//! enter it.
//!
//! ## What folds
//!
//! Literals, `const` bindings of the same function body, parentheses,
//! arithmetic-mode annotations, nested arithmetic and `as` conversions. A
//! conversion folds the way the type checker evaluates one in a module
//! constant: to its operand's value when the target holds it, to the wrap of it
//! under `wrapping(...)`, and to nothing under the checked mode, where the
//! conversion traps — that finding is A059's, so an operation over such a
//! conversion is not reported here as well. A `let` binding does not:
//! it is a variable, and a rule that folded one would be reporting a value the
//! language does not promise stays put. Neither does a call — the annotation
//! does not reach into a callee and neither does this.
//!
//! A body's `const` bindings are collected into one flat map because they share
//! one flat namespace: A041 rejects a body that declares a name twice, and the
//! type checker rejects a body local that shadows a parameter, so a name in that
//! map names exactly one binding wherever it is read.
//!
//! ## The bodies with no run to trap
//!
//! A `forall`-quantified specification function's body, and an unquantified
//! one's, are turned into obligation *terms* and never lowered: the translator
//! emits no instruction for either, in either compilation mode, and a term's
//! `+` is the machine's modular operator with no trap in it. The finding this
//! rule states — a trap taken on every run that reaches the operation — is
//! therefore false of them, so they are skipped. The line is the body's own
//! quantifier, keyed the way the proof-mode rules key theirs and never on
//! lexical containment in `spec { }`: an `exists`/`unique` body *is* compiled
//! and reduced, so it is examined like any other, and so is a function outside
//! the `spec` block that a specification merely calls. Marking the arithmetic
//! of a retained body `wrapping(...)` — which the reachability rules require of
//! it anyway — makes it fold modularly and silences this rule for the same
//! reason it silences it anywhere else.
//!
//! ## Where the line with A022 falls
//!
//! A022 owns a literal that does not fit the type it is measured at. This rule
//! folds nothing that contains one, so `let x: u8 = 300 + 1;` is one finding,
//! A022's, on `300`. The handoff reads
//! [`walker::literal_leaves_range`](crate::walker::literal_leaves_range) rather
//! than restating the comparison, so the rule that steps aside cannot start
//! stepping aside for a shape the other has stopped covering. Everything the
//! fold does produce is therefore in range, which is what lets the message tell
//! a reader that both operands fit and the operation does not.
//!
//! The reproducer this rule is often expected to catch — a fixed-point multiply
//! whose product leaves `i64` — is not one of its findings: its operands are
//! parameters, and nothing folds. That overflow is the guard's to catch at run
//! time.

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, ExprId, NodeId};
use inference_ast::nodes::{ArithMode, Def, Expr, GuardedOp, Stmt};
use inference_type_checker::ConstInt;
use inference_type_checker::type_info::{NumberType, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    errors::{AnalysisDiagnostic, ExactValue, FoldedOperands, LabeledDiagnostic},
    walker,
};

crate::rule! {
    /// Constant arithmetic must fit the type it is performed at.
    #[id = "A052"]
    #[name = "Constant arithmetic overflow"]
    #[severity = error]
    pub struct ConstantArithmeticOverflow;
    fn check(ctx: &TypedContext) -> Vec<LabeledDiagnostic> {
        let mut errors = Vec::new();
        for_each_checked_node(ctx, &mut |module_path, node, folder| {
            let Some(operation) = folder.overflowing_operation(node) else {
                return;
            };
            errors.push(LabeledDiagnostic::new(
                module_path.to_vec(),
                AnalysisDiagnostic::ConstantArithmeticOverflow {
                    expression: operation.source,
                    operands: operation.operands,
                    op: operation.op,
                    number: operation.number,
                    exact: operation.exact,
                    wrapped: operation.wrapped,
                    location: ctx.arena()[node].location,
                },
            ));
        });
        errors
    }
}

/// Applies `visit` to every expression of every lowered function body whose
/// effective arithmetic mode is checked, with the file it is in and a folder
/// over that body's constants.
///
/// The one walk both rules about a constant that leaves its type run on — this
/// one for an operation and A059 for a conversion — so the two examine the same
/// bodies, skip the same specification bodies, and fold with the same constants:
/// neither can report a site the other would have read differently.
pub(super) fn for_each_checked_node(
    ctx: &TypedContext,
    visit: &mut dyn FnMut(&[String], ExprId, &mut Folder<'_>),
) {
    let arena = ctx.arena();
    for source_file in ctx.source_files() {
        let module_path = &source_file.module_path;
        walker::for_each_lowered_function_body(arena, &source_file.defs, &mut |body_id| {
            let constants = body_constants(arena, body_id);
            walker::walk_block_stmts(arena, body_id, &mut |stmt_id| {
                walker::for_each_stmt_expr(&arena[stmt_id].kind, arena, &mut |expr_id| {
                    walker::walk_expr_with_arith_mode(arena, expr_id, None, &mut |node, enclosing| {
                        if walker::arith_mode_under(arena, enclosing) == ArithMode::Checked {
                            visit(module_path, node, &mut Folder::new(ctx, &constants));
                        }
                    });
                });
            });
        });
    }
}

/// Every `const` a function body declares, by name.
///
/// Flat and order-blind, which is exact here: A041 rejects a body that declares
/// one name twice — in disjoint blocks included — and the type checker rejects
/// a local that shadows a parameter, so a name resolves to one binding wherever
/// it is read. The descent mirrors A041's own, since the map is only as sound as
/// the walk that rule holds the body to.
fn body_constants(arena: &AstArena, body_id: BlockId) -> FxHashMap<String, ExprId> {
    let mut constants = FxHashMap::default();
    walker::walk_block_stmts(arena, body_id, &mut |stmt_id| {
        if let Stmt::ConstDef(def_id) = &arena[stmt_id].kind
            && let Def::Constant { name, value, .. } = &arena[*def_id].kind
        {
            constants.insert(arena[*name].name.clone(), *value);
        }
    });
    constants
}

/// A constant an expression folds to, with the expression as the source spells
/// it.
///
/// The two travel together because a message has to name both: the value is
/// what the operation computed with, and the spelling is what the author has to
/// find in the file. Rendering only the folded form would show an expression
/// nobody wrote.
struct Folded {
    value: ConstInt,
    source: String,
}

/// A governed operator whose operands folded, before its result is measured.
struct Operation {
    op: GuardedOp,
    number: NumberType,
    operands: FoldedOperands,
    source: String,
    /// The result in the mathematical integers, which is the point: it is exact
    /// whatever the width, and the range question comes afterwards.
    exact: ExactValue,
    /// The result the machine's wrapping operator leaves, computed on
    /// two's-complement bits rather than reduced from `exact`, which need not
    /// be a value [`ConstInt`] holds.
    wrapped: ConstInt,
}

/// A checked conversion whose operand folded to a value outside its target,
/// with the value `wrapping(...)` would give instead.
pub(super) struct TrappingConversion {
    /// The conversion as the source spells it.
    pub(super) expression: String,
    /// The operand as the source spells it.
    pub(super) operand_source: String,
    pub(super) value: ConstInt,
    pub(super) from: NumberType,
    pub(super) to: NumberType,
    pub(super) wrapped: ConstInt,
}

/// A governed operator whose result leaves its type, with both answers.
struct Overflow {
    op: GuardedOp,
    number: NumberType,
    operands: FoldedOperands,
    source: String,
    exact: ExactValue,
    wrapped: ConstInt,
}

/// Folds constant arithmetic within one function body.
///
/// `visiting` holds the `const` initializers currently being folded, so a cycle
/// among them ends the recursion instead of the stack. The type checker refuses
/// a circular definition, but a rule that reads the arena directly must not
/// depend on an earlier pass to stay finite.
pub(super) struct Folder<'a> {
    ctx: &'a TypedContext,
    constants: &'a FxHashMap<String, ExprId>,
    visiting: FxHashSet<ExprId>,
}

impl<'a> Folder<'a> {
    fn new(ctx: &'a TypedContext, constants: &'a FxHashMap<String, ExprId>) -> Self {
        Self {
            ctx,
            constants,
            visiting: FxHashSet::default(),
        }
    }

    /// The finding at `expr_id`, or `None` when there is none to report.
    ///
    /// Effectively-checked mode is the caller's question; this one is whether
    /// the operands are constants and the result leaves the type. An operand
    /// that itself overflows does not fold, so a chain of operators reports its
    /// innermost overflow and nothing above it: the outer operation has no
    /// constant to compute with, which is exactly true — the program never
    /// reaches it.
    fn overflowing_operation(&mut self, expr_id: ExprId) -> Option<Overflow> {
        let operation = self.operation(expr_id, ArithMode::Checked)?;
        if value_in_range(operation.number, operation.exact).is_some() {
            return None;
        }
        Some(Overflow {
            op: operation.op,
            number: operation.number,
            operands: operation.operands,
            source: operation.source,
            exact: operation.exact,
            wrapped: operation.wrapped,
        })
    }

    /// The finding at the conversion `expr_id`, or `None` when there is none.
    ///
    /// Only a conversion that can lose a value is a candidate, and only one
    /// whose operand folds: an operand that is itself an overflowing operation
    /// does not fold, so `(A + B) as u8` is that operation's finding alone. The
    /// operand folds under the checked mode the caller established, and a
    /// `wrapping(...)` inside it still folds modularly, which is what makes
    /// `wrapping(A + B) as u8` a conversion of the wrapped sum.
    pub(super) fn trapping_conversion(&mut self, expr_id: ExprId) -> Option<TrappingConversion> {
        let governed = self.ctx.governed_operator(expr_id)?;
        let Expr::Cast { expr, .. } = &self.ctx.arena()[expr_id].kind else {
            return None;
        };
        let operand = self.fold(*expr, ArithMode::Checked)?;
        let to = governed.target;
        if to.range().contains(&operand.value) {
            return None;
        }
        Some(TrappingConversion {
            expression: conversion_source(&operand.source, to),
            operand_source: operand.source,
            value: operand.value,
            from: governed.source,
            to,
            wrapped: operand.value.wrap_into(to),
        })
    }

    /// The governed operator at `expr_id` with its operands folded under `mode`,
    /// or `None` when it is not one or an operand does not fold.
    fn operation(&mut self, expr_id: ExprId, mode: ArithMode) -> Option<Operation> {
        let governed = self.ctx.governed_operator(expr_id)?;
        let (op, number) = (governed.op, governed.target);
        let arena = self.ctx.arena();
        match &arena[expr_id].kind {
            Expr::Binary { left, right, .. } => {
                let (left, right) = (*left, *right);
                let left = self.fold(left, mode)?;
                let right = self.fold(right, mode)?;
                let (a, b) = (left.value, right.value);
                let (exact, wrapped) = match op {
                    GuardedOp::Add => (a.checked_add(b), a.wrapping_add_at(b, number)),
                    GuardedOp::Sub => (a.checked_sub(b), a.wrapping_sub_at(b, number)),
                    GuardedOp::Mul => (a.checked_mul(b), a.wrapping_mul_at(b, number)),
                    // The operator was read off this same node, so reaching here
                    // would mean a binary expression writing a unary operator or
                    // a conversion.
                    GuardedOp::Neg | GuardedOp::Cast => return None,
                };
                Some(Operation {
                    op,
                    number,
                    operands: FoldedOperands::Binary(a, b),
                    source: format!("{} {} {}", left.source, op.spelling(), right.source),
                    exact: exact.map_or(ExactValue::Beyond128, ExactValue::Exact),
                    wrapped,
                })
            }
            Expr::PrefixUnary { expr, .. } => {
                let operand = self.fold(*expr, mode)?;
                Some(Operation {
                    op,
                    number,
                    operands: FoldedOperands::Unary(operand.value),
                    source: format!("{}{}", op.spelling(), operand.source),
                    exact: ExactValue::Exact(-operand.value),
                    wrapped: operand.value.wrapping_neg_at(number),
                })
            }
            // A conversion is governed but is not arithmetic: its operand is
            // already a value, and one outside the target is A059's finding.
            _ => None,
        }
    }

    /// The constant `expr_id` folds to under `mode`, or `None` when it is not
    /// constant.
    ///
    /// `mode` governs the arithmetic *inside* the expression: a `wrapping(...)`
    /// region computes the wrapped value and a checked one computes nothing at
    /// all when its result leaves the type, since there is no such value for an
    /// enclosing operation to use.
    fn fold(&mut self, expr_id: ExprId, mode: ArithMode) -> Option<Folded> {
        let arena = self.ctx.arena();
        match &arena[expr_id].kind {
            Expr::NumberLiteral { value } => {
                let TypeInfoKind::Number(number) =
                    self.ctx.get_node_typeinfo(NodeId::Expr(expr_id))?.kind
                else {
                    return None;
                };
                if walker::literal_leaves_range(value, number) {
                    return None;
                }
                Some(Folded {
                    value: ConstInt::parse(value)?,
                    source: value.clone(),
                })
            }
            Expr::Identifier(ident_id) => {
                let initializer = *self.constants.get(&arena[*ident_id].name)?;
                let source = arena[*ident_id].name.clone();
                if !self.visiting.insert(initializer) {
                    return None;
                }
                // A `const` initializer is a statement of its own: the
                // annotation at a use site is lexical over its own parentheses
                // and does not reach back into the declaration.
                let folded = self.fold(initializer, ArithMode::DEFAULT);
                self.visiting.remove(&initializer);
                Some(Folded {
                    value: folded?.value,
                    source,
                })
            }
            Expr::Parenthesized { expr } => {
                let inner = self.fold(*expr, mode)?;
                Some(Folded {
                    value: inner.value,
                    source: format!("({})", inner.source),
                })
            }
            Expr::ArithMode { mode: written, expr } => {
                let (written, expr) = (*written, *expr);
                let inner = self.fold(expr, written)?;
                Some(Folded {
                    value: inner.value,
                    source: format!("{}({})", written.spelling(), inner.source),
                })
            }
            // A conversion the type checker refused has no kind and does not
            // fold; its diagnostic is already reported.
            Expr::Cast { expr, .. } if self.ctx.cast_kind(expr_id).is_some() => {
                let TypeInfoKind::Number(to) =
                    self.ctx.get_node_typeinfo(NodeId::Expr(expr_id))?.kind
                else {
                    return None;
                };
                let operand = self.fold(*expr, mode)?;
                let value = converted(operand.value, to, mode)?;
                Some(Folded {
                    value,
                    source: conversion_source(&operand.source, to),
                })
            }
            Expr::Binary { .. } | Expr::PrefixUnary { .. } => {
                let operation = self.operation(expr_id, mode)?;
                let value = match value_in_range(operation.number, operation.exact) {
                    Some(value) => value,
                    None if mode == ArithMode::Wrapping => operation.wrapped,
                    None => return None,
                };
                Some(Folded {
                    value,
                    source: operation.source,
                })
            }
            _ => None,
        }
    }
}

/// `value` converted to `to` under `mode`, or `None` when the conversion traps.
///
/// The same three answers the type checker's constant evaluator gives a
/// conversion: the value itself when `to` holds it, its wrap when it does not
/// and the conversion is `wrapping(...)`, and nothing when it does not and the
/// conversion is checked — there is no value for an enclosing expression to
/// use, and the conversion is A059's finding.
fn converted(value: ConstInt, to: NumberType, mode: ArithMode) -> Option<ConstInt> {
    if to.range().contains(&value) {
        return Some(value);
    }
    match mode {
        ArithMode::Wrapping => Some(value.wrap_into(to)),
        ArithMode::Checked => None,
    }
}

/// The conversion of `operand` to `to` as the source spells it.
///
/// A target is always one of the integer keywords, so its spelling is the
/// type's own name.
fn conversion_source(operand: &str, to: NumberType) -> String {
    format!("{operand} as {}", to.as_str())
}

/// `exact` when `number`'s range holds it, which is this rule's one question
/// about a result.
///
/// A result beyond the 128-bit range is outside every range there is: it is an
/// overflow wherever it is measured, and there is no value for an enclosing
/// checked operation to fold with.
fn value_in_range(number: NumberType, exact: ExactValue) -> Option<ConstInt> {
    match exact {
        ExactValue::Exact(value) => number.range().contains(&value).then_some(value),
        ExactValue::Beyond128 => None,
    }
}
