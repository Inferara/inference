//! Value-range analysis over a single function body.
//!
//! The analysis computes, for every integer local at every point of a body, a
//! closed interval its value is guaranteed to lie in, and reports two facts
//! the rules read off it:
//!
//! - for every array access whose index is not a bare literal, the interval
//!   the index can take on any run that reaches the access (A056), and
//! - every `assert` whose condition is false on every run that reaches it
//!   (A057).
//!
//! ## Why no control-flow graph
//!
//! Inference's control flow is structured all the way down: `if`/`else`,
//! `loop [cond]`, `break` out of the innermost loop, and `return`, which A003
//! keeps out of loop bodies. There is no `continue` and no `goto`, so the
//! abstract interpreter follows the statement tree directly — an `if` joins
//! its two arms, a loop iterates to a fixpoint at its head, a `break` carries
//! its state to the loop's exit, and a `return` ends its path.
//!
//! ## What a state is
//!
//! A map from local name to the interval that local's value lies in, or no map
//! at all when the point is unreachable. A name with no entry can hold any
//! value of its type, which is what a parameter is at entry and what `@` is.
//! Names identify bindings soundly within one body: the type checker rejects a
//! local that shadows another binding, and a declaration in a sibling block
//! simply rebinds the entry.
//!
//! Only a direct assignment `x = …` can change a scalar local. The language
//! has value semantics — no references, pointers, or globals — so a call never
//! writes a caller's scalar, and an assignment through a field or an element
//! (`s.f = …`, `a[j] = …`) changes no scalar local either. That is what makes
//! "no reassignment between the guard and the use" a consequence of the
//! transfer functions rather than a separate check.
//!
//! ## Where facts come from
//!
//! - Initializers and assignments, evaluated with interval arithmetic that
//!   follows the operator semantics code generation emits: a checked `+`, `-`,
//!   `*` or unary `-` traps on a result its type cannot hold, so every run
//!   that continues has a result inside the type; a `wrapping(...)` one that
//!   can leave the type can be any value of it.
//! - The conditions of `if`, of `loop`, and the left operand of a
//!   short-circuiting `&&`/`||`, which narrow the operands they compare on each
//!   branch.
//!
//! An `assert` is deliberately not a source of facts. It establishes its
//! condition only by halting the program when the condition is false, and
//! the rules built on this analysis exist to make an out-of-range index a path
//! the program handles, not a halt.
//!
//! Everything the analysis cannot reason about — a call's result, a struct
//! field, an array element, a shift of a possibly negative value — is taken to
//! be any value of its type. The analysis over-approximates by construction, so
//! an interval it reports contains every value a run can produce there.
//!
//! ## Results no bound can hold
//!
//! An interval's bounds are [`ConstInt`]s, which hold every value of every
//! integer type but not every result of an operator on two such values:
//! `u128::MAX + 1` and most products of 128-bit values are too large for one.
//! Bound arithmetic therefore yields a [`Span`], whose ends can be infinite, and
//! a span becomes an interval again only by being met with one. An infinite end
//! is never clamped to the last value a `ConstInt` holds: that is `u128`'s own
//! maximum, so the clamped sum of a `wrapping(a + b)` that can wrap would look
//! like one that stays inside the type, and the analysis would report an interval
//! the wrapped value is not in.

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, ExprId, NodeId, StmtId};
use inference_ast::nodes::{ArithMode, Def, Expr, OperatorKind, Stmt, UnaryOperatorKind};
use inference_type_checker::ConstInt;
use inference_type_checker::module_consts::ConstValue;
use inference_type_checker::type_info::{NumberType, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::walker;

/// How many times a loop head is widened before the analysis gives up on the
/// loop's precision and forgets every local the body writes. Widening sends a
/// bound straight to its type's limit, so a loop needs at most two widenings
/// per local it writes; the cap only guards against a state that keeps
/// changing for a reason this bound does not anticipate.
const MAX_LOOP_ITERATIONS: u32 = 64;

/// How many statements one body may execute, across every pass of every loop,
/// before loops stop being iterated. Re-analyzing a nested loop for each pass
/// of the one enclosing it multiplies with the nesting depth, and past this
/// budget each remaining loop is analyzed in a single pass instead.
const STATEMENT_BUDGET: u32 = 100_000;

/// A closed interval of integers. Both ends are always finite, as every integer
/// type's are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Interval {
    pub(crate) lo: ConstInt,
    pub(crate) hi: ConstInt,
}

impl Interval {
    fn exact(value: ConstInt) -> Self {
        Self {
            lo: value,
            hi: value,
        }
    }

    /// Every value `number` can hold.
    pub(crate) fn of_type(number: NumberType) -> Self {
        let (lo, hi) = number.range().into_inner();
        Self { lo, hi }
    }

    fn hull(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    /// The values in both, or `None` when they share none.
    fn meet(self, other: Self) -> Option<Self> {
        let lo = self.lo.max(other.lo);
        let hi = self.hi.min(other.hi);
        (lo <= hi).then_some(Self { lo, hi })
    }

    fn singleton(self) -> Option<ConstInt> {
        (self.lo == self.hi).then_some(self.lo)
    }

    /// The span of `x + offset` for every `x` in `self`.
    fn offset(self, offset: ConstInt) -> Span {
        Span {
            lo: Bound::sum(self.lo, offset),
            hi: Bound::sum(self.hi, offset),
        }
    }

    /// The span of `value - x` for every `x` in `self`.
    fn subtracted_from(self, value: ConstInt) -> Span {
        Span {
            lo: Bound::difference(value, self.hi),
            hi: Bound::difference(value, self.lo),
        }
    }
}

/// One end of an exact result, which can lie past every value [`ConstInt`]
/// holds.
///
/// The variants are declared in numeric order, which is what the derived `Ord`
/// compares by.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Bound {
    /// Less than every value `ConstInt` holds.
    Below,
    At(ConstInt),
    /// Greater than every value `ConstInt` holds.
    Above,
}

impl Bound {
    fn sum(a: ConstInt, b: ConstInt) -> Self {
        // Only two operands of one sign can leave the range, on that sign's side.
        Self::or_past(a.checked_add(b), a.is_negative())
    }

    fn difference(a: ConstInt, b: ConstInt) -> Self {
        Self::sum(a, -b)
    }

    fn product(a: ConstInt, b: ConstInt) -> Self {
        Self::or_past(a.checked_mul(b), a.is_negative() != b.is_negative())
    }

    /// `result`, or the infinity on the side the exact result lies on when it
    /// is one `ConstInt` cannot hold.
    fn or_past(result: Option<ConstInt>, negative: bool) -> Self {
        match result {
            Some(value) => Bound::At(value),
            None if negative => Bound::Below,
            None => Bound::Above,
        }
    }
}

/// The exact result of bound arithmetic, before any type is applied to it.
///
/// Deliberately not an [`Interval`], and never turned into one by clamping an
/// infinite end: see "Results no bound can hold" in the module documentation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Span {
    lo: Bound,
    hi: Bound,
}

impl Span {
    fn less_than(value: ConstInt) -> Self {
        Self {
            lo: Bound::Below,
            hi: Bound::difference(value, ConstInt::from(1_u8)),
        }
    }

    fn at_most(value: ConstInt) -> Self {
        Self {
            lo: Bound::Below,
            hi: Bound::At(value),
        }
    }

    fn greater_than(value: ConstInt) -> Self {
        Self {
            lo: Bound::sum(value, ConstInt::from(1_u8)),
            hi: Bound::Above,
        }
    }

    fn at_least(value: ConstInt) -> Self {
        Self {
            lo: Bound::At(value),
            hi: Bound::Above,
        }
    }

    /// The values in both, or `None` when they share none.
    fn meet(self, interval: Interval) -> Option<Interval> {
        let other = Self::from(interval);
        match (self.lo.max(other.lo), self.hi.min(other.hi)) {
            (Bound::At(lo), Bound::At(hi)) if lo <= hi => Some(Interval { lo, hi }),
            _ => None,
        }
    }

    fn within(self, interval: Interval) -> bool {
        let other = Self::from(interval);
        other.lo <= self.lo && self.hi <= other.hi
    }
}

impl From<Interval> for Span {
    fn from(interval: Interval) -> Self {
        Self {
            lo: Bound::At(interval.lo),
            hi: Bound::At(interval.hi),
        }
    }
}

/// What the analysis established about one array access's index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IndexReach {
    /// No run reaches the access.
    Unreachable,
    /// Every run that reaches the access indexes with a value in this interval.
    Within(Interval),
}

impl IndexReach {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (IndexReach::Unreachable, reach) | (reach, IndexReach::Unreachable) => reach,
            (IndexReach::Within(a), IndexReach::Within(b)) => IndexReach::Within(a.hull(b)),
        }
    }
}

/// The facts [`analyze_body`] establishes about one body.
pub(crate) struct BodyRanges {
    /// Every array access whose index is not a bare number literal, keyed by
    /// the access expression. An access the analysis never met is absent,
    /// which a caller treats as unproven.
    pub(crate) indices: FxHashMap<ExprId, IndexReach>,
    /// Every `assert` statement whose condition is false on every run that
    /// reaches it, in the order the body writes them.
    pub(crate) failing_asserts: Vec<StmtId>,
}

/// Runs the analysis over the body `body` and returns what it established.
pub(crate) fn analyze_body(ctx: &TypedContext, body: BlockId) -> BodyRanges {
    let mut interpreter = Interpreter {
        ctx,
        arena: ctx.arena(),
        recording: true,
        budget: STATEMENT_BUDGET,
        breaks: Vec::new(),
        indices: FxHashMap::default(),
        failing_asserts: Vec::new(),
    };
    interpreter.exec_block(Some(Env::default()), body);
    BodyRanges {
        indices: interpreter.indices,
        failing_asserts: interpreter.failing_asserts,
    }
}

/// An integer local's type and the interval its value lies in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Tracked {
    number: NumberType,
    range: Interval,
}

/// The locals whose value the analysis knows something about. A local with no
/// entry can hold any value of its type.
type Env = FxHashMap<String, Tracked>;

/// A program point's state: `None` when no run reaches it.
type State = Option<Env>;

/// The least state both `a` and `b` are contained in.
fn join(a: State, b: State) -> State {
    match (a, b) {
        (None, state) | (state, None) => state,
        (Some(a), Some(b)) => Some(join_env(&a, &b)),
    }
}

/// A name only one side knows about can hold any value on the other, so it is
/// dropped rather than kept at the side's interval.
fn join_env(a: &Env, b: &Env) -> Env {
    a.iter()
        .filter_map(|(name, left)| {
            let right = b.get(name)?;
            Some((
                name.clone(),
                Tracked {
                    number: left.number,
                    range: left.range.hull(right.range),
                },
            ))
        })
        .collect()
}

/// Widens a loop head: a bound that moved since the previous head goes
/// straight to its type's limit, so the iteration terminates.
fn widen(old: &Env, new: &Env) -> Env {
    new.iter()
        .filter_map(|(name, next)| {
            let previous = old.get(name)?;
            let full = Interval::of_type(next.number);
            let lo = if next.range.lo < previous.range.lo {
                full.lo
            } else {
                previous.range.lo
            };
            let hi = if next.range.hi > previous.range.hi {
                full.hi
            } else {
                previous.range.hi
            };
            Some((
                name.clone(),
                Tracked {
                    number: next.number,
                    range: Interval { lo, hi },
                },
            ))
        })
        .collect()
}

/// A comparison, normalized so that it is the relation that holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Relation {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Relation {
    /// The relation `op` states when it evaluates to `truth`, or `None` when
    /// `op` is not a comparison.
    fn of(op: &OperatorKind, truth: bool) -> Option<Self> {
        let relation = match op {
            OperatorKind::Lt => Relation::Lt,
            OperatorKind::Le => Relation::Le,
            OperatorKind::Gt => Relation::Gt,
            OperatorKind::Ge => Relation::Ge,
            OperatorKind::Eq => Relation::Eq,
            OperatorKind::Ne => Relation::Ne,
            _ => return None,
        };
        Some(if truth { relation } else { relation.negated() })
    }

    fn negated(self) -> Self {
        match self {
            Relation::Lt => Relation::Ge,
            Relation::Le => Relation::Gt,
            Relation::Gt => Relation::Le,
            Relation::Ge => Relation::Lt,
            Relation::Eq => Relation::Ne,
            Relation::Ne => Relation::Eq,
        }
    }

    /// The intervals the two operands can lie in on a run where the relation
    /// holds between them, or `None` when no pair of values satisfies it.
    fn narrow(self, left: Interval, right: Interval) -> Option<(Interval, Interval)> {
        let (left_bound, right_bound) = match self {
            Relation::Lt => (Span::less_than(right.hi), Span::greater_than(left.lo)),
            Relation::Le => (Span::at_most(right.hi), Span::at_least(left.lo)),
            Relation::Gt => (Span::greater_than(right.lo), Span::less_than(left.hi)),
            Relation::Ge => (Span::at_least(right.lo), Span::at_most(left.hi)),
            Relation::Eq => (Span::from(right), Span::from(left)),
            Relation::Ne => return Some((excluding(left, right)?, excluding(right, left)?)),
        };
        Some((left_bound.meet(left)?, right_bound.meet(right)?))
    }
}

/// `values` without the one value `excluded` holds, when it holds exactly one
/// and that value is an endpoint of `values`; otherwise `values` unchanged.
/// `None` when `values` is that single excluded value.
fn excluding(values: Interval, excluded: Interval) -> Option<Interval> {
    let Some(value) = excluded.singleton() else {
        return Some(values);
    };
    if values.lo == value {
        Span::greater_than(value).meet(values)
    } else if values.hi == value {
        Span::less_than(value).meet(values)
    } else {
        Some(values)
    }
}

/// The result of a checked or wrapping `+`, `-`, `*`, unary `-` or `as` whose
/// exact result lies in `exact`, at a type holding `full`.
///
/// A conversion's exact result is its operand's value, so the same answer
/// serves it: kept when the target holds it, trapped or wrapped otherwise.
///
/// A checked operator traps on a result outside the type, so every run that
/// continues has a result inside it; `None` when every result traps. A
/// wrapping one that can leave the type can wrap to any value of it.
fn arithmetic_result(exact: Span, full: Interval, mode: ArithMode) -> Option<Interval> {
    match mode {
        ArithMode::Checked => exact.meet(full),
        ArithMode::Wrapping if exact.within(full) => exact.meet(full),
        ArithMode::Wrapping => Some(full),
    }
}

/// The smallest span holding every value of `f` at the four corners of
/// `left` × `right`, or `None` when `f` has no value at one of them.
fn corners(
    left: Interval,
    right: Interval,
    f: impl Fn(ConstInt, ConstInt) -> Option<Bound>,
) -> Option<Span> {
    let values = [
        f(left.lo, right.lo)?,
        f(left.lo, right.hi)?,
        f(left.hi, right.lo)?,
        f(left.hi, right.hi)?,
    ];
    Some(Span {
        lo: *values.iter().min()?,
        hi: *values.iter().max()?,
    })
}

struct Interpreter<'a> {
    ctx: &'a TypedContext,
    arena: &'a AstArena,
    /// Whether facts are being recorded. Off while a loop head is iterated to
    /// its fixpoint, whose intermediate states are not yet sound for the body;
    /// on for the one pass over the body from the stable head.
    recording: bool,
    /// Statements left before loops are analyzed in a single pass.
    budget: u32,
    /// For each enclosing loop, the join of the states its `break`s leave it
    /// in during the current pass.
    breaks: Vec<State>,
    indices: FxHashMap<ExprId, IndexReach>,
    failing_asserts: Vec<StmtId>,
}

impl Interpreter<'_> {
    fn exec_block(&mut self, state: State, block: BlockId) -> State {
        let arena = self.arena;
        arena[block]
            .stmts
            .iter()
            .fold(state, |state, &stmt| self.exec_stmt(state, stmt))
    }

    fn exec_stmt(&mut self, state: State, stmt_id: StmtId) -> State {
        self.budget = self.budget.saturating_sub(1);
        let arena = self.arena;
        match &arena[stmt_id].kind {
            Stmt::Block(block) => self.exec_block(state, *block),
            Stmt::Expr(expr) => {
                self.visit(*expr, &state, ArithMode::DEFAULT);
                state
            }
            Stmt::VarDef { name, value, .. } => {
                let range = value.and_then(|value| self.evaluate(value, &state));
                self.bind(state, &arena[*name].name, NodeId::Stmt(stmt_id), range)
            }
            Stmt::ConstDef(def_id) => {
                let Def::Constant { name, value, .. } = &arena[*def_id].kind else {
                    return state;
                };
                let range = self.evaluate(*value, &state);
                self.bind(state, &arena[*name].name, NodeId::Stmt(stmt_id), range)
            }
            Stmt::Assign { left, right } => {
                let target = if let Expr::Identifier(ident) = &arena[*left].kind {
                    Some(&arena[*ident].name)
                } else {
                    self.visit(*left, &state, ArithMode::DEFAULT);
                    None
                };
                let range = self.evaluate(*right, &state);
                match target {
                    Some(name) => self.bind(state, name, NodeId::Expr(*left), range),
                    None => state,
                }
            }
            Stmt::Return { expr } => {
                self.visit(*expr, &state, ArithMode::DEFAULT);
                None
            }
            Stmt::Break => {
                if let Some(exit) = self.breaks.last_mut() {
                    *exit = join(exit.take(), state);
                }
                None
            }
            Stmt::Assert { expr } => {
                self.visit(*expr, &state, ArithMode::DEFAULT);
                if self.recording
                    && state.is_some()
                    && self
                        .refine(state.clone(), *expr, true, ArithMode::DEFAULT)
                        .is_none()
                {
                    self.failing_asserts.push(stmt_id);
                }
                state
            }
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => {
                self.visit(*condition, &state, ArithMode::DEFAULT);
                let taken = self.refine(state.clone(), *condition, true, ArithMode::DEFAULT);
                let skipped = self.refine(state, *condition, false, ArithMode::DEFAULT);
                let after_then = self.exec_block(taken, *then_block);
                let after_else = match else_block {
                    Some(block) => self.exec_block(skipped, *block),
                    None => skipped,
                };
                join(after_then, after_else)
            }
            Stmt::Loop { condition, body } => self.exec_loop(state, *condition, *body),
        }
    }

    /// Visits `expr` and returns the interval its value lies in.
    fn evaluate(&mut self, expr: ExprId, state: &State) -> Option<Interval> {
        self.visit(expr, state, ArithMode::DEFAULT);
        self.value_of(expr, state.as_ref()?, ArithMode::DEFAULT)
    }

    /// `state` with the local `name`, typed at `typed_node`, holding a value in
    /// `range` — or forgotten, when it is not an integer.
    fn bind(&self, state: State, name: &str, typed_node: NodeId, range: Option<Interval>) -> State {
        let mut env = state?;
        match self.integer_type_of(typed_node) {
            Some(number) => {
                let full = Interval::of_type(number);
                let range = range.and_then(|range| range.meet(full)).unwrap_or(full);
                env.insert(name.to_string(), Tracked { number, range });
            }
            None => {
                env.remove(name);
            }
        }
        Some(env)
    }

    fn exec_loop(&mut self, state: State, condition: Option<ExprId>, body: BlockId) -> State {
        let Some(entry) = state else {
            // Nothing reaches the loop; one pass records every access in it as
            // unreachable.
            self.loop_pass(None, condition, body);
            return None;
        };
        let recording = std::mem::replace(&mut self.recording, false);
        let mut head = entry;
        let mut iterations = 0;
        loop {
            if self.budget == 0 || iterations == MAX_LOOP_ITERATIONS {
                head = self.havoc(head, body);
                break;
            }
            let (back_edge, _) = self.loop_pass(Some(head.clone()), condition, body);
            let next = match back_edge {
                Some(back_edge) => widen(&head, &join_env(&head, &back_edge)),
                None => head.clone(),
            };
            if next == head {
                break;
            }
            head = next;
            iterations += 1;
        }
        self.recording = recording;
        let (_, breaks) = self.loop_pass(Some(head.clone()), condition, body);
        let exhausted = match condition {
            Some(condition) => self.refine(Some(head), condition, false, ArithMode::DEFAULT),
            None => None,
        };
        join(exhausted, breaks)
    }

    /// One pass over a loop from `head`: the condition is evaluated there and
    /// narrows the state the body starts in. Returns the state the body falls
    /// through to the next iteration in, and the join of its `break`s.
    fn loop_pass(
        &mut self,
        head: State,
        condition: Option<ExprId>,
        body: BlockId,
    ) -> (State, State) {
        let entry = match condition {
            Some(condition) => {
                self.visit(condition, &head, ArithMode::DEFAULT);
                self.refine(head, condition, true, ArithMode::DEFAULT)
            }
            None => head,
        };
        self.breaks.push(None);
        let back_edge = self.exec_block(entry, body);
        let breaks = self.breaks.pop().flatten();
        (back_edge, breaks)
    }

    /// `head` without every local `body` declares or assigns.
    ///
    /// A head that knows nothing about the locals a body writes is a fixpoint
    /// by construction: every other local only narrows on the way through the
    /// body, so the back edge cannot widen the head. This is the single-pass
    /// fallback for a loop the analysis stops iterating.
    fn havoc(&self, mut head: Env, body: BlockId) -> Env {
        let arena = self.arena;
        let mut written = FxHashSet::default();
        walker::walk_block_stmts(arena, body, &mut |stmt_id| match &arena[stmt_id].kind {
            Stmt::VarDef { name, .. } => {
                written.insert(arena[*name].name.clone());
            }
            Stmt::ConstDef(def_id) => {
                if let Def::Constant { name, .. } = &arena[*def_id].kind {
                    written.insert(arena[*name].name.clone());
                }
            }
            Stmt::Assign { left, .. } => {
                if let Expr::Identifier(ident) = &arena[*left].kind {
                    written.insert(arena[*ident].name.clone());
                }
            }
            _ => {}
        });
        head.retain(|name, _| !written.contains(name));
        head
    }

    /// Walks `expr` in evaluation order, recording each array access's index
    /// interval under the state that reaches it. The right operand of `&&`
    /// runs only where the left one held, and that of `||` only where it did
    /// not, so each is visited under the state its left operand leaves.
    fn visit(&mut self, expr: ExprId, state: &State, mode: ArithMode) {
        let arena = self.arena;
        match &arena[expr].kind {
            Expr::ArithMode { mode, expr } => self.visit(*expr, state, *mode),
            Expr::Binary { left, right, op }
                if matches!(op, OperatorKind::And | OperatorKind::Or) =>
            {
                self.visit(*left, state, mode);
                let reached =
                    self.refine(state.clone(), *left, matches!(op, OperatorKind::And), mode);
                self.visit(*right, &reached, mode);
            }
            Expr::ArrayIndexAccess { array, index } => {
                self.visit(*array, state, mode);
                self.visit(*index, state, mode);
                if self.recording && !matches!(arena[*index].kind, Expr::NumberLiteral { .. }) {
                    let reach = match state {
                        None => Some(IndexReach::Unreachable),
                        Some(env) => self.value_of(*index, env, mode).map(IndexReach::Within),
                    };
                    if let Some(reach) = reach {
                        self.indices
                            .entry(expr)
                            .and_modify(|known| *known = known.join(reach))
                            .or_insert(reach);
                    }
                }
            }
            _ => walker::expr_children(arena, expr, &mut |child| self.visit(child, state, mode)),
        }
    }

    /// The interval `expr`'s value lies in on every run reaching it in `env`,
    /// or `None` when `expr` is not an integer.
    fn value_of(&self, expr: ExprId, env: &Env, mode: ArithMode) -> Option<Interval> {
        let number = self.integer_type_of(NodeId::Expr(expr))?;
        let full = Interval::of_type(number);
        let arena = self.arena;
        let value = match &arena[expr].kind {
            Expr::NumberLiteral { value } => ConstInt::parse(value).map(Interval::exact),
            // A module constant is one value on every run, which the type
            // checker has already computed; a local of the same name shadows
            // it, which name resolution has already decided by recording no
            // constant for the identifier.
            Expr::Identifier(_) | Expr::TypeMemberAccess { .. }
                if self.ctx.module_const_ref(expr).is_some() =>
            {
                self.module_const_interval(expr)
            }
            Expr::Identifier(ident) => env.get(&arena[*ident].name).map(|tracked| tracked.range),
            Expr::Parenthesized { expr } => self.value_of(*expr, env, mode),
            Expr::ArithMode { mode, expr } => self.value_of(*expr, env, *mode),
            Expr::PrefixUnary {
                op: UnaryOperatorKind::Neg,
                expr,
            } => {
                let operand = self.value_of(*expr, env, mode)?;
                arithmetic_result(operand.subtracted_from(ConstInt::ZERO), full, mode)
            }
            Expr::Binary { left, right, op } => {
                let left = self.value_of(*left, env, mode)?;
                let right = self.value_of(*right, env, mode)?;
                binary_value(op, left, right, number, mode)
            }
            // The operand's interval is computed at the operand's own type, and
            // the conversion keeps every value the target holds. A checked one
            // traps on the rest, so a run that continues has a value inside the
            // target; a wrapping one can reinterpret them as any value of it.
            Expr::Cast { expr, .. } => self
                .value_of(*expr, env, mode)
                .and_then(|operand| arithmetic_result(operand.into(), full, mode)),
            _ => None,
        };
        Some(value.and_then(|value| value.meet(full)).unwrap_or(full))
    }

    /// `state` narrowed to the runs on which `condition` evaluates to `truth`;
    /// `None` when there are none.
    fn refine(&self, state: State, condition: ExprId, truth: bool, mode: ArithMode) -> State {
        let env = state?;
        let arena = self.arena;
        match &arena[condition].kind {
            Expr::Parenthesized { expr } => self.refine(Some(env), *expr, truth, mode),
            Expr::ArithMode { mode, expr } => self.refine(Some(env), *expr, truth, *mode),
            Expr::BoolLiteral { value } => (*value == truth).then_some(env),
            Expr::PrefixUnary {
                op: UnaryOperatorKind::Not,
                expr,
            } => self.refine(Some(env), *expr, !truth, mode),
            Expr::Binary { left, right, op } => match (op, truth) {
                (OperatorKind::And, true) | (OperatorKind::Or, false) => {
                    let after_left = self.refine(Some(env), *left, truth, mode);
                    self.refine(after_left, *right, truth, mode)
                }
                (OperatorKind::And, false) | (OperatorKind::Or, true) => {
                    let decided = self.refine(Some(env.clone()), *left, truth, mode);
                    let undecided = self.refine(Some(env), *left, !truth, mode);
                    join(decided, self.refine(undecided, *right, truth, mode))
                }
                _ => match Relation::of(op, truth) {
                    Some(relation) => self.refine_comparison(env, *left, *right, relation, mode),
                    None => Some(env),
                },
            },
            _ => Some(env),
        }
    }

    fn refine_comparison(
        &self,
        env: Env,
        left: ExprId,
        right: ExprId,
        relation: Relation,
        mode: ArithMode,
    ) -> State {
        let (Some(left_range), Some(right_range)) = (
            self.value_of(left, &env, mode),
            self.value_of(right, &env, mode),
        ) else {
            return Some(env);
        };
        let (left_range, right_range) = relation.narrow(left_range, right_range)?;
        let env = self.narrow(env, left, left_range, mode)?;
        self.narrow(env, right, right_range, mode)
    }

    /// `env` narrowed so that `expr` evaluates into `target`: a local is
    /// narrowed directly, and a checked `x + c`, `c + x`, `x - c` or `c - x`
    /// with a constant `c` narrows `x` — exact because a checked operator that
    /// did not trap computed the mathematical result. `None` when no value of
    /// the local lands in `target`.
    fn narrow(&self, mut env: Env, expr: ExprId, target: Interval, mode: ArithMode) -> State {
        let arena = self.arena;
        match &arena[expr].kind {
            Expr::Parenthesized { expr } => self.narrow(env, *expr, target, mode),
            Expr::ArithMode { mode, expr } => self.narrow(env, *expr, target, *mode),
            Expr::Identifier(ident) => {
                let Some(number) = self.integer_type_of(NodeId::Expr(expr)) else {
                    return Some(env);
                };
                // A module constant has one value on every run, which no
                // comparison narrows; and it is no local the environment tracks.
                if self.ctx.binding_mutability(expr).is_none()
                    || self.ctx.module_const_ref(expr).is_some()
                {
                    return Some(env);
                }
                let name = &arena[*ident].name;
                let current = env
                    .get(name)
                    .map_or_else(|| Interval::of_type(number), |tracked| tracked.range);
                let range = current.meet(target)?;
                env.insert(name.clone(), Tracked { number, range });
                Some(env)
            }
            Expr::Binary { left, right, op }
                if mode == ArithMode::Checked
                    && matches!(op, OperatorKind::Add | OperatorKind::Sub) =>
            {
                let constant = |operand| {
                    self.value_of(operand, &env, mode)
                        .and_then(Interval::singleton)
                };
                let (operand, exact) = match (op, constant(*left), constant(*right)) {
                    (OperatorKind::Add, _, Some(c)) => (*left, target.offset(-c)),
                    (OperatorKind::Add, Some(c), None) => (*right, target.offset(-c)),
                    (OperatorKind::Sub, _, Some(c)) => (*left, target.offset(c)),
                    (OperatorKind::Sub, Some(c), None) => (*right, target.subtracted_from(c)),
                    _ => return Some(env),
                };
                let Some(number) = self.integer_type_of(NodeId::Expr(operand)) else {
                    return Some(env);
                };
                // The operand is a value of its own type on every run, so an
                // `exact` that shares none with it is a condition no run satisfies.
                let target = exact.meet(Interval::of_type(number))?;
                self.narrow(env, operand, target, mode)
            }
            _ => Some(env),
        }
    }

    /// The exact interval of the integer module constant `expr` names, or
    /// `None` when it names a compound constant or one with no value.
    fn module_const_interval(&self, expr: ExprId) -> Option<Interval> {
        let def_id = self.ctx.module_const_ref(expr)?;
        match self.ctx.module_const_value(def_id)? {
            ConstValue::Int { value, .. } => Some(Interval::exact(*value)),
            _ => None,
        }
    }

    /// The integer type the type checker recorded at `node`, or `None` when it
    /// recorded another type or none.
    fn integer_type_of(&self, node: NodeId) -> Option<NumberType> {
        match self.ctx.get_node_typeinfo(node)?.kind {
            TypeInfoKind::Number(number) => Some(number),
            _ => None,
        }
    }
}

/// The interval of `left op right` at `number` under `mode`, or `None` when
/// the analysis does not model `op` for these operands or when every run traps
/// (the caller then takes the result to be any value of the type).
fn binary_value(
    op: &OperatorKind,
    left: Interval,
    right: Interval,
    number: NumberType,
    mode: ArithMode,
) -> Option<Interval> {
    let full = Interval::of_type(number);
    match op {
        OperatorKind::Add => arithmetic_result(
            Span {
                lo: Bound::sum(left.lo, right.lo),
                hi: Bound::sum(left.hi, right.hi),
            },
            full,
            mode,
        ),
        OperatorKind::Sub => arithmetic_result(
            Span {
                lo: Bound::difference(left.lo, right.hi),
                hi: Bound::difference(left.hi, right.lo),
            },
            full,
            mode,
        ),
        OperatorKind::Mul => {
            let product = corners(left, right, |a, b| Some(Bound::product(a, b)))?;
            arithmetic_result(product, full, mode)
        }
        // Division and remainder truncate toward zero, as `div`/`rem` do, and
        // neither overflows by a positive divisor. Any other divisor may be zero
        // or, for a signed type, the `-1` that overflows the minimum.
        OperatorKind::Div if right.lo > ConstInt::ZERO => {
            corners(left, right, |a, b| a.div_trunc(b).map(Bound::At))?.meet(full)
        }
        OperatorKind::Mod if right.lo > ConstInt::ZERO => {
            let largest = right.hi.checked_sub(ConstInt::from(1_u8))?;
            Some(Interval {
                lo: if left.lo >= ConstInt::ZERO {
                    ConstInt::ZERO
                } else {
                    left.lo.max(-largest)
                },
                hi: if left.hi <= ConstInt::ZERO {
                    ConstInt::ZERO
                } else {
                    left.hi.min(largest)
                },
            })
        }
        // A non-negative operand clears every bit it does not have, so the
        // result lies between zero and that operand.
        OperatorKind::BitAnd => match (left.lo >= ConstInt::ZERO, right.lo >= ConstInt::ZERO) {
            (true, true) => Some(Interval {
                lo: ConstInt::ZERO,
                hi: left.hi.min(right.hi),
            }),
            (true, false) => Some(Interval {
                lo: ConstInt::ZERO,
                hi: left.hi,
            }),
            (false, true) => Some(Interval {
                lo: ConstInt::ZERO,
                hi: right.hi,
            }),
            (false, false) => None,
        },
        OperatorKind::Shr if left.lo >= ConstInt::ZERO => {
            let count = right
                .singleton()
                .and_then(ConstInt::to_u128)
                .and_then(|count| u32::try_from(count).ok())
                .filter(|&count| count < number.bits())?;
            Some(Interval {
                lo: left.lo.shr_at(count, number),
                hi: left.hi.shr_at(count, number),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iv(lo: i128, hi: i128) -> Interval {
        Interval {
            lo: ConstInt::from(lo),
            hi: ConstInt::from(hi),
        }
    }

    /// `lo..=u128::MAX`, whose upper bound no `i128` holds.
    fn from_to_max(lo: u128) -> Interval {
        Interval {
            lo: ConstInt::from(lo),
            hi: ConstInt::from(u128::MAX),
        }
    }

    fn one() -> ConstInt {
        ConstInt::from(1_u8)
    }

    #[test]
    fn a_bound_past_every_value_orders_outside_them() {
        let ascending = [
            Bound::Below,
            Bound::At(ConstInt::MIN),
            Bound::At(-one()),
            Bound::At(ConstInt::ZERO),
            Bound::At(ConstInt::MAX),
            Bound::Above,
        ];
        assert!(ascending.is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn a_sum_or_difference_past_the_ends_is_an_infinity_of_its_sign() {
        let (min, max, zero) = (ConstInt::MIN, ConstInt::MAX, ConstInt::ZERO);
        assert_eq!(Bound::sum(max, zero), Bound::At(max));
        assert_eq!(Bound::sum(max, one()), Bound::Above);
        assert_eq!(Bound::sum(one(), max), Bound::Above);
        assert_eq!(Bound::sum(max, max), Bound::Above);
        assert_eq!(Bound::sum(max, min), Bound::At(zero));
        let top_bit = ConstInt::from(1_u128 << 127);
        assert_eq!(Bound::sum(top_bit, top_bit), Bound::Above);
        assert_eq!(Bound::sum(top_bit, ConstInt::from((1_u128 << 127) - 1)), Bound::At(max));
        assert_eq!(Bound::sum(min, zero), Bound::At(min));
        assert_eq!(Bound::sum(min, -one()), Bound::Below);
        assert_eq!(Bound::sum(min, min), Bound::Below);

        assert_eq!(Bound::difference(min, one()), Bound::Below);
        assert_eq!(Bound::difference(min, max), Bound::Below);
        assert_eq!(Bound::difference(zero, max), Bound::At(min));
        assert_eq!(Bound::difference(zero, min), Bound::At(max));
        assert_eq!(Bound::difference(max, -one()), Bound::Above);
        assert_eq!(Bound::difference(max, min), Bound::Above);
        assert_eq!(Bound::difference(max, max), Bound::At(zero));
    }

    #[test]
    fn a_product_past_the_ends_is_an_infinity_of_its_sign() {
        let (min, max, zero) = (ConstInt::MIN, ConstInt::MAX, ConstInt::ZERO);
        let two = ConstInt::from(2_u8);
        assert_eq!(Bound::product(max, two), Bound::Above);
        let top_bit = ConstInt::from(1_u128 << 127);
        assert_eq!(Bound::product(top_bit, two), Bound::Above);
        assert_eq!(Bound::product(top_bit, -two), Bound::Below);
        assert_eq!(Bound::product(top_bit, one()), Bound::At(top_bit));
        assert_eq!(Bound::product(min, -two), Bound::Above);
        assert_eq!(Bound::product(min, min), Bound::Above);
        assert_eq!(Bound::product(max, -two), Bound::Below);
        assert_eq!(Bound::product(two, min), Bound::Below);
        assert_eq!(Bound::product(max, -one()), Bound::At(min));
        assert_eq!(Bound::product(min, zero), Bound::At(zero));
    }

    #[test]
    fn shifting_an_interval_past_the_ends_keeps_the_end_that_still_fits() {
        let last = ConstInt::from(u128::MAX);
        assert_eq!(
            from_to_max(3).offset(ConstInt::from(5_u8)),
            Span {
                lo: Bound::At(ConstInt::from(8_u8)),
                hi: Bound::Above,
            }
        );
        assert_eq!(
            from_to_max(3).offset(-last),
            Span {
                lo: Bound::At(-ConstInt::from(u128::MAX - 3)),
                hi: Bound::At(ConstInt::ZERO),
            }
        );
        assert_eq!(
            iv(i128::MIN, 1).offset(-last),
            Span {
                lo: Bound::Below,
                hi: Bound::At(-ConstInt::from(u128::MAX - 1)),
            }
        );
        assert_eq!(
            iv(i128::MIN, 1).subtracted_from(last),
            Span {
                lo: Bound::At(ConstInt::from(u128::MAX - 1)),
                hi: Bound::Above,
            }
        );
    }

    #[test]
    fn a_strict_comparison_with_the_last_value_leaves_the_range() {
        let (min, max) = (ConstInt::MIN, ConstInt::MAX);
        assert_eq!(Span::greater_than(max).lo, Bound::Above);
        assert_eq!(Span::less_than(min).hi, Bound::Below);
        assert_eq!(Span::at_least(max).lo, Bound::At(max));
        assert_eq!(Span::at_most(min).hi, Bound::At(min));
        assert_eq!(
            Span::less_than(ConstInt::ZERO),
            Span {
                lo: Bound::Below,
                hi: Bound::At(-one()),
            }
        );
    }

    #[test]
    fn the_widest_types_are_tracked_at_their_whole_range() {
        assert_eq!(
            Interval::of_type(NumberType::U64),
            iv(0, i128::from(u64::MAX))
        );
        assert_eq!(
            Interval::of_type(NumberType::I64),
            iv(i128::from(i64::MIN), i128::from(i64::MAX))
        );
        assert_eq!(Interval::of_type(NumberType::U128), from_to_max(0));
        assert_eq!(
            Interval::of_type(NumberType::I128),
            iv(i128::MIN, i128::MAX)
        );
    }

    #[test]
    fn a_span_meets_an_interval_at_its_finite_part() {
        let span = |lo, hi| Span { lo, hi };
        let at = |value: i128| Bound::At(ConstInt::from(value));
        let everything = span(Bound::Below, Bound::Above);
        assert_eq!(everything.meet(iv(-3, 5)), Some(iv(-3, 5)));
        assert_eq!(everything.meet(from_to_max(0)), Some(from_to_max(0)));
        assert_eq!(span(at(2), Bound::Above).meet(iv(-3, 5)), Some(iv(2, 5)));
        assert_eq!(span(Bound::Below, at(2)).meet(iv(-3, 5)), Some(iv(-3, 2)));
        assert_eq!(span(at(6), Bound::Above).meet(iv(-3, 5)), None);

        let past_the_end = span(Bound::Above, Bound::Above);
        let past_the_start = span(Bound::Below, Bound::Below);
        let widest = Interval {
            lo: ConstInt::MIN,
            hi: ConstInt::MAX,
        };
        assert_eq!(past_the_end.meet(widest), None);
        assert_eq!(past_the_start.meet(widest), None);
    }

    #[test]
    fn a_span_with_an_infinite_end_is_within_no_interval() {
        let widest = Interval {
            lo: ConstInt::MIN,
            hi: ConstInt::MAX,
        };
        assert!(Span::from(widest).within(widest));
        assert!(!Span::at_least(ConstInt::MIN).within(widest));
        assert!(!Span::at_most(ConstInt::MAX).within(widest));
    }

    #[test]
    fn checked_arithmetic_keeps_the_runs_that_do_not_trap() {
        let full = Interval::of_type(NumberType::I8);
        assert_eq!(
            arithmetic_result(iv(100, 200).into(), full, ArithMode::Checked),
            Some(iv(100, 127))
        );
        assert_eq!(
            arithmetic_result(iv(128, 200).into(), full, ArithMode::Checked),
            None
        );
    }

    #[test]
    fn wrapping_arithmetic_that_can_leave_the_type_is_any_value() {
        let full = Interval::of_type(NumberType::I8);
        assert_eq!(
            arithmetic_result(iv(100, 128).into(), full, ArithMode::Wrapping),
            Some(full)
        );
        assert_eq!(
            arithmetic_result(iv(100, 127).into(), full, ArithMode::Wrapping),
            Some(iv(100, 127))
        );
    }

    /// A `u128` sum past `ConstInt::MAX` is past the type as well. Were it
    /// clamped to that value it would end at the type's own maximum, and the
    /// wrapping sum would be reported as `11..` although it can be zero.
    #[test]
    fn a_wrapping_result_past_every_bound_is_any_value() {
        let wrapping = |op: OperatorKind, left, right, number| {
            binary_value(&op, left, right, number, ArithMode::Wrapping)
        };
        let u128_full = Interval::of_type(NumberType::U128);
        assert_eq!(
            wrapping(
                OperatorKind::Add,
                from_to_max(10),
                iv(1, 1),
                NumberType::U128,
            ),
            Some(u128_full)
        );
        assert_eq!(
            wrapping(
                OperatorKind::Mul,
                from_to_max(10),
                iv(2, 2),
                NumberType::U128,
            ),
            Some(u128_full)
        );
        assert_eq!(
            wrapping(OperatorKind::Sub, iv(0, 9), iv(1, 1), NumberType::U128),
            Some(u128_full)
        );
        let i128_full = Interval::of_type(NumberType::I128);
        assert_eq!(
            wrapping(OperatorKind::Mul, i128_full, iv(4, 4), NumberType::I128),
            Some(i128_full)
        );
        assert_eq!(
            wrapping(OperatorKind::Add, iv(0, 9), iv(1, 1), NumberType::U128),
            Some(iv(1, 10)),
            "a sum that cannot leave the type keeps its interval"
        );
    }

    #[test]
    fn a_checked_result_past_every_bound_keeps_the_runs_that_do_not_trap() {
        let checked = |op: OperatorKind, left, right, number| {
            binary_value(&op, left, right, number, ArithMode::Checked)
        };
        assert_eq!(
            checked(
                OperatorKind::Add,
                from_to_max(10),
                iv(1, 1),
                NumberType::U128,
            ),
            Some(from_to_max(11))
        );
        let last = from_to_max(u128::MAX);
        assert_eq!(
            checked(OperatorKind::Add, last, iv(1, 1), NumberType::U128),
            None
        );
        assert_eq!(
            checked(OperatorKind::Mul, last, last, NumberType::U128),
            None
        );
        assert_eq!(
            checked(
                OperatorKind::Mul,
                iv(i128::MIN, -4),
                iv(4, 4),
                NumberType::I128,
            ),
            Some(iv(i128::MIN, -16))
        );
    }

    /// An overflowing corner is an infinity, so the corners that do not
    /// overflow still bound the product.
    #[test]
    fn a_product_keeps_the_bound_that_does_not_overflow() {
        let square = |values, number| {
            binary_value(
                &OperatorKind::Mul,
                values,
                values,
                number,
                ArithMode::Checked,
            )
        };
        assert_eq!(
            square(from_to_max(1024), NumberType::U128),
            Some(from_to_max(1024 * 1024))
        );
        let u64_max = i128::from(u64::MAX);
        assert_eq!(
            square(iv(1024, u64_max), NumberType::U64),
            Some(iv(1024 * 1024, u64_max))
        );
        let i128_full = Interval::of_type(NumberType::I128);
        assert_eq!(square(i128_full, NumberType::I128), Some(i128_full));
    }

    /// Holds [`binary_value`] against Rust's own arithmetic: for every pair of
    /// intervals between two of `$values`, and every pair of those values inside
    /// them, the result the operator leaves lies in the interval computed for it.
    macro_rules! assert_results_are_held {
        ($ty:ty, $number:expr, $values:expr) => {
            let full = Interval::of_type($number);
            let values: &[$ty] = $values;
            let intervals: Vec<(&[$ty], Interval)> = (0..values.len())
                .flat_map(|first| (first..values.len()).map(move |last| &values[first..=last]))
                .map(|held| {
                    let lo = ConstInt::from(held[0]);
                    let hi = ConstInt::from(held[held.len() - 1]);
                    (held, Interval { lo, hi })
                })
                .collect();
            let result = |op: &OperatorKind, mode, x: $ty, y: $ty| match (op, mode) {
                (OperatorKind::Add, ArithMode::Checked) => x.checked_add(y),
                (OperatorKind::Add, ArithMode::Wrapping) => Some(x.wrapping_add(y)),
                (OperatorKind::Sub, ArithMode::Checked) => x.checked_sub(y),
                (OperatorKind::Sub, ArithMode::Wrapping) => Some(x.wrapping_sub(y)),
                (OperatorKind::Mul, ArithMode::Checked) => x.checked_mul(y),
                (OperatorKind::Mul, ArithMode::Wrapping) => Some(x.wrapping_mul(y)),
                (OperatorKind::Div, _) => x.checked_div(y),
                (OperatorKind::Mod, _) => x.checked_rem(y),
                (OperatorKind::BitAnd, _) => Some(x & y),
                (OperatorKind::Shr, _) => u32::try_from(y).ok().and_then(|y| x.checked_shr(y)),
                _ => unreachable!("{op:?} is not checked here"),
            };
            for op in [
                OperatorKind::Add,
                OperatorKind::Sub,
                OperatorKind::Mul,
                OperatorKind::Div,
                OperatorKind::Mod,
                OperatorKind::BitAnd,
                OperatorKind::Shr,
            ] {
                for mode in [ArithMode::Checked, ArithMode::Wrapping] {
                    for &(xs, left) in &intervals {
                        for &(ys, right) in &intervals {
                            let held =
                                binary_value(&op, left, right, $number, mode).unwrap_or(full);
                            for (&x, &y) in xs.iter().flat_map(|x| ys.iter().map(move |y| (x, y))) {
                                if let Some(value) = result(&op, mode, x, y) {
                                    assert!(
                                        Span::from(Interval::exact(value.into())).within(held),
                                        "{mode:?} {x} {op:?} {y} = {value}, outside {held:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        };
    }

    #[test]
    fn a_128_bit_result_is_always_inside_its_interval() {
        assert_results_are_held!(
            u128,
            NumberType::U128,
            &[0, 1, 7, 127, 1 << 64, (1 << 127) - 1, 1 << 127, u128::MAX - 1, u128::MAX]
        );
        assert_results_are_held!(
            i128,
            NumberType::I128,
            &[i128::MIN, i128::MIN + 1, -8, -1, 0, 1, 7, i128::MAX - 1, i128::MAX]
        );
    }

    #[test]
    fn negating_the_least_i128_leaves_the_type() {
        let full = Interval::of_type(NumberType::I128);
        let negated = |values: Interval, mode| {
            arithmetic_result(values.subtracted_from(ConstInt::ZERO), full, mode)
        };
        let from_least = iv(i128::MIN, -5);
        assert_eq!(
            negated(from_least, ArithMode::Checked),
            Some(iv(5, i128::MAX))
        );
        assert_eq!(negated(from_least, ArithMode::Wrapping), Some(full));
        assert_eq!(negated(iv(i128::MIN, i128::MIN), ArithMode::Checked), None);
    }

    #[test]
    fn division_by_a_positive_divisor_truncates_toward_zero() {
        let v = binary_value(
            &OperatorKind::Div,
            iv(-7, 9),
            iv(2, 3),
            NumberType::I32,
            ArithMode::Checked,
        );
        assert_eq!(v, Some(iv(-3, 4)));
        let unknown = binary_value(
            &OperatorKind::Div,
            iv(1, 9),
            iv(0, 3),
            NumberType::I32,
            ArithMode::Checked,
        );
        assert_eq!(unknown, None);
    }

    #[test]
    fn remainder_keeps_the_sign_of_the_dividend() {
        let m = |left| {
            binary_value(
                &OperatorKind::Mod,
                left,
                iv(8, 8),
                NumberType::I32,
                ArithMode::Checked,
            )
        };
        assert_eq!(m(iv(0, 100)), Some(iv(0, 7)));
        assert_eq!(m(iv(-100, 3)), Some(iv(-7, 3)));
        assert_eq!(m(iv(-100, -1)), Some(iv(-7, 0)));
    }

    #[test]
    fn division_and_remainder_reach_the_ends_of_the_128_bit_types() {
        let value = |op: OperatorKind, left, right, number| {
            binary_value(&op, left, right, number, ArithMode::Checked)
        };
        let u128_full = Interval::of_type(NumberType::U128);
        let i128_full = Interval::of_type(NumberType::I128);
        let positive = from_to_max(1);
        assert_eq!(
            value(OperatorKind::Div, u128_full, positive, NumberType::U128),
            Some(u128_full)
        );
        assert_eq!(
            value(OperatorKind::Div, i128_full, iv(2, 2), NumberType::I128),
            Some(iv(i128::MIN / 2, i128::MAX / 2))
        );
        assert_eq!(
            value(OperatorKind::Mod, u128_full, iv(8, 8), NumberType::U128),
            Some(iv(0, 7))
        );
        assert_eq!(
            value(OperatorKind::Mod, u128_full, positive, NumberType::U128),
            Some(Interval {
                lo: ConstInt::ZERO,
                hi: ConstInt::from(u128::MAX - 1),
            })
        );
        assert_eq!(
            value(OperatorKind::Mod, i128_full, iv(8, 8), NumberType::I128),
            Some(iv(-7, 7))
        );
    }

    #[test]
    fn masking_with_a_non_negative_operand_is_bounded_by_it() {
        let v = binary_value(
            &OperatorKind::BitAnd,
            iv(-50, 50),
            iv(7, 7),
            NumberType::I32,
            ArithMode::Checked,
        );
        assert_eq!(v, Some(iv(0, 7)));
        let unknown = binary_value(
            &OperatorKind::BitAnd,
            iv(-50, 50),
            iv(-8, 7),
            NumberType::I32,
            ArithMode::Checked,
        );
        assert_eq!(unknown, None);
    }

    #[test]
    fn right_shift_of_a_non_negative_value_by_a_constant() {
        let v = binary_value(
            &OperatorKind::Shr,
            iv(0, 255),
            iv(4, 4),
            NumberType::U8,
            ArithMode::Checked,
        );
        assert_eq!(v, Some(iv(0, 15)));
        let out_of_width = binary_value(
            &OperatorKind::Shr,
            iv(0, 255),
            iv(8, 8),
            NumberType::U8,
            ArithMode::Checked,
        );
        assert_eq!(out_of_width, None);
    }

    #[test]
    fn right_shift_of_a_128_bit_value_counts_to_its_own_width() {
        let shifted = |values, count, number| {
            binary_value(
                &OperatorKind::Shr,
                values,
                iv(count, count),
                number,
                ArithMode::Checked,
            )
        };
        let full = Interval::of_type(NumberType::U128);
        assert_eq!(shifted(full, 0, NumberType::U128), Some(full));
        assert_eq!(
            shifted(full, 64, NumberType::U128),
            Some(iv(0, i128::from(u64::MAX)))
        );
        assert_eq!(shifted(full, 125, NumberType::U128), Some(iv(0, 7)));
        assert_eq!(shifted(full, 127, NumberType::U128), Some(iv(0, 1)));
        assert_eq!(shifted(full, 128, NumberType::U128), None);
        assert_eq!(shifted(iv(0, 9), -1, NumberType::I128), None);
        assert_eq!(
            shifted(iv(0, i128::MAX), 125, NumberType::I128),
            Some(iv(0, 3))
        );
        assert_eq!(shifted(iv(-1, 9), 1, NumberType::I128), None);
    }

    #[test]
    fn relations_narrow_both_operands() {
        assert_eq!(
            Relation::Lt.narrow(iv(0, 100), iv(5, 8)),
            Some((iv(0, 7), iv(5, 8)))
        );
        assert_eq!(
            Relation::Ge.narrow(iv(-10, 10), iv(0, 0)),
            Some((iv(0, 10), iv(0, 0)))
        );
        assert_eq!(Relation::Lt.narrow(iv(8, 9), iv(0, 8)), None);
        assert_eq!(Relation::Ne.narrow(iv(3, 3), iv(3, 3)), None);
        assert_eq!(
            Relation::Ne.narrow(iv(3, 9), iv(3, 3)),
            Some((iv(4, 9), iv(3, 3)))
        );
    }

    #[test]
    fn relations_narrow_at_the_ends_of_u128() {
        let full = Interval::of_type(NumberType::U128);
        let zero = iv(0, 0);
        let last = from_to_max(u128::MAX);
        let all_but_last = Interval {
            lo: ConstInt::ZERO,
            hi: ConstInt::from(u128::MAX - 1),
        };
        assert_eq!(Relation::Gt.narrow(full, last), None);
        assert_eq!(Relation::Lt.narrow(last, full), None);
        assert_eq!(Relation::Lt.narrow(full, zero), None);
        assert_eq!(Relation::Ge.narrow(full, last), Some((last, last)));
        assert_eq!(Relation::Le.narrow(full, last), Some((full, last)));
        assert_eq!(Relation::Eq.narrow(full, last), Some((last, last)));
        assert_eq!(Relation::Lt.narrow(full, last), Some((all_but_last, last)));
        assert_eq!(Relation::Ne.narrow(full, last), Some((all_but_last, last)));
        assert_eq!(
            Relation::Ne.narrow(full, zero),
            Some((from_to_max(1), zero))
        );
        assert_eq!(Relation::Ne.narrow(last, last), None);
    }

    #[test]
    fn negation_flips_every_relation() {
        for relation in [
            Relation::Lt,
            Relation::Le,
            Relation::Gt,
            Relation::Ge,
            Relation::Eq,
            Relation::Ne,
        ] {
            assert_eq!(relation.negated().negated(), relation);
            assert_ne!(relation.negated(), relation);
        }
    }

    #[test]
    fn widening_sends_a_moving_bound_to_its_type_limit() {
        let tracked = |lo, hi| Tracked {
            number: NumberType::I32,
            range: iv(lo, hi),
        };
        let old: Env = [("i".to_string(), tracked(0, 0))].into_iter().collect();
        let new: Env = [("i".to_string(), tracked(0, 1))].into_iter().collect();
        let widened = widen(&old, &new);
        assert_eq!(widened["i"].range, iv(0, i128::from(i32::MAX)));
    }

    #[test]
    fn widening_a_u128_reaches_the_last_u128() {
        let tracked = |lo, hi| Tracked {
            number: NumberType::U128,
            range: iv(lo, hi),
        };
        let old: Env = [("i".to_string(), tracked(5, 5))].into_iter().collect();
        let new: Env = [("i".to_string(), tracked(5, 6))].into_iter().collect();
        assert_eq!(widen(&old, &new)["i"].range, from_to_max(5));
    }

    #[test]
    fn a_name_one_side_does_not_know_is_dropped_by_join() {
        let tracked = Tracked {
            number: NumberType::I32,
            range: iv(0, 3),
        };
        let a: Env = [("i".to_string(), tracked), ("j".to_string(), tracked)]
            .into_iter()
            .collect();
        let b: Env = [("i".to_string(), tracked)].into_iter().collect();
        let joined = join_env(&a, &b);
        assert!(joined.contains_key("i"));
        assert!(!joined.contains_key("j"));
    }
}
