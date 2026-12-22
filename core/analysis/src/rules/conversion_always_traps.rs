//! A059: a conversion whose operand is a constant must be able to hold it.
//!
//! An `as` conversion that can lose a value traps, under the checked mode, on
//! an operand its target cannot hold. When that operand folds to a constant
//! outside the target, the conversion is not a value at all — it is a trap
//! taken on every run that reaches it, and no `assume`, envelope or
//! specification can recover a value the type cannot hold.
//!
//! What folds is exactly what A052's fold sees: literals, the function body's
//! own `const` bindings, and arithmetic and conversions over them. A
//! module-scope constant operand is not folded, so `A as u8` with a
//! module-scope `const A: i32 = 300;` is not reported here; the conversion's
//! run-time guard traps on it instead.
//!
//! The rule is A052's twin for conversions and runs on the same walk with the
//! same fold ([`super::constant_arithmetic_overflow`]): the same function
//! bodies, the same `const` bindings, the same treatment of `wrapping(...)`.
//! That sharing is what keeps one mistake one diagnostic. `(A + B) as u8` whose
//! sum overflows is A052's finding alone — the sum does not fold, so there is
//! no operand for this rule to measure — while `wrapping(A + B) as u8` folds to
//! the wrapped sum, and a wrapped sum outside `u8` is this rule's finding.
//!
//! A conversion inside a `wrapping(...)` is exempt: there the reinterpretation
//! is the answer the author asked for. A conversion that cannot lose a value is
//! not a candidate, whatever its operand.

use crate::errors::{AnalysisDiagnostic, LabeledDiagnostic};

use super::constant_arithmetic_overflow::for_each_checked_node;

crate::rule! {
    /// A checked conversion of a folded constant must fit its target.
    #[id = "A059"]
    #[name = "Conversion always traps"]
    #[severity = error]
    pub struct ConversionAlwaysTraps;
    fn check(ctx: &TypedContext) -> Vec<LabeledDiagnostic> {
        let mut errors = Vec::new();
        for_each_checked_node(ctx, &mut |module_path, node, folder| {
            let Some(conversion) = folder.trapping_conversion(node) else {
                return;
            };
            errors.push(LabeledDiagnostic::new(
                module_path.to_vec(),
                AnalysisDiagnostic::ConversionAlwaysTraps {
                    expression: conversion.expression,
                    operand_source: conversion.operand_source,
                    value: conversion.value,
                    from: conversion.from,
                    to: conversion.to,
                    wrapped: conversion.wrapped,
                    location: ctx.arena()[node].location,
                },
            ));
        });
        errors
    }
}
