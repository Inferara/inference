//! Pretty-printer for `hassert` verification obligations into wasm-verifier
//! Gallina.
//!
//! A pure function of the [`inference_hassert`] IR plus a resolution map that
//! carries each applied function symbol to its `mod_funcs` index (computed by
//! the translator against the emitted module's function layout). The printer
//! mirrors the wasm-verifier `Assertions.v` constructors one-to-one, with the
//! only sugar being the four definitionally-transparent forms the IR keeps
//! explicit: [`HAssert::TermEq`] → `term_eq`, [`HAssert::Imp`] → `Himpl`,
//! [`HAssert::Or`] → `Hor`, [`HAssert::All`] → `Hall`. Every compound argument
//! is parenthesized, so the output is unambiguous regardless of Gallina's
//! application/precedence rules.
//!
//! ## The 128-bit vocabulary
//!
//! The wide nodes print against `WasmVerifier.Wide`, whose names are
//! definitions over the same `term`/`hassert`:
//!
//! | IR | Printed |
//! | --- | --- |
//! | [`HWideOperand::Pair`] | `(lo, hi)` |
//! | [`HWideOperand::Const`] | `W_const z`, `z` the UNSIGNED value of the bits |
//! | [`HWideOperand::Ext`] / [`HWideOperand::Ext32`] | `W_ext SX_S t` / `W_ext32 SX_U t` |
//! | [`HTerm::WideRel`] | `W_rel WR_ltu a b` |
//! | [`HAssert::nz`] / [`HAssert::eqz`] of a [`HTerm::WideRel`] | `W_true (W_rel …)` / `W_false (W_rel …)` |
//! | [`HAssert::WideDef`] | `W_def WB_add a b out` |
//! | [`HWideDiv`] | `W_div_u n d q`, `W_rem_u n d q r`, `W_div_s n d q`, `W_rem_s n d m r` |
//!
//! `W_const z` is `(I64.repr z, I64.repr (z / 2^64))` upstream, with `Z`'s
//! floor division, so a signed spelling and the unsigned one of the same bits
//! denote the same pair. The unsigned one is printed because it is the one
//! spelling every bit pattern has: never negative, so never parenthesized, and
//! in `[0, 2^128)`, where it is the pair's `w_unsigned` reading.
//!
//! `W_true t` and `W_false t` are by definition `HA_not (term_eq t i32z)` and
//! `term_eq t i32z`, which are exactly the [`HAssert::nz`] and
//! [`HAssert::eqz`] shapes, so printing them by name changes no meaning. They
//! are printed by name whenever `t` is a [`HTerm::WideRel`] because the
//! verifier's `hdenote_wide` tactic recognises a comparison atom syntactically.
//! A [`HTerm::WideRel`] in any other position prints as the bare `W_rel` term.

use crate::gallina::z_literal;
use inference_hassert::{
    HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HTerm, HWideDiv, HWideOp,
    HWideOperand, HWidePair, HWideRel,
};
use rustc_hash::FxHashMap;

/// Renders one obligation as the right-hand side of a
/// `Definition … : hassert :=` binding (no surrounding parentheses).
///
/// `resolved` must carry every function symbol the tree applies; the translator
/// builds it by resolving each symbol against the module's function layout and
/// fails closed before printing, so a missing entry is an internal invariant
/// violation rather than a reachable error.
pub(crate) fn print_assert(a: &HAssert, resolved: &FxHashMap<String, u32>) -> String {
    assert_str(a, resolved)
}

/// Whether printing `a` spells a `WasmVerifier.Wide` name anywhere — which is
/// whether a module carrying it must import that library.
pub(crate) fn uses_wide_vocabulary(a: &HAssert) -> bool {
    match a {
        HAssert::True | HAssert::False => false,
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => uses_wide_vocabulary(x),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            uses_wide_vocabulary(l) || uses_wide_vocabulary(r)
        }
        HAssert::TermEq(l, r) => term_uses_wide_vocabulary(l) || term_uses_wide_vocabulary(r),
        HAssert::HasType(t, _) | HAssert::Defined(t) => term_uses_wide_vocabulary(t),
        HAssert::AppOk(_, args) => args.iter().any(term_uses_wide_vocabulary),
        HAssert::WideDef { .. } | HAssert::WideDiv(_) => true,
    }
}

fn term_uses_wide_vocabulary(t: &HTerm) -> bool {
    match t {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => false,
        HTerm::App(_, args) => args.iter().any(term_uses_wide_vocabulary),
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            term_uses_wide_vocabulary(l) || term_uses_wide_vocabulary(r)
        }
        HTerm::Cvt(_, operand) => term_uses_wide_vocabulary(operand),
        HTerm::WideRel(..) => true,
    }
}

/// Pushes every application a `T_app`/`HA_app_ok` performs anywhere in the tree
/// onto `acc` as a `(symbol, argument count)` pair (with duplicates; the caller
/// sorts and de-duplicates).
///
/// The argument count travels with the symbol because nothing downstream can
/// recover it: an application prints as `T_app <idx> (…)` whatever its arity,
/// and Gallina accepts the result either way — `term`'s argument list is a
/// `seq`, not a fixed-width tuple. An arity that disagrees with the function it
/// resolves to therefore produces a well-formed but meaningless obligation, so
/// the count is checked against the module before anything is printed.
pub(crate) fn collect_symbols<'a>(a: &'a HAssert, acc: &mut Vec<(&'a str, usize)>) {
    match a {
        HAssert::True | HAssert::False => {}
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => collect_symbols(x, acc),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            collect_symbols(l, acc);
            collect_symbols(r, acc);
        }
        HAssert::TermEq(l, r) => {
            collect_term_symbols(l, acc);
            collect_term_symbols(r, acc);
        }
        HAssert::HasType(t, _) | HAssert::Defined(t) => collect_term_symbols(t, acc),
        HAssert::AppOk(f, args) => {
            acc.push((f.0.as_str(), args.len()));
            for arg in args {
                collect_term_symbols(arg, acc);
            }
        }
        HAssert::WideDef(def) => {
            for t in def.terms() {
                collect_term_symbols(t, acc);
            }
        }
        HAssert::WideDiv(form) => {
            for t in form.terms() {
                collect_term_symbols(t, acc);
            }
        }
    }
}

fn collect_term_symbols<'a>(t: &'a HTerm, acc: &mut Vec<(&'a str, usize)>) {
    match t {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
        HTerm::App(f, args) => {
            acc.push((f.0.as_str(), args.len()));
            for arg in args {
                collect_term_symbols(arg, acc);
            }
        }
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            collect_term_symbols(l, acc);
            collect_term_symbols(r, acc);
        }
        HTerm::Cvt(_, operand) => collect_term_symbols(operand, acc),
        HTerm::WideRel(_, a, b) => {
            for t in a.terms().chain(b.terms()) {
                collect_term_symbols(t, acc);
            }
        }
    }
}

/// The comparison `t` when `a` is `term_eq t (T_const (Vi32 0))` with `t` a
/// 128-bit comparison: the body of `W_false t`, and under `HA_not` of
/// `W_true t`.
fn wide_atom(a: &HAssert) -> Option<&HTerm> {
    if let HAssert::TermEq(t @ HTerm::WideRel(..), HTerm::Const(HConst::I32(0))) = a {
        Some(t)
    } else {
        None
    }
}

fn assert_str(a: &HAssert, r: &FxHashMap<String, u32>) -> String {
    if let Some(t) = wide_atom(a) {
        return format!("W_false {}", paren_term(t, r));
    }
    if let HAssert::Not(x) = a
        && let Some(t) = wide_atom(x)
    {
        return format!("W_true {}", paren_term(t, r));
    }
    match a {
        HAssert::True => "HA_true".to_string(),
        HAssert::False => "HA_false".to_string(),
        HAssert::Not(x) => format!("HA_not {}", paren_assert(x, r)),
        HAssert::And(l, rr) => format!("HA_and {} {}", paren_assert(l, r), paren_assert(rr, r)),
        HAssert::Imp(l, rr) => format!("Himpl {} {}", paren_assert(l, r), paren_assert(rr, r)),
        HAssert::Or(l, rr) => format!("Hor {} {}", paren_assert(l, r), paren_assert(rr, r)),
        HAssert::Ex(body) => format!("HA_ex {}", paren_assert(body, r)),
        HAssert::All(body) => format!("Hall {}", paren_assert(body, r)),
        HAssert::TermEq(l, rr) => format!("term_eq {} {}", paren_term(l, r), paren_term(rr, r)),
        HAssert::HasType(t, ty) => format!("HA_has_type {} {}", paren_term(t, r), numtype(*ty)),
        HAssert::Defined(t) => format!("HA_defined {}", paren_term(t, r)),
        HAssert::AppOk(f, args) => {
            format!("HA_app_ok {} {}", app_index(f, r), term_seq(args, r))
        }
        HAssert::WideDef(def) => format!(
            "W_def {} {} {} {}",
            wide_op(def.op),
            paren_operand(&def.a, r),
            paren_operand(&def.b, r),
            pair_str(&def.out, r)
        ),
        HAssert::WideDiv(form) => wide_div_str(form, r),
    }
}

fn wide_div_str(form: &HWideDiv, r: &FxHashMap<String, u32>) -> String {
    let (n, d) = form.operands();
    let (name, witnesses) = match form {
        HWideDiv::DivU { q, .. } => ("W_div_u", pair_str(q, r)),
        HWideDiv::RemU { q, r: rem, .. } => {
            ("W_rem_u", format!("{} {}", pair_str(q, r), pair_str(rem, r)))
        }
        HWideDiv::DivS { q, .. } => ("W_div_s", pair_str(q, r)),
        HWideDiv::RemS { m, r: rem, .. } => {
            ("W_rem_s", format!("{} {}", pair_str(m, r), pair_str(rem, r)))
        }
    };
    format!(
        "{name} {} {} {witnesses}",
        paren_operand(n, r),
        paren_operand(d, r)
    )
}

/// A `wterm` pair, `(lo, hi)`. The comma binds looser than any application,
/// so the halves need no parentheses of their own.
fn pair_str((lo, hi): &HWidePair, r: &FxHashMap<String, u32>) -> String {
    format!("({}, {})", term_str(lo, r), term_str(hi, r))
}

/// A 128-bit operand in argument position: a pair is already delimited, every
/// other operand is an application and is parenthesized.
fn paren_operand(operand: &HWideOperand, r: &FxHashMap<String, u32>) -> String {
    match operand {
        HWideOperand::Pair(lo, hi) => format!("({}, {})", term_str(lo, r), term_str(hi, r)),
        HWideOperand::Const(bits) => format!("(W_const {})", bits.get()),
        HWideOperand::Ext { signed, of } => {
            format!("(W_ext {} {})", sx(*signed), paren_term(of, r))
        }
        HWideOperand::Ext32 { signed, of } => {
            format!("(W_ext32 {} {})", sx(*signed), paren_term(of, r))
        }
    }
}

fn sx(signed: bool) -> &'static str {
    if signed { "SX_S" } else { "SX_U" }
}

fn paren_assert(a: &HAssert, r: &FxHashMap<String, u32>) -> String {
    format!("({})", assert_str(a, r))
}

fn term_str(t: &HTerm, r: &FxHashMap<String, u32>) -> String {
    match t {
        HTerm::Const(c) => format!("T_const ({})", const_str(*c)),
        HTerm::LVar(i) => format!("T_lvar {i}"),
        HTerm::Local(i) => format!("T_local {i}%N"),
        HTerm::App(f, args) => format!("T_app {} {}", app_index(f, r), term_seq(args, r)),
        HTerm::Binop(ty, op, l, rr) => format!(
            "T_binop {} ({}) {} {}",
            numtype(*ty),
            binop(*op),
            paren_term(l, r),
            paren_term(rr, r)
        ),
        HTerm::Relop(ty, op, l, rr) => format!(
            "T_relop {} ({}) {} {}",
            numtype(*ty),
            relop(*op),
            paren_term(l, r),
            paren_term(rr, r)
        ),
        HTerm::Cvt(op, operand) => format!("T_cvtop {} {}", cvtop(*op), paren_term(operand, r)),
        HTerm::WideRel(op, a, b) => format!(
            "W_rel {} {} {}",
            wide_rel(*op),
            paren_operand(a, r),
            paren_operand(b, r)
        ),
    }
}

fn paren_term(t: &HTerm, r: &FxHashMap<String, u32>) -> String {
    format!("({})", term_str(t, r))
}

/// A `seq term` argument list: `nil` when empty, `(t1 :: t2 :: nil)` otherwise,
/// each element parenthesized so cons never binds inside an application.
fn term_seq(args: &[HTerm], r: &FxHashMap<String, u32>) -> String {
    if args.is_empty() {
        return "nil".to_string();
    }
    let mut list = String::from("(");
    for arg in args {
        list.push_str(&paren_term(arg, r));
        list.push_str(" :: ");
    }
    list.push_str("nil)");
    list
}

/// The resolved `mod_funcs` index of an applied function symbol.
fn app_index(f: &HFnRef, r: &FxHashMap<String, u32>) -> u32 {
    r.get(&f.0)
        .copied()
        .expect("every applied symbol is resolved before printing")
}

fn numtype(ty: HNumType) -> &'static str {
    match ty {
        HNumType::I32 => "T_i32",
        HNumType::I64 => "T_i64",
    }
}

fn binop(op: HBinop) -> &'static str {
    match op {
        HBinop::Add => "Binop_i BOI_add",
        HBinop::Sub => "Binop_i BOI_sub",
        HBinop::Mul => "Binop_i BOI_mul",
        HBinop::DivS => "Binop_i (BOI_div SX_S)",
        HBinop::DivU => "Binop_i (BOI_div SX_U)",
        HBinop::RemS => "Binop_i (BOI_rem SX_S)",
        HBinop::RemU => "Binop_i (BOI_rem SX_U)",
        HBinop::And => "Binop_i BOI_and",
        HBinop::Or => "Binop_i BOI_or",
        HBinop::Xor => "Binop_i BOI_xor",
        HBinop::Shl => "Binop_i BOI_shl",
        HBinop::ShrS => "Binop_i (BOI_shr SX_S)",
        HBinop::ShrU => "Binop_i (BOI_shr SX_U)",
    }
}

fn relop(op: HRelop) -> &'static str {
    match op {
        HRelop::Eq => "Relop_i ROI_eq",
        HRelop::Ne => "Relop_i ROI_ne",
        HRelop::LtS => "Relop_i (ROI_lt SX_S)",
        HRelop::LtU => "Relop_i (ROI_lt SX_U)",
        HRelop::GtS => "Relop_i (ROI_gt SX_S)",
        HRelop::GtU => "Relop_i (ROI_gt SX_U)",
        HRelop::LeS => "Relop_i (ROI_le SX_S)",
        HRelop::LeU => "Relop_i (ROI_le SX_U)",
        HRelop::GeS => "Relop_i (ROI_ge SX_S)",
        HRelop::GeU => "Relop_i (ROI_ge SX_U)",
    }
}

fn wide_op(op: HWideOp) -> &'static str {
    match op {
        HWideOp::Add => "WB_add",
        HWideOp::Sub => "WB_sub",
        HWideOp::Mul => "WB_mul",
        HWideOp::And => "WB_and",
        HWideOp::Or => "WB_or",
        HWideOp::Xor => "WB_xor",
    }
}

fn wide_rel(op: HWideRel) -> &'static str {
    match op {
        HWideRel::Eq => "WR_eq",
        HWideRel::Ne => "WR_ne",
        HWideRel::LtU => "WR_ltu",
        HWideRel::LeU => "WR_leu",
        HWideRel::GtU => "WR_gtu",
        HWideRel::GeU => "WR_geu",
        HWideRel::LtS => "WR_lts",
        HWideRel::LeS => "WR_les",
        HWideRel::GtS => "WR_gts",
        HWideRel::GeS => "WR_ges",
    }
}

/// The four leading `T_cvtop` arguments — target type, operator, source type,
/// signedness — in upstream's argument order.
fn cvtop(op: HCvt) -> &'static str {
    match op {
        HCvt::WrapI64 => "T_i32 CVO_wrap T_i64 None",
        HCvt::ExtendS => "T_i64 CVO_extend T_i32 (Some SX_S)",
        HCvt::ExtendU => "T_i64 CVO_extend T_i32 (Some SX_U)",
    }
}

/// Renders a numeric constant as the emitted `Vi32`/`Vi64` helper application.
fn const_str(c: HConst) -> String {
    match c {
        HConst::I32(v) => format!("Vi32 {}", z_literal(i64::from(v))),
        HConst::I64(v) => format!("Vi64 {}", z_literal(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::{collect_symbols, print_assert, uses_wide_vocabulary};
    use inference_hassert::{
        HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HTerm, HWideDiv, HWideOp,
        HWideOperand, HWideRel,
    };
    use rustc_hash::FxHashMap;

    fn cvt(op: HCvt, operand: HTerm) -> HTerm {
        HTerm::Cvt(op, Box::new(operand))
    }

    fn printed(a: &HAssert) -> String {
        print_assert(a, &FxHashMap::default())
    }

    /// Each conversion prints the four leading `T_cvtop` arguments in
    /// upstream's order — target type, operator, source type, signedness — and
    /// then its parenthesized operand.
    #[test]
    fn each_conversion_prints_its_exact_t_cvtop_spelling() {
        for (op, expected) in [
            (
                HCvt::WrapI64,
                "HA_defined (T_cvtop T_i32 CVO_wrap T_i64 None (T_local 0%N))",
            ),
            (
                HCvt::ExtendS,
                "HA_defined (T_cvtop T_i64 CVO_extend T_i32 (Some SX_S) (T_local 0%N))",
            ),
            (
                HCvt::ExtendU,
                "HA_defined (T_cvtop T_i64 CVO_extend T_i32 (Some SX_U) (T_local 0%N))",
            ),
        ] {
            assert_eq!(printed(&HAssert::Defined(cvt(op, HTerm::Local(0)))), expected);
        }
    }

    /// A conversion nested as a binop operand, with a compound operand of its
    /// own and another conversion inside that, parenthesizes at every level.
    #[test]
    fn a_nested_conversion_parenthesizes_at_every_level() {
        let term = HTerm::Binop(
            HNumType::I32,
            HBinop::And,
            Box::new(cvt(
                HCvt::WrapI64,
                HTerm::Binop(
                    HNumType::I64,
                    HBinop::Add,
                    Box::new(cvt(HCvt::ExtendU, HTerm::LVar(1))),
                    Box::new(HTerm::Const(HConst::I64(-1))),
                ),
            )),
            Box::new(HTerm::Const(HConst::I32(255))),
        );
        assert_eq!(
            printed(&HAssert::TermEq(term, HTerm::Const(HConst::I32(0)))),
            "term_eq (T_binop T_i32 (Binop_i BOI_and) (T_cvtop T_i32 CVO_wrap T_i64 None \
             (T_binop T_i64 (Binop_i BOI_add) (T_cvtop T_i64 CVO_extend T_i32 (Some SX_U) \
             (T_lvar 1)) (T_const (Vi64 (-1))))) (T_const (Vi32 255))) (T_const (Vi32 0))"
        );
    }

    /// A conversion as a relop operand, and the relop's own class read off
    /// the conversion's target.
    #[test]
    fn a_conversion_under_a_relop_prints_inside_its_operand_slot() {
        let a = HAssert::nz(HTerm::Relop(
            HNumType::I64,
            HRelop::GeS,
            Box::new(cvt(HCvt::ExtendS, HTerm::Local(2))),
            Box::new(HTerm::Const(HConst::I64(0))),
        ));
        assert_eq!(
            printed(&a),
            "HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_ge SX_S)) (T_cvtop T_i64 CVO_extend \
             T_i32 (Some SX_S) (T_local 2%N)) (T_const (Vi64 0))) (T_const (Vi32 0)))"
        );
    }

    /// An application under a conversion is still collected for resolution,
    /// and the conversion prints around the resolved `T_app`.
    #[test]
    fn an_application_under_a_conversion_is_collected_and_resolved() {
        let a = HAssert::Defined(cvt(
            HCvt::WrapI64,
            HTerm::App(HFnRef("callee".to_string()), vec![HTerm::Local(0)]),
        ));
        let mut symbols = Vec::new();
        collect_symbols(&a, &mut symbols);
        assert_eq!(symbols, [("callee", 1)]);
        let mut resolved = FxHashMap::default();
        resolved.insert("callee".to_string(), 4);
        assert_eq!(
            print_assert(&a, &resolved),
            "HA_defined (T_cvtop T_i32 CVO_wrap T_i64 None (T_app 4 ((T_local 0%N) :: nil)))"
        );
    }

    // -- the 128-bit vocabulary -------------------------------------------

    fn lvar_pair(lo: u32, hi: u32) -> HWideOperand {
        HWideOperand::pair(HTerm::LVar(lo), HTerm::LVar(hi))
    }

    /// Every comparison prints its `WasmVerifier.Wide` constructor, as the
    /// holding atom `W_true (W_rel …)` and as the failing atom
    /// `W_false (W_rel …)`.
    #[test]
    fn each_wide_comparison_prints_as_a_w_true_and_a_w_false_atom() {
        for (op, name) in [
            (HWideRel::Eq, "WR_eq"),
            (HWideRel::Ne, "WR_ne"),
            (HWideRel::LtU, "WR_ltu"),
            (HWideRel::LeU, "WR_leu"),
            (HWideRel::GtU, "WR_gtu"),
            (HWideRel::GeU, "WR_geu"),
            (HWideRel::LtS, "WR_lts"),
            (HWideRel::LeS, "WR_les"),
            (HWideRel::GtS, "WR_gts"),
            (HWideRel::GeS, "WR_ges"),
        ] {
            let holds = HAssert::wide_holds(op, lvar_pair(3, 2), lvar_pair(1, 0));
            assert_eq!(
                printed(&holds),
                format!("W_true (W_rel {name} (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0))")
            );
            let fails = HAssert::wide_fails(op, lvar_pair(3, 2), lvar_pair(1, 0));
            assert_eq!(
                printed(&fails),
                format!("W_false (W_rel {name} (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0))")
            );
        }
    }

    /// The four operand shapes: a pair of arbitrary terms, a constant printed
    /// as the unsigned value of its bits (never negative, so never
    /// parenthesized inside the application), and the two extensions with
    /// their signedness.
    #[test]
    fn each_wide_operand_prints_its_exact_spelling() {
        let rel = |b: HWideOperand| {
            printed(&HAssert::wide_holds(
                HWideRel::Eq,
                HWideOperand::pair(HTerm::Local(0), HTerm::Local(1)),
                b,
            ))
        };
        let lhs = "W_true (W_rel WR_eq (T_local 0%N, T_local 1%N)";
        for (operand, expected) in [
            (HWideOperand::constant(0), "(W_const 0)"),
            (HWideOperand::constant(1 << 64), "(W_const 18446744073709551616)"),
            (
                HWideOperand::constant(u128::MAX),
                "(W_const 340282366920938463463374607431768211455)",
            ),
            (
                HWideOperand::constant(i128::MIN.cast_unsigned()),
                "(W_const 170141183460469231731687303715884105728)",
            ),
            (
                HWideOperand::ext(true, HTerm::Local(2)),
                "(W_ext SX_S (T_local 2%N))",
            ),
            (
                HWideOperand::ext(false, HTerm::Const(HConst::I64(-1))),
                "(W_ext SX_U (T_const (Vi64 (-1))))",
            ),
            (
                HWideOperand::ext32(true, HTerm::Const(HConst::I32(-7))),
                "(W_ext32 SX_S (T_const (Vi32 (-7))))",
            ),
            (
                HWideOperand::ext32(false, HTerm::Local(3)),
                "(W_ext32 SX_U (T_local 3%N))",
            ),
            (
                HWideOperand::pair(
                    HTerm::Cvt(HCvt::ExtendU, Box::new(HTerm::Local(4))),
                    HTerm::Const(HConst::I64(0)),
                ),
                "(T_cvtop T_i64 CVO_extend T_i32 (Some SX_U) (T_local 4%N), T_const (Vi64 0))",
            ),
        ] {
            assert_eq!(rel(operand), format!("{lhs} {expected})"));
        }
    }

    #[test]
    fn each_wide_operator_prints_as_a_w_def() {
        for (op, name) in [
            (HWideOp::Add, "WB_add"),
            (HWideOp::Sub, "WB_sub"),
            (HWideOp::Mul, "WB_mul"),
            (HWideOp::And, "WB_and"),
            (HWideOp::Or, "WB_or"),
            (HWideOp::Xor, "WB_xor"),
        ] {
            let def = HAssert::wide_def(
                op,
                lvar_pair(5, 4),
                HWideOperand::constant(7),
                (HTerm::LVar(1), HTerm::LVar(0)),
            );
            assert_eq!(
                printed(&def),
                format!("W_def {name} (T_lvar 5, T_lvar 4) (W_const 7) (T_lvar 1, T_lvar 0)")
            );
        }
    }

    /// The four division forms, each with its own arity: a quotient pins one
    /// witness pair, a remainder two — its quotient co-witness, or for the
    /// signed remainder the quotient's magnitude, then the remainder.
    #[test]
    fn each_wide_division_form_prints_with_its_own_arity() {
        let n = || lvar_pair(7, 6);
        let d = || HWideOperand::constant(4_294_967_296);
        let pair = |lo, hi| (HTerm::LVar(lo), HTerm::LVar(hi));
        for (form, expected) in [
            (
                HWideDiv::DivU {
                    n: n(),
                    d: d(),
                    q: pair(1, 0),
                },
                "W_div_u (T_lvar 7, T_lvar 6) (W_const 4294967296) (T_lvar 1, T_lvar 0)",
            ),
            (
                HWideDiv::RemU {
                    n: n(),
                    d: d(),
                    q: pair(3, 2),
                    r: pair(1, 0),
                },
                "W_rem_u (T_lvar 7, T_lvar 6) (W_const 4294967296) (T_lvar 3, T_lvar 2) \
                 (T_lvar 1, T_lvar 0)",
            ),
            (
                HWideDiv::DivS {
                    n: n(),
                    d: lvar_pair(5, 4),
                    q: pair(1, 0),
                },
                "W_div_s (T_lvar 7, T_lvar 6) (T_lvar 5, T_lvar 4) (T_lvar 1, T_lvar 0)",
            ),
            (
                HWideDiv::RemS {
                    n: n(),
                    d: lvar_pair(5, 4),
                    m: pair(3, 2),
                    r: pair(1, 0),
                },
                "W_rem_s (T_lvar 7, T_lvar 6) (T_lvar 5, T_lvar 4) (T_lvar 3, T_lvar 2) \
                 (T_lvar 1, T_lvar 0)",
            ),
        ] {
            assert_eq!(printed(&HAssert::wide_div(form)), expected);
        }
    }

    /// Only the two atom shapes are spelled `W_true`/`W_false`. A comparison
    /// equated with anything but the `i32` zero, a comparison under a binop,
    /// and an atom negated once more all print the bare `W_rel` term or the
    /// ordinary connective around the atom.
    #[test]
    fn a_wide_comparison_outside_an_atom_prints_as_a_bare_w_rel_term() {
        let rel = || HTerm::wide_rel(HWideRel::GeS, lvar_pair(1, 0), HWideOperand::constant(0));
        let bare = "W_rel WR_ges (T_lvar 1, T_lvar 0) (W_const 0)";
        assert_eq!(
            printed(&HAssert::TermEq(rel(), HTerm::Const(HConst::I32(1)))),
            format!("term_eq ({bare}) (T_const (Vi32 1))")
        );
        assert_eq!(
            printed(&HAssert::TermEq(HTerm::Const(HConst::I32(0)), rel())),
            format!("term_eq (T_const (Vi32 0)) ({bare})")
        );
        assert_eq!(
            printed(&HAssert::nz(HTerm::Binop(
                HNumType::I32,
                HBinop::And,
                Box::new(rel()),
                Box::new(HTerm::Const(HConst::I32(1))),
            ))),
            format!(
                "HA_not (term_eq (T_binop T_i32 (Binop_i BOI_and) ({bare}) (T_const (Vi32 1))) \
                 (T_const (Vi32 0)))"
            )
        );
        assert_eq!(
            printed(&HAssert::Not(Box::new(HAssert::nz(rel())))),
            format!("HA_not (W_true ({bare}))")
        );
    }

    /// An application inside any operand slot of a wide node is collected for
    /// resolution and prints around its resolved index.
    #[test]
    fn an_application_inside_a_wide_operand_is_collected_and_resolved() {
        let call = |arg: u32| HTerm::App(HFnRef("callee".to_string()), vec![HTerm::Local(arg)]);
        let a = HAssert::and(
            HAssert::wide_holds(
                HWideRel::LtU,
                HWideOperand::ext(false, call(0)),
                HWideOperand::pair(HTerm::LVar(0), call(1)),
            ),
            HAssert::wide_div(HWideDiv::DivU {
                n: HWideOperand::ext32(true, call(2)),
                d: HWideOperand::constant(3),
                q: (HTerm::LVar(1), call(3)),
            }),
        );
        let mut symbols = Vec::new();
        collect_symbols(&a, &mut symbols);
        assert_eq!(symbols, [("callee", 1); 4]);
        let mut resolved = FxHashMap::default();
        resolved.insert("callee".to_string(), 9);
        assert_eq!(
            print_assert(&a, &resolved),
            "HA_and (W_true (W_rel WR_ltu (W_ext SX_U (T_app 9 ((T_local 0%N) :: nil))) \
             (T_lvar 0, T_app 9 ((T_local 1%N) :: nil)))) (W_div_u (W_ext32 SX_S \
             (T_app 9 ((T_local 2%N) :: nil))) (W_const 3) (T_lvar 1, T_app 9 \
             ((T_local 3%N) :: nil)))"
        );
    }

    /// The import condition: any wide node, at any depth and in any term
    /// position, and nothing else.
    #[test]
    fn only_an_obligation_with_a_wide_node_uses_the_wide_vocabulary() {
        let narrow = HAssert::all(HAssert::imp(
            HAssert::HasType(HTerm::LVar(0), HNumType::I64),
            HAssert::nz(HTerm::Relop(
                HNumType::I64,
                HRelop::LtU,
                Box::new(HTerm::LVar(0)),
                Box::new(HTerm::Const(HConst::I64(5))),
            )),
        ));
        assert!(!uses_wide_vocabulary(&narrow));
        let rel = HTerm::wide_rel(HWideRel::Eq, lvar_pair(1, 0), HWideOperand::constant(0));
        for wide in [
            HAssert::Defined(HTerm::App(HFnRef("f".to_string()), vec![rel.clone()])),
            HAssert::ex(HAssert::and(narrow.clone(), HAssert::eqz(rel))),
            HAssert::wide_def(
                HWideOp::Add,
                lvar_pair(1, 0),
                lvar_pair(1, 0),
                (HTerm::LVar(3), HTerm::LVar(2)),
            ),
            HAssert::or(
                narrow.clone(),
                HAssert::wide_div(HWideDiv::DivS {
                    n: lvar_pair(1, 0),
                    d: HWideOperand::constant(1),
                    q: (HTerm::LVar(3), HTerm::LVar(2)),
                }),
            ),
        ] {
            assert!(uses_wide_vocabulary(&wide), "{wide:?}");
        }
    }

    /// Every edge constant prints as the unsigned value of its bits, so a bit
    /// pattern that reads as negative at `i128` — `-1`, `MIN`, `-2^64` — prints
    /// as the large positive `Z` with the same bits, never as a negative
    /// literal needing parentheses.
    #[test]
    fn every_edge_constant_prints_as_the_unsigned_value_of_its_bits() {
        for (bits, expected) in [
            (0, "0"),
            (1, "1"),
            (u128::from(u64::MAX), "18446744073709551615"),
            (1 << 64, "18446744073709551616"),
            ((1 << 127) - 1, "170141183460469231731687303715884105727"),
            (1 << 127, "170141183460469231731687303715884105728"),
            ((-1_i128).cast_unsigned(), "340282366920938463463374607431768211455"),
            (i128::MIN.cast_unsigned(), "170141183460469231731687303715884105728"),
            (
                (-(1_i128 << 64)).cast_unsigned(),
                "340282366920938463444927863358058659840",
            ),
        ] {
            assert_eq!(
                printed(&HAssert::wide_def(
                    HWideOp::Sub,
                    HWideOperand::constant(bits),
                    HWideOperand::constant(bits),
                    (HTerm::LVar(1), HTerm::LVar(0)),
                )),
                format!(
                    "W_def WB_sub (W_const {expected}) (W_const {expected}) (T_lvar 1, T_lvar 0)"
                ),
                "{bits:#x}"
            );
        }
    }

    /// The shapes an obligation over a 128-bit value actually takes, printed
    /// whole: a universal pair opened by two `Hall` over one hypothesis typing
    /// both halves, and an existential witness pair whose halves are each
    /// typed inside their own `HA_ex` before the definition — every pair low
    /// half first, every atom spelled by name under the binders.
    #[test]
    fn wide_nodes_print_nested_under_both_binders() {
        let typed = |n: u32| HAssert::HasType(HTerm::LVar(n), HNumType::I64);
        let universal = HAssert::all(HAssert::all(HAssert::imp(
            HAssert::and(typed(1), typed(0)),
            HAssert::wide_fails(
                HWideRel::LtU,
                lvar_pair(1, 0),
                HWideOperand::ext32(false, HTerm::Local(0)),
            ),
        )));
        assert_eq!(
            printed(&universal),
            "Hall (Hall (Himpl (HA_and (HA_has_type (T_lvar 1) T_i64) (HA_has_type (T_lvar 0) \
             T_i64)) (W_false (W_rel WR_ltu (T_lvar 1, T_lvar 0) (W_ext32 SX_U (T_local \
             0%N))))))"
        );
        let existential = HAssert::ex(HAssert::and(
            typed(0),
            HAssert::ex(HAssert::and(
                typed(0),
                HAssert::and(
                    HAssert::wide_def(
                        HWideOp::Add,
                        HWideOperand::pair(HTerm::Local(0), HTerm::Local(1)),
                        HWideOperand::constant(1),
                        (HTerm::LVar(1), HTerm::LVar(0)),
                    ),
                    HAssert::wide_holds(HWideRel::GeS, lvar_pair(1, 0), HWideOperand::constant(0)),
                ),
            )),
        ));
        assert_eq!(
            printed(&existential),
            "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) \
             T_i64) (HA_and (W_def WB_add (T_local 0%N, T_local 1%N) (W_const 1) (T_lvar 1, \
             T_lvar 0)) (W_true (W_rel WR_ges (T_lvar 1, T_lvar 0) (W_const 0)))))))"
        );
    }
}
