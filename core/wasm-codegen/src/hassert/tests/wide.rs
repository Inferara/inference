//! 128-bit `forall` obligations (#559), judged from outside the pass.
//!
//! Four independent instruments, none of which asks the translation what to
//! expect:
//!
//! - a typing audit over the produced tree: every pair a wide node reads, and
//!   every witness pair a definition pins, is typed `i64` on both halves where
//!   it is bound — the property whose absence makes false claims provable;
//! - an evaluator of the IR under a concrete valuation, differential against
//!   Rust's native `u128`/`i128`: every existential witness is computed from
//!   its own definition, so a wrong de Bruijn index surfaces as a definition
//!   that fails or a truth value that disagrees with Rust;
//! - exact trees for the group rule, the application arguments and the
//!   existential equality;
//! - the refusals, by exact text.

use super::*;
use inference_hassert::{HWideDiv, HWideOp, HWidePair};

// ----- the typing audit ---------------------------------------------------

/// A variable an `i64` typing can be stated about: a universal slot, or the
/// binder at an absolute level counted from the outermost.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Typed {
    Slot(u32),
    Level(usize),
}

/// What the audit found: how many pair reads and witness pairs it checked,
/// and every one that was not typed `i64` on both halves where it is bound.
#[derive(Default, Debug)]
struct WideTypingAudit {
    pair_reads: usize,
    witness_pairs: usize,
    violations: Vec<String>,
}

/// The walk behind [`audit_wide_typing`]. A typing is in force for a read
/// when it is a conjunct of the antecedent of an enclosing implication — the
/// universal guard of a slot, the hypothesis of a `Hall` group — or a
/// conjunct of the body of the variable's own `HA_ex`, which is where an
/// existential half is typed. Anything else — a typing under a disjunction,
/// one stated about another binder, none at all — does not count.
struct TypingWalk {
    depth: usize,
    facts: Vec<Typed>,
    audit: WideTypingAudit,
}

impl TypingWalk {
    fn variable(&self, t: &HTerm) -> Option<Typed> {
        match t {
            HTerm::Local(n) => Some(Typed::Slot(*n)),
            HTerm::LVar(index) => self
                .depth
                .checked_sub(*index as usize + 1)
                .map(Typed::Level),
            HTerm::Const(_)
            | HTerm::App(..)
            | HTerm::Binop(..)
            | HTerm::Relop(..)
            | HTerm::Cvt(..)
            | HTerm::WideRel(..) => None,
        }
    }

    /// The `i64` typings among the conjuncts of `a`.
    fn i64_typings(&self, a: &HAssert, out: &mut Vec<Typed>) {
        match a {
            HAssert::And(l, r) => {
                self.i64_typings(l, out);
                self.i64_typings(r, out);
            }
            HAssert::HasType(t, ty) => {
                if *ty == HNumType::I64
                    && let Some(variable) = self.variable(t)
                {
                    out.push(variable);
                }
            }
            HAssert::True
            | HAssert::False
            | HAssert::Not(_)
            | HAssert::Imp(..)
            | HAssert::Or(..)
            | HAssert::Ex(_)
            | HAssert::All(_)
            | HAssert::TermEq(..)
            | HAssert::Defined(_)
            | HAssert::AppOk(..)
            | HAssert::WideDef(_)
            | HAssert::WideDiv(_) => {}
        }
    }

    fn assertion(&mut self, a: &HAssert) {
        match a {
            HAssert::True | HAssert::False => {}
            HAssert::Not(x) => self.assertion(x),
            HAssert::And(l, r) | HAssert::Or(l, r) => {
                self.assertion(l);
                self.assertion(r);
            }
            HAssert::Imp(l, r) => {
                let mut facts = Vec::new();
                self.i64_typings(l, &mut facts);
                let pushed = facts.len();
                self.facts.extend(facts);
                self.assertion(l);
                self.assertion(r);
                self.facts.truncate(self.facts.len() - pushed);
            }
            HAssert::Ex(body) => {
                self.depth += 1;
                let own = Typed::Level(self.depth - 1);
                let mut facts = Vec::new();
                self.i64_typings(body, &mut facts);
                let typed = facts.contains(&own);
                if typed {
                    self.facts.push(own);
                }
                self.assertion(body);
                if typed {
                    self.facts.pop();
                }
                self.depth -= 1;
            }
            HAssert::All(body) => {
                self.depth += 1;
                self.assertion(body);
                self.depth -= 1;
            }
            HAssert::TermEq(l, r) => {
                self.term(l);
                self.term(r);
            }
            HAssert::HasType(t, _) | HAssert::Defined(t) => self.term(t),
            HAssert::AppOk(_, args) => args.iter().for_each(|t| self.term(t)),
            HAssert::WideDef(def) => {
                self.operand(&def.a);
                self.operand(&def.b);
                self.witness(&def.out, "the out pair of a `W_def`");
            }
            HAssert::WideDiv(form) => {
                let (n, d) = form.operands();
                self.operand(n);
                self.operand(d);
                match form.as_ref() {
                    HWideDiv::DivU { q, .. } | HWideDiv::DivS { q, .. } => {
                        self.witness(q, "a quotient pair");
                    }
                    HWideDiv::RemU { q, r, .. } => {
                        self.witness(q, "a quotient co-witness pair");
                        self.witness(r, "a remainder pair");
                    }
                    HWideDiv::RemS { m, r, .. } => {
                        self.witness(m, "a magnitude co-witness pair");
                        self.witness(r, "a remainder pair");
                    }
                }
            }
        }
    }

    fn term(&mut self, t: &HTerm) {
        match t {
            HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
            HTerm::App(_, args) => args.iter().for_each(|arg| self.term(arg)),
            HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
                self.term(l);
                self.term(r);
            }
            HTerm::Cvt(_, operand) => self.term(operand),
            HTerm::WideRel(_, a, b) => {
                self.operand(a);
                self.operand(b);
            }
        }
    }

    fn operand(&mut self, operand: &HWideOperand) {
        match operand {
            HWideOperand::Pair(lo, hi) => {
                self.audit.pair_reads += 1;
                self.half(lo, "the low half of a read pair");
                self.half(hi, "the high half of a read pair");
                self.term(lo);
                self.term(hi);
            }
            HWideOperand::Const(_) => {}
            HWideOperand::Ext { of, .. } | HWideOperand::Ext32 { of, .. } => self.term(of),
        }
    }

    fn witness(&mut self, (lo, hi): &HWidePair, role: &str) {
        self.audit.witness_pairs += 1;
        for (half, which) in [(lo, "low"), (hi, "high")] {
            if !matches!(half, HTerm::LVar(_)) {
                self.audit
                    .violations
                    .push(format!("the {which} half of {role} is not a binder: {half:?}"));
            }
            self.half(half, &format!("the {which} half of {role}"));
        }
    }

    fn half(&mut self, t: &HTerm, role: &str) {
        match self.variable(t) {
            Some(variable) if self.facts.contains(&variable) => {}
            Some(variable) => self
                .audit
                .violations
                .push(format!("{role} {t:?} ({variable:?}) is read with no `i64` typing in force")),
            None => self
                .audit
                .violations
                .push(format!("{role} is not a typed variable: {t:?}")),
        }
    }
}

/// Audits `a` for the wide typing invariant.
fn audit_wide_typing(a: &HAssert) -> WideTypingAudit {
    let mut walk = TypingWalk {
        depth: 0,
        facts: Vec::new(),
        audit: WideTypingAudit::default(),
    };
    walk.assertion(a);
    walk.audit
}

/// The deepest binder nesting in `a`.
fn binder_depth(a: &HAssert) -> usize {
    match a {
        HAssert::True
        | HAssert::False
        | HAssert::TermEq(..)
        | HAssert::HasType(..)
        | HAssert::Defined(_)
        | HAssert::AppOk(..)
        | HAssert::WideDef(_)
        | HAssert::WideDiv(_) => 0,
        HAssert::Not(x) => binder_depth(x),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            binder_depth(l).max(binder_depth(r))
        }
        HAssert::Ex(x) | HAssert::All(x) => 1 + binder_depth(x),
    }
}

/// How many wide assertion nodes — definitions and division forms — `a`
/// holds, and how many `HasType(LVar _)` typings.
fn wide_census(a: &HAssert) -> (usize, usize) {
    match a {
        HAssert::True
        | HAssert::False
        | HAssert::TermEq(..)
        | HAssert::Defined(_)
        | HAssert::AppOk(..) => (0, 0),
        HAssert::HasType(t, _) => (0, usize::from(matches!(t, HTerm::LVar(_)))),
        HAssert::WideDef(_) | HAssert::WideDiv(_) => (1, 0),
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => wide_census(x),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            let (a, b) = (wide_census(l), wide_census(r));
            (a.0 + b.0, a.1 + b.1)
        }
    }
}

/// The sources the typing audit runs over: every position a 128-bit value can
/// take in a `forall` body, every operator, nested blocks of both kinds, a
/// division guarded by an `assume` and bound after it, and both fixtures.
/// `{T}` is the 128-bit type.
const AUDITED_BODIES: &[&str] = &[
    "fn f(a: {T}, b: {T}) forall { assert((a + b) - (a * b) == ((a & b) | (a ^ b))); }",
    "fn f(a: {T}, b: {T}) forall { assert(a / b <= a || a % b == b); }",
    "fn f() forall { let x: {T} = @; let y: {T} = @; assert(x / (y | 1) <= x || x % 3 == 1); }",
    "fn f(a: {T}) forall { let x: {T} = a * a + 1; let y: {T} = x - a; assert(y >= x || y < x); }",
    "fn g(a: {T}, k: i32) -> i32 { return k; }\nspec S { fn f(x: {T}) forall { assert(g(@, 1) == 1); assert(g(x + 1, 2) == g(x / 3, 2)); } }",
    "struct P { a: {T}; b: {T}; c: i32; }\nspec S { fn f(p: P) forall { assert(p.a * p.b == p.b * p.a); let q: P = @; assert(q.a % p.b <= q.a); } }",
    "fn f(v: [{T}; 3], i: i32) forall { assert(v[0] - v[2] == v[1]); assume { assert(i >= 0 && i < 3); } assert(v[i] * 2 == v[i] + v[i]); }",
    "fn f() forall { let w: [{T}; 2] = @; let m: [[{T}; 2]; 2] = @; assert((w[0] ^ w[1]) == (m[1][0] ^ m[0][1])); }",
    "fn f(a: {T}) forall { exists { let e: {T} = @; assert(e == a + 1); forall { let r: {T} = @; assert(r * e == e * r); } } }",
    "fn f(a: {T}) forall { forall { let r: {T} = @; assert(r / 7 <= r || r < 0); } }",
    "fn f(a: {T}, b: {T}, k: {T}) forall { assume { assert(b != 0); } let q: {T} = a / b; let r: {T} = a % b; assume { assert(q == k); assert(r == 1); } assert(a > b); }",
    "fn f(a: {T}, b: {T}) forall { if a / b > 0 { assert(a >= b); } else { assert(a % b == a); } }",
    "fn f(a: {T}, b: {T}) forall { assert(a == 0 || b / a == 1); assert(a != 0 && b % a < a); }",
    "fn f(a: {T}, x: u64, y: i32, z: u8) forall { assert(((a as u64) as {T}) == (a & 18446744073709551615)); assert((x as {T}) + (y as {T}) - (z as {T}) != a); }",
    "fn f(a: {T}) forall { assert((((a * 3) as i64) as {T}) * 2 == a); assert(((a / 5) as u32) < 9); }",
    "fn f(a: {T}, b: {T}) forall { exists { let q: {T} = @; let r: {T} = @; assert(q * b + r == a && r < b); } }",
    "fn f(a: {T}) forall { exists { let e: {T} = @; exists { let d: {T} = @; assert(e / (d | 1) == a % (e | 1)); } } }",
    "fn f(a: {T}, b: {T}) forall { assert(-(~a) == (a ^ b) - (b ^ a) + a + 1); }",
];

/// Every 128-bit pair read and every witness pair in every audited
/// obligation is typed `i64` on both halves where it is bound.
#[test]
fn every_wide_pair_is_typed_on_both_halves_where_it_is_bound() {
    let mut obligations = Vec::new();
    for ty in ["u128", "i128"] {
        for body in AUDITED_BODIES {
            let body = body.replace("{T}", ty);
            let source = if body.contains("spec S") {
                body
            } else {
                format!("spec S {{ {body} }}")
            };
            if ty == "u128" && source.contains("-(~a)") {
                continue;
            }
            obligations.push((source.clone(), sole_obligation(&ok(&source), "S")));
        }
    }
    for fixture in [WIDE_FIXTURE, FAST_PATH_FIXTURE] {
        for entries in ok(fixture).values() {
            for entry in entries {
                obligations.push((entry.fn_symbol.0.clone(), entry.hassert.clone()));
            }
        }
    }
    let (mut reads, mut witnesses) = (0, 0);
    let mut violations = Vec::new();
    for (name, obligation) in &obligations {
        let audit = audit_wide_typing(obligation);
        reads += audit.pair_reads;
        witnesses += audit.witness_pairs;
        violations.extend(audit.violations.into_iter().map(|v| format!("{name}: {v}")));
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
    assert!(obligations.len() >= 40, "{} obligations audited", obligations.len());
    assert!(reads >= 300, "only {reads} pair reads were audited");
    assert!(witnesses >= 150, "only {witnesses} witness pairs were audited");
}

/// The audit has teeth: an obligation built by hand exactly as the pass
/// builds `a + b == b`, and the same obligation with one typing removed —
/// from either half of the witness, or from either half of a slot pair, or
/// moved out of the antecedent into a disjunct — each fails it, naming the
/// half.
#[test]
fn the_typing_audit_rejects_every_untyped_half() {
    let t64 = |t: HTerm| hastype(t, HNumType::I64);
    let slots = |typings: [bool; 4]| {
        conjoin_all(
            (0..4)
                .filter(|n| typings[*n as usize])
                .map(|n| t64(local(n)))
                .collect(),
        )
    };
    let body = |lo_typed: bool, hi_typed: bool| {
        let def = HAssert::wide_def(
            HWideOp::Add,
            HWideOperand::pair(local(0), local(1)),
            HWideOperand::pair(local(2), local(3)),
            (lvar(1), lvar(0)),
        );
        let atom = HAssert::wide_holds(
            HWideRel::Eq,
            HWideOperand::pair(lvar(1), lvar(0)),
            HWideOperand::pair(local(2), local(3)),
        );
        let inner = and(
            if hi_typed { t64(lvar(0)) } else { HAssert::True },
            and(def, atom),
        );
        ex(and(
            if lo_typed { t64(lvar(0)) } else { HAssert::True },
            ex(inner),
        ))
    };
    let sound = imp(slots([true; 4]), body(true, true));
    let audit = audit_wide_typing(&sound);
    assert!(audit.violations.is_empty(), "{:?}", audit.violations);
    assert_eq!((audit.pair_reads, audit.witness_pairs), (4, 1));

    let mut unsound = vec![
        ("witness lo", imp(slots([true; 4]), body(false, true))),
        ("witness hi", imp(slots([true; 4]), body(true, false))),
        ("slot 0", imp(slots([false, true, true, true]), body(true, true))),
        ("slot 3", imp(slots([true, true, true, false]), body(true, true))),
        (
            "slot typing under a disjunction",
            imp(
                or(slots([true; 4]), HAssert::False),
                body(true, true),
            ),
        ),
        ("no antecedent", body(true, true)),
    ];
    unsound.push((
        "hi typing stated about the other binder",
        imp(slots([true; 4]), {
            let def = HAssert::wide_def(
                HWideOp::Add,
                HWideOperand::pair(local(0), local(1)),
                HWideOperand::constant(1),
                (lvar(1), lvar(0)),
            );
            ex(and(
                hastype(lvar(0), HNumType::I64),
                ex(and(hastype(lvar(1), HNumType::I64), def)),
            ))
        }),
    ));
    unsound.push((
        "lo typed at i32",
        imp(slots([true; 4]), {
            let def = HAssert::wide_div(HWideDiv::DivU {
                n: HWideOperand::pair(local(0), local(1)),
                d: HWideOperand::constant(1),
                q: (lvar(1), lvar(0)),
            });
            ex(and(
                hastype(lvar(0), HNumType::I32),
                ex(and(hastype(lvar(0), HNumType::I64), def)),
            ))
        }),
    ));
    for (what, obligation) in unsound {
        let audit = audit_wide_typing(&obligation);
        assert!(
            !audit.violations.is_empty(),
            "the audit must reject an obligation with {what} untyped: {obligation:?}"
        );
    }
}

/// [`conjoin`]'s right fold over test-side assertions.
fn conjoin_all(assertions: Vec<HAssert>) -> HAssert {
    assertions
        .into_iter()
        .rev()
        .reduce(|acc, a| and(a, acc))
        .unwrap_or(HAssert::True)
}

// ----- the evaluator ------------------------------------------------------

/// Why an evaluation has no truth value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    /// A division form, or a one-word division, at a divisor where its source
    /// operator traps: the verifier's forms hold in neither polarity there.
    Undefined,
    /// The binder at this absolute level was read before anything defined it.
    Unassigned(usize),
}

/// The values a binder nothing defines is tried at, when a body reads it:
/// both classes, so a typing guard decides which ones count.
const FREE_BINDER_CANDIDATES: [Word; 8] = [
    Word::I64(0),
    Word::I64(1),
    Word::I64(-1),
    Word::I64(i64::MIN),
    Word::I64(i64::MAX),
    Word::I64(7),
    Word::I32(0),
    Word::I32(1),
];

/// A concrete valuation of an obligation: the universal slots, and the
/// binders in scope from the outermost, each unknown until a definition — a
/// `W_def`, a division form, or a `term_eq` with the binder on one side —
/// computes it. A binder read before anything defined it is tried at every
/// one of [`FREE_BINDER_CANDIDATES`] instead.
///
/// The verifier's reading of every 128-bit node is restated here from its
/// meaning, not from the pass: a definition pins its out pair to the wrapping
/// result, the quotient forms to the truncating quotient and are undefined
/// where the source division traps, the unsigned remainder pins its quotient
/// and remainder, and the signed one the quotient's unsigned magnitude and
/// the remainder with the dividend's sign, defined at `MIN % -1`.
struct Valuation<'a> {
    slots: &'a [Word],
    levels: Vec<Option<Word>>,
    required: Vec<Option<HNumType>>,
}

fn class_of_word(word: Word) -> HNumType {
    match word {
        Word::I32(_) => HNumType::I32,
        Word::I64(_) => HNumType::I64,
    }
}

/// The two `i64` words of a 128-bit value, low word first.
#[allow(clippy::cast_possible_truncation)]
fn wide_words(value: u128) -> [Word; 2] {
    [
        Word::I64((value as u64).cast_signed()),
        Word::I64(((value >> 64) as u64).cast_signed()),
    ]
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn binop_word(ty: HNumType, op: HBinop, l: Word, r: Word) -> Result<Word, Stop> {
    match (ty, l, r) {
        (HNumType::I32, Word::I32(a), Word::I32(b)) => Ok(Word::I32(match op {
            HBinop::Add => a.wrapping_add(b),
            HBinop::Sub => a.wrapping_sub(b),
            HBinop::Mul => a.wrapping_mul(b),
            HBinop::DivS => a.checked_div(b).ok_or(Stop::Undefined)?,
            HBinop::DivU => {
                a.cast_unsigned().checked_div(b.cast_unsigned()).ok_or(Stop::Undefined)?.cast_signed()
            }
            HBinop::RemS => {
                if b == 0 {
                    return Err(Stop::Undefined);
                }
                a.wrapping_rem(b)
            }
            HBinop::RemU => {
                a.cast_unsigned().checked_rem(b.cast_unsigned()).ok_or(Stop::Undefined)?.cast_signed()
            }
            HBinop::And => a & b,
            HBinop::Or => a | b,
            HBinop::Xor => a ^ b,
            HBinop::Shl => a.wrapping_shl(b as u32),
            HBinop::ShrS => a.wrapping_shr(b as u32),
            HBinop::ShrU => a.cast_unsigned().wrapping_shr(b.cast_unsigned()).cast_signed(),
        })),
        (HNumType::I64, Word::I64(a), Word::I64(b)) => Ok(Word::I64(match op {
            HBinop::Add => a.wrapping_add(b),
            HBinop::Sub => a.wrapping_sub(b),
            HBinop::Mul => a.wrapping_mul(b),
            HBinop::DivS => a.checked_div(b).ok_or(Stop::Undefined)?,
            HBinop::DivU => {
                a.cast_unsigned().checked_div(b.cast_unsigned()).ok_or(Stop::Undefined)?.cast_signed()
            }
            HBinop::RemS => {
                if b == 0 {
                    return Err(Stop::Undefined);
                }
                a.wrapping_rem(b)
            }
            HBinop::RemU => {
                a.cast_unsigned().checked_rem(b.cast_unsigned()).ok_or(Stop::Undefined)?.cast_signed()
            }
            HBinop::And => a & b,
            HBinop::Or => a | b,
            HBinop::Xor => a ^ b,
            HBinop::Shl => a.wrapping_shl(b as u32),
            HBinop::ShrS => a.wrapping_shr(b as u32),
            HBinop::ShrU => a.cast_unsigned().wrapping_shr(b as u32).cast_signed(),
        })),
        (ty, a, b) => panic!("ill-typed binop {op:?} at {ty:?}: {a:?}, {b:?}"),
    }
}

#[allow(clippy::cast_sign_loss)]
fn relop_word(ty: HNumType, op: HRelop, l: Word, r: Word) -> Word {
    let (signed, unsigned) = match (ty, l, r) {
        (HNumType::I32, Word::I32(a), Word::I32(b)) => (a.cmp(&b), (a as u32).cmp(&(b as u32))),
        (HNumType::I64, Word::I64(a), Word::I64(b)) => (a.cmp(&b), (a as u64).cmp(&(b as u64))),
        (ty, a, b) => panic!("ill-typed relop {op:?} at {ty:?}: {a:?}, {b:?}"),
    };
    Word::I32(i32::from(match op {
        HRelop::Eq => signed.is_eq(),
        HRelop::Ne => signed.is_ne(),
        HRelop::LtS => signed.is_lt(),
        HRelop::LtU => unsigned.is_lt(),
        HRelop::GtS => signed.is_gt(),
        HRelop::GtU => unsigned.is_gt(),
        HRelop::LeS => signed.is_le(),
        HRelop::LeU => unsigned.is_le(),
        HRelop::GeS => signed.is_ge(),
        HRelop::GeU => unsigned.is_ge(),
    }))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn cvt_word(op: HCvt, word: Word) -> Word {
    match (op, word) {
        (HCvt::WrapI64, Word::I64(v)) => Word::I32(v as i32),
        (HCvt::ExtendS, Word::I32(v)) => Word::I64(i64::from(v)),
        (HCvt::ExtendU, Word::I32(v)) => Word::I64(i64::from(v as u32)),
        (op, word) => panic!("ill-typed conversion {op:?} of {word:?}"),
    }
}

fn wide_rel_holds(op: HWideRel, a: u128, b: u128) -> bool {
    let (signed, unsigned) = (a.cast_signed().cmp(&b.cast_signed()), a.cmp(&b));
    match op {
        HWideRel::Eq => unsigned.is_eq(),
        HWideRel::Ne => unsigned.is_ne(),
        HWideRel::LtU => unsigned.is_lt(),
        HWideRel::LeU => unsigned.is_le(),
        HWideRel::GtU => unsigned.is_gt(),
        HWideRel::GeU => unsigned.is_ge(),
        HWideRel::LtS => signed.is_lt(),
        HWideRel::LeS => signed.is_le(),
        HWideRel::GtS => signed.is_gt(),
        HWideRel::GeS => signed.is_ge(),
    }
}

impl<'a> Valuation<'a> {
    fn new(slots: &'a [Word]) -> Self {
        Valuation {
            slots,
            levels: Vec::new(),
            required: Vec::new(),
        }
    }

    fn level(&self, index: u32) -> usize {
        self.levels
            .len()
            .checked_sub(index as usize + 1)
            .unwrap_or_else(|| {
                panic!("`T_lvar {index}` is not bound at depth {}", self.levels.len())
            })
    }

    /// The level `t` names when it is a binder nothing has defined yet.
    fn undefined_binder(&self, t: &HTerm) -> Option<usize> {
        match t {
            HTerm::LVar(index) => {
                let level = self.level(*index);
                self.levels[level].is_none().then_some(level)
            }
            HTerm::Const(_)
            | HTerm::Local(_)
            | HTerm::App(..)
            | HTerm::Binop(..)
            | HTerm::Relop(..)
            | HTerm::Cvt(..)
            | HTerm::WideRel(..) => None,
        }
    }

    fn define(&mut self, level: usize, word: Word) {
        if let Some(required) = self.required[level] {
            assert_eq!(
                required,
                class_of_word(word),
                "the binder at level {level} is typed {required:?} and defined as {word:?}"
            );
        }
        self.levels[level] = Some(word);
    }

    fn term(&mut self, t: &HTerm) -> Result<Word, Stop> {
        match t {
            HTerm::Const(HConst::I32(v)) => Ok(Word::I32(*v)),
            HTerm::Const(HConst::I64(v)) => Ok(Word::I64(*v)),
            HTerm::Local(n) => Ok(*self
                .slots
                .get(*n as usize)
                .unwrap_or_else(|| panic!("no value for slot {n}"))),
            HTerm::LVar(index) => {
                let level = self.level(*index);
                self.levels[level].ok_or(Stop::Unassigned(level))
            }
            HTerm::App(f, _) => panic!("the evaluator does not apply `{}`", f.0),
            HTerm::Binop(ty, op, l, r) => {
                let (l, r) = (self.term(l)?, self.term(r)?);
                binop_word(*ty, *op, l, r)
            }
            HTerm::Relop(ty, op, l, r) => {
                let (l, r) = (self.term(l)?, self.term(r)?);
                Ok(relop_word(*ty, *op, l, r))
            }
            HTerm::Cvt(op, operand) => Ok(cvt_word(*op, self.term(operand)?)),
            HTerm::WideRel(op, a, b) => {
                let (a, b) = (self.wide(a)?, self.wide(b)?);
                Ok(Word::I32(i32::from(wide_rel_holds(*op, a, b))))
            }
        }
    }

    fn wide(&mut self, operand: &HWideOperand) -> Result<u128, Stop> {
        match operand {
            HWideOperand::Pair(lo, hi) => match (self.term(lo)?, self.term(hi)?) {
                (Word::I64(lo), Word::I64(hi)) => {
                    Ok((u128::from(hi.cast_unsigned()) << 64) | u128::from(lo.cast_unsigned()))
                }
                (lo, hi) => panic!("ill-typed 128-bit pair ({lo:?}, {hi:?})"),
            },
            HWideOperand::Const(bits) => Ok(bits.get()),
            HWideOperand::Ext { signed, of } => match self.term(of)? {
                Word::I64(v) if *signed => Ok(i128::from(v).cast_unsigned()),
                Word::I64(v) => Ok(u128::from(v.cast_unsigned())),
                word @ Word::I32(_) => panic!("`W_ext` of a non-i64 word {word:?}"),
            },
            HWideOperand::Ext32 { signed, of } => match self.term(of)? {
                Word::I32(v) if *signed => Ok(i128::from(v).cast_unsigned()),
                Word::I32(v) => Ok(u128::from(v.cast_unsigned())),
                word @ Word::I64(_) => panic!("`W_ext32` of a non-i32 word {word:?}"),
            },
        }
    }

    /// Pins `pair` to `value`: defines each half nothing has defined yet, and
    /// checks each one something has.
    fn pin(&mut self, (lo, hi): &HWidePair, value: u128) -> Result<bool, Stop> {
        let mut holds = true;
        for (half, word) in [lo, hi].into_iter().zip(wide_words(value)) {
            if let Some(level) = self.undefined_binder(half) {
                self.define(level, word);
            } else if self.term(half)? != word {
                holds = false;
            }
        }
        Ok(holds)
    }

    fn division(&mut self, form: &HWideDiv) -> Result<bool, Stop> {
        let (n, d) = form.operands();
        let (n, d) = (self.wide(n)?, self.wide(d)?);
        if d == 0 {
            return Err(Stop::Undefined);
        }
        let (sn, sd) = (n.cast_signed(), d.cast_signed());
        match form {
            HWideDiv::DivU { q, .. } => self.pin(q, n / d),
            HWideDiv::RemU { q, r, .. } => Ok(self.pin(q, n / d)? & self.pin(r, n % d)?),
            HWideDiv::DivS { q, .. } => {
                let quotient = sn.checked_div(sd).ok_or(Stop::Undefined)?;
                self.pin(q, quotient.cast_unsigned())
            }
            HWideDiv::RemS { m, r, .. } => {
                let magnitude = sn.unsigned_abs() / sd.unsigned_abs();
                let remainder = sn.wrapping_rem(sd).cast_unsigned();
                Ok(self.pin(m, magnitude)? & self.pin(r, remainder)?)
            }
        }
    }

    fn holds(&mut self, a: &HAssert) -> Result<bool, Stop> {
        match a {
            HAssert::True => Ok(true),
            HAssert::False => Ok(false),
            HAssert::Not(x) => Ok(!self.holds(x)?),
            HAssert::And(l, r) => Ok(self.holds(l)? && self.holds(r)?),
            HAssert::Or(l, r) => Ok(self.holds(l)? || self.holds(r)?),
            HAssert::Imp(l, r) => Ok(!self.holds(l)? || self.holds(r)?),
            HAssert::Ex(body) => self.quantified(body, true),
            HAssert::All(body) => self.quantified(body, false),
            HAssert::TermEq(l, r) => {
                if let Some(level) = self.undefined_binder(l) {
                    let word = self.term(r)?;
                    self.define(level, word);
                    return Ok(true);
                }
                if let Some(level) = self.undefined_binder(r) {
                    let word = self.term(l)?;
                    self.define(level, word);
                    return Ok(true);
                }
                Ok(self.term(l)? == self.term(r)?)
            }
            HAssert::HasType(t, ty) => {
                if let Some(level) = self.undefined_binder(t) {
                    self.required[level] = Some(*ty);
                    return Ok(true);
                }
                Ok(class_of_word(self.term(t)?) == *ty)
            }
            HAssert::Defined(t) => self.term(t).map(|_| true),
            HAssert::AppOk(f, _) => panic!("the evaluator does not apply `{}`", f.0),
            HAssert::WideDef(def) => {
                let (a, b) = (self.wide(&def.a)?, self.wide(&def.b)?);
                let value = match def.op {
                    HWideOp::Add => a.wrapping_add(b),
                    HWideOp::Sub => a.wrapping_sub(b),
                    HWideOp::Mul => a.wrapping_mul(b),
                    HWideOp::And => a & b,
                    HWideOp::Or => a | b,
                    HWideOp::Xor => a ^ b,
                };
                self.pin(&def.out, value)
            }
            HAssert::WideDiv(form) => self.division(form),
        }
    }

    fn quantified(&mut self, body: &HAssert, existential: bool) -> Result<bool, Stop> {
        let level = self.levels.len();
        self.levels.push(None);
        self.required.push(None);
        let result = match self.holds(body) {
            Err(Stop::Unassigned(read)) if read == level => {
                let mut outcome = Ok(!existential);
                for candidate in FREE_BINDER_CANDIDATES {
                    self.levels[level] = Some(candidate);
                    self.required[level] = None;
                    match self.holds(body) {
                        Ok(value) if value == existential => {
                            outcome = Ok(existential);
                            break;
                        }
                        Ok(_) => {}
                        Err(stop) => outcome = Err(stop),
                    }
                }
                outcome
            }
            other => other,
        };
        self.levels.pop();
        self.required.pop();
        result
    }
}

/// The truth of `obligation` with its universal slots at `slots`.
fn evaluate(obligation: &HAssert, slots: &[Word]) -> Result<bool, Stop> {
    Valuation::new(slots).holds(obligation)
}

/// The slots of the 128-bit values `values`, in order, each as two words.
fn wide_slots(values: &[u128]) -> Vec<Word> {
    values.iter().flat_map(|v| wide_words(*v)).collect()
}

/// The evaluator itself, against hand-built trees: a definition computes its
/// witness, a pinned pair whose level is off by one reads a binder nothing
/// defined or contradicts its own definition, a division at a zero divisor
/// is undefined, and a signed remainder's co-witness is the magnitude.
#[test]
fn the_evaluator_computes_witnesses_from_their_definitions() {
    let t64 = |n| hastype(lvar(n), HNumType::I64);
    let sum = |out: HWidePair, read: HWideOperand| {
        imp(
            conjoin_all((0..4).map(|n| hastype(local(n), HNumType::I64)).collect()),
            ex(and(
                t64(0),
                ex(and(
                    t64(0),
                    and(
                        HAssert::wide_def(
                            HWideOp::Add,
                            HWideOperand::pair(local(0), local(1)),
                            HWideOperand::pair(local(2), local(3)),
                            out,
                        ),
                        HAssert::wide_holds(HWideRel::Eq, read, HWideOperand::constant(u128::MAX)),
                    ),
                )),
            )),
        )
    };
    let right = sum((lvar(1), lvar(0)), HWideOperand::pair(lvar(1), lvar(0)));
    let inputs = wide_slots(&[u128::MAX - 5, 5]);
    assert_eq!(evaluate(&right, &inputs), Ok(true));
    assert_eq!(evaluate(&right, &wide_slots(&[1, 5])), Ok(false));
    let read_swapped = sum((lvar(1), lvar(0)), HWideOperand::pair(lvar(0), lvar(1)));
    assert_eq!(evaluate(&read_swapped, &wide_slots(&[(1 << 64) - 2, 1])), Ok(false));
    let pinned_twice = sum((lvar(1), lvar(1)), HWideOperand::pair(lvar(1), lvar(0)));
    assert_eq!(evaluate(&pinned_twice, &wide_slots(&[(1 << 64) + 6, 5])), Ok(false));

    let rem_s = |n: u128, d: u128, m: u128, r: u128| {
        evaluate(
            &HAssert::wide_div(HWideDiv::RemS {
                n: HWideOperand::constant(n),
                d: HWideOperand::constant(d),
                m: (local(0), local(1)),
                r: (local(2), local(3)),
            }),
            &wide_slots(&[m, r]),
        )
    };
    let min = 1u128 << 127;
    assert_eq!(rem_s(min, u128::MAX, min, 0), Ok(true));
    assert_eq!(rem_s((-7i128).cast_unsigned(), 2, 3, (-1i128).cast_unsigned()), Ok(true));
    let (minus_7, minus_3, minus_1) =
        ((-7i128).cast_unsigned(), (-3i128).cast_unsigned(), (-1i128).cast_unsigned());
    assert_eq!(rem_s(minus_7, 2, minus_3, minus_1), Ok(false));
    assert_eq!(rem_s(7, 0, 0, 0), Err(Stop::Undefined));
    let div_s = HAssert::wide_div(HWideDiv::DivS {
        n: HWideOperand::constant(min),
        d: HWideOperand::constant(u128::MAX),
        q: (local(0), local(1)),
    });
    assert_eq!(evaluate(&div_s, &wide_slots(&[0])), Err(Stop::Undefined));
}

// ----- the differential oracle --------------------------------------------

/// The 128-bit edge values: the small ones, either side of 2^32, 2^63, 2^64
/// and 2^127, the top of the range, the negative ones at `i128`, and one
/// value with every word distinct.
const WIDE_EDGES: [u128; 19] = [
    0,
    1,
    2,
    (1 << 32) - 1,
    1 << 32,
    (1 << 32) + 1,
    (1 << 63) - 1,
    1 << 63,
    (1 << 63) + 1,
    (1 << 64) - 1,
    1 << 64,
    (1 << 64) + 1,
    (1 << 127) - 1,
    1 << 127,
    (1 << 127) + 1,
    u128::MAX,
    u128::MAX - 1,
    u128::MAX << 64,
    0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
];

/// A deterministic xorshift stream, so a failure reproduces.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A 128-bit value from one of four shapes: any bits, one word, small,
    /// small and negative.
    fn wide(&mut self) -> u128 {
        let bits = (u128::from(self.next()) << 64) | u128::from(self.next());
        match self.next() % 4 {
            0 => bits,
            1 => bits & u128::from(u64::MAX),
            2 => bits % 1000,
            _ => (bits % 1000).wrapping_neg(),
        }
    }
}

/// The edge values, then `random` more — a few edges only under Miri, which
/// runs this crate's tests and is too slow for the full products.
fn wide_inputs(random: usize) -> Vec<u128> {
    if cfg!(miri) {
        return WIDE_EDGES[..4].to_vec();
    }
    let mut stream = XorShift(0x9E37_79B9_7F4A_7C15);
    WIDE_EDGES
        .into_iter()
        .chain((0..random).map(|_| stream.wide()))
        .collect()
}

/// Every ordered pair of edge values, then `random` pairs from the stream.
fn wide_input_pairs(random: usize) -> Vec<(u128, u128)> {
    let edges = if cfg!(miri) { &WIDE_EDGES[..3] } else { &WIDE_EDGES[..] };
    let mut pairs: Vec<(u128, u128)> = edges
        .iter()
        .flat_map(|a| edges.iter().map(move |b| (*a, *b)))
        .collect();
    if !cfg!(miri) {
        let mut stream = XorShift(0xD1B5_4A32_D192_ED03);
        pairs.extend((0..random).map(|_| (stream.wide(), stream.wide())));
    }
    pairs
}

/// The obligation of the single spec function `body` declares, in a spec `S`.
fn wide_obligation(body: &str) -> HAssert {
    sole_obligation(&ok(&format!("spec S {{ {body} }}")), "S")
}

/// Rust's result of `a op b` at the 128-bit type of the given signedness, or
/// `None` where the operator traps.
fn wide_binary_oracle(op: &str, signed: bool, a: u128, b: u128) -> Option<u128> {
    let (sa, sb) = (a.cast_signed(), b.cast_signed());
    match (op, signed) {
        ("+", _) => Some(a.wrapping_add(b)),
        ("-", _) => Some(a.wrapping_sub(b)),
        ("*", _) => Some(a.wrapping_mul(b)),
        ("&", _) => Some(a & b),
        ("|", _) => Some(a | b),
        ("^", _) => Some(a ^ b),
        ("/", false) => a.checked_div(b),
        ("/", true) => sa.checked_div(sb).map(i128::cast_unsigned),
        ("%", false) => a.checked_rem(b),
        ("%", true) => (b != 0).then(|| sa.wrapping_rem(sb).cast_unsigned()),
        (other, _) => panic!("no oracle for `{other}`"),
    }
}

/// Checks that an obligation stating `expected == c` over leading 128-bit
/// inputs and a trailing 128-bit `c` is true at `c = expected`, false at
/// every other `c` tried, and undefined at every `c` where Rust traps.
fn check_pinned(
    obligation: &HAssert,
    inputs: &[u128],
    expected: Option<u128>,
    failures: &mut Vec<String>,
    what: &str,
) {
    let at = |c: u128| {
        let mut values = inputs.to_vec();
        values.push(c);
        evaluate(obligation, &wide_slots(&values))
    };
    match expected {
        Some(c) => {
            for (value, truth) in [(c, true), (c.wrapping_add(1), false), (c ^ (1 << 64), false)] {
                let actual = at(value);
                if actual != Ok(truth) {
                    failures.push(format!(
                        "{what} at {inputs:x?}, c = {value:#x}: expected {truth}, got {actual:?}"
                    ));
                }
            }
        }
        None => {
            for value in [0, 1] {
                let actual = at(value);
                if actual != Err(Stop::Undefined) {
                    failures.push(format!(
                        "{what} at {inputs:x?}: Rust traps, the obligation gives {actual:?}"
                    ));
                }
            }
        }
    }
}

fn report(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} disagreements with Rust, the first:\n{}",
        failures.len(),
        failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// Every binary operator at both signednesses evaluates, through its pinned
/// witness pair, to exactly Rust's wrapping result — and to nothing where
/// Rust traps: `/` and `%` by zero, and the signed `MIN / -1`, while the
/// signed `MIN % -1` is the defined zero.
#[test]
fn every_wide_binary_operator_evaluates_to_rusts_result() {
    let pairs = wide_input_pairs(400);
    let mut failures = Vec::new();
    let mut evaluated = 0;
    for ty in ["u128", "i128"] {
        for op in ["+", "-", "*", "&", "|", "^", "/", "%"] {
            let obligation = wide_obligation(&format!(
                "fn f(a: {ty}, b: {ty}, c: {ty}) forall {{ assert((a {op} b) == c); }}"
            ));
            for &(a, b) in &pairs {
                let expected = wide_binary_oracle(op, ty == "i128", a, b);
                check_pinned(&obligation, &[a, b], expected, &mut failures, &format!("{ty} {op}"));
                evaluated += 1;
            }
        }
    }
    report(&failures);
    assert!(cfg!(miri) || evaluated > 10_000, "only {evaluated} evaluations");
}

/// Both prefix operators: `~` at both signednesses, `-` at `i128`, each
/// pinned to its own witness.
#[test]
fn every_wide_prefix_operator_evaluates_to_rusts_result() {
    let mut failures = Vec::new();
    for (ty, op) in [("u128", "~"), ("i128", "~"), ("i128", "-")] {
        let obligation = wide_obligation(&format!(
            "fn f(a: {ty}, c: {ty}) forall {{ assert(({op}a) == c); }}"
        ));
        for a in wide_inputs(300) {
            let expected = if op == "~" { !a } else { a.wrapping_neg() };
            check_pinned(&obligation, &[a], Some(expected), &mut failures, &format!("{op}{ty}"));
        }
    }
    report(&failures);
}

/// Every comparison at both signednesses is true exactly where Rust's is.
#[test]
fn every_wide_comparison_evaluates_to_rusts_result() {
    let pairs = wide_input_pairs(400);
    let mut failures = Vec::new();
    for ty in ["u128", "i128"] {
        for op in ["==", "!=", "<", "<=", ">", ">="] {
            let obligation =
                wide_obligation(&format!("fn f(a: {ty}, b: {ty}) forall {{ assert(a {op} b); }}"));
            for &(a, b) in &pairs {
                let ordering = if ty == "i128" {
                    a.cast_signed().cmp(&b.cast_signed())
                } else {
                    a.cmp(&b)
                };
                let expected = match op {
                    "==" => ordering.is_eq(),
                    "!=" => ordering.is_ne(),
                    "<" => ordering.is_lt(),
                    "<=" => ordering.is_le(),
                    ">" => ordering.is_gt(),
                    _ => ordering.is_ge(),
                };
                let actual = evaluate(&obligation, &wide_slots(&[a, b]));
                if actual != Ok(expected) {
                    failures.push(format!(
                        "{a:#x} {op} {b:#x} at {ty}: Rust says {expected}, got {actual:?}"
                    ));
                }
            }
        }
    }
    report(&failures);
}

/// A value of a one-word integer type at `ty`, from the stream.
fn narrow_value(stream: &mut XorShift, ty: &str) -> i128 {
    let (lo, hi) = integer_range(ty);
    let span = (hi - lo + 1).cast_unsigned();
    lo + (u128::from(stream.next()) % span).cast_signed()
}

/// The one-word inputs of `ty`: its edge inputs, then values from the stream.
fn narrow_inputs(ty: &str) -> Vec<i128> {
    let (lo, hi) = integer_range(ty);
    let mut inputs: Vec<i128> = CONVERSION_EDGE_INPUTS
        .into_iter()
        .filter(|v| (lo..=hi).contains(v))
        .collect();
    if cfg!(miri) {
        inputs.truncate(3);
        return inputs;
    }
    let mut stream = XorShift(0x2545_F491_4F6C_DD1D);
    inputs.extend((0..64).map(|_| narrow_value(&mut stream, ty)));
    inputs
}

/// The value after `value` in `ty`'s range, wrapping at its top.
fn next_in_range(ty: &str, value: i128) -> i128 {
    let (lo, hi) = integer_range(ty);
    if value == hi { lo } else { value + 1 }
}

/// A conversion into 128 bits from every one-word integer type, to both
/// 128-bit types, extends by the source's own signedness: the result is
/// Rust's `as`, and its off-by-one twin is false.
#[test]
fn every_conversion_into_128_bits_evaluates_to_rusts_as() {
    let mut failures = Vec::new();
    for from in INTEGER_TYPES {
        for to in ["u128", "i128"] {
            let obligation = wide_obligation(&format!(
                "fn f(x: {from}, c: {to}) forall {{ assert((x as {to}) == c); }}"
            ));
            for value in narrow_inputs(from) {
                let expected = value.cast_unsigned();
                for (c, truth) in [(expected, true), (expected.wrapping_add(1), false)] {
                    let mut slots = vec![canonical_word(from, value)];
                    slots.extend(wide_words(c));
                    let actual = evaluate(&obligation, &slots);
                    if actual != Ok(truth) {
                        failures.push(format!(
                            "`{value}_{from} as {to}` == {c:#x}: expected {truth}, got {actual:?}"
                        ));
                    }
                }
            }
        }
    }
    report(&failures);
}

/// A conversion out of 128 bits to every one-word integer type keeps the
/// low bits of the low half, as Rust's `as` does, and a conversion between
/// the two 128-bit types keeps every bit; the next value in the target's
/// range is false.
#[test]
fn every_conversion_out_of_128_bits_evaluates_to_rusts_as() {
    let mut failures = Vec::new();
    for from in ["u128", "i128"] {
        for to in INTEGER_TYPES {
            let obligation = wide_obligation(&format!(
                "fn f(x: {from}, c: {to}) forall {{ assert((x as {to}) == c); }}"
            ));
            for value in wide_inputs(200) {
                #[allow(clippy::cast_possible_truncation)]
                let low = i128::from(value as u64);
                let expected = rust_as(low, "u64", to);
                for (c, truth) in [(expected, true), (next_in_range(to, expected), false)] {
                    let mut slots = wide_slots(&[value]);
                    slots.push(canonical_word(to, c));
                    let actual = evaluate(&obligation, &slots);
                    if actual != Ok(truth) {
                        failures.push(format!(
                            "`{value:#x}_{from} as {to}` == {c}: expected {truth}, got {actual:?}"
                        ));
                    }
                }
            }
        }
        let to = if from == "u128" { "i128" } else { "u128" };
        let obligation = wide_obligation(&format!(
            "fn f(x: {from}, c: {to}) forall {{ assert((x as {to}) == c); }}"
        ));
        for value in wide_inputs(100) {
            let what = format!("{from} as {to}");
            check_pinned(&obligation, &[value], Some(value), &mut failures, &what);
        }
    }
    report(&failures);
}

/// Conversions inside 128-bit arithmetic: a product of two sign-extended
/// `i64`s and a zero-extended `u32` is the exact `i128` product, which no
/// 64-bit computation reproduces.
#[test]
fn conversions_inside_wide_arithmetic_evaluate_to_rusts_result() {
    let obligation = wide_obligation(
        "fn f(x: i64, y: i64, z: u32, c: i128) forall { \
         assert((x as i128) * (y as i128) - (z as i128) == c); }",
    );
    let mut failures = Vec::new();
    let xs = narrow_inputs("i64");
    let zs = narrow_inputs("u32");
    for (i, &x) in xs.iter().enumerate() {
        for &y in &xs[i..] {
            for &z in zs.iter().take(6) {
                let expected = (x * y - z).cast_unsigned();
                for (c, truth) in [(expected, true), (expected.wrapping_sub(1), false)] {
                    let mut slots = vec![
                        canonical_word("i64", x),
                        canonical_word("i64", y),
                        canonical_word("u32", z),
                    ];
                    slots.extend(wide_words(c));
                    let actual = evaluate(&obligation, &slots);
                    if actual != Ok(truth) {
                        failures.push(format!(
                            "{x} * {y} - {z} == {c:#x}: expected {truth}, got {actual:?}"
                        ));
                    }
                }
            }
        }
    }
    report(&failures);
}

/// The chain the de Bruijn test reads: nine pinned results, one of them a
/// remainder with its co-witness, twenty binders deep.
const DEEP_CHAIN: &str = "((a + b) * c - (a ^ b)) / (c | 1) % ((b & c) | 1)";

fn deep_chain_oracle(signed: bool, a: u128, b: u128, c: u128) -> Option<u128> {
    let op = |op: &str, x: Option<u128>, y: Option<u128>| wide_binary_oracle(op, signed, x?, y?);
    let (a, b, c) = (Some(a), Some(b), Some(c));
    let left = op("-", op("*", op("+", a, b), c), op("^", a, b));
    let quotient = op("/", left, op("|", c, Some(1)));
    op("%", quotient, op("|", op("&", b, c), Some(1)))
}

/// The de Bruijn test: an obligation nesting twenty binders — nine pinned
/// witness pairs, each defined over the ones before it — evaluates to Rust's
/// value of the whole chain at every input in the edge-value cross product
/// and along the stream, and its off-by-one twin to false. A witness level
/// off by one anywhere in the chain reads a binder nothing has defined yet
/// or pins a pair its own definition contradicts.
#[test]
fn a_twenty_binder_chain_evaluates_to_rusts_result() {
    for ty in ["u128", "i128"] {
        let obligation = wide_obligation(&format!(
            "fn f(a: {ty}, b: {ty}, c: {ty}, r: {ty}) forall {{ assert({DEEP_CHAIN} == r); }}"
        ));
        assert_eq!(binder_depth(&obligation), 20, "{ty}");
        assert_eq!(wide_census(&obligation), (9, 20), "{ty}: nine nodes, twenty typings");
        let edges: &[u128] = if cfg!(miri) { &WIDE_EDGES[..2] } else { &WIDE_EDGES };
        let mut inputs: Vec<[u128; 3]> = edges
            .iter()
            .flat_map(|a| edges.iter().flat_map(move |b| edges.iter().map(move |c| [*a, *b, *c])))
            .collect();
        if !cfg!(miri) {
            let mut stream = XorShift(0x5851_F42D_4C95_7F2D);
            inputs.extend((0..2000).map(|_| [stream.wide(), stream.wide(), stream.wide()]));
        }
        let mut failures = Vec::new();
        let mut undefined = 0;
        for [a, b, c] in &inputs {
            let expected = deep_chain_oracle(ty == "i128", *a, *b, *c);
            undefined += usize::from(expected.is_none());
            check_pinned(&obligation, &[*a, *b, *c], expected, &mut failures, ty);
        }
        report(&failures);
        if !cfg!(miri) && ty == "i128" {
            assert!(undefined > 0, "no input reached the signed `MIN / -1` trap");
        }
    }
}

/// A spec fixture's source.
const FAST_PATH_FIXTURE: &str =
    include_str!("../../../../../tests/test_data/inf/spec_wide_fast_path.inf");
const WIDE_FIXTURE: &str = include_str!("../../../../../tests/test_data/inf/spec_wide_integers.inf");

/// The obligation of the spec function whose symbol's last segment is `name`.
fn fixture_obligation(map: &HSpecMap, name: &str) -> HAssert {
    let matching: Vec<&HAssert> = map
        .values()
        .flatten()
        .filter(|entry| {
            entry
                .fn_symbol
                .0
                .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                == Some(name)
        })
        .map(|entry| &entry.hassert)
        .collect();
    assert_eq!(matching.len(), 1, "one obligation named `{name}`");
    matching[0].clone()
}

/// `fixture` with `from` replaced by `to`, which must occur exactly once.
fn twin_of(fixture: &str, from: &str, to: &str) -> String {
    assert_eq!(fixture.matches(from).count(), 1, "`{from}` must occur once");
    fixture.replace(from, to)
}

/// The issue's two properties, evaluated on the emitted obligations: the
/// repricing step reassembles its principal on every input its `assume`
/// admits, including every edge of every bound, and the head round trip holds
/// for every value; the off-by-one twin of each — a remainder bound one too
/// tight, a reassembly one too large — is false on inputs that reach it.
#[test]
fn the_issue_properties_and_their_false_twins_evaluate_as_rust_does() {
    const WEEK: u64 = 604_800;
    let truth = ok(FAST_PATH_FIXTURE);
    let fast_path = fixture_obligation(&truth, "fast_path_equals_reprice");
    let round_trip = fixture_obligation(&truth, "head_round_trip");
    assert!(binder_depth(&fast_path) >= 14, "{}", binder_depth(&fast_path));
    let reassembly = "assert((whole as u128) * HORIZON + (rem as u128) == n1);";
    let fast_twin = fixture_obligation(
        &ok(&twin_of(
            FAST_PATH_FIXTURE,
            reassembly,
            "assert((whole as u128) * HORIZON + (rem as u128) == n1 + 1);",
        )),
        "fast_path_equals_reprice",
    );
    let round_twin = fixture_obligation(
        &ok(&twin_of(
            FAST_PATH_FIXTURE,
            "n % HORIZON < HORIZON);",
            "n % HORIZON < HORIZON - 1);",
        )),
        "head_round_trip",
    );

    let mut stream = XorShift(0x1405_7B7E_F767_814F);
    let mut admitted = Vec::new();
    for (a0, span) in [(0, 0), (0, WEEK), ((1 << 32) - 1, WEEK), ((1 << 32) - 1, 0), (1, 1)] {
        admitted.push((a0, span, 0u128, 0u64));
        admitted.push((a0, span, (1u128 << 96) - 1, u64::MAX - WEEK));
    }
    let count = if cfg!(miri) { 2 } else { 400 };
    for _ in 0..count {
        let a0 = stream.next() % (1 << 32);
        let span = stream.next() % (WEEK + 1);
        let charge = 9 * u128::from(a0) * u128::from(span);
        let headroom = (1u128 << 96) - charge;
        let extra = ((u128::from(stream.next()) << 64) | u128::from(stream.next())) % headroom;
        admitted.push((a0, span, extra, stream.next() % (u64::MAX - WEEK)));
    }
    let mut failures = Vec::new();
    for (a0, span, extra, from) in admitted {
        let charge = 9 * u128::from(a0) * u128::from(span);
        let n0 = charge + extra.min((1u128 << 96) - 1 - charge);
        let mut slots = wide_slots(&[n0]);
        slots.extend([a0, from, from + span].map(|v| Word::I64(v.cast_signed())));
        let cases = [(&fast_path, true, "fast path"), (&fast_twin, false, "its twin")];
        for (obligation, expected, what) in cases {
            let actual = evaluate(obligation, &slots);
            if actual != Ok(expected) {
                failures.push(format!(
                    "{what} at n0 = {n0:#x}, a0 = {a0}, span = {span}: expected {expected}, got {actual:?}"
                ));
            }
        }
    }
    let mut refuted = 0;
    for n in wide_inputs(500) {
        let slots = wide_slots(&[n]);
        let actual = evaluate(&round_trip, &slots);
        if actual != Ok(true) {
            failures.push(format!("round trip at {n:#x}: got {actual:?}"));
        }
        let twin = evaluate(&round_twin, &slots);
        let expected = n % (1 << 32) != (1 << 32) - 1;
        refuted += usize::from(!expected);
        if twin != Ok(expected) {
            failures.push(format!("round-trip twin at {n:#x}: expected {expected}, got {twin:?}"));
        }
    }
    report(&failures);
    assert!(refuted > 0, "no input refuted the round-trip twin");
}

/// The slots `a` types, with the class each is typed at, from the guards it
/// states anywhere.
fn slot_classes(a: &HAssert, out: &mut Vec<Option<HNumType>>) {
    match a {
        HAssert::HasType(HTerm::Local(n), ty) => {
            let n = *n as usize;
            if out.len() <= n {
                out.resize(n + 1, None);
            }
            out[n] = Some(*ty);
        }
        HAssert::True
        | HAssert::False
        | HAssert::TermEq(..)
        | HAssert::HasType(..)
        | HAssert::Defined(_)
        | HAssert::AppOk(..)
        | HAssert::WideDef(_)
        | HAssert::WideDiv(_) => {}
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => slot_classes(x, out),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            slot_classes(l, out);
            slot_classes(r, out);
        }
    }
}

/// Every obligation of the fixture that covers the whole 128-bit vocabulary —
/// all but the one that applies a function — is true at every valuation of
/// its slots: edge words, stream words, and small values for the narrow
/// slots so their declared domains admit them.
#[test]
fn every_wide_fixture_obligation_evaluates_true() {
    let map = ok(WIDE_FIXTURE);
    let mut stream = XorShift(0x0BAD_5EED_1234_5678);
    let words: Vec<u64> = WIDE_EDGES
        .iter()
        .flat_map(|v| {
            #[allow(clippy::cast_possible_truncation)]
            [*v as u64, (*v >> 64) as u64]
        })
        .collect();
    let mut evaluated = 0;
    for name in ["unsigned_ops", "signed_ops", "conversions", "aggregates", "nested"] {
        let obligation = fixture_obligation(&map, name);
        let mut classes = Vec::new();
        slot_classes(&obligation, &mut classes);
        let rounds = if cfg!(miri) { 2 } else { 600 };
        for round in 0..rounds {
            let slots: Vec<Word> = classes
                .iter()
                .enumerate()
                .map(|(i, class)| {
                    let pick = stream.next();
                    let word = if round % 3 == 0 {
                        let start = usize::try_from(pick % words.len() as u64)
                            .expect("an index below the length fits");
                        words[(start + i) % words.len()]
                    } else {
                        pick
                    };
                    match class {
                        Some(HNumType::I64) => Word::I64(word.cast_signed()),
                        Some(HNumType::I32) | None => {
                            Word::I32((word % 256) as i32 - i32::from(round % 2 == 0) * 3)
                        }
                    }
                })
                .collect();
            let actual = evaluate(&obligation, &slots);
            assert_eq!(actual, Ok(true), "`{name}` at {slots:?}");
            evaluated += 1;
        }
    }
    assert!(evaluated >= 10);
}

// ----- exact trees: the group rule, application arguments, equality -------

fn t64(t: HTerm) -> HAssert {
    hastype(t, HNumType::I64)
}

fn wpair(lo: HTerm, hi: HTerm) -> HWideOperand {
    HWideOperand::pair(lo, hi)
}

/// The hypothesis a 128-bit slot pair from `n` contributes: both halves
/// typed `i64`, as one conjunction.
fn wide_guard(n: u32) -> HAssert {
    and(t64(local(n)), t64(local(n + 1)))
}

/// An existential witness group over `body`: one `HA_ex` per level, each
/// half typed inside its own binder, low half bound first.
fn witness_group(levels: u32, body: HAssert) -> HAssert {
    (0..levels).fold(body, |acc, _| ex(and(t64(lvar(0)), acc)))
}

/// `n / H` reads only the low half of the quotient, which is the outer of
/// its two levels; the group rule keeps the definition that ties both halves
/// to `n` and the typing of both, though nothing reads the high half.
#[test]
fn a_quotient_read_through_one_half_keeps_its_definition_and_both_typings() {
    let quotient = HAssert::wide_div(HWideDiv::DivU {
        n: wpair(local(0), local(1)),
        d: HWideOperand::constant(7),
        q: (lvar(1), lvar(0)),
    });
    assert_eq!(
        wide_obligation("fn f(n: u128) forall { assert(((n / 7) as u64) == 1); }"),
        imp(
            wide_guard(0),
            witness_group(
                2,
                and(quotient, nz(rel(HNumType::I64, HRelop::Eq, lvar(1), i64c(1))))
            )
        )
    );
}

/// A pinned result nothing reads keeps its two binders — dropping them would
/// shift every level inside — and drops the definition and both typings
/// with them, so a claim about an unused value does not appear.
#[test]
fn a_fully_unread_pinned_result_keeps_neither_its_definition_nor_its_typings() {
    let obligation =
        wide_obligation("fn f(a: u128) forall { let x: u128 = a + 1; assert(a == a); }");
    assert_eq!(
        obligation,
        imp(
            wide_guard(0),
            ex(ex(HAssert::wide_holds(
                HWideRel::Eq,
                wpair(local(0), local(1)),
                wpair(local(0), local(1))
            )))
        )
    );
    assert_eq!(wide_census(&obligation), (0, 0));
}

/// A remainder is four levels in one group: its quotient co-witness, which
/// nothing reads, keeps both typings because the remainder pair is read —
/// for both signednesses, the signed one pinning the quotient's magnitude.
#[test]
fn a_remainder_keeps_all_four_typings_though_its_co_witness_is_unread() {
    for (ty, signed) in [("u128", false), ("i128", true)] {
        let (co, r) = ((lvar(3), lvar(2)), (lvar(1), lvar(0)));
        let (n, d) = (wpair(local(0), local(1)), wpair(local(2), local(3)));
        let form = if signed {
            HWideDiv::RemS { n, d, m: co, r }
        } else {
            HWideDiv::RemU { n, d, q: co, r }
        };
        assert_eq!(
            wide_obligation(&format!(
                "fn f(a: {ty}, b: {ty}, c: {ty}) forall {{ assert(a % b == c); }}"
            )),
            imp(
                and(wide_guard(0), and(wide_guard(2), wide_guard(4))),
                witness_group(
                    4,
                    and(
                        HAssert::wide_div(form),
                        HAssert::wide_holds(
                            HWideRel::Eq,
                            wpair(lvar(1), lvar(0)),
                            wpair(local(4), local(5))
                        )
                    )
                )
            ),
            "{ty}"
        );
    }
}

/// Short-circuit operands: a division in the right arm of `||` or `&&` has
/// its definition captured into that arm — the arm the source skips does
/// not demand it — while both typings stay at the binders, where the pair
/// is bound.
#[test]
fn a_short_circuit_arm_captures_the_definition_and_leaves_the_typings_at_the_binders() {
    let quotient = || {
        HAssert::wide_div(HWideDiv::DivU {
            n: wpair(local(2), local(3)),
            d: wpair(local(0), local(1)),
            q: (lvar(1), lvar(0)),
        })
    };
    let right = || {
        and(
            quotient(),
            HAssert::wide_holds(HWideRel::Eq, wpair(lvar(1), lvar(0)), HWideOperand::constant(1)),
        )
    };
    let left = |rel| HAssert::wide_holds(rel, wpair(local(0), local(1)), HWideOperand::constant(0));
    for (op, rel, connective) in [
        ("||", HWideRel::Eq, or as fn(HAssert, HAssert) -> HAssert),
        ("&&", HWideRel::Ne, and as fn(HAssert, HAssert) -> HAssert),
    ] {
        let comparison = if op == "||" { "==" } else { "!=" };
        assert_eq!(
            wide_obligation(&format!(
                "fn f(a: u128, b: u128) forall {{ assert(a {comparison} 0 {op} b / a == 1); }}"
            )),
            imp(
                and(wide_guard(0), wide_guard(2)),
                witness_group(2, connective(left(rel), right()))
            ),
            "{op}"
        );
    }
}

/// The guarded `||` is also what the evaluator reads: at `a = 0` the skipped
/// arm's division is never demanded, so the claim holds rather than being
/// undefined.
#[test]
fn a_guarded_division_is_not_demanded_on_the_arm_the_source_skips() {
    let obligation =
        wide_obligation("fn f(a: u128, b: u128) forall { assert(a == 0 || b / a <= b); }");
    for b in wide_inputs(50) {
        for a in [0, 1, b | 1] {
            assert_eq!(evaluate(&obligation, &wide_slots(&[a, b])), Ok(true), "{a:#x} {b:#x}");
        }
    }
    let unguarded = wide_obligation("fn f(a: u128, b: u128) forall { assert(b / a <= b); }");
    assert_eq!(evaluate(&unguarded, &wide_slots(&[0, 5])), Err(Stop::Undefined));
}

/// An anonymous `@` passed for a 128-bit parameter inside a nested universal
/// block is a universal group: two `Hall`s over one hypothesis typing both
/// halves, the application reading the pair low half first.
#[test]
fn an_anonymous_wide_argument_in_a_nested_universal_block_is_one_hall_group() {
    let obligation = sole_obligation(
        &ok("fn g(a: u128) -> i32 { return 1; }\n\
             spec S { fn f() forall { exists { let e: i32 = @; forall { assert(g(@) == e); } } } }"),
        "S",
    );
    assert_eq!(
        obligation,
        ex(and(
            hastype(lvar(0), HNumType::I32),
            all(all(imp(
                and(t64(lvar(1)), t64(lvar(0))),
                nz(eqs(app("g", vec![lvar(1), lvar(0)]), lvar(2)))
            )))
        ))
    );
}

/// Every 128-bit argument is two terms, low half first, so an application's
/// arity is the callee's WebAssembly arity: a slot pair, a constant (a
/// negative one is all ones in both words), a sign- and a zero-extension
/// from either word class, and a conversion of a conversion — beside the
/// one-word arguments of the same call.
#[test]
fn a_wide_argument_is_two_terms_low_half_first() {
    let source = "fn g(a: u128, b: i128, c: u64, d: u32, k: i32) -> i32 { return k; }\n\
                  spec S { fn f(x: u128, y: i64, z: i32, w: u32) forall { \
                  assert(g(x, -1, 7, w, z) == g(5, y as i128, 1, 2, 3)); \
                  assert(g(z as u128, z as i128, 0, 0, 0) == g(w as u128, (w as i64) as i128, 0, 0, 0)); } }";
    let shr = |t: HTerm| bin(HNumType::I64, HBinop::ShrS, t, i64c(63));
    let sx = |t: HTerm| HTerm::Cvt(HCvt::ExtendS, Box::new(t));
    let zx = |t: HTerm| HTerm::Cvt(HCvt::ExtendU, Box::new(t));
    let call = |args: Vec<HTerm>| app("g", args);
    let first = nz(eqs(
        call(vec![local(0), local(1), i64c(-1), i64c(-1), i64c(7), local(4), local(3)]),
        call(vec![i64c(5), i64c(0), local(2), shr(local(2)), i64c(1), i32c(2), i32c(3)]),
    ));
    let second = nz(eqs(
        call(vec![
            sx(local(3)),
            shr(sx(local(3))),
            sx(local(3)),
            shr(sx(local(3))),
            i64c(0),
            i32c(0),
            i32c(0),
        ]),
        call(vec![
            zx(local(4)),
            i64c(0),
            zx(local(4)),
            shr(zx(local(4))),
            i64c(0),
            i32c(0),
            i32c(0),
        ]),
    ));
    let obligation = sole_obligation(&ok(source), "S");
    assert_eq!(
        obligation,
        imp(
            and(wide_guard(0), and(t64(local(2)), and(guard(3), guard(4)))),
            and(first, second)
        )
    );
    for arity in applied_arities(&obligation) {
        assert_eq!(arity, 7, "`g` takes seven WebAssembly parameters");
    }
}

/// The argument counts of every application in `a`.
fn applied_arities(a: &HAssert) -> Vec<usize> {
    fn term(t: &HTerm, out: &mut Vec<usize>) {
        match t {
            HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
            HTerm::App(_, args) => {
                out.push(args.len());
                for arg in args {
                    term(arg, out);
                }
            }
            HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
                term(l, out);
                term(r, out);
            }
            HTerm::Cvt(_, operand) => term(operand, out),
            HTerm::WideRel(_, a, b) => {
                for t in a.terms().chain(b.terms()) {
                    term(t, out);
                }
            }
        }
    }
    fn assertion(a: &HAssert, out: &mut Vec<usize>) {
        match a {
            HAssert::True | HAssert::False => {}
            HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => assertion(x, out),
            HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
                assertion(l, out);
                assertion(r, out);
            }
            HAssert::TermEq(l, r) => {
                term(l, out);
                term(r, out);
            }
            HAssert::HasType(t, _) | HAssert::Defined(t) => term(t, out),
            HAssert::AppOk(_, args) => {
                out.push(args.len());
                for t in args {
                    term(t, out);
                }
            }
            HAssert::WideDef(def) => {
                for t in def.terms() {
                    term(t, out);
                }
            }
            HAssert::WideDiv(form) => {
                for t in form.terms() {
                    term(t, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    assertion(a, &mut out);
    out
}

/// The two argument terms of a converted one-word value evaluate to the two
/// words of Rust's `as` into 128 bits, from every one-word type to both
/// 128-bit types: the extension takes the source's signedness, and the high
/// word is the low word's sign spread or zero.
#[test]
fn the_argument_halves_of_a_conversion_evaluate_to_rusts_as() {
    let mut failures = Vec::new();
    for from in INTEGER_TYPES {
        for to in ["u128", "i128"] {
            let obligation = sole_obligation(
                &ok(&format!(
                    "fn g(a: {to}) -> i32 {{ return 1; }}\n\
                     spec S {{ fn f(x: {from}) forall {{ assert(g(x as {to}) == 1); }} }}"
                )),
                "S",
            );
            let HAssert::Imp(_, atom) = &obligation else {
                panic!("an implication over the guard: {obligation:?}");
            };
            let args = match atom.as_ref() {
                HAssert::Not(inner) => match inner.as_ref() {
                    HAssert::TermEq(HTerm::Relop(_, _, call, _), _) => match call.as_ref() {
                        HTerm::App(_, args) => args.clone(),
                        other => panic!("not an application: {other:?}"),
                    },
                    other => panic!("not a comparison: {other:?}"),
                },
                other => panic!("not a holding atom: {other:?}"),
            };
            assert_eq!(args.len(), 2, "{from} as {to}");
            for value in narrow_inputs(from) {
                let slots = [canonical_word(from, value)];
                let mut valuation = Valuation::new(&slots);
                let halves = [valuation.term(&args[0]), valuation.term(&args[1])];
                let expected = wide_words(value.cast_unsigned()).map(Ok);
                if halves != expected {
                    failures.push(format!(
                        "`{value}_{from} as {to}` passes {halves:?}, Rust gives {expected:?}"
                    ));
                }
            }
        }
    }
    report(&failures);
}

/// Where an equality pins — an existential body, and the `assume` that
/// introduces a hypothesis — a 128-bit `==` is the strict `term_eq` of each
/// half, low half first, exactly as a one-word `==` is there; nowhere else
/// is it.
#[test]
fn a_pinning_wide_equality_is_term_eq_of_each_half() {
    assert_eq!(
        wide_obligation("fn f(a: u128) forall { exists { let e: u128 = @; assert(e == a); } }"),
        imp(
            wide_guard(0),
            witness_group(2, and(teq(lvar(1), local(0)), teq(lvar(0), local(1))))
        )
    );
    assert_eq!(
        wide_obligation(
            "fn f(a: i128, b: i128) forall { assume { assert(a == -2); } assert(b == a); }"
        ),
        imp(
            and(
                wide_guard(0),
                and(wide_guard(2), and(teq(local(0), i64c(-2)), teq(local(1), i64c(-1))))
            ),
            HAssert::wide_holds(HWideRel::Eq, wpair(local(2), local(3)), wpair(local(0), local(1)))
        )
    );
}

// ----- the refusals -------------------------------------------------------

/// The single diagnostic `source` raises, which must be exactly one.
fn single_diagnostic(source: &str) -> String {
    let diagnostics = diagnostics_of(source);
    assert_eq!(diagnostics.len(), 1, "{source}: {diagnostics:?}");
    diagnostics.into_iter().next().expect("checked above")
}

/// A 128-bit shift is refused with `P002`, its one diagnostic, in either
/// direction and at either signedness, by a constant and by a variable
/// count, at the top of a `forall` body and inside a nested `exists` and
/// `forall` block.
#[test]
fn p002_refuses_every_128_bit_shift_in_every_universal_position() {
    let mut checked = 0;
    for ty in ["u128", "i128"] {
        for op in ["<<", ">>"] {
            for count in ["3", "k"] {
                for (open, close) in [
                    ("", ""),
                    ("exists { let e: i32 = @; ", " assert(e == e); }"),
                    ("forall { let e: i32 = @; ", " assert(e == e); }"),
                ] {
                    let source = format!(
                        "spec S {{ fn f(x: {ty}, k: {ty}) forall {{ {open}assert((x {op} {count}) == x);{close} }} }}"
                    );
                    let at = source.find(&format!("x {op}")).expect("the shift") + 1;
                    assert_eq!(
                        single_diagnostic(&source),
                        format!("1:{at}: {}", wide_shift_refusal(op, ty)),
                        "{source}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 24);
}

/// A call returning a 128-bit integer is refused with `P005` wherever its
/// result would be read: as a 128-bit call argument, under a conversion out
/// of 128 bits, compared, inside a nested `exists` block — one diagnostic
/// per call, at the callee.
#[test]
fn p005_refuses_a_wide_result_call_in_every_position() {
    for ty in ["u128", "i128"] {
        let prelude = format!(
            "fn g(x: i32) -> {ty} {{ return 1; }}\nfn h(a: {ty}, k: i32) -> i32 {{ return k; }}\n"
        );
        for body in [
            "spec S { fn f() forall { let n: i32 = @; assert(h(g(n), n) == n); } }",
            "spec S { fn f() forall { let n: i32 = @; assert((g(n) as u64) == 1); } }",
            "spec S { fn f() forall { let n: i32 = @; assert(g(n) > g(n) - g(n)); } }",
            "spec S { fn f() forall { exists { let n: i32 = @; assert(g(n) == 1); } } }",
            "spec S { fn f() forall { exists { let n: i32 = @; g(n); assert(n == 1); } } }",
        ] {
            let source = format!("{prelude}{body}");
            let expected: Vec<String> = body
                .match_indices("g(n)")
                .map(|(at, _)| format!("3:{}: {}", at + 1, wide_result_call_refusal("g", ty)))
                .collect();
            assert_eq!(diagnostics_of(&source), expected, "{source}");
        }
    }
}

/// A 128-bit value anywhere in an `exists`/`unique` spec function — a
/// parameter, a draw, a drawn array or struct holding one, a conversion into
/// 128 bits (located at its parentheses, the outermost expression the scan
/// meets), a conversion out of 128 bits, a constant — is refused with one
/// `P004`, at the first offender, parameters before the body, however many
/// offenders follow.
#[test]
fn p004_refuses_every_128_bit_value_in_a_reachability_body_once() {
    let prelude = "const K: u128 = 5;\nstruct P { a: i128; b: i32; }\n";
    for kind in ["exists", "unique"] {
        let article = if kind == "exists" { "an" } else { "a" };
        for (signature, body, offender, ty) in [
            ("x: u128", "assert(1 == 1);", "x: u128", "u128"),
            ("y: i32, x: i128", "let v: u128 = @; assert(y == 1);", "x: i128", "i128"),
            ("y: i32", "let v: i128 = @; assert(y == 1);", "@", "i128"),
            ("y: i32", "let v: [u128; 2] = @; assert(y == 1);", "@", "u128"),
            ("y: i32", "let p: P = @; assert(y == 1);", "@", "i128"),
            ("p: P", "assert(1 == 1);", "p: P", "i128"),
            ("y: u64", "assert((y as u128) == (y as u128));", "(y as u128)", "u128"),
            ("y: i32", "assert(wrapping(K as i32) == y);", "K as i32", "u128"),
            ("y: i32", "assert(wrapping(K as i32) == y); let v: i128 = @;", "K as i32", "u128"),
        ] {
            let spec = format!("spec S {{ fn f({signature}) {kind} {{ {body} }} }}");
            let source = format!("{prelude}{spec}");
            let at = spec.find(offender).expect("the offender") + 1;
            assert_eq!(
                single_diagnostic(&source),
                format!("3:{at}: {}", wide_in_reach_refusal(ty, article, kind)),
                "{source}"
            );
        }
    }
}

/// The fail-closed `P004` for a 128-bit value where a term takes one machine
/// word: an array index, which analysis refuses earlier in a real build.
#[test]
fn p004_refuses_a_wide_value_in_a_one_word_position() {
    for ty in ["u128", "i128"] {
        let index = format!("spec S {{ fn f(v: [i32; 3], k: {ty}) forall {{ assert(v[k] == 1); }} }}");
        let at = index.find("k]").expect("the index") + 1;
        assert_eq!(
            single_diagnostic(&index),
            format!(
                "1:{at}: error[P004]: type `{ty}` cannot appear in this position of a \
                 specification term yet: a 128-bit integer is two machine words, and this \
                 position takes a single one — tracked under issue #568; convert the value to a \
                 64-bit type with `as` first"
            )
        );
    }
}

/// The `P004` refusal of a 128-bit value in a `unique` block.
fn wide_unique_block_refusal(ty: &str) -> String {
    format!(
        "error[P004]: type `{ty}` cannot appear in a `unique` block yet: the block is read a \
         second time as the premise every rival must satisfy, where a 128-bit result's separate \
         definition could rule a rival out instead of leaving the premise undefined, and drawn \
         values are compared with their rivals one machine word at a time — tracked under issue \
         #567; move the 128-bit computation outside the `unique` block, or draw 64-bit values \
         in it"
    )
}

/// Any 128-bit expression in a `unique` block of a `forall` body — a draw, a
/// division over a one-word draw, a read of a 128-bit parameter, a block
/// nested in an `exists` — is refused once per block, at the first one.
#[test]
fn p004_refuses_any_wide_expression_in_a_unique_block_once() {
    for ty in ["u128", "i128"] {
        for (body, offender) in [
            ("unique { let v: TY = @; assert(v == 3); }", "@"),
            (
                "unique { let v: u64 = @; assert(n / ((v as TY) - 1) == n); }",
                "n / ((v",
            ),
            ("unique { let v: u64 = @; assert((v as TY) == n && n == n); }", "(v as TY)"),
            ("exists { unique { let v: i32 = @; assert(n == n); assert(v == 1); } }", "n == n"),
        ] {
            let body = body.replace("TY", ty);
            let source = format!("spec S {{ fn f(n: {ty}) forall {{ {body} }} }}");
            let at = source.find(&offender.replace("TY", ty)).expect("the offender") + 1;
            assert_eq!(
                single_diagnostic(&source),
                format!("1:{at}: {}", wide_unique_block_refusal(ty)),
                "{source}"
            );
        }
    }
}

/// The `P002` refusal of a 128-bit `op` whose definition can fail to denote,
/// inside a universal `assume`.
fn wide_antecedent_refusal(op: &str, ty: &str, division: bool) -> String {
    let (what, trap) = if division {
        ("a 128-bit division", "the division traps")
    } else {
        ("a 128-bit operation over a value that can trap", "it traps")
    };
    format!(
        "error[P002]: `{op}` on `{ty}` has no encoding inside an assumption yet: {what} names \
         its result by a separate definition, and where {trap} that definition would rule the \
         input out instead of leaving the assumption undefined — tracked under issue #568; \
         state the guard first and bind the result outside the assumption, as in `assume {{ \
         assert(d != 0); }} let q: {ty} = n / d; assume {{ assert(q > 3); }}`"
    )
}

/// A 128-bit `/` or `%` inside a universal `assume` is refused, at the
/// operator, wherever in the assumption it sits: the remainder the
/// discharge found provable, the shapes that launder its trap into a false
/// assumption, and a division under a `let`, an `if`, a nested `forall`,
/// `exists` or `assume` block, and a call argument.
#[test]
fn p002_refuses_a_128_bit_division_inside_an_assumption() {
    let mut checked = 0;
    for ty in ["u128", "i128"] {
        let prelude = format!("fn h(a: {ty}, k: i32) -> i32 {{ return k; }}\n");
        for (assumption, op, offender) in [
            ("assert(n % d < d);", "%", "n % d"),
            ("assert(d == 0); assert(n % d < d);", "%", "n % d"),
            ("assert(d == 0); assert((n / d) * 0 == 1);", "/", "n / d"),
            ("let q: TY = n / d; assert(q > 3);", "/", "n / d"),
            ("if n > d { assert(n / d > 1); }", "/", "n / d"),
            ("forall { let e: TY = @; assert(n / d != e); }", "/", "n / d"),
            ("exists { let e: TY = @; assert(n / d == e); }", "/", "n / d"),
            ("assume { assert(n % d == 0); }", "%", "n % d"),
            ("assert(h(n / d, 1) == 1);", "/", "n / d"),
        ] {
            let assumption = assumption.replace("TY", ty);
            let spec = format!(
                "spec S {{ fn f(n: {ty}, d: {ty}) forall {{ assume {{ {assumption} }} \
                 assert(d != 0); }} }}"
            );
            let source = format!("{prelude}{spec}");
            let at = spec.find(offender).expect("the operator") + 1;
            assert_eq!(
                single_diagnostic(&source),
                format!("2:{at}: {}", wide_antecedent_refusal(op, ty, true)),
                "{source}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 18);
}

/// A total 128-bit operator over an operand that can trap is refused inside
/// a universal `assume` too: its definition does not denote where the
/// operand traps. A trapping one-word division under a conversion, and a
/// call, whose body may trap, are the two ways an operand can.
#[test]
fn p002_refuses_a_wide_operation_over_a_partial_operand_inside_an_assumption() {
    for (prelude, assumption, op, offender, ty) in [
        (
            "",
            "assert(((x / y) as u128) + 0 < 0);",
            "+",
            "((x / y) as u128) + 0",
            "u128",
        ),
        (
            "fn g(x: u64) -> u64 { return x; }\n",
            "assert((g(x) as u128) + 1 > 0);",
            "+",
            "(g(x) as u128) + 1",
            "u128",
        ),
        ("", "assert(-((x % y) as i128) < 0);", "-", "-((x % y)", "i128"),
    ] {
        let spec = format!(
            "spec S {{ fn f(x: u64, y: u64) forall {{ assume {{ {assumption} }} \
             assert(y != 0); }} }}"
        );
        let source = format!("{prelude}{spec}");
        let line = if prelude.is_empty() { 1 } else { 2 };
        let at = spec.find(offender).expect("the operator") + 1;
        assert_eq!(
            single_diagnostic(&source),
            format!("{line}:{at}: {}", wide_antecedent_refusal(op, ty, false)),
            "{source}"
        );
    }
}

/// What stays accepted: division in claim position under `!`, `||` and an
/// `if`; inside a positive nested `exists`; a total operator inside an
/// assumption, over a division by a constant too; a comparison over a partial extension inside one, which
/// keeps the trap inside its one atom; and the rewrite the refusal offers,
/// whose `let` group sits in positive position while the later assumption
/// reads only its witness.
#[test]
fn a_division_outside_any_assumption_and_a_total_one_inside_are_accepted() {
    for ty in ["u128", "i128"] {
        for body in [
            "assert(!(n % d >= d));",
            "assert(n % d < d || d == 0);",
            "if n % d < d { assert(d != 0); }",
            "exists { let q: TY = n / d; assert(q == q); }",
            "assume { assert(n * d < n + d); } assert(d == d);",
            "assume { assert(d != 0); } let q: TY = n / d; assume { assert(q > 3); } \
             assert(n >= d);",
        ] {
            let body = body.replace("TY", ty);
            let _ = ok(&format!("spec S {{ fn f(n: {ty}, d: {ty}) forall {{ {body} }} }}"));
        }
    }
    let _ = ok("spec S { fn f(x: u64, y: u64) forall { assume { assert(((x / y) as u128) < 5); } \
                assert(y != 0); } }");
    let _ = ok("spec S { fn f(x: u64, y: u64, k: u128) forall { assume { exists { let e: u64 = \
                @; assert(((x / y) as u128) == k); assert(e == e); } } assert(y != 0); } }");
    // A division by a constant that cannot trap is total.
    let _ = ok("spec S { fn f(x: u64, k: u128) forall { assume { assert((x / 2) as u128 + 1 < k); } \
                assert(k != 0); } }");
}

/// The guard-then-`let` rewrite the refusal offers prints the quotient's
/// group in positive position — around the rest of the body, under the
/// first assumption — and the second assumption reads only the witness.
#[test]
fn the_guard_then_let_rewrite_pins_the_quotient_in_positive_position() {
    let obligation = wide_obligation(
        "fn f(n: u128, d: u128) forall { assume { assert(d != 0); } let q: u128 = n / d; \
         assume { assert(q > 3); } assert(n >= d); }",
    );
    let HAssert::Imp(antecedent, consequent) = &obligation else {
        panic!("a universal antecedent first: {obligation:?}");
    };
    assert!(!format!("{antecedent:?}").contains("WideDiv"), "{obligation:?}");
    let HAssert::Ex(_) = consequent.as_ref() else {
        panic!("the quotient's group is the consequent: {obligation:?}");
    };
    let rendered = format!("{consequent:?}");
    let division = rendered.find("WideDiv").expect("the division form");
    let inner_imp = rendered.find("Imp(").expect("the second assumption");
    assert!(division < inner_imp, "{obligation:?}");
}

/// An `==` that pins — in an existential block or an `assume` — over an
/// extension of a term that can trap is the one `W_rel` atom, so the trap
/// stays inside it; over total operands it is `term_eq` of each half.
#[test]
fn a_pinning_wide_equality_over_a_partial_operand_is_one_atom() {
    let partial = wide_obligation(
        "fn f(x: u64, y: u64, k: u128) forall { exists { let e: u64 = @; \
         assert(((x / y) as u128) == k); assert(e >= e); } }",
    );
    let rendered = format!("{partial:?}");
    assert!(rendered.contains("WideRel(Eq"), "{rendered}");
    assert!(!rendered.contains("TermEq(Binop"), "{rendered}");
    let assumed = wide_obligation(
        "fn f(x: u64, y: u64, k: u128) forall { assume { assert(((x / y) as u128) == k); } \
         assert(y != 0); }",
    );
    let rendered = format!("{assumed:?}");
    assert!(rendered.contains("WideRel(Eq"), "{rendered}");
    assert!(!rendered.contains("TermEq(Binop"), "{rendered}");
    let total = wide_obligation(
        "fn f(x: u64, k: u128) forall { assume { assert((x as u128) == k); } assert(k >= 0); }",
    );
    let rendered = format!("{total:?}");
    assert!(!rendered.contains("WideRel(Eq"), "{rendered}");
    assert!(rendered.contains("TermEq(Binop") || rendered.contains("TermEq(Local"), "{rendered}");
}

/// An arithmetic annotation over 128-bit arithmetic in a `forall` body is
/// refused with `P017`, word for word the refusal the same annotation over
/// 64-bit arithmetic gets: 128-bit arithmetic in an obligation wraps, as all
/// of it does.
#[test]
fn p017_refuses_an_annotation_over_wide_arithmetic_as_it_does_over_narrow() {
    for annotation in ["wrapping", "checked"] {
        for op in ["+", "-", "*"] {
            for ty in ["u128", "i128"] {
                let wide = format!(
                    "spec S {{ fn f(a: {ty}, b: {ty}) forall {{ assert({annotation}(a {op} b) == b); }} }}"
                );
                let narrow = wide.replace(ty, if ty == "u128" { "u64" } else { "i64" });
                let diagnostic = single_diagnostic(&wide);
                let at = wide.find(annotation).expect("the annotation") + 1;
                assert!(
                    diagnostic.starts_with(&format!("1:{at}: error[P017]: `{annotation}(...)`")),
                    "{diagnostic}"
                );
                let shift = wide.len() - narrow.len();
                let narrow_at = narrow.find(annotation).expect("the annotation") + 1;
                assert_eq!(at - narrow_at, shift);
                assert_eq!(
                    diagnostic.replacen(&format!("1:{at}:"), "", 1),
                    single_diagnostic(&narrow).replacen(&format!("1:{narrow_at}:"), "", 1),
                    "{wide}"
                );
            }
        }
    }
}

/// The leaf budget counts a 128-bit leaf twice: 64 leaves fit, the 65th —
/// whichever introduction brings it — is `P013`, and only a message about a
/// value holding a 128-bit leaf says why it counted twice.
#[test]
fn p013_counts_a_128_bit_leaf_as_two() {
    let _ = ok("spec S { fn f(a: [u128; 32]) forall { assert(a[0] == a[31]); } }");
    let _ = ok("spec S { fn f(a: [u128; 31], b: [i32; 2]) forall { assert(a[0] == a[1]); } }");
    let _ = ok("spec S { fn f() forall { let a: [i128; 30] = @; let b: [u128; 2] = @; assert((a[0] as u128) == b[1]); } }");
    let note = " (a 128-bit integer counts as two, one per 64-bit half)";
    for (source, opening) in [
        (
            "spec S { fn f(a: [u128; 33]) forall { assert(a[0] == a[1]); } }",
            format!("parameter `a` of type `[u128; 33]` contributes 66 scalar leaves{note}, and this specification already quantifies 0 of the 64"),
        ),
        (
            "spec S { fn f(a: [i32; 63], b: [u128; 1]) forall { assert(a[0] == 1); } }",
            format!("parameter `b` of type `[u128; 1]` contributes 2 scalar leaves{note}, and this specification already quantifies 63 of the 64"),
        ),
        (
            "spec S { fn f(a: [u128; 31], b: [i32; 3]) forall { assert(a[0] == a[1]); } }",
            "parameter `b` of type `[i32; 3]` contributes 3 scalar leaves, and this specification already quantifies 62 of the 64".to_string(),
        ),
        (
            "spec S { fn f() forall { let a: [u128; 33] = @; assert(a[0] == a[1]); } }",
            format!("uzumaki (@) over compound type `[u128; 33]` quantifies 66 scalar leaves{note}, and this specification already quantifies 0 of the 64"),
        ),
    ] {
        let diagnostic = single_diagnostic(source);
        assert!(diagnostic.contains("error[P013]"), "{diagnostic}");
        assert!(diagnostic.contains(&opening), "{source}: {diagnostic}");
    }
}
