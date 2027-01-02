//! The specification-body-to-`hassert` translation itself.
//!
//! One [`SpecFnTranslator`] per specification function walks its typed AST and
//! produces a single [`HAssert`] obligation. The scheme is a right-folded
//! statement translator with four modes ([`Mode::Univ`]/[`Mode::UnivLvl`]/
//! [`Mode::Exist`]/[`Mode::Reach`]) and a small term translator that mirrors the
//! WASM operators code generation emits for the same expressions, so the
//! obligation speaks the same numeric language as the compiled body it
//! constrains.
//!
//! ## The one place a term and the body it constrains say different things
//!
//! That mirroring is exact for every operator but the four an arithmetic-mode
//! annotation governs. A term's `+`, `-` and `*` are `Wasm_int.int_add`/
//! `int_sub`/`int_mul` — modular at the operand width, always — because that is
//! the only arithmetic the assertion language has. A compiled `+` whose
//! effective mode is checked traps instead. The divergence is real and cannot
//! be closed here: there is no second operator downstream to translate a
//! checked one to.
//!
//! So the rules are stated rather than papered over. An annotation is refused
//! in any body that becomes a term ([`PCode::P017`], first wording), because
//! both spellings would produce the identical term and whichever the author
//! wrote would vanish. Effective-checked arithmetic is refused in an
//! `exists`/`unique` body (second wording) and so is reaching one through a
//! call ([`PCode::P018`]), because that body *is* reduced and a trap on the
//! reduced path falsifies the claim. What is left — unmarked arithmetic in a
//! `forall` body denoting the wrapping operator — is the divergence itself, and
//! it is documented in `docs/specification-obligations.md` rather than
//! diagnosed, since there is nothing for the author to do differently.
//!
//! ## Alternating quantifiers need a real universal binder
//!
//! A `forall` block nested inside an existential context — an `exists` block, an
//! `assume` block, or a `forall`-kinded `if` branch of one — states a universal
//! claim *under* an existential one. Its statements read universally, but its
//! `@`s cannot take quantifier slots: the downstream judgment quantifies every
//! slot a payload reads, from outside the whole obligation, so a slot here would
//! be bound outside the enclosing `HA_ex` and `∃x. ∀y. P` would silently become
//! `∀y. ∃x. P` — a different and weaker property, and the reason this nesting
//! was rejected before there was a binder to express it.
//!
//! [`Mode::UnivLvl`] is that combination: universal statement semantics on the
//! level channel, wrapped in [`HAssert::All`]. Its typing guards name
//! [`HTerm::LVar`]s, which is why they must be discharged inside their own
//! binder — a `T_lvar` written outside its quantifier names nothing, and the
//! downstream strictification would collapse the guard rather than reject it,
//! quietly hardening the obligation. Both channels that carry a guard keep it
//! inside: the named form pushes it through the guard channel, whose `all` wrap
//! encloses the translation that drains it, while the anonymous call-argument
//! form carries it on the binder itself.
//!
//! ## Reachability bodies read their choices from the frame
//!
//! An `exists`/`unique`-quantified body translates in [`Mode::Reach`], whose
//! statement semantics are those of [`Mode::Exist`] (an `assume` block is a
//! conjunct, an `if` a strict disjunction of guarded conjunctions) but whose
//! `@` handling is entirely different: the downstream judgment runs the
//! compiled body and quantifies the hidden trailing choice *parameters* code
//! generation appended for each scalar `@`, so the payload binds each `@` to
//! the [`HTerm::Local`] slot of its own choice parameter — no `HA_ex` binder
//! (the predicate already quantifies the choices operationally; a binder would
//! double-quantify and detach the payload from the frame) and no
//! `HA_has_type` slot guard (the payload denotes against the *real* reached
//! frame, where every slot carries its runtime type; the guard discipline
//! below targets `ValidSpec`'s unconstrained valuations). Both the compiled
//! body and this translator read the same choice plan, keyed by `ExprId`, so a
//! payload slot index equals the frame index of the same choice by
//! construction rather than by parallel counting. `HA_ex` still appears in
//! reachability payloads, but only for short-circuit witnesses, whose
//! machinery is mode-independent.
//!
//! ## Logical variables carry levels, not indices, until the end
//!
//! While a tree is under construction every [`HTerm::LVar`] stores an *absolute
//! binder level* (counted from the outside), not a de Bruijn index. A single
//! [`lower_assert`] pass then rewrites each level to the index it
//! has at its own depth. Levels are position-independent, so a pure `let` that
//! captures an `HA_ex`-bound variable (a prover-chosen `@` or a pinned witness)
//! and is used further inside more binders needs no re-indexing at its use site
//! — the final pass alone resolves it. This is what keeps
//! `exists { let a = @; let t = a + 1; let b = @; assert(b > t); }` correct
//! without shifting already-built subterms.
//!
//! ## Universal slots state their own typing
//!
//! wasm-verifier's `ValidSpec` evaluates an obligation through a strong-Kleene
//! strictification (`Assertions.ktrue`) over valuations it constrains in no way,
//! so a slot readout may simply fail to denote. A payload that reads a universal
//! slot is dischargeable only when it says so itself, which is why every slot
//! introduction — a scalar parameter, `let x: T = @`, a `@` in call-argument
//! position — records a pending `HA_has_type (T_local i) T_i32`/`T_i64` guard
//! that the next *structural* statement in the same block discharges as the
//! antecedent of its own claim. `T_local` is prover-uncontrolled and bears no
//! `T_app`, so such an antecedent is honestly refutable rather than a vacuous
//! escape: where the slot is undefined or mis-typed the guard is refuted, and
//! everywhere else it hands the proof the value together with its typing. A body
//! that introduces no slot is untouched — its antecedent is `⊤`, which
//! [`HAssert::imp`] absorbs (issue #353).
//!
//! ## A narrow scalar also states the domain it was declared over
//!
//! A typing guard names only the machine class a readout rides in, and `u8`,
//! `u16`, `i8`, `i16`, `bool` and an enum tag all ride `i32`. Stated alone it
//! leaves the downstream valuation free to pick values the declaration forbids:
//! a property that holds of every `u8` is unprovable at `300`, and its
//! existential mirror — a witness the program could never draw — discharges
//! while saying nothing. Every scalar introduction therefore states the *set*
//! its declaration admits beside the class it rides in ([`ScalarDomain`]), and
//! that set is the one code generation's normalization of a draw produces
//! (`emit_uzumaki_domain_constraint`, whose table this one is paired with), so
//! the obligation and the compiled body it constrains speak about the same
//! values. Only the *sets* pair: the instruction that realizes one differs by
//! row — a mask for the zero-extending widths and `bool`, a `shl`/`shr_s` pair
//! for the sign-extending ones, and an `i32.rem_u N` for an enum tag.
//!
//! **The polarity belongs to the quantifier, not to the constraint.** Under
//! universal quantification the domain joins the width guard as an `Himpl`
//! antecedent: it narrows what the claim has to cover. Under existential
//! quantification it is an `HA_and` conjunct *inside* the binder: it bounds the
//! witness. That asymmetry is the one place a mechanical copy from one position
//! to the other is silently unsound — an `Himpl` beneath an `HA_ex` lets the
//! prover choose a value that refutes the antecedent and discharge the
//! obligation without ever meeting the payload. [`quantify`] holds the decision
//! so that no introduction site has to restate it, and an existential domain
//! bound is dropped there, like any binder definition, when the body never reads
//! the variable — a bound nothing reads would turn an obligation that claims
//! nothing into a trivially true one and hide it from [`PCode::P010`].
//!
//! ## An aggregate is its ordered scalar leaves
//!
//! There is no aggregate *term*. An aggregate introduction — a compound `@`, a
//! compound parameter, an array or struct literal, a call's result, a copy of
//! one — is translated to a shape-preserving tree ([`AggValue`]) whose leaves
//! are ordinary scalar terms, and every field or constant-index read selects a
//! child of that tree at translation time. Nothing about the aggregate survives
//! into the obligation except the leaves the claim actually mentions, and the
//! guards over all of them.
//!
//! **Enumeration order** is arrays row-major and struct fields in
//! `compute_struct_field_layout` order, recursing — the order the runtime
//! unrolling of a compound `@` uses, over the shapes both sides support
//! (arrays of scalars at any rank; structs whose fields are scalars or
//! one-dimensional scalar arrays). **Allocation order** is parameters first in
//! declaration order, then each `@` in binding order, one slot per scalar leaf.
//! Those two rules together fix every `T_local` index in the emitted payload,
//! and the indices are user-visible the moment a proof fails, so they are part
//! of the contract rather than an implementation detail.
//!
//! In a universal payload a hypothesis is pushed for *every* leaf, including
//! leaves the claim never reads. They are antecedents, so extra ones only
//! weaken the obligation, and uniformity beats a use analysis that would make
//! the slot numbering depend on what the body happens to mention. The cost is
//! real and worth knowing: an N-leaf aggregate puts N hypotheses in front of
//! every obligation of its function. A literal's leaves are constants that
//! neither bind nor guard.
//!
//! A leaf states the same hypothesis its declared element or field type would
//! state as a scalar, which is why [`AggShape`] carries a leaf's value domain
//! beside its numeric class: the declared type is out of reach by the time a
//! leaf is materialized, and a `u8` element quantified over the whole `i32`
//! class would make `a[0] > 255` provable at a value the program can never
//! draw. An existential leaf states the same two things — its class and its
//! declared bound — as conjuncts inside its own binder, wherever the claim
//! reads it: the prover picks a witness from every value there is, so the
//! class has to be demanded of it rather than assumed.
//!
//! A rejected introduction still advances the slot counter — one slot for a
//! refused non-scalar parameter, the full leaf count for an aggregate over the
//! budget — so a diagnostic never shifts the slot numbers of the declarations
//! after it.
//!
//! For `fn f() forall { let a: [i32; 3] = @; assert(a[0] <= a[2]); }` that is
//!
//! ```text
//! Himpl (HA_has_type (T_local 0) T_i32 ∧
//!        HA_has_type (T_local 1) T_i32 ∧
//!        HA_has_type (T_local 2) T_i32)
//!       (T_relop ROI_le (T_local 0) (T_local 2) ≠ 0)
//! ```
//!
//! — three slots for the three leaves, guarded together because the guards drain
//! at the first structural statement, and the claim reading slots 0 and 2 while
//! slot 1 is quantified and unread.
//!
//! (Emitted output is one line; the layout above is this comment's.)
//!
//! The size of that expansion is what [`SPEC_FN_MAX_QUANTIFIED_LEAVES`] bounds,
//! and it is a per-function running total rather than a per-introduction cap,
//! because the levels of every introduction — guards here, `All` and `Ex`
//! binders elsewhere — nest into one chain.
//!
//! ## A call that takes or returns an aggregate applies the callee's scalar adapters
//!
//! The compiled function takes a struct or an array by address, and stores one it
//! returns through an address the caller hands it. An address is not something an
//! obligation can name. So such a callee is not applied itself: the obligation
//! applies a function code generation adds to the module for it, a *scalar
//! adapter*, which takes every leaf as a parameter of its own, writes the
//! aggregates into its frame, calls the real function and returns one word. With
//! `struct Head { whole: u64; rem: u32; }`, the call `age(h, n)` is
//!
//! ```text
//! T_app "age$result" [h.whole; h.rem; n]
//! ```
//!
//! and `log(h);` is `HA_app_ok "log$call" [h.whole; h.rem]`. A result of several
//! words takes one adapter per word, so `let next: Head = advance(h, n);` binds
//! `next` to the tree
//!
//! ```text
//! next.whole = T_app "advance$result.whole" [h.whole; h.rem; n]
//! next.rem   = T_app "advance$result.rem"   [h.whole; h.rem; n]
//! ```
//!
//! which is read, compared and passed on like any other. Nothing says that the two
//! come from one call, and nothing has to: the function is deterministic, and the
//! adapters of one callee trap on the same arguments, so the components are all
//! defined or all undefined.
//!
//! The leaves come in enumeration order, which is the order the adapter takes them
//! in. A narrow leaf is stored through its declared width, so the callee sees what
//! the source would have stored whatever term stands for it, and one of a result is
//! loaded through its declared width and signedness.
//!
//! Which form a call takes depends on the callee's declaration alone. A function
//! from scalars to a scalar is applied directly, 128-bit parameters included, since
//! two `i64` terms are exactly what it is compiled to take. The adapters asked for are
//! collected on the side ([`AdapterDemand`]); the ones the finished obligations
//! still apply are what code generation emits.
//!
//! ## Short-circuit `&&`/`||` become pinned witnesses
//!
//! The term language is strict: every constructor demands each operand denote,
//! and it has no conditional. Code generation lowers `a && b` to
//! `if a != 0 then b else 0` and `a || b` to `if a != 0 then 1 else b`, so the
//! right operand is evaluated on one arm only. An eager `T_binop` term would
//! therefore demand a value the program never computes, and
//! `x == 0 || 10 / x == 10 / x` — true for every `i32` — would become refutable
//! at `x = 0`.
//!
//! Assertion position never had that problem: `&&`/`||` split into `HA_and`/
//! `Hor`, and neither demands its right conjunct on the arm the source skips.
//! Term position borrows the same escape hatch one layer up. A term-position
//! `&&`/`||` allocates a fresh `HA_ex`-bound *witness* and pins it with a
//! two-armed constraint mirroring the compiled control flow — for `a || b`,
//! `Hor (nz a ∧ v = 1) (eqz a ∧ … ∧ v = b)`. The witness is the operator's
//! term; its constraint is planted where the enclosing statement's atom is
//! wrapped in the binder.
//!
//! Placement follows evaluation. A constraint planted unconditionally is
//! demanded unconditionally, which re-creates the very bug one level up, so the
//! constraints a *right operand of `&&`/`||`* introduces are captured and moved
//! into the arm that evaluates it — in term position and in both assertion
//! polarities alike. Every other operand position is evaluated unconditionally
//! and keeps its constraints pending for the atom. The binder itself always
//! hoists to the atom even when its constraint moved deeper; the one left
//! behind is simply unconstrained, which is sound because the skipped arm never
//! reads it.
//!
//! Witnesses are the reason [`HAssert::Ex`] now appears under [`Mode::Univ`]:
//! before this, a binder could only come from an existential `@`.
//!
//! ## A non-constant index defines its element by cases
//!
//! An aggregate is translated to its ordered scalar leaves, so a *constant*
//! index resolves at translation time — the access is simply that leaf's term.
//! A non-constant index names an element the translation cannot pick, so it
//! borrows the witness machinery one more time: `a[i]` over an `N`-element
//! array is a fresh binder `v` pinned by
//!
//! ```text
//! (i <u N) ∧ ⋀_{c<N} Himpl (i = c) (v = leaf c)
//! ```
//!
//! The range bound is the **first** conjunct — a reader of a failing goal
//! should meet it before the case split — and it is a single *unsigned*
//! comparison, under which a negative index is a huge value, so no lower bound
//! is missing rather than merely omitted.
//!
//! Out of range the definition is unsatisfiable and the enclosing atom is
//! refuted. That is a definedness rule, not a mirror of any runtime check —
//! not because proof mode is unguarded (it emits the same guard Compile mode
//! does), but because no compiled access corresponds to this bound: a
//! `forall`/plain spec function is left out of `mod_funcs`, and the one body
//! kind that is compiled refuses the non-constant index that would produce the
//! bound ([`PCode::P016`]). `a[i]` denotes *the element at index `i`, which
//! exists*, and the constraint saying which element that is exists only where
//! `i` is in range. The alternative — a guarded
//! implication that leaves an out-of-range read vacuously satisfied — would
//! hand back a proof saying nothing about most values of `i`, which is the very
//! thing [`PCode::P010`] rejects elsewhere.
//!
//! Constant steps of an access chain descend eagerly, so `m[1][j]` is a
//! symbolic read of one already-selected row. A chain with two non-constant
//! steps is rejected: the split would be their product, and one obligation
//! carries one such split per chain.
//!
//! ## A 128-bit value is a pair of typed `i64` leaves
//!
//! The term language has one machine word per term, and a `u128`/`i128` is
//! two. A 128-bit value is therefore never a term: it is an
//! [`HWideOperand`] — a pair of `i64` terms, low half first, a constant, or
//! an `i64`/`i32` term extended to 128 bits — and only the flat 128-bit nodes
//! ([`HAssert::WideDef`], [`HAssert::WideDiv`], [`HTerm::WideRel`]) take one.
//! A parameter, a `let x: u128 = @`, and a 128-bit field or element of an
//! aggregate introduction take two slots or levels each, and the leaf budget
//! counts both. Both halves are typed `i64` at every binder and in every
//! universal hypothesis: the verifier's division forms are undefined, and its
//! remainder forms refutable, over a pair whose halves are not `i64` values,
//! so an untyped half would let a prover pick its way past a definition.
//!
//! Every operator result is pinned to a fresh witness pair by its definition
//! — `W_def` for `+ - * & | ^` (and for `-x` as `0 - x`, `~x` as
//! `x ^ (2^128 - 1)`), `W_div_u`/`W_div_s` for `/`, `W_rem_u`/`W_rem_s` with
//! a co-witness pair for `%` — so every operand of every 128-bit node is a
//! leaf, and the obligation grows linearly with the source. The pairs ride
//! the short-circuit witness machinery as *groups*: two levels per pair (four
//! for a remainder), one typing guard per level, and one definition that is
//! kept, with every guard of the group, as soon as the body reads any level of
//! it ([`quantify_group`]). A comparison is `W_true (W_rel …)` — the `nz` of
//! an `i32` truth term, as a one-word comparison is — except an `==` that
//! pins (an existential or reachability `==`) over operands that cannot trap,
//! which is `term_eq` half by half, the strict reading a one-word `==` has
//! there; over one that can, the one atom keeps the trap inside it. A conversion to 128
//! bits is an extension by the source's own signedness; a conversion from 128
//! bits reads the low half and goes on as a conversion from 64 bits would.
//! A 128-bit call argument is its two terms, so an application's arity is the
//! compiled callee's. A 128-bit *result*, which the callee stores through a
//! pointer, is a pair too: one application per half, each of the callee's
//! scalar adapter that returns it (see [`super::adapter`]). Both stay
//! applications wherever the value is read, so an operand that is a call counts
//! as one that can trap.
//!
//! Refused, each tracked under a follow-up issue (#567 for `exists` and
//! `unique`, #568 for the rest): a 128-bit shift ([`PCode::P002`]:
//! the vocabulary has no shift for a pair); a 128-bit `/` or `%` inside a
//! universal `assume`, or a 128-bit operator there over an operand that can
//! trap ([`PCode::P002`]: the pinned definition would sit in a negative
//! position, where its failure to denote refutes the assumption instead of
//! leaving it undefined); any 128-bit value in an `exists`/`unique` body
//! ([`PCode::P004`], once per body: the frame a real run reaches holds the
//! value as two locals reachability translation does not represent); a 128-bit
//! value where a term takes one machine word ([`PCode::P004`]); and any 128-bit
//! expression in a `unique` block ([`PCode::P004`], once per block: the block is
//! read again as the premise of every rival, the other negative position).

use std::rc::Rc;

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, DefId, ExprId, IdentId, StmtId, TypeId};
use inference_ast::nodes::{
    ArgKind, ArithMode, BlockKind, Def, Expr, Location, OperatorKind, Stmt, UnaryOperatorKind,
    file_label,
};
use inference_fn_key::{FnKey, adapter_name, merged_name};
use inference_hassert::{
    HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HTerm, HWideBits, HWideDiv, HWideOp,
    HWideOperand, HWidePair, HWideRel,
};
use inference_type_checker::module_consts::ConstValue;
use inference_type_checker::{ConstInt, ExternIndex, ExternKind};
use inference_type_checker::type_info::{CastKind, NumberType, TypeInfo, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;
use rustc_hash::FxHashMap;

use crate::compiler::{CalleeScope, Compiler, MAX_WASM_PARAMS};
use crate::overflow_guard::ModeSource;
use crate::spec_adapter;

use super::CalleeIndex;
use super::adapter::{AdapterDemand, AdapterRequest, AdapterWord};
use super::diag::{HassertDiagnostic, PCode};
use super::overflow_reach::{GuardReach, GuardReason};
use super::reach::ReachPlan;

/// Polarity of the surrounding quantification.
///
/// A mode answers two independent questions, which is why the predicates below
/// exist rather than bare equality tests: how *statements* read (`assume`, `if`
/// and `==` are universal or existential), and which *channel* a `@` binds
/// through (a `T_local` slot, a `T_lvar` level, or the frame slot of a planned
/// choice parameter). Neither answer decides whether an `HA_ex` binder can
/// appear: a short-circuit witness is bound in every mode.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Universal context: `assume` filters (antecedent), `if` is a
    /// conjunction of guarded implications, `@` takes a `T_local` slot.
    Univ,
    /// Universal context nested inside an existential one — a `forall` block
    /// under an `exists`/`assume` block. Statements read exactly as under
    /// [`Mode::Univ`], but a `@` binds a *logical variable* wrapped in
    /// [`HAssert::All`] rather than a slot: the enclosing existential already
    /// binds levels, and a free slot here would be quantified by the outer
    /// judgment instead, silently turning `∃x. ∀y` into `∀y. ∃x`.
    UnivLvl,
    /// Existential context: `assume` constrains the witness (conjunct), `if` is
    /// a strict disjunction of guarded conjunctions, `@` binds an `HA_ex`
    /// logical variable.
    Exist,
    /// Reachability context (`exists`/`unique`-quantified body): statement
    /// semantics of [`Mode::Exist`], but `@` reads the [`HTerm::Local`] slot
    /// of the choice parameter the pre-scan planned for it — the downstream
    /// judgment quantifies the choices operationally, so no binder and no
    /// typing guard is introduced.
    Reach,
}

impl Mode {
    /// Whether statements read universally: an `assume` block becomes the
    /// antecedent of what follows, an `if` a conjunction of guarded
    /// implications, an `==` the refutable `nz (T_relop … eq …)` rather than a
    /// witness equation. This is also the axis the typing-guard channel follows
    /// — only a universal payload states the typing of the variables it reads,
    /// because only it is evaluated over valuations nothing constrains.
    fn is_universal(self) -> bool {
        matches!(self, Mode::Univ | Mode::UnivLvl)
    }

    /// Whether a `@` reads the frame slot of the choice parameter the pre-scan
    /// planned for it instead of introducing a quantified variable of its own.
    fn binds_choice_slots(self) -> bool {
        matches!(self, Mode::Reach)
    }

    /// Whether a quantified introduction consumes fresh `T_local` slots from
    /// this function's own counter. True only for [`Mode::Univ`]: the nested
    /// universal mode binds levels, and a reachability `@` reads a slot the
    /// pre-scan already assigned rather than allocating one.
    fn allocates_slots(self) -> bool {
        matches!(self, Mode::Univ)
    }
}

/// The reachability context of the function being translated, present exactly
/// while its `exists`/`unique` body translates in [`Mode::Reach`].
struct ReachCtx<'a> {
    /// The reachability view of this function's choice plan — the same map
    /// code generation consumed for the signature suffix and the `@` lowering.
    plan: ReachPlan<'a>,
    /// Whether the body is `unique`-quantified. An anonymous call-argument
    /// `@` is rejected there ([`PCode::P012`]): it is excluded from the
    /// source-visible observation, which would silently weaken uniqueness.
    unique: bool,
}

/// What an identifier resolves to inside a specification body.
///
/// Not `Clone`: reading a name into the obligation repeats what it is bound to,
/// and [`SpecFnTranslator::repeat_term`] and its siblings are what charge that
/// to the obligation's size budget.
enum Binding {
    /// A universally-quantified slot (`T_local n`).
    Slot(u32),
    /// An existential logical variable, stored as an absolute binder *level*.
    Level(u32),
    /// A pure `let`, inlined as its translated term. Any [`HTerm::LVar`] inside
    /// keeps its absolute level, so the term re-indexes correctly wherever it is
    /// later embedded.
    Term(HTerm),
    /// An aggregate value — a compound `@`, a compound parameter, an
    /// array/struct literal, or a copy of one — held as its leaf tree.
    Aggregate(AggValue),
    /// A 128-bit integer: a parameter or a drawn value (a pair of slots or of
    /// levels), or a pure `let`, inlined as the leaf operand its right-hand
    /// side translated to. Never an operator result: that is pinned to a
    /// witness pair first, and the pair is what is bound.
    Wide(HWideOperand),
}

/// The names in scope and what each is bound to.
///
/// A block is translated in a copy of the enclosing scope, so the bindings are
/// shared: copying the scope must not copy the terms in it.
#[derive(Clone, Default)]
struct Env {
    bindings: FxHashMap<String, Rc<Binding>>,
}

impl Env {
    fn insert(&mut self, name: String, binding: Binding) {
        self.bindings.insert(name, Rc::new(binding));
    }

    /// The binding `name` resolves to, shared rather than borrowed so that a
    /// reader can go on translating while it holds the binding.
    fn get(&self, name: &str) -> Option<Rc<Binding>> {
        self.bindings.get(name).cloned()
    }
}

/// How many nodes one specification function's obligation may hold —
/// [`PCode::P023`] past it.
///
/// A node is one [`HAssert`] or [`HTerm`] constructor, as
/// [`HAssert::node_count`] counts them; a 128-bit operand counts by the terms
/// it holds. Three numbers are bounded, and this constant sets all three.
///
/// - **One copy.** A term about to be written a second time is measured first
///   ([`SpecFnTranslator::charge_nodes`]) and refused if it is larger than the
///   budget: kept, it alone would be an obligation over the budget. This is the
///   bound that ends a chain of `let`s that each read the one before twice.
///   Such a chain doubles at every step and has to be refused before its last
///   copies are made, and it is: the first value larger than the budget is
///   built from copies that fit, and is never read.
/// - **The finished obligation.** It is counted once at the end, which adds
///   what the source wrote out itself.
/// - **All the copies together.** A copy made for a `let` that only another
///   `let` reads costs its memory and time without reaching the obligation, so
///   the copies are also added up, against [`SPEC_FN_COPY_FACTOR`] times the
///   budget. That bound is on the work of the translation, not on the size of
///   its result, and its diagnostic says so.
///
/// The third is kept apart from the first two because the sum of the copies
/// says little about the obligation. A chain of `n` `let`s that each read the
/// one before *once*, adding `k` nodes, copies about `k * n^2 / 2` nodes on the
/// way to an obligation of `k * n`: sixty-four steps of thirty-two nodes copy
/// more than the budget for an obligation of some two thousand. Held to the
/// budget itself, that sum would refuse an obligation a thirtieth of the size
/// the diagnostic names.
///
/// The value is a margin over a measurement, not a limit of the encoding. Over
/// everything the test suite translates, the largest obligation is 3999 nodes —
/// a 200-value `unique` block built to overrun the encoder's depth cap — the
/// largest one that is emitted 1293, and the largest in a `.inf` fixture 321.
/// 65536 is the first power of two sixteen times above the first of those.
///
/// A doubling chain `let v1 = v0 ^ v0; let v2 = v1 ^ v1; …` is `2^(n+1) - 1`
/// nodes at its step `n`. Fourteen steps are the longest that translate, to
/// an obligation of 32775 nodes and about 0.8 MB of emitted `.v`. The fifteenth
/// value still fits as one copy and puts the finished obligation over the
/// budget; the sixteenth is built from two copies that fit, at 131071 nodes,
/// and the first read of it is refused. A chain of any length ends there, at
/// some fifteen megabytes of memory.
pub(crate) const SPEC_FN_MAX_OBLIGATION_NODES: usize = 1 << 16;

/// How many times the node budget the copies of one specification function may
/// add up to — [`PCode::P023`] past it, in a wording of its own.
///
/// The product bounds the memory and time one function's translation takes:
/// 1048576 copied nodes under [`SPEC_FN_MAX_OBLIGATION_NODES`], on top of the
/// terms the source spells out, which are as long as the source. A function
/// that reaches it was measured at some seventy megabytes and half a second in
/// an unoptimised build.
///
/// Sixteen leaves room for the specifications that copy much and keep little.
/// A chain of `let`s that each read the one before once is the plainest of
/// them, and the encoder's `inference_hassert::MAX_TREE_DEPTH` ends one after
/// some 250 steps, each step being at least a level deeper. A chain that long
/// copies under the limit while a step adds thirty-two nodes or fewer.
pub(crate) const SPEC_FN_COPY_FACTOR: usize = 16;

/// Cumulative cap on the quantified scalar leaves one specification function
/// may introduce, shared by every aggregate introduction (compound `@`s,
/// compound parameters, array/struct literals, and the struct, array or 128-bit
/// results of calls) — [`PCode::P013`] past it.
///
/// The resource the cap protects is the assertion-tree depth budget
/// (`inference_hassert::MAX_TREE_DEPTH`, 256 levels, all of them usable — the
/// codec refuses a tree *deeper* than the maximum, so one exactly at it
/// validates): leaf hypotheses nest right-associated and accumulate across
/// *all* introductions until the first structural statement, so a
/// per-introduction cap would not bound the resource it names — four
/// introductions of 64 leaves each would still overrun the encoder.
///
/// The metric is narrower than it looks, and eyeballing it gets it wrong.
/// `codec.rs::validate_assert` is entered at depth 1 and counts **assertion
/// nodes only**: `TermEq`/`HasType`/`Defined`/`AppOk` hand their terms to
/// `validate_term` on a *fresh* counter, so a term never extends the assertion
/// depth however deeply it nests. Printed-paren nesting in the emitted `.v` is
/// a different number and cannot stand in for this one.
///
/// Measured at the budget's exact ceiling, every leaf read:
///
/// | shape | depth |
/// | --- | --- |
/// | `[i32; 64]`, universal | 66 |
/// | `[u8; 64]` / `[u16; 64]` / `[bool; 64]`, universal | 67 |
/// | `[i8; 64]` / `[i16; 64]`, universal | 68 |
/// | any width at 64 leaves, existential | 192 |
///
/// Universally a leaf costs one level whatever its declared type: its guard is
/// a single entry of the antecedent's `HA_and` spine, and the domain grouped
/// into that entry deepens only the entry's own subtree, which the fold does not
/// continue along. Existentially a read leaf costs two, and it is the worst
/// case: it is emitted as `HA_ex (HA_and typing body)`, where the typing — the
/// class, and at a narrow width the bound beside it — is one conjunct node
/// whatever it holds. Neither width nor signedness makes a difference there.
///
/// So the deepest 64-leaf introduction reaches 192 of 256 and leaves 64 levels
/// for the claim itself. Any *scalar* ceiling quoted alongside these must name
/// the shape it was measured on: `N` draws drained at one `assert` and `N`
/// draws each with its own `assert` are different trees.
///
/// The check must run against the *type* before any leaf is materialized: the
/// translator keeps going after a diagnostic, and a materialized
/// many-thousand-node conjunction overflows the stack in its derived `Drop` —
/// the exact hazard the codec's `MAX_TREE_DEPTH` documentation names.
const SPEC_FN_MAX_QUANTIFIED_LEAVES: u32 = 64;

/// A translated aggregate value: the shape-preserving tree whose leaves are
/// ordinary scalar terms. Arrays hold children in index order (row-major
/// overall); structs hold `(field_name, child)` in field-layout order — the
/// declaration order `compute_struct_field_layout` also lays fields out in,
/// and the same order the runtime `@`-unrolling enumerates for the shapes
/// both sides support.
#[derive(Clone, Debug)]
enum AggValue {
    /// A scalar leaf's term. The leaf's numeric class lives on the
    /// [`AggShape`] the introduction materialized from — no reader of a built
    /// value consumes it, so the value tree does not carry it.
    Scalar(HTerm),
    /// An array, children in index order.
    Array(Vec<AggValue>),
    /// A struct, `(field_name, child)` in field-layout order.
    Struct(Vec<(String, AggValue)>),
    /// A 128-bit leaf: two `i64` leaves read as one value.
    Wide(HWideOperand),
    /// Bound in place of a rejected aggregate (out-of-surface shape, leaf
    /// budget, or a rejected introduction mode): any read at any path resolves
    /// to a silent zero sentinel without a second diagnostic — one mistake,
    /// one message.
    Sentinel,
}

impl AggValue {
    /// The nodes of every leaf term together — what one more copy of the value
    /// adds to an obligation.
    fn node_count(&self) -> usize {
        match self {
            AggValue::Scalar(term) => term.node_count(),
            AggValue::Wide(operand) => operand.node_count(),
            AggValue::Array(children) => children.iter().map(AggValue::node_count).sum(),
            AggValue::Struct(fields) => fields.iter().map(|(_, child)| child.node_count()).sum(),
            AggValue::Sentinel => 0,
        }
    }
}

/// A step of a chain over a module constant was rejected, and its diagnostic is
/// recorded.
struct ConstStepRejected;

/// One step of an access chain, carrying the access expression it was written
/// as so a rejection points at the step the author can change.
#[derive(Clone, Copy)]
enum AccessStep {
    /// `.name`, read against a struct value.
    Field { at: ExprId, name: IdentId },
    /// `[index]`, read against an array value. Whether the index is constant
    /// is decided when the step is walked, not when the chain is split.
    Index { at: ExprId, index: ExprId },
}

/// What an access chain has resolved to partway through.
///
/// A chain carries one value until a non-constant index is met; from there it
/// carries one candidate per element of the indexed array, and every remaining
/// step applies to all of them. The candidates are siblings of a single
/// element type, so each later step resolves identically for each — which is
/// what lets the step decision be taken once, and a bad step report once.
///
/// The values are borrowed from the aggregate the chain reads, so walking a
/// chain copies nothing; what it ends at is copied once, by the reader.
enum ChainValue<'v> {
    /// No non-constant index yet.
    One(&'v AggValue),
    /// One non-constant index taken: its translated term, the numeric class
    /// that term rides in, and the candidates in index order.
    Split {
        index: HTerm,
        class: HNumType,
        candidates: Vec<&'v AggValue>,
    },
}

impl<'v> ChainValue<'v> {
    /// The candidate every step decision is taken against.
    fn sample(&self) -> &'v AggValue {
        match self {
            ChainValue::One(value) => value,
            ChainValue::Split { candidates, .. } => candidates
                .first()
                .expect("a split carries the elements of a positive-length array"),
        }
    }

    /// Applies a decided step to every candidate, keeping the split.
    fn map(self, select: impl Fn(&'v AggValue) -> &'v AggValue) -> ChainValue<'v> {
        match self {
            ChainValue::One(value) => ChainValue::One(select(value)),
            ChainValue::Split {
                index,
                class,
                candidates,
            } => ChainValue::Split {
                index,
                class,
                candidates: candidates.into_iter().map(select).collect(),
            },
        }
    }
}

/// The leaf skeleton of a *supported* aggregate type. The supported surface
/// equals the executable `@` surface (spec aggregate support must not exceed
/// it while proof mode lowers spec bodies): scalar arrays of any rank, and
/// flat structs whose fields are scalars or one-dimensional scalar arrays —
/// exactly the boundary analysis rules A027/A028 keep for the executable
/// unrolling. Out-of-surface shapes (arrays of structs, structs with struct
/// or multidimensional-array fields) never get a shape and keep their
/// pre-existing rejections.
///
/// A shape is the unit the leaf budget is checked against: its leaf count is a
/// product over the type's structure, computable without materializing a
/// single leaf.
enum AggShape {
    /// A scalar leaf's numeric class and the value domain its declared element
    /// or field type admits.
    Scalar(HNumType, ScalarDomain),
    /// A 128-bit leaf: two `i64` leaves, both typed, with no narrower domain.
    Wide,
    /// An array of `u32` children of one shape.
    Array(Box<AggShape>, u32),
    /// A struct, `(field_name, field_shape)` in field-layout order.
    Struct(Vec<(String, AggShape)>),
}

impl AggShape {
    /// The number of scalar leaves, saturating — the budget check only needs
    /// "over the cap", and the cap is far below the saturation point.
    fn leaf_count(&self) -> u32 {
        match self {
            AggShape::Scalar(..) => 1,
            AggShape::Wide => 2,
            AggShape::Array(elem, len) => elem.leaf_count().saturating_mul(*len),
            AggShape::Struct(fields) => fields
                .iter()
                .fold(0u32, |acc, (_, f)| acc.saturating_add(f.leaf_count())),
        }
    }

    /// Appends the class of every scalar leaf, in the order
    /// [`SpecFnTranslator::collect_leaves`] lists the leaves of a value of this shape.
    fn leaf_classes(&self, out: &mut Vec<HNumType>) {
        match self {
            AggShape::Scalar(class, _) => out.push(*class),
            AggShape::Wide => out.extend([HNumType::I64; 2]),
            AggShape::Array(elem, len) => (0..*len).for_each(|_| elem.leaf_classes(out)),
            AggShape::Struct(fields) => fields.iter().for_each(|(_, f)| f.leaf_classes(out)),
        }
    }

    /// Appends the path of every scalar leaf from the value itself, in the order of
    /// [`Self::leaf_classes`]: field names and decimal indices joined by `.`, the
    /// halves of a 128-bit leaf as `lo` and `hi`. `path` is the path to this shape,
    /// empty for the whole value.
    fn leaf_paths(&self, path: &str, out: &mut Vec<String>) {
        let step = |name: &str| {
            if path.is_empty() {
                name.to_string()
            } else {
                format!("{path}.{name}")
            }
        };
        match self {
            AggShape::Scalar(..) => out.push(path.to_string()),
            AggShape::Wide => out.extend([step("lo"), step("hi")]),
            AggShape::Array(elem, len) => {
                for index in 0..*len {
                    elem.leaf_paths(&step(&index.to_string()), out);
                }
            }
            AggShape::Struct(fields) => {
                for (name, field) in fields {
                    field.leaf_paths(&step(name), out);
                }
            }
        }
    }

    /// The words an adapter returns for a call's result of this shape, in the order
    /// of [`Self::leaf_classes`]: which one it is, its path and its class.
    fn result_words(&self) -> Vec<(AdapterWord, String, HNumType)> {
        let (mut paths, mut classes) = (Vec::new(), Vec::new());
        self.leaf_paths("", &mut paths);
        self.leaf_classes(&mut classes);
        (0..)
            .map(AdapterWord::ResultWord)
            .zip(paths)
            .zip(classes)
            .map(|((word, path), class)| (word, path, class))
            .collect()
    }

    /// The value of this shape whose leaves are the next terms of `leaves`, in the
    /// order of [`Self::leaf_classes`].
    fn value_of(&self, leaves: &mut impl Iterator<Item = HTerm>) -> AggValue {
        let mut next = || leaves.next().expect("one term per leaf of the shape");
        match self {
            AggShape::Scalar(..) => AggValue::Scalar(next()),
            AggShape::Wide => {
                let (lo, hi) = (next(), next());
                AggValue::Wide(HWideOperand::pair(lo, hi))
            }
            AggShape::Array(elem, len) => {
                AggValue::Array((0..*len).map(|_| elem.value_of(leaves)).collect())
            }
            AggShape::Struct(fields) => AggValue::Struct(
                fields
                    .iter()
                    .map(|(name, field)| (name.clone(), field.value_of(leaves)))
                    .collect(),
            ),
        }
    }

    /// Whether any leaf is a 128-bit integer, which the leaf budget counts
    /// twice.
    fn holds_wide(&self) -> bool {
        match self {
            AggShape::Scalar(..) => false,
            AggShape::Wide => true,
            AggShape::Array(elem, _) => elem.holds_wide(),
            AggShape::Struct(fields) => fields.iter().any(|(_, f)| f.holds_wide()),
        }
    }
}

/// A callee a specification claim can name, resolved to the symbol its
/// application carries and the declaration whose signature classifies its
/// result.
///
/// The two cases differ in where the body comes from — this module's own
/// compilation, or a static merge that has not happened yet — and therefore in
/// who names it, which is why the symbol travels rather than being re-derived
/// at the application site.
enum Callee {
    /// A function compiled from this program's source, named by the identity
    /// code generation registered it under.
    Defined { key: FnKey, def_id: DefId },
    /// A bound `external fn`, named by the symbol the static-merge linker gives
    /// its merged body.
    External { symbol: String, decl: DefId },
}

impl Callee {
    /// The symbol the application references, resolved downstream against the
    /// `name` section by string equality.
    ///
    /// A defined callee is rendered by `FnKey`'s `Display`, which for the only
    /// keys that reach here — free functions and struct methods — is exactly
    /// [`FnKey::name_section_symbol`]. The two renderings part only for a spec
    /// key, and there `Display` is the safe one: [`Self::Defined`] never holds a
    /// spec key ([`CalleeError::SpecLocal`] refuses it first), but were one to
    /// slip through, its folded `Spec.name` form is carried by no function and
    /// fails closed downstream, whereas the bare name-section form may be
    /// carried by an unrelated program function of the same name, which the
    /// translator — dropping spec carriers from an applied symbol's candidates —
    /// would then apply in its place.
    fn symbol(&self) -> String {
        match self {
            Callee::Defined { key, .. } => key.to_string(),
            Callee::External { symbol, .. } => symbol.clone(),
        }
    }

    /// The declaration whose declared return type classifies the result.
    fn def_id(&self) -> DefId {
        match self {
            Callee::Defined { def_id, .. } => *def_id,
            Callee::External { decl, .. } => *decl,
        }
    }
}

/// Why a callee cannot serve a specification claim, deciding which diagnostic
/// the call site raises.
enum CalleeError {
    /// Not a module-defined deterministic function, for this reason —
    /// [`PCode::P005`].
    NotApplicable(&'static str),
    /// An `exists`/`unique`-quantified spec function ([`PCode::P011`]),
    /// carrying its quantifier word. A reachability spec function is the
    /// subject of a judgment about running its own body with its own choices,
    /// not a callable — and its compiled form has hidden trailing choice
    /// parameters no call site supplies.
    ReachabilitySpec { kind: &'static str },
    /// A deterministic function defined inside a `spec` block — a spec free
    /// function, or an associated function of a spec-inner struct
    /// ([`PCode::P005`]). Carries the bare spec name, and the struct's name for
    /// the second form.
    ///
    /// A `forall`/plain spec function is omitted from the module record the
    /// obligations are about, and both the linker and the proof translator drop
    /// specification functions from an applied symbol's candidates, so an
    /// application of one names a function the verified module does not have.
    /// It is refused here, where the call site is still known, rather than left
    /// to fail the translation after code generation reported success.
    SpecLocal {
        spec: String,
        struct_name: Option<String>,
    },
}

/// A call that goes through its callee's scalar adapters: the function they call
/// and the arguments every one of them takes.
struct AdaptedCall {
    callee: FnKey,
    callee_def: DefId,
    /// The arguments leaf by leaf, in the adapters' parameter order.
    terms: Vec<HTerm>,
    /// The class of each of `terms`.
    classes: Vec<HNumType>,
}

/// The classification of a call's result, deciding whether it can be a term.
enum ResultClass {
    /// One machine word (bool, enum, or an integer of at most 64 bits) — a valid
    /// `T_app` term.
    Scalar,
    /// No result (`()`) — only realizable as an `HA_app_ok` statement.
    Void,
    /// A result the callee stores through a pointer (an array, a struct, or a
    /// 128-bit integer) — a value of one term per scalar leaf and never a term
    /// itself.
    Stored,
}

/// Which quantifier wraps a pending binder, and therefore how its definition
/// attaches to the body it is wrapped around.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Binder {
    /// `∃v. (definition ∧ body)` — a short-circuit witness, an element pinned
    /// by a non-constant index, or a call-argument `@` in an existential
    /// context. The definition says what the witness must satisfy — a value it
    /// is pinned to, or, where the choice is the program's own, the declared
    /// domain it is bounded by — so it is a conjunct either way.
    Ex,
    /// `∀v. (definition → body)` — a call-argument `@` under
    /// [`Mode::UnivLvl`]. Nothing pins a universally quantified value; its
    /// definition is what its readers may assume about it — the typing guard
    /// and the values the declaration admits — so it enters as an antecedent
    /// rather than as a claim. This is also what keeps such a hypothesis
    /// *inside* its own binder: a `T_lvar` guard that escaped its quantifier
    /// would name a variable nothing binds.
    All,
}

/// One binder allocated but not yet wrapped around the assertion that reads
/// it — or one *group* of binders that a single definition constrains together.
///
/// A scalar binder is one level whose definition carries everything it states.
/// A 128-bit witness or variable is a group: two levels per pair, low half
/// first, each with its own typing guard, and one definition — a `W_def`, a
/// division form — spanning them all. A group is kept or dropped whole (see
/// [`quantify_group`]), which a per-level rule could not do: the definition of
/// `n / H` names the quotient's high half, which nothing may read.
struct PendingBinder {
    quant: Binder,
    /// How many consecutive levels the binder occupies: 1 for a scalar, 2 per
    /// 128-bit pair.
    levels: u32,
    /// One typing guard per level, in level order, for a group; empty for a
    /// scalar binder, whose typing (if any) is part of its definition.
    typings: Vec<HAssert>,
    definition: HAssert,
}

/// Pending binders taken off the stack as one group, ready to be wrapped.
///
/// The level of the group's first binder travels with the binders because
/// wrapping needs both: the definitions become the quantifier bodies, and the
/// levels name the variables whose occurrence decides which definitions survive.
/// Deriving the level at the split — rather than reading `depth` at the wrap —
/// is what keeps a group correct when binders allocated before it are left
/// behind for an enclosing wrap.
struct PendingGroup {
    /// One entry per binder, in allocation order; the first is outermost.
    binders: Vec<PendingBinder>,
    /// The absolute level of the first binder in `binders`.
    base_level: u32,
}

pub(super) struct SpecFnTranslator<'a> {
    arena: &'a AstArena,
    ctx: &'a TypedContext,
    module_path: &'a [String],
    spec_name: &'a str,
    callee: &'a CalleeIndex,
    externs: &'a ExternIndex,
    /// Which functions reach arithmetic that traps on overflow, computed once
    /// for the whole module.
    guard_reach: &'a GuardReach,
    /// The arithmetic mode an operator written outside every annotation is
    /// compiled at, read from the compiler that is emitting this module so the
    /// diagnostics describe the arithmetic the bytes actually carry.
    default_arith_mode: ArithMode,
    /// Next universal slot number. Parameters take `0..P-1`; each universal `@`
    /// takes the next in encounter order. Never rewound — slots are global to
    /// the function.
    slots: u32,
    /// Number of committed existential binders enclosing the current point.
    depth: u32,
    /// Existential binders introduced within the statement currently being
    /// translated and not yet wrapped around its atom, in allocation order:
    /// entry `i` is the *defining constraint* of the binder at level
    /// `depth + i`.
    ///
    /// A binder nothing constrains carries [`HAssert::True`] — a witness whose
    /// constraint moved into a conditional arm, or a call-argument `@` at a
    /// type whose declaration admits every value of its class. A narrow one
    /// carries its declared domain instead: the prover still chooses the value
    /// freely, but only from the set the declaration names. Every allocation
    /// site drains its own binders around its own statement, so this is empty
    /// at every statement boundary.
    pending: Vec<PendingBinder>,
    /// The hypotheses the universal introductions made since the last
    /// structural statement depend on, in introduction order, awaiting their
    /// drain. One entry per introduction, whatever its declared type and
    /// whichever carrier names it — a `T_local` slot or a `T_lvar` level — and
    /// each entry is the introduction's typing guard conjoined with the values
    /// its declaration admits, or the bare typing guard where the declaration
    /// admits every value of its class. Grouping rather than pairing is what
    /// keeps the drain's fold one level deep per introduction; the drain reads
    /// this vector as a flat list and would spend a level on each entry.
    univ_guards: Vec<HAssert>,
    /// Running total of the scalar leaves this function's aggregate
    /// introductions have materialized, checked against
    /// [`SPEC_FN_MAX_QUANTIFIED_LEAVES`] *before* each introduction
    /// materializes anything. Scalar introductions are deliberately uncounted:
    /// the cap targets the aggregate amplification, and many-scalar bodies
    /// keep their pre-existing encoder backstop.
    leaves_introduced: u32,
    /// The aggregate or 128-bit child of a literal being resolved, whose leaves
    /// the literal's introduction has already counted with its own. A module
    /// constant read whole as that child, or a call's result, is not counted a
    /// second time; one read anywhere else is counted as its value tree is built.
    counted_child: Option<ExprId>,
    /// The reachability context, `Some` exactly while an `exists`/`unique`
    /// body translates in [`Mode::Reach`].
    reach: Option<ReachCtx<'a>>,
    env: Env,
    diags: Vec<HassertDiagnostic>,
    /// The name of the function being translated, for the diagnostics that
    /// name it in their remedy.
    fn_name: String,
    /// Where that name is written, for the one diagnostic that is about the
    /// function as a whole rather than an expression in it.
    fn_location: Location,
    /// How many nodes the function's obligation may hold, and how many one
    /// copy may. [`Self::copy_budget`] is derived from it.
    node_budget: usize,
    /// Nodes this function's translation has copied so far, whether or not the
    /// obligation keeps them; see [`Self::charge_nodes`].
    nodes_copied: usize,
    /// Set once any of the three bounds of [`SPEC_FN_MAX_OBLIGATION_NODES`] is
    /// passed and [`PCode::P023`] is recorded. Nothing is copied and no
    /// statement is translated from then on.
    oversized: bool,
    /// What a `let … = @;` is bound to when a `unique` block has already
    /// decided it, keyed by the `@` expression. A `unique` block reads its body
    /// twice against two sets of variables it wraps itself, so the `let`s that
    /// introduce its values must not build binders of their own.
    ///
    /// Keyed by expression rather than by name: a value may shadow an outer
    /// name that an earlier statement of the block still reads, and a
    /// name-keyed pre-binding would hand that statement the wrong variable.
    prebound: FxHashMap<ExprId, Prebound>,
    /// How many `unique` blocks enclose the statement being translated.
    unique_nesting: u32,
    /// How many universal `assume` blocks enclose the statement being
    /// translated: nonzero exactly while it translates into the antecedent of
    /// an `Himpl`, a negative position, where a pinned 128-bit result is
    /// unsound unless its definition is total (see
    /// [`Self::refuse_partial_wide_in_antecedent`]).
    antecedent: u32,
    /// The scalar adapters the obligation applies.
    adapters: AdapterDemand,
}

impl<'a> SpecFnTranslator<'a> {
    pub(super) fn new(
        ctx: &'a TypedContext,
        module_path: &'a [String],
        spec_name: &'a str,
        callee: &'a CalleeIndex,
        externs: &'a ExternIndex,
        guard_reach: &'a GuardReach,
        default_arith_mode: ArithMode,
    ) -> Self {
        Self {
            arena: ctx.arena(),
            ctx,
            module_path,
            spec_name,
            callee,
            externs,
            guard_reach,
            default_arith_mode,
            slots: 0,
            depth: 0,
            pending: Vec::new(),
            univ_guards: Vec::new(),
            leaves_introduced: 0,
            counted_child: None,
            reach: None,
            env: Env::default(),
            diags: Vec::new(),
            fn_name: String::new(),
            fn_location: Location::default(),
            node_budget: SPEC_FN_MAX_OBLIGATION_NODES,
            nodes_copied: 0,
            oversized: false,
            prebound: FxHashMap::default(),
            unique_nesting: 0,
            antecedent: 0,
            adapters: AdapterDemand::default(),
        }
    }

    /// Replaces the budget of [`SPEC_FN_MAX_OBLIGATION_NODES`] nodes. The limit
    /// on the copies together follows it, at [`SPEC_FN_COPY_FACTOR`] times
    /// `nodes`.
    #[must_use = "returns the translator with the new budget"]
    pub(super) fn with_node_budget(mut self, nodes: usize) -> Self {
        self.node_budget = nodes;
        self
    }

    /// How many nodes the function's translation may copy in all.
    fn copy_budget(&self) -> usize {
        self.node_budget.saturating_mul(SPEC_FN_COPY_FACTOR)
    }

    /// The nodes the translation has copied so far.
    #[cfg(test)]
    pub(super) fn nodes_copied(&self) -> usize {
        self.nodes_copied
    }

    /// Removes and returns the diagnostics gathered so far.
    pub(super) fn take_diagnostics(&mut self) -> Vec<HassertDiagnostic> {
        std::mem::take(&mut self.diags)
    }

    /// Removes and returns the adapters asked for so far.
    pub(super) fn take_adapters(&mut self) -> AdapterDemand {
        std::mem::take(&mut self.adapters)
    }

    /// Translates one specification free function into its obligation.
    ///
    /// A `forall`-quantified or plain (`Regular`) body is translated in
    /// universal mode; an `exists`/`unique`-quantified one in reachability
    /// mode, reading its `@` slots from `plan` (the same choice plan code
    /// generation consumed, so payload slots and compiled frame indices agree
    /// by construction). `plan` is read only on the reachability arm, so a
    /// universal payload cannot depend on the compiled frame even in
    /// principle. An `assume`-quantified body states no property — `assume` is
    /// not a quantifier — and yields [`PCode::P001`] plus a trivial `⊤`
    /// obligation (discarded, since any diagnostic aborts code generation).
    pub(super) fn translate_fn(&mut self, def_id: DefId, plan: Option<ReachPlan<'a>>) -> HAssert {
        let (name, args, body) = match &self.arena[def_id].kind {
            Def::Function {
                name, args, body, ..
            } => (*name, args.clone(), *body),
            _ => return HAssert::True,
        };

        self.fn_name = self.arena[name].name.clone();
        self.fn_location = self.arena[name].location;
        let body_kind = self.arena[body].block_kind;
        let mode = match body_kind {
            BlockKind::Forall | BlockKind::Regular => Mode::Univ,
            BlockKind::Exists | BlockKind::Unique => {
                let plan = plan.expect(
                    "an exists/unique-bodied spec free function reached translation without a \
                     reachability plan — the view walks the same spec-function bucket this pass \
                     iterates, so a missing plan means the two walks disagree",
                );
                self.reach = Some(ReachCtx {
                    plan,
                    unique: body_kind == BlockKind::Unique,
                });
                Mode::Reach
            }
            BlockKind::Assume => {
                let name = self.arena.def_name(def_id).to_string();
                self.error(
                    PCode::P001,
                    self.arena[def_id].location,
                    format!(
                        "spec function `{name}` has an `assume` body, which states no property: \
                         `assume` is not a quantifier — it only reinterprets a failing path as a \
                         filtered-out one for an enclosing `forall`, so with nothing enclosing it \
                         there is no claim to prove; give the function a `forall` body and nest \
                         the `assume` inside it, ahead of the assertion the surviving paths must \
                         satisfy"
                    ),
                );
                return HAssert::True;
            }
        };

        // Ahead of the translation, not inside it: an annotation reaches a
        // value through paths that fold it away — an array index, an aggregate
        // literal element — so a check that lived on the term walk would accept
        // exactly the spellings that vanish most quietly. Translation still
        // runs afterwards, and its result is discarded because the function has
        // a diagnostic, which is what lets the rest of the body report its own
        // mistakes in the same pass.
        self.reject_untranslatable_arithmetic(body);
        // A reachability body that names a 128-bit value is refused once and
        // not translated: every later read of the value would only restate
        // the same refusal, and its obligation is discarded either way.
        if mode == Mode::Reach && self.refuse_wide_in_reach(&args, body) {
            return HAssert::True;
        }

        self.bind_parameters(&args, mode);
        if body_kind == BlockKind::Unique {
            self.scan_unique_body(body, self.arena[def_id].location);
        }

        let stmts = self.arena[body].stmts.clone();
        let raw = self.t_stmts(&stmts, mode);
        // The charges bound what was copied; what the source spells out once
        // counts toward the obligation too.
        if raw.node_count() > self.node_budget {
            self.refuse_oversized(Oversized::Obligation);
        }
        if self.oversized {
            return HAssert::True;
        }
        // Rewrite every logical-variable level to the de Bruijn index it has at
        // its own binder depth, now that the whole tree (and thus every binder)
        // is known.
        lower_assert(&raw, 0)
    }

    /// Binds each parameter in declaration order: a scalar to its slot, a
    /// supported-shape aggregate to its leaf slots.
    fn bind_parameters(&mut self, args: &[inference_ast::nodes::ArgData], mode: Mode) {
        for arg in args {
            match &arg.kind {
                ArgKind::Named { name, ty, .. } => {
                    let param_name = self.arena[*name].name.clone();
                    let binding = self.parameter_binding(arg.location, *ty, mode, &param_name);
                    self.env.insert(param_name, binding);
                }
                ArgKind::Ignored { ty } => {
                    let _ = self.parameter_binding(arg.location, *ty, mode, "_");
                }
                // Neither spelling consumes a payload slot, and the two silences
                // are not the same fact. A receiver is a parameter this payload
                // deliberately does not number: the obligation denotes over the
                // declared arguments, and the receiver is not one of them.
                //
                // A parameter declared by its type alone never reaches an emitted
                // obligation at all. A050 owns the front-end rejection, but it is
                // not what stops the analysis-free path: specification bodies are
                // compiled before this pass runs, and the parameter loop in
                // `visit_function_definition_body` refuses the form there, so code
                // generation has already failed by the time an obligation would be
                // built. Skipping the slot here is therefore inert either way.
                ArgKind::SelfRef { .. } | ArgKind::TypeOnly(_) => {}
            }
        }
    }

    /// Consumes the slots a parameter occupies and, under universal
    /// quantification, records the typing guards its readers depend on. An
    /// ignored parameter is guarded like a named one: the guard is inert for a
    /// slot the payload never reads, and uniformity beats a use analysis. The
    /// third spelling, a parameter declared by its type alone, never reaches an
    /// emitted obligation — A050 rejects it on a defined function, and on the
    /// analysis-free path code generation refuses it while compiling the body,
    /// which happens first — so the alignment below is stated over the two
    /// spellings that do arrive.
    ///
    /// A scalar takes one slot. A supported-shape aggregate (scalar arrays of
    /// any rank; flat structs with scalar or 1-D scalar-array fields) takes
    /// one slot and one guard per scalar leaf in a universal payload —
    /// `ValidSpec` evaluates the payload over unconstrained valuations, so
    /// leaf slots are free names rather than frame locals, and the leaf
    /// expansion deliberately abandons the one-pointer-local coincidence the
    /// compiled function keeps. An out-of-surface aggregate, and any
    /// non-scalar in [`Mode::Reach`], stays [`PCode::P004`]; its single slot
    /// is still consumed so later slot numbers stay aligned with the source
    /// (in reachability mode this alignment is load-bearing, not merely tidy:
    /// the downstream judgment reads choices at `entry_arity + k`, so every
    /// declared parameter must keep costing exactly one payload slot), and an
    /// aggregate binds a sentinel so one mistake yields one message.
    ///
    /// A reachability payload pushes no guard for any slot: it denotes against
    /// the frame an actual execution reaches, where every slot already carries
    /// its runtime type, so a stated typing would be dead weight the downstream
    /// exemplars do not carry.
    fn parameter_binding(
        &mut self,
        location: Location,
        ty: TypeId,
        mode: Mode,
        name: &str,
    ) -> Binding {
        if self.type_is_wide(ty) {
            // Two slots, low half first — the order the compiled function
            // takes the two `i64` parameters in — and one hypothesis typing
            // both.
            return Binding::Wide(if mode.is_universal() {
                self.univ_wide_slots()
            } else {
                self.slots += 2;
                wide_sentinel()
            });
        }
        if self.type_is_scalar(ty) {
            let slot = self.next_slot();
            // Resolved and admitted ahead of the mode split, like every other
            // introduction: an uninhabited declaration is meaningless to
            // quantify whichever judgment consumes the body, so the refusal
            // cannot live on the branch that happens to need the constraint.
            let declared = self.declared_domain(ty);
            let domain = self.admitted_domain(declared, location, &format!("parameter `{name}`"));
            if mode.is_universal() {
                let width = self.declared_class(ty);
                self.push_univ_guard(slot, width, &domain);
            }
            return Binding::Slot(slot);
        }
        if !mode.binds_choice_slots()
            && let Some(shape) = self.agg_shape_of_type(ty)
        {
            let count = shape.leaf_count();
            if self.leaf_budget_exceeded(count) {
                self.error(
                    PCode::P013,
                    location,
                    format!(
                        "parameter `{name}` of type `{}` contributes {count} scalar leaves{}, and \
                         this specification already holds {} of the \
                         {SPEC_FN_MAX_QUANTIFIED_LEAVES} one function may hold: every leaf \
                         becomes its own quantified variable with its own typing guard, and the \
                         assertion encoding caps how deeply one obligation may nest; take the \
                         components the property reads as scalar parameters instead",
                        TypeInfo::from_type_id(self.arena, ty),
                        wide_leaf_note(shape.holds_wide()),
                        self.leaves_introduced,
                    ),
                );
                // Counter arithmetic only — nothing is materialized, so later
                // slot numbers stay source-aligned without a guard chain whose
                // very depth is the problem being reported.
                self.slots += count;
                return Binding::Aggregate(AggValue::Sentinel);
            }
            self.leaves_introduced += count;
            self.admit_aggregate_leaves(&shape, location, &format!("a leaf of parameter `{name}`"));
            let value = match mode {
                Mode::Univ => self.univ_agg_value(&shape),
                Mode::UnivLvl | Mode::Exist | Mode::Reach => unreachable!(
                    "parameters bind at function entry, whose only modes are universal and \
                     reachability — the nested universal and existential modes are entered by a \
                     block, which has no parameters"
                ),
            };
            return Binding::Aggregate(value);
        }
        let aggregate = self.type_is_aggregate(ty);
        let message = if aggregate && mode.binds_choice_slots() {
            self.reach_parameter_message(name, ty)
        } else {
            self.non_scalar_message(ty)
        };
        self.error(PCode::P004, location, message);
        let slot = self.next_slot();
        if aggregate {
            Binding::Aggregate(AggValue::Sentinel)
        } else {
            Binding::Slot(slot)
        }
    }

    /// Refuses a reachability body that names a 128-bit value anywhere — a
    /// parameter, a drawn or computed value, a literal, a constant, a
    /// conversion either way — with one [`PCode::P004`] at the first, the
    /// parameters before the body. Returns whether it did.
    ///
    /// The payload of such a body denotes against the frame a real run
    /// reaches, where a 128-bit value is two locals the choice plan and the
    /// reachability vocabulary have no reading for; a `forall` body quantifies
    /// the same value as two typed leaves instead.
    fn refuse_wide_in_reach(
        &mut self,
        args: &[inference_ast::nodes::ArgData],
        body: BlockId,
    ) -> bool {
        let declared = args.iter().find_map(|arg| match &arg.kind {
            ArgKind::Named { ty, .. } | ArgKind::Ignored { ty } | ArgKind::TypeOnly(ty) => self
                .wide_leaf(&TypeInfo::from_type_id(self.arena, *ty).kind)
                .map(|number| (arg.location, number)),
            ArgKind::SelfRef { .. } => None,
        });
        let first = declared.or_else(|| self.first_wide_expression(body));
        let Some((location, number)) = first else {
            return false;
        };
        let message = wide_in_reach_message(number, self.reach_kind());
        self.error(PCode::P004, location, message);
        true
    }

    /// The location and 128-bit type of the first expression in `block`, at
    /// any depth, whose type is or holds a 128-bit integer.
    fn first_wide_expression(&self, block: BlockId) -> Option<(Location, NumberType)> {
        let mut first = None;
        Compiler::visit_body_expressions(self.arena, block, &mut |arena, expr_id| {
            if first.is_none()
                && let Some(info) = self.ctx.get_node_typeinfo(node_expr(expr_id))
                && let Some(number) = self.wide_leaf(&info.kind)
            {
                first = Some((arena[expr_id].location, number));
            }
        });
        first
    }

    /// The reachability-body [`PCode::P004`] message for a compound parameter.
    /// A universal payload leaf-expands the same declaration, so the wording
    /// names the quantifier rather than the type: what rules it out here is
    /// that the obligation denotes against a frame an actual run reaches, in
    /// which the parameter is one pointer local.
    fn reach_parameter_message(&self, name: &str, ty: TypeId) -> String {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        let rendered = TypeInfo::from_type_id(self.arena, ty).to_string();
        format!(
            "parameter `{name}` of type `{rendered}` cannot appear in {article} \
             `{kind}`-quantified spec function: its obligation denotes against the frame an \
             actual run reaches, where a `{rendered}` value is one pointer local; take the \
             scalar components as separate parameters, or state the property in a \
             `forall`-bodied spec function, where a compound parameter quantifies one variable \
             per scalar leaf"
        )
    }

    // ----- statement-list translation -----------------------------------

    /// The right-folded statement translator. `⊤` for the empty list; each
    /// statement contributes a conjunct (or an implication antecedent, for a
    /// universal `assume`) over the translation of the rest.
    fn t_stmts(&mut self, stmts: &[StmtId], mode: Mode) -> HAssert {
        debug_assert!(
            self.pending.is_empty(),
            "a binder leaked across a statement boundary: every allocation site drains its own \
             binders around its own statement's atom, so a binder still pending here would be \
             wrapped around a later statement at a level that no longer names it"
        );
        // Past the size budget the obligation is discarded whatever the rest of
        // the body says, and every name read there would stand for a sentinel
        // the author never wrote.
        let stmts = if self.oversized { &[] } else { stmts };
        let Some((first, rest)) = stmts.split_first() else {
            // A slot introduced with nothing left to read it guards nothing.
            self.univ_guards.clear();
            return HAssert::True;
        };
        let stmt_id = *first;
        match &self.arena[stmt_id].kind {
            Stmt::VarDef {
                name, ty, value, ..
            } => {
                let (name, ty, value) = (*name, *ty, *value);
                self.t_var_def(name, ty, value, rest, mode)
            }
            Stmt::Assert { expr } => {
                let expr = *expr;
                let atom = self.eval_atom(|s| s.p_expr(expr, mode));
                self.t_structural(atom, rest, mode)
            }
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => {
                let (condition, then_block, else_block) = (*condition, *then_block, *else_block);
                let location = self.arena[stmt_id].location;
                let guarded = self.t_if(location, condition, then_block, else_block, mode);
                self.t_structural(guarded, rest, mode)
            }
            Stmt::Block(block_id) => {
                let block_id = *block_id;
                self.t_block(block_id, rest, mode)
            }
            Stmt::Return { expr } => {
                let expr = *expr;
                // A returned expression is validated (it may surface a
                // diagnostic) but contributes nothing; `return` is reachable
                // only in a `Regular`-kind body (analysis bans it under any
                // non-deterministic block).
                self.discard_term(expr, mode);
                self.t_stmts(rest, mode)
            }
            Stmt::Expr(expr) => {
                let expr = *expr;
                self.t_expr_stmt(expr, rest, mode)
            }
            Stmt::ConstDef(def_id) => {
                let def_id = *def_id;
                self.bind_const(def_id, rest, mode)
            }
            Stmt::Assign { .. } => {
                self.error(
                    PCode::P003,
                    self.arena[stmt_id].location,
                    "reassignment has no place in a specification body: a specification names \
                     values, not storage — every name stands for one value throughout the \
                     claim, which is what lets the translation read a name as the same term \
                     wherever it appears; bind a new `let` for the new value"
                        .to_string(),
                );
                self.t_stmts(rest, mode)
            }
            Stmt::Loop { .. } => {
                self.error(
                    PCode::P002,
                    self.arena[stmt_id].location,
                    "`loop` has no encoding in the verification assertion language: a loop \
                     states a property only through an invariant this translation cannot \
                     infer, while a specification states the same property directly by \
                     quantifying; to say something about every element of an aggregate, bind \
                     it with `@`, bind an index with `@`, constrain the index in an `assume` \
                     block, and assert the property at that index; to compute a value, move \
                     the computation into an executable function the spec calls"
                        .to_string(),
                );
                self.t_stmts(rest, mode)
            }
            Stmt::Break => {
                self.error_no_encoding(self.arena[stmt_id].location, "`break`");
                self.t_stmts(rest, mode)
            }
        }
    }

    /// A structural statement's contribution: the universal-slot guards pending
    /// at this point become the antecedent of the statement's own claim
    /// conjoined with the rest of the block.
    ///
    /// `contribution` must already be translated *and* already wrapped in the
    /// binders it introduced, so a `@` in call-argument position inside this
    /// statement joins the same drain and an `HA_ex` built inside it lands in
    /// the consequent rather than over the antecedent. Draining *before* the
    /// rest is what scopes a slot over every later reader of it rather than
    /// letting a deeper structural statement capture it into a narrower
    /// antecedent.
    fn t_structural(&mut self, contribution: HAssert, rest: &[StmtId], mode: Mode) -> HAssert {
        let antecedent = self.drain_guards_over(HAssert::True);
        debug_assert!(
            mode.is_universal() || antecedent == HAssert::True,
            "the guard channel pends only under universal quantification: an existential \
             variable is constrained inside its own binder instead — pinned to a value, or \
             bounded by the values its declaration admits — and reachability translation \
             deliberately pushes no guard for any slot (its payload denotes against the real \
             reached frame), so nothing can be pending in either mode"
        );
        let tail = self.t_stmts(rest, mode);
        HAssert::imp(antecedent, HAssert::and(contribution, tail))
    }

    /// Removes every pending universal-slot guard and right-folds it over
    /// `seed`: `g₁ ∧ (g₂ ∧ (… ∧ seed))`.
    fn drain_guards_over(&mut self, seed: HAssert) -> HAssert {
        std::mem::take(&mut self.univ_guards)
            .into_iter()
            .rev()
            .fold(seed, |acc, guard| HAssert::and(guard, acc))
    }

    /// Records the typing and the declared value domain a newly-introduced
    /// universal slot depends on.
    fn push_univ_guard(&mut self, slot: u32, width: HNumType, domain: &ScalarDomain) {
        let term = HTerm::Local(slot);
        self.push_guard(&term, width, domain);
    }

    /// Records the typing and the declared value domain a newly-introduced
    /// universal *logical variable* depends on ([`Mode::UnivLvl`]).
    ///
    /// The hypotheses travel the same channel as a slot's, but unlike a
    /// `T_local` — which names something wherever it is written — a `T_lvar` is
    /// meaningful only inside the binder that introduced it. Every caller must
    /// therefore keep the drain within its own [`HAssert::all`] wrap, which the
    /// statement-list translation does by construction: the wrap encloses the
    /// translation of the rest of the block, and that is where the drain
    /// happens.
    fn push_lvar_guard(&mut self, level: u32, width: HNumType, domain: &ScalarDomain) {
        let term = HTerm::LVar(level);
        self.push_guard(&term, width, domain);
    }

    /// The shared body of the two pushers: **one** channel entry per
    /// introduction, holding the typing guard over `term` conjoined with the
    /// values its declaration admits.
    ///
    /// One entry rather than two adjacent ones, for three reasons that agree.
    /// The channel drains as a right fold, so every entry is one level of the
    /// antecedent's `HA_and` spine and a second entry per introduction would
    /// halve how many narrow introductions fit under the encoder's tree-depth
    /// cap — a body that translated before would start being refused. The
    /// grouped shape is also the one [`Self::bind_universal`] builds for the
    /// same width-and-domain pair, so the two carriers of the same hypothesis
    /// stop disagreeing about how they spell it. And it is the shape the
    /// downstream narrow-idiom proofs are written against: one
    /// `HA_and (HA_has_type x T) bound` per variable.
    ///
    /// A domain that says nothing beyond the class contributes nothing here,
    /// because [`HAssert::and`] absorbs the `⊤` its constraint builds — a
    /// full-width introduction pushes the bare typing guard it always did.
    fn push_guard(&mut self, term: &HTerm, width: HNumType, domain: &ScalarDomain) {
        self.univ_guards.push(typed(term, width, domain));
    }

    /// `let` translation. A bare `@` right-hand side binds a slot (universal) or
    /// an existential binder; any other right-hand side is a pure `let`, inlined
    /// as a term.
    fn t_var_def(
        &mut self,
        name_id: IdentId,
        ty: TypeId,
        value: Option<ExprId>,
        rest: &[StmtId],
        mode: Mode,
    ) -> HAssert {
        let name = self.arena[name_id].name.clone();
        let Some(value_expr) = value else {
            // `let x: T;` without an initializer binds nothing to translate.
            return self.t_stmts(rest, mode);
        };

        if matches!(self.arena[value_expr].kind, Expr::Uzumaki) {
            return self.t_uzumaki_let(name, ty, value_expr, rest, mode);
        }

        // Pure aggregate `let`: the right-hand side is a value tree (a
        // literal, a copy of another aggregate, or a field/element read of
        // one), bound whole. Value-copy semantics make the pure inlining
        // exact, so a copy is a clone of the bound tree.
        if self.type_is_aggregate(ty) {
            let base = self.pending.len();
            let value = if self.agg_shape_of_type(ty).is_none() {
                // An out-of-surface declared type keeps its pre-existing
                // right-hand-side diagnostics; the sentinel keeps its reads
                // from stacking further messages onto the same mistake.
                let _ = self.term(value_expr, mode);
                AggValue::Sentinel
            } else {
                self.agg_value(value_expr, mode)
            };
            let group = self.split_pending(base);
            self.env.insert(name, Binding::Aggregate(value));
            return self.scoped_over_rest(group, rest, mode);
        }

        // Pure `let`: translate the right-hand side once, then inline it. A
        // call-argument `@` or a short-circuit witness in the right-hand side
        // introduces binders that must scope over the rest of the block, since
        // that is where the inlined term is read. A 128-bit right-hand side is
        // the leaf operand it translates to — a pinned witness pair where it
        // computes anything.
        let base = self.pending.len();
        let binding = if self.type_is_wide(ty) {
            Binding::Wide(self.wide(value_expr, mode))
        } else {
            Binding::Term(self.term(value_expr, mode))
        };
        let group = self.split_pending(base);
        self.env.insert(name, binding);
        self.scoped_over_rest(group, rest, mode)
    }

    /// `let x: T = @;` — a scalar binds one slot (universal), one existential
    /// binder, or its choice parameter (reachability); a compound type
    /// dispatches to the leaf expansion.
    fn t_uzumaki_let(
        &mut self,
        name: String,
        ty: TypeId,
        value_expr: ExprId,
        rest: &[StmtId],
        mode: Mode,
    ) -> HAssert {
        // A `unique` block has already decided what this draw is, and
        // resolved its domain while deciding. Checked ahead of everything else
        // so that neither the domain refusal nor the compound dispatch runs a
        // second time for it.
        if let Some(prebound) = self.prebound.get(&value_expr).copied() {
            let binding = match prebound {
                Prebound::Level(level) => Binding::Level(level),
                Prebound::Slot(slot) => Binding::Slot(slot),
                Prebound::Sentinel => Binding::Aggregate(AggValue::Sentinel),
            };
            self.env.insert(name, binding);
            return self.t_stmts(rest, mode);
        }
        if self.type_is_wide(ty) {
            return self.t_wide_uzumaki_let(name, rest, mode);
        }
        if self.type_is_scalar(ty) {
            // Resolved once for every mode, including the reachability mode
            // that has no use for it: an uninhabited declaration is meaningless
            // to quantify whichever judgment consumes the body, so the refusal
            // cannot live on the branch that happens to need the constraint.
            let declared = self.declared_domain(ty);
            let domain = self.admitted_domain(declared, self.arena[value_expr].location, "`@`");
            return match mode {
                Mode::Univ => {
                    let slot = self.next_slot();
                    let width = self.declared_class(ty);
                    self.push_univ_guard(slot, width, &domain);
                    self.env.insert(name, Binding::Slot(slot));
                    self.t_stmts(rest, Mode::Univ)
                }
                Mode::UnivLvl => {
                    let level = self.depth;
                    let width = self.declared_class(ty);
                    self.push_lvar_guard(level, width, &domain);
                    self.env.insert(name, Binding::Level(level));
                    self.depth += 1;
                    let body = self.t_stmts(rest, Mode::UnivLvl);
                    self.depth -= 1;
                    HAssert::all(body)
                }
                Mode::Exist => {
                    let level = self.depth;
                    self.env.insert(name, Binding::Level(level));
                    self.depth += 1;
                    let body = self.t_stmts(rest, Mode::Exist);
                    self.depth -= 1;
                    // The only introduction with a definition of its own to
                    // attach to a binder it builds itself, so it borrows the
                    // polarity and vacuity rules from the shared helper rather
                    // than restating them here.
                    let width = self.declared_class(ty);
                    quantify(
                        Binder::Ex,
                        level,
                        typed(&HTerm::LVar(level), width, &domain),
                        body,
                    )
                }
                Mode::Reach => {
                    // The choice already lives in its appended parameter, and a
                    // *named* one is normalized into that parameter: the `let`'s
                    // own `local.set` writes the narrowed value back, so the
                    // payload and the compiled body read the same value from the
                    // same frame slot. (An anonymous choice is normalized at its
                    // use site instead, which is sound for the separate reason
                    // `Self::uzumaki_argument` records.) Either way: no binder,
                    // no guard.
                    let slot = self.choice_slot(value_expr);
                    self.env.insert(name, Binding::Slot(slot));
                    self.t_stmts(rest, Mode::Reach)
                }
            };
        }
        self.t_compound_uzumaki_let(name, ty, value_expr, rest, mode)
    }

    /// `let x: u128 = @;` (or `i128`): two quantified `i64` leaves, low half
    /// first, both typed — two slots under one hypothesis universally, two
    /// `Hall` binders over one hypothesis in a nested universal block, and an
    /// existential pair, each half typed inside its own binder.
    ///
    /// A reachability body never gets here: it is refused whole before its
    /// translation starts, the moment it names a 128-bit value.
    fn t_wide_uzumaki_let(&mut self, name: String, rest: &[StmtId], mode: Mode) -> HAssert {
        match mode {
            Mode::Univ => {
                let pair = self.univ_wide_slots();
                self.env.insert(name, Binding::Wide(pair));
                self.t_stmts(rest, Mode::Univ)
            }
            Mode::UnivLvl => {
                let level = self.depth;
                let (lo, hi) = (HTerm::LVar(level), HTerm::LVar(level + 1));
                self.univ_guards.push(typed_pair(&lo, &hi));
                self.env
                    .insert(name, Binding::Wide(HWideOperand::pair(lo, hi)));
                self.depth += 2;
                let body = self.t_stmts(rest, Mode::UnivLvl);
                self.depth -= 2;
                HAssert::all(HAssert::all(body))
            }
            Mode::Exist => {
                let level = self.depth;
                let pair = (HTerm::LVar(level), HTerm::LVar(level + 1));
                let typings = wide_typings(std::slice::from_ref(&pair));
                self.env
                    .insert(name, Binding::Wide(HWideOperand::pair(pair.0, pair.1)));
                self.depth += 2;
                let body = self.t_stmts(rest, Mode::Exist);
                self.depth -= 2;
                quantify_group(Binder::Ex, level, 2, typings, HAssert::True, body)
            }
            Mode::Reach => {
                self.env.insert(name, Binding::Wide(wide_sentinel()));
                self.t_stmts(rest, Mode::Reach)
            }
        }
    }

    /// Two fresh universal slots for a 128-bit value, low half first, and the
    /// one hypothesis typing both — what a parameter, a `let … = @;` and a
    /// leaf of an aggregate introduction take universally.
    fn univ_wide_slots(&mut self) -> HWideOperand {
        let lo = HTerm::Local(self.next_slot());
        let hi = HTerm::Local(self.next_slot());
        self.univ_guards.push(typed_pair(&lo, &hi));
        HWideOperand::pair(lo, hi)
    }

    /// A compound-type `let … = @;`. A supported shape quantifies one variable
    /// per scalar leaf (slots under universal quantification, nested `Hall`
    /// binders under nested-universal, nested `HA_ex` binders under
    /// existential), subject to the cumulative leaf budget.
    /// [`Mode::Reach`] keeps its rejection: there a `@` is an operationally
    /// existential choice parameter shared with the compiled body, arriving as
    /// one scalar parameter per choice, and an aggregate cannot be represented
    /// without a choice-plan and lowering redesign.
    fn t_compound_uzumaki_let(
        &mut self,
        name: String,
        ty: TypeId,
        value_expr: ExprId,
        rest: &[StmtId],
        mode: Mode,
    ) -> HAssert {
        if !mode.binds_choice_slots()
            && let Some(shape) = self.agg_shape_of_type(ty)
        {
            let count = shape.leaf_count();
            if self.leaf_budget_exceeded(count) {
                self.error(
                    PCode::P013,
                    self.arena[value_expr].location,
                    format!(
                        "uzumaki (@) over compound type `{}` quantifies {count} scalar \
                         leaves{}, and this specification already holds {} of the \
                         {SPEC_FN_MAX_QUANTIFIED_LEAVES} one function may hold: every leaf \
                         becomes its own quantified variable with its own typing guard, and the \
                         assertion encoding caps how deeply one obligation may nest; quantify a \
                         smaller aggregate, or only the components the property actually reads",
                        TypeInfo::from_type_id(self.arena, ty),
                        wide_leaf_note(shape.holds_wide()),
                        self.leaves_introduced,
                    ),
                );
                if mode.allocates_slots() {
                    // Counter-only slot advance: source alignment without
                    // materializing the guard chain being reported.
                    self.slots += count;
                }
                self.env
                    .insert(name, Binding::Aggregate(AggValue::Sentinel));
                return self.t_stmts(rest, mode);
            }
            self.leaves_introduced += count;
            self.admit_aggregate_leaves(
                &shape,
                self.arena[value_expr].location,
                "a leaf of the `@`",
            );
            return match mode {
                Mode::Univ => {
                    let value = self.univ_agg_value(&shape);
                    self.env.insert(name, Binding::Aggregate(value));
                    self.t_stmts(rest, Mode::Univ)
                }
                Mode::UnivLvl => {
                    let mut next_level = self.depth;
                    let value = self.univ_lvl_agg_value(&shape, &mut next_level);
                    self.env.insert(name, Binding::Aggregate(value));
                    self.depth += count;
                    let body = self.t_stmts(rest, Mode::UnivLvl);
                    self.depth -= count;
                    (0..count).fold(body, |acc, _| HAssert::all(acc))
                }
                Mode::Exist => {
                    let mut next_level = self.depth;
                    let mut bounds = Vec::new();
                    let value = exist_agg_value(&shape, &mut next_level, &mut bounds);
                    self.env.insert(name, Binding::Aggregate(value));
                    self.depth += count;
                    let body = self.t_stmts(rest, Mode::Exist);
                    self.depth -= count;
                    // Innermost first, so the last level allocated becomes the
                    // innermost binder and a bound dropped over an unread leaf
                    // cascades outward — the same walk, and the same shared
                    // decision, every other binder site goes through. A 128-bit
                    // leaf is one group of two levels, typed whole or not at all.
                    bounds.into_iter().rev().fold(body, |acc, bound| {
                        quantify_group(
                            Binder::Ex,
                            bound.base_level,
                            bound.levels,
                            bound.typings,
                            HAssert::True,
                            acc,
                        )
                    })
                }
                Mode::Reach => unreachable!("excluded above"),
            };
        }
        self.t_rejected_compound_uzumaki_let(name, ty, value_expr, rest, mode)
    }

    /// The rejected half of a compound `let … = @;`: an out-of-surface compound,
    /// another non-scalar type, or any of them in reachability mode.
    ///
    /// The rejection is raised once and the binding still made, so the rest of
    /// the block translates against something: an aggregate gets a sentinel
    /// (its reads resolve silently, keeping one mistake to one message) and
    /// anything else gets the binding its mode would have given it, so later
    /// slot numbers and binder levels stay where the source puts them.
    fn t_rejected_compound_uzumaki_let(
        &mut self,
        name: String,
        ty: TypeId,
        value_expr: ExprId,
        rest: &[StmtId],
        mode: Mode,
    ) -> HAssert {
        self.emit_non_scalar_uzumaki(ty, self.arena[value_expr].location, mode);
        let aggregate = self.type_is_aggregate(ty);
        match mode {
            Mode::Univ => {
                let slot = self.next_slot();
                let binding = if aggregate {
                    Binding::Aggregate(AggValue::Sentinel)
                } else {
                    Binding::Slot(slot)
                };
                self.env.insert(name, binding);
                self.t_stmts(rest, Mode::Univ)
            }
            Mode::UnivLvl => {
                let level = self.depth;
                let binding = if aggregate {
                    Binding::Aggregate(AggValue::Sentinel)
                } else {
                    Binding::Level(level)
                };
                self.env.insert(name, binding);
                self.depth += 1;
                let body = self.t_stmts(rest, Mode::UnivLvl);
                self.depth -= 1;
                HAssert::all(body)
            }
            Mode::Exist => {
                let level = self.depth;
                let binding = if aggregate {
                    Binding::Aggregate(AggValue::Sentinel)
                } else {
                    Binding::Level(level)
                };
                self.env.insert(name, binding);
                self.depth += 1;
                let body = self.t_stmts(rest, Mode::Exist);
                self.depth -= 1;
                HAssert::ex(body)
            }
            Mode::Reach => {
                // A non-scalar `@` was never planned and already carries its
                // diagnostic above; an aggregate binds the sentinel so its
                // reads do not cascade.
                if aggregate {
                    self.env
                        .insert(name, Binding::Aggregate(AggValue::Sentinel));
                }
                self.t_stmts(rest, Mode::Reach)
            }
        }
    }

    /// Scopes the binders `defs` introduced by a pure `let` or a `const` over
    /// the rest of the block, dominated by the universal-slot guards pending at
    /// the binding.
    ///
    /// A pure `let` is not a structural statement, so a guard introduced earlier
    /// in the block is still undrained here. A witness constraint reads the very
    /// slots those guards type, so leaving the guards pending would put them
    /// *inside* the `HA_ex` — demanding the constraint at a slot nothing has
    /// typed yet, which is exactly the escape the slot guards exist to close.
    /// Draining first yields `Himpl guard (HA_ex (constraint ∧ …))`.
    ///
    /// A binding that introduced no binder drains nothing, so a `let` without a
    /// witness keeps the guard pending for the next structural statement.
    fn scoped_over_rest(&mut self, group: PendingGroup, rest: &[StmtId], mode: Mode) -> HAssert {
        if group.binders.is_empty() {
            return self.t_stmts(rest, mode);
        }
        let antecedent = self.drain_guards_over(HAssert::True);
        let body = self.scoped_under(group, |s| s.t_stmts(rest, mode));
        HAssert::imp(antecedent, body)
    }

    /// Commits a group as enclosing binders for the duration of `f`, then wraps
    /// what `f` built in them. The binders keep the levels they were allocated
    /// at, so `f` may read them and any binder it allocates itself takes a level
    /// beyond them.
    fn scoped_under<F>(&mut self, group: PendingGroup, f: F) -> HAssert
    where
        F: FnOnce(&mut Self) -> HAssert,
    {
        let outer_depth = self.depth;
        self.depth = group.base_level + binder_levels(&group.binders);
        let body = f(self);
        self.depth = outer_depth;
        wrap_binders(body, group)
    }

    /// A bare `if`, translated to its own contribution alone — the caller folds
    /// in the rest of the block. Universal mode is a conjunction of guarded
    /// implications (`nz`/`eqz` guards); existential mode is a strict disjunction
    /// of guarded conjunctions, so a non-denoting condition cannot fabricate a
    /// witness.
    ///
    /// The condition is translated once and read on both arms, so the binders it
    /// introduces are committed around the whole contribution rather than per
    /// arm. They stay inside what the caller's drain makes the consequent, which
    /// is why the guards need no draining here.
    ///
    /// An existential `if` whose arms both contribute nothing is refused
    /// ([`PCode::P022`]): its disjunction would state only that the condition
    /// has a value.
    fn t_if(
        &mut self,
        location: Location,
        condition: ExprId,
        then_block: BlockId,
        else_block: Option<BlockId>,
        mode: Mode,
    ) -> HAssert {
        let base = self.pending.len();
        let cond = self.term(condition, mode);
        let group = self.split_pending(base);
        self.scoped_under(group, |s| match mode {
            Mode::Univ | Mode::UnivLvl => {
                let then_h = s.arm(then_block, mode);
                if let Some(else_id) = else_block {
                    let else_h = s.arm(else_id, mode);
                    HAssert::and(
                        HAssert::imp(HAssert::nz(s.repeat_term(&cond)), then_h),
                        HAssert::imp(HAssert::eqz(cond), else_h),
                    )
                } else {
                    HAssert::imp(HAssert::nz(cond), then_h)
                }
            }
            // Reachability shares the existential shape: a branch's claim holds
            // on the arm the run takes, and its statements translate in the
            // enclosing mode so a reachability branch keeps reading its choice
            // parameters.
            Mode::Exist | Mode::Reach => {
                let reported = s.diags.len();
                let then_h = s.arm(then_block, mode);
                let else_h = else_block.map(|else_id| s.arm(else_id, mode));
                // An arm folds to `⊤` after a refusal too. One raised inside
                // it, a nested `P022` included, drops the construct it was
                // raised in; one raised earlier binds a name that reads as
                // `⊤` wherever a later `assert` compares it. Either way that
                // diagnostic is the one to report, not this.
                if then_h == HAssert::True
                    && else_h.as_ref().is_none_or(|h| *h == HAssert::True)
                    && s.antecedent == 0
                    && s.diags.len() == reported
                    && s.diags.iter().all(|d| d.code() == PCode::P022)
                {
                    s.refuse_claimless_existential_if(location);
                }
                if let Some(else_h) = else_h {
                    HAssert::or(
                        HAssert::and(HAssert::nz(s.repeat_term(&cond)), then_h),
                        HAssert::and(HAssert::eqz(cond), else_h),
                    )
                } else {
                    // No `else`: the else path is trivially satisfiable, so a
                    // determinate false condition alone discharges it.
                    HAssert::or(
                        HAssert::and(HAssert::nz(s.repeat_term(&cond)), then_h),
                        HAssert::eqz(cond),
                    )
                }
            }
        })
    }

    /// A block statement, dispatched on its kind. Under universal
    /// quantification an `assume` body translates existentially (its `@`s read
    /// as "some choice satisfies the filter"); `assume` flips between
    /// implication (universal) and conjunction (existential and reachability).
    ///
    /// A universal `assume` fuses the pending slot guards into the antecedent it
    /// already builds, so `let n: i32 = @; assume { assert(n > 1); }` states the
    /// slot's typing and the source filter as one hypothesis.
    fn t_block(&mut self, block_id: BlockId, rest: &[StmtId], mode: Mode) -> HAssert {
        let kind = self.arena[block_id].block_kind;
        // Inside a reachability body, a nested `assume`/`exists` block keeps
        // translating in reachability mode: its `@`s are choice parameters of
        // the enclosing function (the pre-scan hoisted them), so an
        // existential binder here would name a value the frame already holds.
        let nested_exist_mode = if mode.binds_choice_slots() {
            Mode::Reach
        } else {
            Mode::Exist
        };
        match kind {
            BlockKind::Assume => {
                let negative = mode.is_universal();
                self.antecedent += u32::from(negative);
                let body = self.scoped_block(block_id, nested_exist_mode);
                self.antecedent -= u32::from(negative);
                match mode {
                    Mode::Univ | Mode::UnivLvl => {
                        let antecedent = self.drain_guards_over(body);
                        HAssert::imp(antecedent, self.t_stmts(rest, mode))
                    }
                    Mode::Exist | Mode::Reach => HAssert::and(body, self.t_stmts(rest, mode)),
                }
            }
            BlockKind::Regular => {
                let body = self.scoped_block(block_id, mode);
                self.t_structural(body, rest, mode)
            }
            BlockKind::Forall => {
                if mode.binds_choice_slots() {
                    self.error_reach_forall(self.arena[block_id].location);
                }
                // Under an existential context the nested block is the
                // alternation itself: its statements read universally while its
                // `@`s bind logical variables, so the claim comes back as a
                // `Hall` the enclosing `HA_ex` encloses — the one shape a free
                // slot could not express, since the outer judgment would
                // quantify it and swap the two quantifiers.
                let body = self.scoped_block(block_id, self.branch_mode(block_id, mode));
                self.t_structural(body, rest, mode)
            }
            BlockKind::Exists => {
                let body = self.scoped_block(block_id, nested_exist_mode);
                self.t_structural(body, rest, mode)
            }
            BlockKind::Unique => {
                let body = self.unique_contribution(block_id, mode);
                self.t_structural(body, rest, mode)
            }
        }
    }

    /// A bare expression statement. A call becomes an `HA_app_ok` obligation at
    /// any result arity; any other expression is validated and dropped.
    fn t_expr_stmt(&mut self, expr: ExprId, rest: &[StmtId], mode: Mode) -> HAssert {
        if matches!(self.arena[expr].kind, Expr::FunctionCall { .. }) {
            let atom = self.eval_atom(|s| s.app_ok(expr, mode));
            self.t_structural(atom, rest, mode)
        } else {
            self.discard_term(expr, mode);
            self.t_stmts(rest, mode)
        }
    }

    /// Translates an expression for its diagnostics alone and drops both the
    /// term and every binder it introduced.
    ///
    /// The expression contributes no claim, so nothing wraps those binders.
    /// Leaving them pending would hand them to a later statement's atom, which
    /// wraps them at a depth where their levels name something else.
    fn discard_term(&mut self, expr: ExprId, mode: Mode) {
        let base = self.pending.len();
        if self.expr_is_wide(expr) {
            let _ = self.wide(expr, mode);
        } else {
            let _ = self.term(expr, mode);
        }
        self.pending.truncate(base);
    }

    /// Binds a block-local `const` as a pure term, exactly like a pure `let` —
    /// binders in its initializer scope over the rest of the block, where the
    /// inlined term is read.
    fn bind_const(&mut self, def_id: DefId, rest: &[StmtId], mode: Mode) -> HAssert {
        let Def::Constant {
            name, value, ty, ..
        } = &self.arena[def_id].kind
        else {
            return self.t_stmts(rest, mode);
        };
        let (name, value, ty) = (*name, *value, *ty);
        let base = self.pending.len();
        // An aggregate `const` binds a value tree exactly like an aggregate
        // pure `let`.
        if self.type_is_aggregate(ty) {
            let agg = if self.agg_shape_of_type(ty).is_none() {
                let _ = self.term(value, mode);
                AggValue::Sentinel
            } else {
                self.agg_value(value, mode)
            };
            let group = self.split_pending(base);
            self.env
                .insert(self.arena[name].name.clone(), Binding::Aggregate(agg));
            return self.scoped_over_rest(group, rest, mode);
        }
        let binding = if self.type_is_wide(ty) {
            Binding::Wide(self.wide(value, mode))
        } else {
            Binding::Term(self.term(value, mode))
        };
        let group = self.split_pending(base);
        self.env.insert(self.arena[name].name.clone(), binding);
        self.scoped_over_rest(group, rest, mode)
    }

    // ----- assertion-position translators -------------------------------

    /// Truthiness of an assertion expression.
    ///
    /// `&&`/`||` split into `HA_and`/`Hor`, which is already faithful to
    /// short-circuit evaluation — neither demands its right side on the arm the
    /// source skips. The right side's own witness constraints must join it
    /// there, or they would be demanded on both arms.
    fn p_expr(&mut self, expr: ExprId, mode: Mode) -> HAssert {
        match &self.arena[expr].kind {
            // Both grouping forms are peeled, and for the same reason: neither
            // contributes a value of its own, so a predicate written inside one
            // has to read as the predicate it is rather than collapsing into a
            // term. Whether an arithmetic-mode annotation belongs in this body
            // at all is settled before translation begins, by the scan that owns
            // `P017`; by the time a predicate reaches here the annotation is
            // either accepted and transparent or already reported.
            Expr::Parenthesized { expr: inner } | Expr::ArithMode { expr: inner, .. } => {
                let inner = *inner;
                return self.p_expr(inner, mode);
            }
            Expr::PrefixUnary {
                expr,
                op: UnaryOperatorKind::Not,
            } => {
                let expr = *expr;
                return self.n_expr(expr, mode);
            }
            Expr::Binary { left, right, op } => {
                let (left, right, op) = (*left, *right, op.clone());
                match op {
                    OperatorKind::And => {
                        let left_h = self.p_expr(left, mode);
                        let (right_h, right_defs) =
                            self.capture_definitions(|s| s.p_expr(right, mode));
                        return HAssert::and(left_h, HAssert::and(right_defs, right_h));
                    }
                    OperatorKind::Or => {
                        let left_h = self.p_expr(left, mode);
                        let (right_h, right_defs) =
                            self.capture_definitions(|s| s.p_expr(right, mode));
                        return HAssert::or(left_h, HAssert::and(right_defs, right_h));
                    }
                    OperatorKind::Eq
                    | OperatorKind::Ne
                    | OperatorKind::Lt
                    | OperatorKind::Le
                    | OperatorKind::Gt
                    | OperatorKind::Ge => {
                        return self.p_comparison(left, right, &op, mode);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        // Atom: a bool variable, a call, a literal, …
        HAssert::nz(self.term(expr, mode))
    }

    /// Falsiness of an assertion expression (the De Morgan dual of
    /// [`Self::p_expr`]). The right side's witness constraints ride with it into
    /// the dual arm, for the same reason.
    fn n_expr(&mut self, expr: ExprId, mode: Mode) -> HAssert {
        match &self.arena[expr].kind {
            // Both grouping forms, for the reason [`Self::p_expr`] gives.
            Expr::Parenthesized { expr: inner } | Expr::ArithMode { expr: inner, .. } => {
                let inner = *inner;
                return self.n_expr(inner, mode);
            }
            Expr::PrefixUnary {
                expr,
                op: UnaryOperatorKind::Not,
            } => {
                let expr = *expr;
                return self.p_expr(expr, mode);
            }
            Expr::Binary {
                left,
                right,
                op: OperatorKind::And,
            } => {
                let (left, right) = (*left, *right);
                let left_h = self.n_expr(left, mode);
                let (right_h, right_defs) = self.capture_definitions(|s| s.n_expr(right, mode));
                return HAssert::or(left_h, HAssert::and(right_defs, right_h));
            }
            Expr::Binary {
                left,
                right,
                op: OperatorKind::Or,
            } => {
                let (left, right) = (*left, *right);
                let left_h = self.n_expr(left, mode);
                let (right_h, right_defs) = self.capture_definitions(|s| s.n_expr(right, mode));
                return HAssert::and(left_h, HAssert::and(right_defs, right_h));
            }
            // A negated aggregate comparison flips to its leafwise dual; the
            // generic atom below would demand the aggregate as a single term.
            Expr::Binary {
                left,
                right,
                op: op @ (OperatorKind::Eq | OperatorKind::Ne),
            } if self.expr_is_aggregate(*left) || self.expr_is_aggregate(*right) => {
                let (left, right) = (*left, *right);
                let negated = matches!(op, OperatorKind::Eq);
                return self.aggregate_comparison(left, right, negated, mode);
            }
            _ => {}
        }
        // Atom: the strict positive zero-equality.
        HAssert::eqz(self.term(expr, mode))
    }

    /// A comparison in assertion position. An aggregate `==`/`!=` leaves
    /// first, through [`Self::aggregate_comparison`], which is leafwise
    /// `term_eq` in every mode; the mode dispatch below governs *scalar*
    /// comparison alone.
    ///
    /// Among scalar comparisons, `==` is the one operator whose encoding
    /// depends on the mode: strict `term_eq` on the existential and
    /// reachability paths, `nz(relop)` under universal quantification. A relop
    /// is defined whatever its operands are — over values of two different
    /// classes it is false, not undefined — so neither spelling says anything
    /// about the class of what it compares; that is stated separately, by the
    /// typing every quantified variable carries.
    ///
    /// Every other comparison, `!=` included, is the bare `nz(relop)`. A
    /// per-side `HA_defined` conjunct would add nothing: wasm-verifier's
    /// `ValidSpec` evaluates the payload through a strong-Kleene strictification
    /// (`Assertions.ktrue`) under which a negated equality already demands that
    /// both sides denote, so the definedness a disequality needs comes from the
    /// relop itself rather than from an emitted conjunct.
    ///
    /// That leaves scalar `!=` in a relop where scalar `==` is in a `term_eq`,
    /// and the asymmetry is kept deliberately rather than by omission. A
    /// downstream proof pays for it — one that assumes `a[0] != 3` and concludes
    /// over a leafwise aggregate disequality has to bridge "the `ne` relop is
    /// nonzero" to "these values differ" — and matching `!=` to `term_eq` would
    /// remove that step.
    ///
    /// The rule that keeps it is **positional, not operator-wise**. The
    /// existential and reachability modes are the positions that *pin* a value:
    /// an existential `@`'s witness, and — since an `assume` body translates in
    /// [`Mode::Exist`] even inside a universal function — the antecedent of a
    /// universal claim. `term_eq` is the pinning form, so `==` takes it there
    /// and the refutable relop in a claim position, which is exactly why the
    /// same operator flips between the two. `!=` never pins anything: there is
    /// no value it names, only a computation whose result must be nonzero, so it
    /// stays with the operator the program executes, at that operator's own
    /// width and signedness. Encoding it as `¬term_eq` would state a
    /// disequality of mathematical values where the program compares two i32
    /// registers — the same class of divergence the eager `&&`/`||` term had.
    ///
    /// The aggregate arm above is not an exception to that rule but a different
    /// question answered by the language: `==` at aggregate type compares
    /// *values*, and an aggregate's value is its ordered scalar leaves, so it is
    /// leafwise in every mode. The compiled comparison of frame pointers is the
    /// side that must change, tracked separately.
    fn p_comparison(
        &mut self,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        mode: Mode,
    ) -> HAssert {
        if matches!(op, OperatorKind::Eq | OperatorKind::Ne)
            && (self.expr_is_aggregate(left) || self.expr_is_aggregate(right))
        {
            let negated = matches!(op, OperatorKind::Ne);
            return self.aggregate_comparison(left, right, negated, mode);
        }
        if let Some(number) = self.number_type_of(left).and_then(wide_number) {
            return self.wide_comparison(left, right, op, number, mode);
        }
        let (num_ty, unsigned) = self.operand_class(left);
        let ta = self.term(left, mode);
        let tb = self.term(right, mode);
        match op {
            OperatorKind::Eq => match mode {
                // Both universal modes take the refutable relop reading; only
                // the binder channel differs between them, and an `==` reads no
                // binder. Folding either into the existential arm would flip
                // the polarity of every equality in a universal claim.
                Mode::Univ | Mode::UnivLvl => HAssert::nz(relop(num_ty, HRelop::Eq, ta, tb)),
                Mode::Exist | Mode::Reach => HAssert::TermEq(ta, tb),
            },
            OperatorKind::Ne => HAssert::nz(relop(num_ty, HRelop::Ne, ta, tb)),
            OperatorKind::Lt => HAssert::nz(relop(num_ty, signed_relop(unsigned, Lt), ta, tb)),
            OperatorKind::Le => HAssert::nz(relop(num_ty, signed_relop(unsigned, Le), ta, tb)),
            OperatorKind::Gt => HAssert::nz(relop(num_ty, signed_relop(unsigned, Gt), ta, tb)),
            OperatorKind::Ge => HAssert::nz(relop(num_ty, signed_relop(unsigned, Ge), ta, tb)),
            _ => unreachable!("p_comparison only handles comparison operators"),
        }
    }

    /// A comparison of two 128-bit operands in assertion position, on the
    /// rule [`Self::p_comparison`] states for one-word operands.
    ///
    /// Every comparison is `W_true (W_rel …)` — the same `nz` of an `i32`
    /// truth term a one-word comparison is — except `==` where an equality
    /// pins (the existential and reachability positions). There a one-word
    /// `==` is the strict `term_eq`, and the 128-bit equivalent is `term_eq`
    /// of each half: true exactly where the two values are one, which is the
    /// 64-bit reading half by half and the leafwise reading an aggregate `==`
    /// already has.
    ///
    /// Only while both operands always denote, though. Two conjuncts are
    /// refuted as soon as one is, so over an extension of a term that can
    /// trap — `(x / y) as u128 == k` — the half that does not read the trap
    /// would refute the comparison where the program traps, and inside an
    /// `assume` that excludes the input. The single `W_true (W_rel WR_eq …)`
    /// atom keeps the trap inside the atom, as a one-word comparison does.
    fn wide_comparison(
        &mut self,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        number: NumberType,
        mode: Mode,
    ) -> HAssert {
        let rel = wide_relation(op, number.is_signed())
            .expect("p_comparison only handles comparison operators");
        let a = self.wide(left, mode);
        let b = self.wide(right, mode);
        let pins = match mode {
            Mode::Exist | Mode::Reach => true,
            Mode::Univ | Mode::UnivLvl => false,
        };
        match rel {
            HWideRel::Eq if pins && !operand_may_fail(&a) && !operand_may_fail(&b) => {
                let (a_lo, a_hi) = self.operand_halves(&a);
                let (b_lo, b_hi) = self.operand_halves(&b);
                HAssert::and(HAssert::TermEq(a_lo, b_lo), HAssert::TermEq(a_hi, b_hi))
            }
            HWideRel::Eq
            | HWideRel::Ne
            | HWideRel::LtU
            | HWideRel::LeU
            | HWideRel::GtU
            | HWideRel::GeU
            | HWideRel::LtS
            | HWideRel::LeS
            | HWideRel::GtS
            | HWideRel::GeS => HAssert::wide_holds(rel, a, b),
        }
    }

    // ----- term translation ---------------------------------------------

    /// Translates an expression to a term. On an untranslatable expression a
    /// diagnostic is recorded and a zero sentinel returned, so a single pass
    /// still collects every problem before the build is discarded.
    fn term(&mut self, expr: ExprId, mode: Mode) -> HTerm {
        // Every position that can hold a 128-bit value asks for it through
        // [`Self::wide`]: an operand of a 128-bit operator or comparison, a
        // conversion's operand, a call argument, a `let`. What is left is a
        // position that takes one machine word — an array index — and there a
        // 128-bit value has no single term to be.
        if let Some(number) = self.number_type_of(expr).and_then(wide_number) {
            self.error(
                PCode::P004,
                self.arena[expr].location,
                wide_in_word_position_message(number),
            );
            return zero_sentinel();
        }
        match &self.arena[expr].kind {
            Expr::Parenthesized { expr } => {
                let expr = *expr;
                self.term(expr, mode)
            }
            Expr::NumberLiteral { value } => {
                let value = value.clone();
                self.number_literal(expr, &value)
            }
            Expr::BoolLiteral { value } => HTerm::Const(HConst::I32(i32::from(*value))),
            // A module constant, bare or qualified, is its computed value. Asked
            // first: a qualified constant has an enum variant's shape, and name
            // resolution has already decided that a local of the same name
            // shadows it by recording no constant for the expression.
            Expr::Identifier(_) | Expr::TypeMemberAccess { .. }
                if self.ctx.module_const_ref(expr).is_some() =>
            {
                self.module_const_term(expr)
            }
            Expr::TypeMemberAccess {
                expr: type_expr,
                name,
            } => {
                let (type_expr, name) = (*type_expr, *name);
                self.enum_variant(expr, type_expr, name)
            }
            Expr::Identifier(ident_id) => {
                let ident_id = *ident_id;
                self.identifier(expr, ident_id)
            }
            Expr::Binary { left, right, op } => {
                let (left, right, op) = (*left, *right, op.clone());
                self.binary(expr, left, right, &op, mode)
            }
            Expr::PrefixUnary { expr: inner, op } => {
                let (inner, op) = (*inner, op.clone());
                self.unary(expr, inner, &op, mode)
            }
            Expr::FunctionCall { .. } => self.call_term(expr, mode),
            // An unnamed draw, wherever a scalar value is read: the same free
            // choice a call argument makes, translated the same way. A
            // reachability body needs no check of its own, because the choice
            // plan it reads is what refuses a compound `@` there.
            Expr::Uzumaki if mode == Mode::Reach || self.expr_is_scalar(expr) => {
                self.uzumaki_argument(expr, mode)
            }
            Expr::Uzumaki => {
                self.error(
                    PCode::P006,
                    self.arena[expr].location,
                    "a struct or array uzumaki (@) can only be bound by a `let` inside a \
                     translated spec body"
                        .to_string(),
                );
                zero_sentinel()
            }
            Expr::ArrayIndexAccess { .. } | Expr::MemberAccess { .. } => {
                // A scalar read out of an aggregate: resolve the access chain
                // against the value tree and take the leaf's term.
                match self.agg_value(expr, mode) {
                    AggValue::Scalar(term) => term,
                    // A 128-bit leaf carries its type on the read, which the
                    // gate above refused before the chain was walked.
                    AggValue::Sentinel | AggValue::Wide(_) => zero_sentinel(),
                    AggValue::Array(_) | AggValue::Struct(_) => {
                        // An aggregate-valued access read in scalar term
                        // position — ill-typed source the checker rejects
                        // before translation; kept as a diagnostic rather
                        // than an invariant so a checker gap degrades softly.
                        self.error_non_scalar_expr(expr);
                        zero_sentinel()
                    }
                }
            }
            Expr::StructLiteral { .. } => {
                self.error_no_encoding(self.arena[expr].location, "a struct literal");
                zero_sentinel()
            }
            Expr::ArrayLiteral { .. } => {
                self.error_no_encoding(self.arena[expr].location, "an array literal");
                zero_sentinel()
            }
            Expr::ArrayRepeat { .. } => {
                self.error_no_encoding(self.arena[expr].location, "a repeated array literal");
                zero_sentinel()
            }
            Expr::StringLiteral { .. } => {
                self.error_no_encoding(self.arena[expr].location, "a string literal");
                zero_sentinel()
            }
            Expr::Cast { expr: operand, .. } => {
                let operand = *operand;
                self.cast(expr, operand, mode)
            }
            // Transparent, deliberately. An annotation that has no business in
            // this body was already reported by the scan that owns `P017`, and
            // the obligation of a function that raised a diagnostic is thrown
            // away — so the only annotation that reaches a term for real is the
            // one a reachability body is allowed to write, whose whole purpose
            // is that the term be the one the unmarked spelling produces.
            Expr::ArithMode { expr: inner, .. } => {
                let inner = *inner;
                self.term(inner, mode)
            }
            Expr::UnitLiteral | Expr::Type(_) => {
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    non_scalar_term_message(&"()"),
                );
                zero_sentinel()
            }
        }
    }

    /// The conversion `operand as T` at `expr`: the wrapping one, whatever mode
    /// governs it, mirroring `lower_cast_expression` in `crate::compiler` on the
    /// path that compiles it under `wrapping(...)`.
    ///
    /// A value rides canonical in its machine word — a 64-bit type in an `i64`,
    /// every other type in an `i32` holding its mathematical value — so the term
    /// changes class exactly where the instruction does: an `i32`-class source
    /// widened to `i64` is extended by the *source's* signedness, an `i64`
    /// source narrowed to the `i32` class is wrapped, and within one class the
    /// bits already are the result's. A conversion that can lose a value is
    /// then re-narrowed to a sub-word target, as the compiled wrapping path
    /// does; one that cannot produces a value the target holds and adds
    /// nothing.
    ///
    /// No obligation that the value fits is emitted. Where a conversion may
    /// trap — a checked one in a reachability body — the scan that owns `P017`
    /// has already refused it, so the wrapping reading is the only one that
    /// reaches a term.
    fn cast(&mut self, expr: ExprId, operand: ExprId, mode: Mode) -> HTerm {
        let (Some(from), Some(to), Some(kind)) = (
            self.number_type_of(operand),
            self.number_type_of(expr),
            self.ctx.cast_kind(expr),
        ) else {
            // The checker records both integer types and the conversion's kind
            // for every conversion it accepts; one that arrives without them
            // was refused there, and the refusal is the diagnostic that matters.
            self.error(
                PCode::P004,
                self.arena[expr].location,
                unknown_type_term_message(),
            );
            return zero_sentinel();
        };
        // A conversion to a 128-bit type is a 128-bit value, which only
        // [`Self::wide`] translates; [`Self::term`]'s gate refuses it before
        // dispatching here.
        debug_assert!(
            wide_number(to).is_none(),
            "a conversion to `{}` reached the one-word conversion",
            to.as_str()
        );
        // From a 128-bit source the conversion keeps the low bits, so it reads
        // the low half of the operand's leaf pair and goes on exactly as a
        // conversion from a 64-bit source would: wrapped to the `i32` class,
        // then re-narrowed to a sub-word target.
        let (term, from) = if wide_number(from).is_some() {
            let operand = self.wide(operand, mode);
            let from = if from.is_signed() {
                NumberType::I64
            } else {
                NumberType::U64
            };
            (wide_halves(&operand).0, from)
        } else {
            (self.term(operand, mode), from)
        };
        let (from_kind, to_kind) = (TypeInfoKind::Number(from), TypeInfoKind::Number(to));
        let converted = match (num_class(Some(&from_kind)), num_class(Some(&to_kind))) {
            (HNumType::I32, HNumType::I64) => {
                let extend = if from.is_signed() {
                    HCvt::ExtendS
                } else {
                    HCvt::ExtendU
                };
                HTerm::Cvt(extend, Box::new(term))
            }
            (HNumType::I64, HNumType::I32) => HTerm::Cvt(HCvt::WrapI64, Box::new(term)),
            (HNumType::I32, HNumType::I32) | (HNumType::I64, HNumType::I64) => term,
        };
        match kind {
            CastKind::Narrowing => narrow(converted, Some(&to_kind)),
            CastKind::Lossless => converted,
        }
    }

    /// A number literal, parsed and widened exactly as code generation lowers it.
    ///
    /// The recorded type is an invariant of the phases that ran before this one,
    /// not something to fall back from: a literal that arrives untyped means an
    /// earlier phase failed to type it, and denoting it `i32` anyway would put a
    /// constant into a proof obligation that the compiled program never computes
    /// — the obligation would then be about a different program than the one that
    /// runs.
    fn number_literal(&mut self, expr: ExprId, value: &str) -> HTerm {
        let kind = self
            .ctx
            .get_node_typeinfo(node_expr(expr))
            .map(|t| t.kind)
            .expect(
                "literal reached hassert translation without a recorded type — the type checker \
                 records a type for every literal",
            );
        match kind {
            TypeInfoKind::Number(width) => {
                if let Some(constant) = number_const(width, value) {
                    HTerm::Const(constant)
                } else {
                    // Not reached from `term`, whose 128-bit gate takes the
                    // literal first; kept so the match over widths is total.
                    self.error(
                        PCode::P004,
                        self.arena[expr].location,
                        wide_in_word_position_message(width),
                    );
                    zero_sentinel()
                }
            }
            other => {
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    non_scalar_term_message(&other),
                );
                zero_sentinel()
            }
        }
    }

    /// A scalar module constant read in term position: its computed value, as
    /// the constant code generation emits for it. An aggregate one read whole
    /// is rejected exactly as an aggregate binding is — an aggregate is not a
    /// term — and one with no value has its own diagnostic already, so it
    /// stays silent.
    fn module_const_term(&mut self, expr: ExprId) -> HTerm {
        match self.module_const(expr) {
            Some(value) if value.is_compound() => {
                self.error_non_scalar_expr(expr);
                zero_sentinel()
            }
            // A 128-bit scalar is taken by `term`'s gate before this call; the
            // fallback exists because `const_scalar_term` is total.
            Some(value) => const_scalar_term(value).unwrap_or_else(|number| {
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    wide_in_word_position_message(number),
                );
                zero_sentinel()
            }),
            None => zero_sentinel(),
        }
    }

    /// The computed value of the module constant `expr` names, or `None` when
    /// the expression names none or its initializer has no value.
    fn module_const(&self, expr: ExprId) -> Option<&'a ConstValue> {
        let ctx = self.ctx;
        ctx.module_const_value(ctx.module_const_ref(expr)?)
    }

    /// A module constant's value, or the part of one a constant access chain
    /// selected, read as a value tree at `at`.
    ///
    /// The leaves of an array or struct are constants, and they cost the leaf
    /// budget exactly as a literal's do: a comparison against the value nests
    /// one conjunct per leaf, and a non-constant index into it defines the
    /// element by one case per element. The count is read off the computed
    /// value and checked before the tree is built, so a constant too large for
    /// one obligation is refused rather than expanded. A scalar is one
    /// constant term and costs nothing, as it does in term position.
    fn module_const_agg_value(&mut self, at: ExprId, value: &ConstValue) -> AggValue {
        if value.is_compound() && self.counted_child != Some(at) {
            let count = const_leaf_count(value);
            if count > 0 && self.leaf_budget_exceeded(count) {
                let rendered = self
                    .ctx
                    .get_node_typeinfo(node_expr(at))
                    .map_or_else(|| "this value".to_string(), |t| t.to_string());
                self.error(
                    PCode::P013,
                    self.arena[at].location,
                    format!(
                        "this `{rendered}` constant value has {count} scalar leaves{}, and this \
                         specification already holds {} of the \
                         {SPEC_FN_MAX_QUANTIFIED_LEAVES} one function may hold: each leaf \
                         becomes a term of its own, a comparison against the value or a \
                         non-constant index into it nests one conjunct per leaf, and the \
                         assertion encoding caps how deeply one obligation may nest; read the \
                         elements you need at constant indices, or state the property over a \
                         smaller constant",
                        wide_leaf_note(const_holds_wide(value)),
                        self.leaves_introduced,
                    ),
                );
                return AggValue::Sentinel;
            }
            self.leaves_introduced += count;
        }
        const_agg_value(value)
    }

    /// Takes the leading constant steps of a chain that reads a module
    /// constant inside the constant's computed value, so `TABLE[3]` or
    /// `GRID[1].xs[0]` reaches the one element it names without building any
    /// other. Stops at the first non-constant index, whose case split needs
    /// every element of the array it indexes.
    ///
    /// Returns the value reached, the access expression that reached it, and
    /// the number of steps taken; `None` when a step was rejected, with its
    /// diagnostic recorded, exactly as [`Self::walk_step`] rejects it.
    fn walk_const_steps(
        &mut self,
        base: ExprId,
        mut value: &'a ConstValue,
        steps: &[AccessStep],
    ) -> Option<(&'a ConstValue, ExprId, usize)> {
        let mut reached = base;
        for (taken, step) in steps.iter().enumerate() {
            value = match *step {
                AccessStep::Field { at, name } => {
                    let Some(field) = value.field(&self.arena[name].name) else {
                        self.error_non_scalar_expr(at);
                        return None;
                    };
                    reached = at;
                    field
                }
                AccessStep::Index { at, index } => {
                    let Some(len) = value.element_count() else {
                        self.error_non_scalar_expr(at);
                        return None;
                    };
                    let Some(k) = self.fold_const_index(index) else {
                        return Some((value, reached, taken));
                    };
                    let position = k.to_u128().and_then(|p| u32::try_from(p).ok());
                    let Some(element) = position.and_then(|p| value.element(p)) else {
                        let _ = self.reject_out_of_bounds(index, k, len as usize);
                        return None;
                    };
                    reached = at;
                    element
                }
            };
        }
        Some((value, reached, steps.len()))
    }

    /// An enum variant reference, lowered to its zero-based tag constant.
    fn enum_variant(&mut self, expr: ExprId, type_expr: ExprId, name: IdentId) -> HTerm {
        let variant = self.arena[name].name.clone();
        let enum_info = match self.ctx.get_node_typeinfo(node_expr(expr)).map(|t| t.kind) {
            Some(TypeInfoKind::Enum(_, key)) => self.ctx.lookup_enum(&key),
            _ => None,
        }
        .or_else(|| {
            let type_name = self.type_expr_name(type_expr)?;
            self.ctx.lookup_enum_in(&type_name, self.module_path)
        });

        if let Some(info) = enum_info {
            let tag = i32::try_from(info.variant_index(&variant).unwrap_or(0)).unwrap_or(0);
            HTerm::Const(HConst::I32(tag))
        } else {
            self.error(
                PCode::P004,
                self.arena[expr].location,
                unknown_type_term_message(),
            );
            zero_sentinel()
        }
    }

    /// An identifier, resolved through the environment. A universal slot becomes
    /// `T_local`; an existential variable becomes `T_lvar` at its level (finalized
    /// later); a pure `let` inlines its stored term. An aggregate binding read
    /// whole in scalar term position is rejected — an aggregate is not a term —
    /// except for the sentinel of an already-rejected aggregate, which stays
    /// silent so one mistake yields one message.
    fn identifier(&mut self, expr: ExprId, ident_id: IdentId) -> HTerm {
        let binding = self.env.get(&self.arena[ident_id].name);
        match binding.as_deref() {
            Some(Binding::Slot(n)) => HTerm::Local(*n),
            Some(Binding::Level(level)) => HTerm::LVar(*level),
            Some(Binding::Term(term) | Binding::Aggregate(AggValue::Scalar(term))) => {
                self.repeat_term(term)
            }
            // A 128-bit binding read as one word is refused by `term`'s gate
            // before this lookup, from the type the read carries.
            Some(Binding::Aggregate(AggValue::Sentinel) | Binding::Wide(_)) => zero_sentinel(),
            Some(Binding::Aggregate(_)) | None => {
                self.error_non_scalar_expr(expr);
                zero_sentinel()
            }
        }
    }

    /// A binary expression as a term, mirroring `lower_binary_expression`: the
    /// number class and signedness come from the left operand, sub-word results
    /// are narrowed after the arithmetic and bitwise operators, and `**` has no
    /// encoding.
    ///
    /// `&&`/`||` are the two operators `lower_binary_expression` does not
    /// itself lower — it hands them to `lower_short_circuit_binary` and leaves
    /// `unreachable!` in their place. They leave here the same way, through
    /// [`Self::short_circuit`], before the narrowing tail.
    fn binary(
        &mut self,
        expr: ExprId,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        mode: Mode,
    ) -> HTerm {
        if matches!(op, OperatorKind::Pow) {
            self.error_no_encoding(self.arena[expr].location, "`**` (the power operator)");
            return zero_sentinel();
        }
        if matches!(op, OperatorKind::And | OperatorKind::Or) {
            return self.short_circuit(left, right, op, mode);
        }
        // A comparison of two 128-bit operands is an `i32` truth term like
        // any other; every other 128-bit operator has a 128-bit result, which
        // only `wide` translates and `term`'s gate refuses before this point.
        if let Some(number) = self.number_type_of(left).and_then(wide_number) {
            let rel = wide_relation(op, number.is_signed())
                .expect("a 128-bit operator with a 128-bit result is translated by `wide`");
            let a = self.wide(left, mode);
            let b = self.wide(right, mode);
            return HTerm::wide_rel(rel, a, b);
        }
        let (num_ty, unsigned) = self.operand_class(left);
        let l = self.term(left, mode);
        let r = self.term(right, mode);
        let term = match op {
            OperatorKind::Add => binop(num_ty, HBinop::Add, l, r),
            OperatorKind::Sub => binop(num_ty, HBinop::Sub, l, r),
            OperatorKind::Mul => binop(num_ty, HBinop::Mul, l, r),
            OperatorKind::Div => binop(
                num_ty,
                if unsigned { HBinop::DivU } else { HBinop::DivS },
                l,
                r,
            ),
            OperatorKind::Mod => binop(
                num_ty,
                if unsigned { HBinop::RemU } else { HBinop::RemS },
                l,
                r,
            ),
            OperatorKind::BitAnd => binop(num_ty, HBinop::And, l, r),
            OperatorKind::BitOr => binop(num_ty, HBinop::Or, l, r),
            OperatorKind::BitXor => binop(num_ty, HBinop::Xor, l, r),
            OperatorKind::Shl => binop(num_ty, HBinop::Shl, l, r),
            OperatorKind::Shr => binop(
                num_ty,
                if unsigned { HBinop::ShrU } else { HBinop::ShrS },
                l,
                r,
            ),
            OperatorKind::And | OperatorKind::Or => {
                unreachable!("`&&`/`||` handled above")
            }
            OperatorKind::Eq => relop(num_ty, HRelop::Eq, l, r),
            OperatorKind::Ne => relop(num_ty, HRelop::Ne, l, r),
            OperatorKind::Lt => relop(num_ty, signed_relop(unsigned, Lt), l, r),
            OperatorKind::Le => relop(num_ty, signed_relop(unsigned, Le), l, r),
            OperatorKind::Gt => relop(num_ty, signed_relop(unsigned, Gt), l, r),
            OperatorKind::Ge => relop(num_ty, signed_relop(unsigned, Ge), l, r),
            OperatorKind::Pow => unreachable!("`**` handled above"),
        };
        if narrows(op) {
            let left_kind = self.ctx.get_node_typeinfo(node_expr(left)).map(|t| t.kind);
            narrow(term, left_kind.as_ref())
        } else {
            term
        }
    }

    /// A term-position `&&`/`||`, mirroring `lower_short_circuit_binary`:
    /// `a && b` computes `if a != 0 then b else 0` and `a || b` computes
    /// `if a != 0 then 1 else b`, over canonical 0/1 truth values.
    ///
    /// The term language has no conditional and is strict in every operand, so
    /// the result is a fresh logical variable pinned by a two-armed constraint
    /// naming the same two cases. The constraints the right operand introduced
    /// ride in the arm that evaluates it: on the other arm the source never
    /// computes it, so demanding it there would refute an obligation the program
    /// satisfies.
    fn short_circuit(
        &mut self,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        mode: Mode,
    ) -> HTerm {
        let l = self.term(left, mode);
        let (r, right_defs) = self.capture_definitions(|s| s.term(right, mode));
        let taken = HAssert::nz(self.repeat_term(&l));
        let skipped = HAssert::eqz(l);
        match op {
            OperatorKind::And => self.bind_witness(|v| {
                HAssert::or(
                    HAssert::and(
                        taken,
                        HAssert::and(right_defs, HAssert::TermEq(v.clone(), r)),
                    ),
                    HAssert::and(
                        skipped,
                        HAssert::TermEq(v.clone(), HTerm::Const(HConst::I32(0))),
                    ),
                )
            }),
            OperatorKind::Or => self.bind_witness(|v| {
                HAssert::or(
                    HAssert::and(
                        taken,
                        HAssert::TermEq(v.clone(), HTerm::Const(HConst::I32(1))),
                    ),
                    HAssert::and(
                        skipped,
                        HAssert::and(right_defs, HAssert::TermEq(v.clone(), r)),
                    ),
                )
            }),
            _ => unreachable!("short_circuit only handles `&&` and `||`"),
        }
    }

    /// A prefix-unary expression as a term, mirroring code generation: negation
    /// is `0 - x` (narrowed), logical `!` is the term-level `i32.eqz`
    /// (`relop Eq 0`), bitwise `~` is `xor -1` (narrowed).
    fn unary(&mut self, expr: ExprId, inner: ExprId, op: &UnaryOperatorKind, mode: Mode) -> HTerm {
        let kind = self.ctx.get_node_typeinfo(node_expr(expr)).map(|t| t.kind);
        let num_ty = num_class(kind.as_ref());
        let is_i64 = num_ty == HNumType::I64;
        let inner_term = self.term(inner, mode);
        match op {
            UnaryOperatorKind::Neg => {
                let zero = if is_i64 {
                    HTerm::Const(HConst::I64(0))
                } else {
                    HTerm::Const(HConst::I32(0))
                };
                let sub = binop(num_ty, HBinop::Sub, zero, inner_term);
                if is_i64 {
                    sub
                } else {
                    narrow(sub, kind.as_ref())
                }
            }
            UnaryOperatorKind::Not => relop(
                HNumType::I32,
                HRelop::Eq,
                inner_term,
                HTerm::Const(HConst::I32(0)),
            ),
            UnaryOperatorKind::BitNot => {
                let minus_one = if is_i64 {
                    HTerm::Const(HConst::I64(-1))
                } else {
                    HTerm::Const(HConst::I32(-1))
                };
                let xor = binop(num_ty, HBinop::Xor, inner_term, minus_one);
                if is_i64 {
                    xor
                } else {
                    narrow(xor, kind.as_ref())
                }
            }
        }
    }

    // ----- 128-bit translation --------------------------------------------

    /// Translates an expression of a 128-bit type to the leaf operand that
    /// stands for its value: a pair of slots or levels, a constant, an
    /// extension of a one-word term — never an operator. Every operator result
    /// is pinned to a fresh witness pair by its definition and the pair is
    /// returned, so every operand of every 128-bit node is a leaf, the
    /// obligation stays linear in the source, and the IR needs no recursive
    /// 128-bit sort.
    ///
    /// Every operator denotes the wrapping machine operation modulo 2^128, as
    /// all arithmetic in an obligation does. On an untranslatable expression a
    /// diagnostic is recorded and the zero constant returned, as
    /// [`Self::term`] does.
    fn wide(&mut self, expr: ExprId, mode: Mode) -> HWideOperand {
        match &self.arena[expr].kind {
            Expr::Parenthesized { expr: inner } | Expr::ArithMode { expr: inner, .. } => {
                let inner = *inner;
                self.wide(inner, mode)
            }
            Expr::NumberLiteral { value } => {
                let value = value.clone();
                self.wide_literal(expr, &value)
            }
            Expr::Identifier(_) | Expr::TypeMemberAccess { .. }
                if self.ctx.module_const_ref(expr).is_some() =>
            {
                match self.module_const(expr) {
                    Some(ConstValue::Int { value, .. }) => wide_constant(*value),
                    // A constant with no value carries its own diagnostic.
                    _ => wide_sentinel(),
                }
            }
            Expr::Identifier(ident_id) => {
                let binding = self.env.get(&self.arena[*ident_id].name);
                match binding.as_deref() {
                    Some(Binding::Wide(operand)) => {
                        if self.charge_nodes(operand.node_count()) {
                            operand.clone()
                        } else {
                            wide_sentinel()
                        }
                    }
                    // A refused draw, already diagnosed.
                    Some(Binding::Aggregate(AggValue::Sentinel)) => wide_sentinel(),
                    _ => {
                        self.error_non_scalar_expr(expr);
                        wide_sentinel()
                    }
                }
            }
            Expr::ArrayIndexAccess { .. }
            | Expr::MemberAccess { .. }
            | Expr::FunctionCall { .. } => {
                match self.agg_value(expr, mode) {
                    AggValue::Wide(operand) => operand,
                    AggValue::Sentinel => wide_sentinel(),
                    AggValue::Scalar(_) | AggValue::Array(_) | AggValue::Struct(_) => {
                        self.error_non_scalar_expr(expr);
                        wide_sentinel()
                    }
                }
            }
            Expr::Binary { left, right, op } => {
                let (left, right, op) = (*left, *right, op.clone());
                self.wide_binary(expr, left, right, &op, mode)
            }
            Expr::PrefixUnary { expr: inner, op } => {
                let (inner, op) = (*inner, op.clone());
                self.wide_unary(expr, inner, &op, mode)
            }
            Expr::Cast { expr: operand, .. } => {
                let operand = *operand;
                self.wide_cast(expr, operand, mode)
            }
            Expr::Uzumaki => self.wide_uzumaki_argument(mode),
            Expr::BoolLiteral { .. }
            | Expr::StringLiteral { .. }
            | Expr::UnitLiteral
            | Expr::Type(_)
            | Expr::TypeMemberAccess { .. }
            | Expr::StructLiteral { .. }
            | Expr::ArrayLiteral { .. }
            | Expr::ArrayRepeat { .. } => {
                // None of these has a 128-bit type in a checked program.
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    unknown_type_term_message(),
                );
                wide_sentinel()
            }
        }
    }

    /// A number literal typed at a 128-bit width: its two's-complement bits.
    fn wide_literal(&mut self, expr: ExprId, value: &str) -> HWideOperand {
        if let Some(width) = self.number_type_of(expr) {
            return wide_constant(number_value(width, value));
        }
        self.error(
            PCode::P004,
            self.arena[expr].location,
            unknown_type_term_message(),
        );
        wide_sentinel()
    }

    /// A binary operator with a 128-bit result: `+ - * & | ^` pinned by
    /// `W_def`, `/` and `%` by the division forms, a shift refused.
    ///
    /// Signedness is the result type's, which is both operands' type.
    fn wide_binary(
        &mut self,
        expr: ExprId,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        mode: Mode,
    ) -> HWideOperand {
        let number = self.number_type_of(expr).unwrap_or(NumberType::U128);
        let def_op = match op {
            OperatorKind::Add => HWideOp::Add,
            OperatorKind::Sub => HWideOp::Sub,
            OperatorKind::Mul => HWideOp::Mul,
            OperatorKind::BitAnd => HWideOp::And,
            OperatorKind::BitOr => HWideOp::Or,
            OperatorKind::BitXor => HWideOp::Xor,
            OperatorKind::Div => {
                let n = self.wide(left, mode);
                let d = self.wide(right, mode);
                let division = WidePartiality::Division;
                if self.refuse_partial_wide_in_antecedent(expr, "/", number, division) {
                    return wide_sentinel();
                }
                return self.pin_wide_quotient(number.is_signed(), n, d);
            }
            OperatorKind::Mod => {
                let n = self.wide(left, mode);
                let d = self.wide(right, mode);
                let division = WidePartiality::Division;
                if self.refuse_partial_wide_in_antecedent(expr, "%", number, division) {
                    return wide_sentinel();
                }
                return self.pin_wide_remainder(number.is_signed(), n, d);
            }
            OperatorKind::Shl | OperatorKind::Shr => {
                self.error(
                    PCode::P002,
                    self.arena[expr].location,
                    wide_shift_message(binary_operator_spelling(op), number),
                );
                return wide_sentinel();
            }
            OperatorKind::Pow => {
                self.error_no_encoding(self.arena[expr].location, "`**` (the power operator)");
                return wide_sentinel();
            }
            OperatorKind::And
            | OperatorKind::Or
            | OperatorKind::Eq
            | OperatorKind::Ne
            | OperatorKind::Lt
            | OperatorKind::Le
            | OperatorKind::Gt
            | OperatorKind::Ge => {
                // A `bool` result, never a 128-bit one, in a checked program.
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    unknown_type_term_message(),
                );
                return wide_sentinel();
            }
        };
        let a = self.wide(left, mode);
        let b = self.wide(right, mode);
        if operand_may_fail(&a) || operand_may_fail(&b) {
            let op = binary_operator_spelling(op);
            if self.refuse_partial_wide_in_antecedent(expr, op, number, WidePartiality::Operand) {
                return wide_sentinel();
            }
        }
        self.pin_wide_def(def_op, a, b)
    }

    /// A prefix operator with a 128-bit result: `-x` is `0 - x` and `~x` is
    /// `x ^ (2^128 - 1)`, both pinned by `W_def`. Over a constant they are
    /// folded instead, so a negative literal stays the constant it names.
    fn wide_unary(
        &mut self,
        expr: ExprId,
        inner: ExprId,
        op: &UnaryOperatorKind,
        mode: Mode,
    ) -> HWideOperand {
        let operand = self.wide(inner, mode);
        if operand_may_fail(&operand) {
            let spelling = match op {
                UnaryOperatorKind::Neg => "-",
                UnaryOperatorKind::BitNot => "~",
                UnaryOperatorKind::Not => "!",
            };
            let number = self.number_type_of(expr).unwrap_or(NumberType::U128);
            if self.refuse_partial_wide_in_antecedent(
                expr,
                spelling,
                number,
                WidePartiality::Operand,
            ) {
                return wide_sentinel();
            }
        }
        match op {
            UnaryOperatorKind::Neg => match operand {
                HWideOperand::Const(bits) => {
                    HWideOperand::constant(bits.get().wrapping_neg())
                }
                operand => self.pin_wide_def(HWideOp::Sub, HWideOperand::constant(0), operand),
            },
            UnaryOperatorKind::BitNot => match operand {
                HWideOperand::Const(bits) => HWideOperand::constant(!bits.get()),
                operand => {
                    self.pin_wide_def(HWideOp::Xor, operand, HWideOperand::constant(u128::MAX))
                }
            },
            UnaryOperatorKind::Not => {
                // `!` takes and gives a `bool` in a checked program.
                self.error(
                    PCode::P004,
                    self.arena[expr].location,
                    unknown_type_term_message(),
                );
                wide_sentinel()
            }
        }
    }

    /// The conversion `operand as T` to a 128-bit `T`, the wrapping one as
    /// every conversion in an obligation is: a 128-bit operand is the same
    /// pair under either signedness, and a one-word operand is extended by its
    /// *own* signedness — `W_ext` from an `i64`-class value, `W_ext32` from an
    /// `i32`-class one, which holds a sub-word value already sign- or
    /// zero-extended to its word by the source's signedness.
    fn wide_cast(&mut self, expr: ExprId, operand: ExprId, mode: Mode) -> HWideOperand {
        let Some(from) = self.number_type_of(operand) else {
            self.error(
                PCode::P004,
                self.arena[expr].location,
                unknown_type_term_message(),
            );
            return wide_sentinel();
        };
        if wide_number(from).is_some() {
            return self.wide(operand, mode);
        }
        let term = self.term(operand, mode);
        match num_class(Some(&TypeInfoKind::Number(from))) {
            HNumType::I64 => HWideOperand::ext(from.is_signed(), term),
            HNumType::I32 => HWideOperand::ext32(from.is_signed(), term),
        }
    }

    /// Refuses, with [`PCode::P002`], a 128-bit result about to be pinned
    /// inside a universal `assume` when its definition can fail to denote,
    /// and returns whether it did.
    ///
    /// A pinned result is a group `∃w. (def ∧ rest)`, and inside an `Himpl`
    /// antecedent that group sits in negative position. The strictified
    /// conjunction is refuted as soon as either side is, so at an input where
    /// `def` does not denote — a division by zero, an operand that traps — a
    /// `rest` false of every witness refutes the whole group: the assumption
    /// then excludes the trapping input instead of leaving the claim
    /// undefined there, and the obligation becomes provable for the wrong
    /// reason. A one-word operator is immune, because its partial term stays
    /// inside the atom that reads it. A total definition — a `W_def` over
    /// operands that always denote — has exactly one typed witness for every
    /// input, so it is sound in either position and is not refused; neither
    /// is a 128-bit comparison, which pins nothing.
    fn refuse_partial_wide_in_antecedent(
        &mut self,
        expr: ExprId,
        op: &str,
        number: NumberType,
        partiality: WidePartiality,
    ) -> bool {
        if self.antecedent == 0 {
            return false;
        }
        self.error(
            PCode::P002,
            self.arena[expr].location,
            wide_in_antecedent_message(op, number, partiality),
        );
        true
    }

    /// Pins `a op b` to a fresh witness pair by `W_def`, and returns the pair.
    fn pin_wide_def(&mut self, op: HWideOp, a: HWideOperand, b: HWideOperand) -> HWideOperand {
        let pairs = self.bind_wide_witnesses(1, |pairs| {
            HAssert::wide_def(op, a, b, pairs[0].clone())
        });
        let [(lo, hi)]: [HWidePair; 1] = pairs.try_into().expect("one pair was allocated");
        HWideOperand::pair(lo, hi)
    }

    /// Pins `n / d` to a fresh quotient pair by `W_div_u` or `W_div_s`, which
    /// are undefined exactly where the division traps.
    fn pin_wide_quotient(
        &mut self,
        signed: bool,
        n: HWideOperand,
        d: HWideOperand,
    ) -> HWideOperand {
        let pairs = self.bind_wide_witnesses(1, |pairs| {
            let q = pairs[0].clone();
            HAssert::wide_div(if signed {
                HWideDiv::DivS { n, d, q }
            } else {
                HWideDiv::DivU { n, d, q }
            })
        });
        let [(lo, hi)]: [HWidePair; 1] = pairs.try_into().expect("one pair was allocated");
        HWideOperand::pair(lo, hi)
    }

    /// Pins `n % d` to a fresh remainder pair by `W_rem_u` or `W_rem_s`, with
    /// the co-witness each form needs in front of it: the quotient for the
    /// unsigned form, the quotient's unsigned magnitude for the signed one —
    /// which exists at `MIN % -1`, where the remainder is defined and the
    /// quotient is not. Four levels, one group; the remainder is the second
    /// pair, and nothing reads the first.
    fn pin_wide_remainder(
        &mut self,
        signed: bool,
        n: HWideOperand,
        d: HWideOperand,
    ) -> HWideOperand {
        let pairs = self.bind_wide_witnesses(2, |pairs| {
            let (co, r) = (pairs[0].clone(), pairs[1].clone());
            HAssert::wide_div(if signed {
                HWideDiv::RemS { n, d, m: co, r }
            } else {
                HWideDiv::RemU { n, d, q: co, r }
            })
        });
        let [_, (lo, hi)]: [HWidePair; 2] = pairs.try_into().expect("two pairs were allocated");
        HWideOperand::pair(lo, hi)
    }

    /// The [`PCode::P005`] refusal of a call of an `external fn` whose result is
    /// 128-bit. Its own wording, because the remedy for a struct or an array — a
    /// file-scope function that forwards the call — is none here: code generation
    /// takes no `external fn` with a 128-bit integer in its signature (#565), so
    /// this is reached only by a translation run without it.
    fn refuse_wide_result_call(&mut self, function: ExprId, number: NumberType) {
        let name = self.call_display_name(function);
        let ty = number.as_str();
        self.error(
            PCode::P005,
            self.arena[function].location,
            format!(
                "call to `{name}` cannot be used in a specification: it is an external function \
                 that returns a `{ty}`, and a linked library passes such a value through memory \
                 by its own convention, which an obligation cannot state; split it into two \
                 external functions that return the low and high 64-bit halves and call those"
            ),
        );
    }

    /// A call in term position: a single scalar result becomes a `T_app` term of
    /// what [`Self::application`] says stands for the callee. A struct or an array
    /// is a value and no term ([`Self::stored_result_call`] reports what else is
    /// wrong with the call first), and a call that returns nothing is neither
    /// ([`PCode::P005`]). A 128-bit result does not arrive here: [`Self::term`]
    /// refuses the position it would be read in.
    fn call_term(&mut self, call_expr: ExprId, mode: Mode) -> HTerm {
        let (function, args) = self.call_parts(call_expr);
        match self.resolve_callee(function) {
            Ok(callee) => match self.result_class(call_expr, callee.def_id()) {
                ResultClass::Scalar => {
                    let result = Some(self.expr_class(call_expr));
                    self.application(function, &callee, &args, result, mode)
                        .map_or_else(zero_sentinel, |(symbol, terms)| HTerm::App(symbol, terms))
                }
                ResultClass::Void => {
                    self.error_call(function, "it returns no value");
                    zero_sentinel()
                }
                ResultClass::Stored => {
                    if !matches!(self.stored_result_call(call_expr, mode), AggValue::Sentinel) {
                        self.error_non_scalar_expr(call_expr);
                    }
                    zero_sentinel()
                }
            },
            Err(error) => {
                self.emit_callee_error(function, &error);
                zero_sentinel()
            }
        }
    }

    /// A bare statement call, realized as `HA_app_ok` whatever the callee returns.
    fn app_ok(&mut self, call_expr: ExprId, mode: Mode) -> HAssert {
        let (function, args) = self.call_parts(call_expr);
        match self.resolve_callee(function) {
            Ok(callee) => {
                let result = match self.result_class(call_expr, callee.def_id()) {
                    ResultClass::Void => None,
                    ResultClass::Scalar => Some(self.expr_class(call_expr)),
                    ResultClass::Stored => {
                        return self
                            .stored_result_app_ok(call_expr, &callee, &args, mode)
                            .unwrap_or(HAssert::True);
                    }
                };
                self.application(function, &callee, &args, result, mode)
                    .map_or(HAssert::True, |(symbol, terms)| HAssert::AppOk(symbol, terms))
            }
            Err(error) => {
                self.emit_callee_error(function, &error);
                HAssert::True
            }
        }
    }

    /// What an obligation applies for a call of `callee`, whose result is one
    /// word of class `result` or nothing: the symbol and the argument terms. `None`
    /// when the call is refused, with the diagnostic recorded.
    ///
    /// A callee whose compiled parameters are the scalars the call writes — a
    /// 128-bit integer being two — is applied directly. One that takes an
    /// aggregate takes its address, which no term names, so the obligation
    /// applies the callee's scalar adapter to the leaves instead, and the adapter
    /// is asked of code generation (see [`super::adapter`]). The callee's declared
    /// parameters decide, so every call of one function goes the same way.
    fn application(
        &mut self,
        function: ExprId,
        callee: &Callee,
        args: &[(Option<IdentId>, ExprId)],
        result: Option<HNumType>,
        mode: Mode,
    ) -> Option<(HFnRef, Vec<HTerm>)> {
        let params = self.aggregate_params(callee);
        if params.iter().all(Option::is_none) {
            return Some((HFnRef(callee.symbol()), self.arg_terms(args, mode)));
        }
        let adapted = self.adapted_callee(function, callee, args, &params, None)?;
        let call = self.adapted_call(function, adapted, args, &params, mode)?;
        let applied = match result {
            Some(_) => self.request_adapter(&call, AdapterWord::Result, "", result),
            None => self.request_adapter(&call, AdapterWord::Call, "", None),
        };
        Some((applied, call.terms))
    }

    /// The value of a call that returns a struct, an array or a 128-bit integer:
    /// per scalar leaf of the result, an application of the adapter that returns
    /// that leaf, all of them to the same arguments. A 128-bit integer is two
    /// leaves, the low half first. [`AggValue::Sentinel`] when the call is refused,
    /// with the diagnostic recorded.
    ///
    /// The arguments are translated once and copied into every leaf, so a variable
    /// one of them introduces is one variable however many leaves are read. The
    /// copies are charged before they are made: a call that is itself given such a
    /// value repeats all of it in every leaf, so a chain of them multiplies at each
    /// step.
    ///
    /// The leaves count against the leaf budget as a literal's do and for the same
    /// reason: a leafwise comparison nests one conjunct per leaf whichever side the
    /// leaf came from. Like a literal's they are counted first, before anything of
    /// the call is translated.
    fn stored_result_call(&mut self, call_expr: ExprId, mode: Mode) -> AggValue {
        let (function, args) = self.call_parts(call_expr);
        let callee = match self.resolve_callee(function) {
            Ok(callee) => callee,
            Err(error) => {
                self.emit_callee_error(function, &error);
                return AggValue::Sentinel;
            }
        };
        let params = self.aggregate_params(&callee);
        let Some((adapted, shape)) =
            self.stored_result_callee(call_expr, &callee, &args, &params)
        else {
            return AggValue::Sentinel;
        };
        let count = shape.leaf_count();
        // The leaves of a literal's child are the literal's own, already counted.
        if self.counted_child != Some(call_expr) {
            if self.leaf_budget_exceeded(count) {
                let message = format!(
                    "the result of `{}` has type `{}`, which has {count} scalar leaves{}, and \
                     this specification already holds {} of the \
                     {SPEC_FN_MAX_QUANTIFIED_LEAVES} one function may hold: each leaf becomes a \
                     term of its own, a comparison against the value nests one conjunct per \
                     leaf, and the assertion encoding caps how deeply one obligation may nest; \
                     split the property across several spec functions, or call a function that \
                     returns only the components the property reads",
                    self.call_display_name(function),
                    self.declared_result(&callee),
                    wide_leaf_note(shape.holds_wide()),
                    self.leaves_introduced,
                );
                self.error(PCode::P013, self.arena[call_expr].location, message);
                return AggValue::Sentinel;
            }
            self.leaves_introduced += count;
        }
        let Some(call) = self.adapted_call(function, adapted, &args, &params, mode) else {
            return AggValue::Sentinel;
        };
        let application = 1 + call.terms.iter().map(HTerm::node_count).sum::<usize>();
        if !self.charge_nodes(application.saturating_mul(count as usize)) {
            return AggValue::Sentinel;
        }
        let leaves: Vec<HTerm> = shape
            .result_words()
            .into_iter()
            .map(|(word, path, class)| {
                let applied = self.request_adapter(&call, word, &path, Some(class));
                HTerm::App(applied, call.terms.clone())
            })
            .collect();
        shape.value_of(&mut leaves.into_iter())
    }

    /// The claim that a call returning a struct, an array or a 128-bit integer
    /// finishes, made over the adapter of the result's first word. Any word would
    /// do: the adapters of one callee differ in what they load after the callee has
    /// returned. `None` when the call is refused.
    ///
    /// The result is read nowhere, so its leaves do not count against the leaf
    /// budget.
    fn stored_result_app_ok(
        &mut self,
        call_expr: ExprId,
        callee: &Callee,
        args: &[(Option<IdentId>, ExprId)],
        mode: Mode,
    ) -> Option<HAssert> {
        let (function, _) = self.call_parts(call_expr);
        let params = self.aggregate_params(callee);
        let (adapted, shape) = self.stored_result_callee(call_expr, callee, args, &params)?;
        let call = self.adapted_call(function, adapted, args, &params, mode)?;
        let first = shape.result_words().into_iter().next();
        let (word, path, class) = first.expect("a supported shape has a leaf");
        let applied = self.request_adapter(&call, word, &path, Some(class));
        Some(HAssert::AppOk(applied, call.terms))
    }

    /// The callee of a call that returns a struct, an array or a 128-bit integer,
    /// and the shape of that result. `None` when the call is refused, with the
    /// diagnostic recorded: for what [`Self::adapted_callee`] refuses, or for a
    /// result that cannot be taken apart into words an obligation names.
    fn stored_result_callee(
        &mut self,
        call_expr: ExprId,
        callee: &Callee,
        args: &[(Option<IdentId>, ExprId)],
        params: &[Option<TypeInfo>],
    ) -> Option<((FnKey, DefId), AggShape)> {
        let (function, _) = self.call_parts(call_expr);
        let ty = self.declared_result(callee);
        let adapted = self.adapted_callee(function, callee, args, params, Some(&ty))?;
        let recorded = self.ctx.get_node_typeinfo(node_expr(call_expr));
        let Some(shape) = recorded.and_then(|ty| self.stored_shape(&ty.kind)) else {
            let name = self.call_display_name(function);
            self.error(
                PCode::P004,
                self.arena[function].location,
                format!(
                    "`{name}` returns `{ty}`, a shape a specification cannot take apart: an \
                     aggregate becomes one term per scalar leaf, which reaches through arrays of \
                     scalars at any rank and structs whose fields are scalars or one-dimensional \
                     arrays of those, and no deeper; call a file-scope function that returns the \
                     components the property reads"
                ),
            );
            return None;
        };
        Some((adapted, shape))
    }

    /// The shape of a call's result of type `kind`: a supported aggregate's, or the
    /// two leaves of a 128-bit integer.
    fn stored_shape(&self, kind: &TypeInfoKind) -> Option<AggShape> {
        match wide_scalar_leaf(kind) {
            Some(_) => Some(AggShape::Wide),
            None => self.agg_shape_of_kind(kind),
        }
    }

    /// The function to wrap when a call goes through a scalar adapter: its key and
    /// its declaration. `result` is the struct, array or 128-bit integer the call
    /// returns, `None` when only its arguments call for the adapter.
    ///
    /// `None` when no adapter can stand for the call, with the diagnostic recorded:
    /// in an `exists`/`unique` function, whose obligation is about an actual run,
    /// and for an `external fn`, whose body passes such a value its own way.
    fn adapted_callee(
        &mut self,
        function: ExprId,
        callee: &Callee,
        args: &[(Option<IdentId>, ExprId)],
        params: &[Option<TypeInfo>],
        result: Option<&TypeInfo>,
    ) -> Option<(FnKey, DefId)> {
        if args.iter().any(|&(_, arg)| self.reads_refused_value(arg)) {
            return None;
        }
        let (crosses, aggregate) = match (params.iter().flatten().next(), result) {
            (Some(taken), _) => ("takes", taken),
            (None, Some(returned)) => ("returns", returned),
            (None, None) => unreachable!("a call over scalars alone needs no adapter"),
        };
        let name = self.call_display_name(function);
        if self.reach.is_some() {
            // A choice over an aggregate is refused for what it draws, in a call
            // as in a `let`.
            let mut passed = args.iter().zip(params);
            if let Some((&(_, draw), _)) =
                passed.find(|&(&(_, arg), param)| param.is_some() && self.is_uzumaki(arg))
            {
                self.emit_unplanned_reach_argument(draw);
                return None;
            }
            let kind = self.reach_kind();
            let article = quantifier_article(kind);
            self.error(
                PCode::P004,
                self.arena[function].location,
                format!(
                    "`{name}` {crosses} a `{aggregate}`, and such a call cannot appear in \
                     {article} `{kind}`-quantified spec function: its obligation is checked \
                     against the frame an actual run reaches, where a `{aggregate}` value lives \
                     in linear memory rather than in one scalar; state the property in a \
                     `forall`-bodied spec function, or call a file-scope function that takes and \
                     returns single scalars"
                ),
            );
            return None;
        }
        match callee {
            Callee::Defined { key, def_id } => Some((key.clone(), *def_id)),
            Callee::External { .. } => {
                if let Some(number) = wide_scalar_leaf(&aggregate.kind) {
                    self.refuse_wide_result_call(function, number);
                    return None;
                }
                self.error(
                    PCode::P005,
                    self.arena[function].location,
                    format!(
                        "call to `{name}` cannot be used in a specification: it is an external \
                         function that {crosses} a `{aggregate}`, and a linked library passes \
                         such a value through memory by its own convention, which an obligation \
                         cannot state; declare a file-scope function that calls `{name}` with \
                         the same parameters and result, and use that function here"
                    ),
                );
                None
            }
        }
    }

    /// The arguments every adapter of `callee` takes for this call. `None` when one
    /// is refused or there are more than a function can take, with the diagnostic
    /// recorded.
    fn adapted_call(
        &mut self,
        function: ExprId,
        (callee, callee_def): (FnKey, DefId),
        args: &[(Option<IdentId>, ExprId)],
        params: &[Option<TypeInfo>],
        mode: Mode,
    ) -> Option<AdaptedCall> {
        let name = self.call_display_name(function);
        let (terms, classes, flattened) = self.flat_arg_terms(&name, args, params, mode)?;
        if flattened > MAX_WASM_PARAMS {
            self.error(
                PCode::P005,
                self.arena[function].location,
                format!(
                    "call to `{name}` cannot be used in a specification: an obligation passes a \
                     struct or array one scalar at a time and a 128-bit integer as two, which \
                     makes {flattened} arguments here, and a function takes at most \
                     {MAX_WASM_PARAMS}; pass fewer or smaller aggregates"
                ),
            );
            return None;
        }
        Some(AdaptedCall {
            callee,
            callee_def,
            terms,
            classes,
        })
    }

    /// Asks code generation for the adapter of `call`'s callee that returns `word`,
    /// of class `result` and at `path` in the callee's result, and names it.
    fn request_adapter(
        &mut self,
        call: &AdaptedCall,
        word: AdapterWord,
        path: &str,
        result: Option<HNumType>,
    ) -> HFnRef {
        let callee = call.callee.to_string();
        let symbol = match word {
            AdapterWord::Call => adapter_name::call(&callee),
            AdapterWord::Result | AdapterWord::ResultWord(_) => {
                adapter_name::result(&callee, path)
            }
        };
        self.adapters.request(
            call.callee.clone(),
            word,
            AdapterRequest {
                callee_def: call.callee_def,
                symbol: symbol.clone(),
                params: call.classes.clone(),
                result,
            },
        );
        HFnRef(symbol)
    }

    /// The declared result type of `callee`, as its file spells it.
    fn declared_result(&self, callee: &Callee) -> TypeInfo {
        let (Def::Function { returns, .. } | Def::ExternFunction { returns, .. }) =
            &self.arena[callee.def_id()].kind
        else {
            unreachable!("a callee is a function");
        };
        returns.map_or_else(TypeInfo::default, |ty| TypeInfo::from_type_id(self.arena, ty))
    }

    /// Per declared parameter of `callee`, its type when that is a struct or an
    /// array and `None` when it is a scalar. A type is read in the file the callee
    /// is written in.
    fn aggregate_params(&self, callee: &Callee) -> Vec<Option<TypeInfo>> {
        let module_path = match callee {
            Callee::Defined { key, .. } => key.module_path(),
            // A bare name finds an `external fn` of its own file only.
            Callee::External { .. } => self.module_path,
        };
        let (Def::Function { args, .. } | Def::ExternFunction { args, .. }) =
            &self.arena[callee.def_id()].kind
        else {
            unreachable!("a callee is a function");
        };
        args.iter()
            .map(|arg| match &arg.kind {
                ArgKind::Named { ty, .. } | ArgKind::Ignored { ty } | ArgKind::TypeOnly(ty) => {
                    let ty = TypeInfo::from_type_id(self.arena, *ty);
                    spec_adapter::is_aggregate(&ty.kind, self.ctx, module_path).then_some(ty)
                }
                ArgKind::SelfRef { .. } => unreachable!(
                    "an instance method is no callee, and the type checker refuses one called \
                     as an associated function"
                ),
            })
            .collect()
    }

    /// Whether `expr` reads a value whose introduction was refused, directly or
    /// through an access chain. The message is already there, and a call that
    /// takes the value has nothing to add to it.
    fn reads_refused_value(&self, expr: ExprId) -> bool {
        let (base, _) = self.split_access_chain(expr);
        let Expr::Identifier(ident_id) = &self.arena[base].kind else {
            return false;
        };
        matches!(
            self.env.get(&self.arena[*ident_id].name).as_deref(),
            Some(Binding::Aggregate(AggValue::Sentinel))
        )
    }

    /// Whether `expr` is an `@`, parenthesized or not.
    fn is_uzumaki(&self, expr: ExprId) -> bool {
        matches!(self.arena[self.arena.peel_transparent(expr)].kind, Expr::Uzumaki)
    }

    /// The arguments of a call as an adapter of its callee takes them: a struct or
    /// an array leaf by leaf, any other argument as [`Self::arg_terms`] passes it,
    /// each term with its class, and the number of arguments the call flattens
    /// to. `None` when an argument is refused; every one is translated first, so
    /// each reports its own mistake.
    ///
    /// The leaves are not counted against the leaf budget: they become arguments
    /// side by side, not levels of the obligation. A value that was introduced —
    /// drawn, bound or written as a literal — was counted there. A module
    /// constant has no introduction, so one passed whole, or a part of one
    /// reached by constant steps, is read off its computed value and costs
    /// nothing. Every leaf is charged to the size budget like any other read of
    /// a name: an aggregate passed twice is there twice.
    ///
    /// The count is larger than the number of terms only when it is past
    /// [`MAX_WASM_PARAMS`]: a constant that would take the call past that limit
    /// is counted and not expanded, and the caller refuses the call.
    fn flat_arg_terms(
        &mut self,
        name: &str,
        args: &[(Option<IdentId>, ExprId)],
        params: &[Option<TypeInfo>],
        mode: Mode,
    ) -> Option<(Vec<HTerm>, Vec<HNumType>, usize)> {
        debug_assert_eq!(args.len(), params.len(), "the type checker matches arguments");
        let mut terms = Vec::new();
        let mut classes = Vec::new();
        let mut unexpanded = 0usize;
        let mut complete = true;
        for (&(_, arg), param) in args.iter().zip(params) {
            let Some(ty) = param else {
                self.push_arg_terms(arg, mode, &mut terms);
                if self.expr_is_wide(arg) {
                    classes.extend([HNumType::I64; 2]);
                } else {
                    classes.push(self.expr_class(arg));
                }
                continue;
            };
            let location = self.arena[arg].location;
            let shape = self
                .ctx
                .get_node_typeinfo(node_expr(arg))
                .and_then(|info| self.agg_shape_of_kind(&info.kind));
            let Some(shape) = shape else {
                self.error(
                    PCode::P004,
                    location,
                    format!(
                        "`{name}` takes `{ty}`, a shape a specification cannot take apart: an \
                         aggregate becomes one term per scalar leaf, which reaches through \
                         arrays of scalars at any rank and structs whose fields are scalars or \
                         one-dimensional arrays of those, and no deeper; call a file-scope \
                         function that takes the components the property reads"
                    ),
                );
                complete = false;
                continue;
            };
            if self.is_uzumaki(arg) {
                self.error(
                    PCode::P006,
                    location,
                    format!(
                        "a struct or array uzumaki (@) cannot be passed directly to a call: the \
                         obligation reads its leaves by name, so it needs one; bind it first, as \
                         in `let v: {ty} = @;`, and pass `v`"
                    ),
                );
                complete = false;
                continue;
            }
            match self.const_argument(arg) {
                Err(ConstStepRejected) => {
                    complete = false;
                    continue;
                }
                Ok(Some(value)) => {
                    let leaves = const_leaf_count(value) as usize;
                    if terms.len().saturating_add(unexpanded).saturating_add(leaves)
                        > MAX_WASM_PARAMS
                    {
                        unexpanded = unexpanded.saturating_add(leaves);
                        continue;
                    }
                    let value = const_agg_value(value);
                    complete &= self.collect_leaves(value, &mut terms);
                }
                Ok(None) => {
                    let value = self.agg_value(arg, mode);
                    complete &= self.collect_leaves(value, &mut terms);
                }
            }
            shape.leaf_classes(&mut classes);
        }
        let flattened = terms.len().saturating_add(unexpanded);
        complete.then_some((terms, classes, flattened))
    }

    /// The computed value of an argument that is a module constant, or a part
    /// of one that constant steps alone reach, such as `GRID[1].xs`. `Ok(None)`
    /// for any other argument, a constant read at a non-constant index
    /// included: that read is a case split over the elements, which
    /// [`Self::access_chain`] builds and counts.
    fn const_argument(
        &mut self,
        arg: ExprId,
    ) -> Result<Option<&'a ConstValue>, ConstStepRejected> {
        let (base, steps) = self.split_access_chain(arg);
        let Some(value) = self.module_const(base) else {
            return Ok(None);
        };
        let (value, _, taken) = self
            .walk_const_steps(base, value, &steps)
            .ok_or(ConstStepRejected)?;
        Ok((taken == steps.len()).then_some(value))
    }

    /// Translates the arguments of a call that applies its callee directly.
    fn arg_terms(&mut self, args: &[(Option<IdentId>, ExprId)], mode: Mode) -> Vec<HTerm> {
        let mut terms = Vec::with_capacity(args.len());
        for &(_, arg) in args {
            self.push_arg_terms(arg, mode, &mut terms);
        }
        terms
    }

    /// Appends the terms of one scalar argument, with `@` in argument position
    /// taking a fresh slot (universal) or an existential binder (existential).
    ///
    /// A 128-bit argument is passed as its two `i64` terms, low half first —
    /// the two parameters the compiled callee declares for it — so the
    /// application's arity is the callee's WebAssembly arity. A constant or an
    /// extension is spelled out as two closed terms ([`wide_halves`]) rather
    /// than pinned to a witness: nothing about it needs one.
    fn push_arg_terms(&mut self, arg: ExprId, mode: Mode, terms: &mut Vec<HTerm>) {
        let uzumaki = matches!(self.arena[arg].kind, Expr::Uzumaki);
        if self.expr_is_wide(arg) {
            let operand = if uzumaki {
                self.wide_uzumaki_argument(mode)
            } else {
                self.wide(arg, mode)
            };
            let (lo, hi) = self.operand_halves(&operand);
            terms.extend([lo, hi]);
        } else if uzumaki {
            terms.push(self.uzumaki_argument(arg, mode));
        } else {
            terms.push(self.term(arg, mode));
        }
    }

    /// A `@` passed for a 128-bit parameter: two fresh slots under one
    /// hypothesis universally, and otherwise a pending pair of binders — `Hall`
    /// in a nested universal block, `HA_ex` in an existential one — both halves
    /// typed `i64` inside their binders. A 128-bit integer has no narrower
    /// domain to state.
    fn wide_uzumaki_argument(&mut self, mode: Mode) -> HWideOperand {
        match mode {
            Mode::Univ => self.univ_wide_slots(),
            Mode::UnivLvl => self.bind_wide_variable(Binder::All),
            Mode::Exist => self.bind_wide_variable(Binder::Ex),
            // Refused whole before translation starts.
            Mode::Reach => wide_sentinel(),
        }
    }

    /// An `@` that no `let` names — a call argument, an operand, a condition,
    /// an aggregate's leaf: an anonymous universal slot, a pending
    /// binder (universal or existential, per the context) to be wrapped around
    /// the enclosing statement, or — in a reachability body — the choice
    /// parameter the pre-scan planned for it. An anonymous `@` has no
    /// annotation of its own, so both its guard width and its value domain come
    /// from the type recorded for it — the callee's declared parameter type,
    /// or the type its position expects or its neighbour has.
    ///
    /// Unlike a short-circuit witness, this binder is never *pinned*: `@` is
    /// the free choice itself, so fixing it to a value would be the opposite of
    /// what it means. Bounding it is a different act, and a necessary one — the
    /// choice ranges over the recorded type, not over its machine
    /// class, so an existential binder carries that type's value domain as a
    /// conjunct and a nested-universal one carries it beside the typing guard,
    /// where both assume rather than demand.
    ///
    /// A reachability body reads the raw choice parameter, and nothing here
    /// bounds it. Code generation normalizes an anonymous narrow choice at its
    /// use site rather than in the parameter itself, so the payload's reading of
    /// the parameter and the body's reading of the normalized value differ off
    /// the declared domain — which is sound because of a gate the payload does
    /// not have to restate.
    ///
    /// The reachability judgment (`reaches_hassert_fi_at`, in the verifier's
    /// `Exists.v`) counts only runs that reduce *normally* to an exit state; a
    /// trap is not such a reduction. Every payload-contributing statement of a
    /// reachability body — `assert` and `assume` alike — compiles to
    /// `… eqz; if unreachable`, so a choice vector that fails the source
    /// condition on the normalized values traps and is not a run the judgment
    /// counts at all. What remains are exactly the vectors satisfying the source
    /// condition on normalized values, and every in-domain value is a fixed
    /// point of the normalization, so on those the raw and normalized readings
    /// coincide. A false specification therefore traps on every vector and stays
    /// correctly unprovable, and a true one has an in-domain witness whose two
    /// readings agree.
    ///
    /// An anonymous choice written directly in a `unique` body is refused
    /// before translation reaches it ([`PCode::P012`], raised by the scan of
    /// the body): it is excluded from what the judgment compares, so distinct
    /// choices nothing names would collapse into one observation. One under a
    /// nested `exists` arrives here and is read like any other.
    fn uzumaki_argument(&mut self, arg: ExprId, mode: Mode) -> HTerm {
        let recorded = self.expr_domain(arg);
        let domain = self.admitted_domain(recorded, self.arena[arg].location, "`@`");
        match mode {
            Mode::Univ => {
                let slot = self.next_slot();
                let width = self.expr_class(arg);
                self.push_univ_guard(slot, width, &domain);
                HTerm::Local(slot)
            }
            Mode::UnivLvl => {
                let width = self.expr_class(arg);
                self.bind_universal(width, &domain)
            }
            Mode::Exist => {
                let width = self.expr_class(arg);
                self.bind_witness(move |v| typed(v, width, &domain))
            }
            Mode::Reach => {
                let planned = self
                    .reach
                    .as_ref()
                    .expect("Mode::Reach requires a reachability context")
                    .plan
                    .try_choice_slot(arg);
                // Unlike the `let` seam, this position performs no scalarity
                // pre-check of its own, so the plan lookup is the check: the
                // planner plans every scalar `@`, and an unplanned one here
                // is at a non-scalar type.
                let Some(slot) = planned else {
                    self.emit_unplanned_reach_argument(arg);
                    return zero_sentinel();
                };
                HTerm::Local(slot)
            }
        }
    }

    /// Resolves a call's callee to the [`Callee`] its application names, or the
    /// [`CalleeError`] the call site raises.
    ///
    /// Mirrors code generation's resolution: an `external fn` visible in the
    /// enclosing scope resolves by declaration; a bare same-file call is
    /// resolved spec-first then by the current file's free key; a cross-file
    /// item import, a `::`-qualified free function, and an associated function
    /// use the type-checker-recorded target; an instance method has no term
    /// encoding.
    ///
    /// Resolving spec-first matters even though a spec-local callee is never
    /// applicable: it is the function the call lowers to, so it is the one the
    /// call site has to be refused for ([`CalleeError::SpecLocal`]).
    fn resolve_callee(&self, function: ExprId) -> Result<Callee, CalleeError> {
        match &self.arena[function].kind {
            Expr::Identifier(ident_id) => {
                let name = self.arena[*ident_id].name.clone();
                // Ahead of the defined-function arms, and safe there only
                // because the type checker rejects a spec-inner function that
                // shadows a top-level one of the same name — extern or not. A
                // name reaching this point is therefore an extern or a defined
                // function, never both, so the order decides nothing. If that
                // rule is ever relaxed, this must become a real innermost-first
                // walk over both kinds: a file-scope extern would otherwise
                // hide a spec-sibling function that shadows it.
                if let Some(decl) =
                    self.externs
                        .lookup(self.module_path, Some(self.spec_name), &name)
                {
                    return self.resolve_external(decl);
                }
                // A cross-file item import (`use lib::arith::{add}; add()`)
                // resolves to its defining file via the recorded target.
                if let Some(target) = self.ctx.call_target(function)
                    && target.receiver_struct.is_none()
                    && target.module_path != self.module_path
                {
                    return self.validate_defined(FnKey::free_in(
                        target.module_path.clone(),
                        target.name.clone(),
                    ));
                }
                // Same-file: the spec-mangled sibling key first, then the file's
                // free key — the order `resolve_free_callee_idx` lowers the call
                // by. A sibling found here is refused by `validate_body`.
                let spec_key =
                    FnKey::spec_free_folded(self.module_path, self.spec_name, name.clone());
                if let Some(def_id) = self.callee.get(&spec_key) {
                    // An `exists`/`unique`-bodied sibling is carved out *before*
                    // the general non-deterministic-body arm below: it would
                    // otherwise be swallowed by that arm's `P005`, whose
                    // "specification term" wording is wrong for a void callee
                    // and whose remedy does not fit — this callee is the
                    // subject of its own reachability judgment, not a body
                    // that merely lacks executable meaning.
                    if let Some(kind) = self.reachability_kind(def_id) {
                        return Err(CalleeError::ReachabilitySpec { kind });
                    }
                    return self.validate_body(spec_key, def_id);
                }
                let free_key = FnKey::free_in(self.module_path.to_vec(), name);
                if let Some(def_id) = self.callee.get(&free_key) {
                    return self.validate_body(free_key, def_id);
                }
                Err(CalleeError::NotApplicable(
                    "it does not resolve to a function this module defines or links",
                ))
            }
            // `Point::new()` / `math::arith::add()`: the recorded target names the
            // struct's or free function's defining file.
            Expr::TypeMemberAccess { .. } => {
                let Some(target) = self.ctx.call_target(function) else {
                    return Err(CalleeError::NotApplicable(
                        "it does not resolve to a module-defined function",
                    ));
                };
                let key = match &target.receiver_struct {
                    Some(struct_name) => FnKey::method_in(
                        target.module_path.clone(),
                        struct_name.clone(),
                        target.name.clone(),
                    ),
                    None => FnKey::free_in(target.module_path.clone(), target.name.clone()),
                };
                // A same-file associated call may name a struct declared inside
                // this spec, which code generation registers under the spec key
                // and resolves spec-first; a cross-file one never does.
                if self.callee.get(&key).is_none()
                    && let Some(struct_name) = &target.receiver_struct
                    && target.module_path == self.module_path
                {
                    let spec_key = FnKey::spec_method_folded(
                        self.module_path,
                        self.spec_name,
                        struct_name.clone(),
                        target.name.clone(),
                    );
                    if let Some(def_id) = self.callee.get(&spec_key) {
                        return self.validate_body(spec_key, def_id);
                    }
                }
                self.validate_defined(key)
            }
            Expr::MemberAccess { .. } => Err(CalleeError::NotApplicable(
                "instance methods operate on memory",
            )),
            _ => Err(CalleeError::NotApplicable(
                "it does not resolve to a module-defined function",
            )),
        }
    }

    /// Confirms a `FnKey` names a function compiled from source and validates
    /// its body.
    fn validate_defined(&self, key: FnKey) -> Result<Callee, CalleeError> {
        match self.callee.get(&key) {
            Some(def_id) => self.validate_body(key, def_id),
            None => Err(CalleeError::NotApplicable(
                "it does not resolve to a function this module defines or links",
            )),
        }
    }

    /// Rejects a callee whose body contains non-deterministic constructs — it can
    /// carry no realized claim — and then one defined inside a `spec` block,
    /// which the verified module does not contain.
    ///
    /// Every defined callee passes through here, so the spec-local refusal holds
    /// for each resolution arm. The non-determinism check runs first because its
    /// reason is the more specific one: a quantified sibling cannot be moved out
    /// of its `spec` block at all, so the spec-local remedy would not fit it.
    fn validate_body(&self, key: FnKey, def_id: DefId) -> Result<Callee, CalleeError> {
        if self.arena.def_is_non_det(def_id) {
            return Err(CalleeError::NotApplicable(
                "its body is non-deterministic and has no executable meaning",
            ));
        }
        match key {
            FnKey::SpecFree { spec, .. } => Err(CalleeError::SpecLocal {
                spec,
                struct_name: None,
            }),
            FnKey::SpecMethod {
                spec, struct_name, ..
            } => Err(CalleeError::SpecLocal {
                spec,
                struct_name: Some(struct_name),
            }),
            FnKey::Free { .. } | FnKey::Method { .. } => Ok(Callee::Defined { key, def_id }),
        }
    }

    /// Resolves an `external fn` declaration to the symbol its linked body
    /// carries, or rejects it when this build supplies no such body.
    ///
    /// A *linked* extern is a legitimate specification subject: the static merge
    /// splices its body into the emitted module, where the downstream
    /// realization obligation reduces it like any other. The two other states
    /// are not, for the same underlying reason stated two different ways — the
    /// artifact an obligation is about holds no body to reduce. An unbound
    /// declaration names no module at all; a host one names a module whose body
    /// arrives from outside the build and is never spliced in, so minting a
    /// merged symbol for it would name a function the merged module does not
    /// define.
    fn resolve_external(&self, decl: DefId) -> Result<Callee, CalleeError> {
        let Some(origin) = self.ctx.extern_origin_by_decl(decl) else {
            return Err(CalleeError::NotApplicable(
                "it is an external function with no `use … from` binding, so this build names \
                 no module at all to take the body an obligation about it would reduce from",
            ));
        };
        if origin.kind == ExternKind::Host {
            return Err(CalleeError::NotApplicable(
                "it is a host import, whose body the embedder supplies at run time, so nothing in \
                 the artifact an obligation is about implements it; a host contract would have to \
                 be stated as an assumption, which this translation cannot do yet",
            ));
        }
        Ok(Callee::External {
            symbol: merged_name::root(&origin.logical_module, &origin.export_field),
            decl,
        })
    }

    /// The quantifier word of an `exists`/`unique`-quantified function body,
    /// or `None` for any other body kind.
    fn reachability_kind(&self, def_id: DefId) -> Option<&'static str> {
        match &self.arena[def_id].kind {
            Def::Function { body, .. } => match self.arena[*body].block_kind {
                BlockKind::Exists => Some("exists"),
                BlockKind::Unique => Some("unique"),
                _ => None,
            },
            _ => None,
        }
    }

    /// Classifies a call's result. The recorded result type is preferred; a
    /// missing one falls back to the callee's declared return type.
    fn result_class(&self, call_expr: ExprId, def_id: DefId) -> ResultClass {
        if let Some(kind) = self
            .ctx
            .get_node_typeinfo(node_expr(call_expr))
            .map(|t| t.kind)
        {
            return self.classify_type_kind(&kind);
        }
        match &self.arena[def_id].kind {
            Def::Function { returns, .. } | Def::ExternFunction { returns, .. } => match returns {
                None => ResultClass::Void,
                Some(ty) => self.classify_type_kind(&TypeInfo::from_type_id(self.arena, *ty).kind),
            },
            _ => ResultClass::Stored,
        }
    }

    fn classify_type_kind(&self, kind: &TypeInfoKind) -> ResultClass {
        match kind {
            TypeInfoKind::Number(number) if wide_number(*number).is_some() => ResultClass::Stored,
            TypeInfoKind::Bool | TypeInfoKind::Number(_) | TypeInfoKind::Enum(_, _) => {
                ResultClass::Scalar
            }
            TypeInfoKind::Unit => ResultClass::Void,
            TypeInfoKind::Custom(name) => {
                if self.ctx.lookup_enum_in(name, self.module_path).is_some() {
                    ResultClass::Scalar
                } else {
                    ResultClass::Stored
                }
            }
            _ => ResultClass::Stored,
        }
    }

    // ----- helpers -------------------------------------------------------

    /// Splits a `FunctionCall` into its callee expression and owned argument list.
    fn call_parts(&self, call_expr: ExprId) -> (ExprId, Vec<(Option<IdentId>, ExprId)>) {
        match &self.arena[call_expr].kind {
            Expr::FunctionCall { function, args, .. } => (*function, args.clone()),
            _ => unreachable!("call_parts called on a non-call expression"),
        }
    }

    /// Runs `f` and wraps its atom in one `HA_ex` per binder `f` introduced —
    /// a call-argument `@` on a witness path, or a short-circuit witness in
    /// either mode. The atom is built while the binders are still pending, so
    /// it reads them at the levels they were allocated at and needs no depth
    /// adjustment.
    fn eval_atom<F>(&mut self, f: F) -> HAssert
    where
        F: FnOnce(&mut Self) -> HAssert,
    {
        let base = self.pending.len();
        let atom = f(self);
        let group = self.split_pending(base);
        wrap_binders(atom, group)
    }

    /// Translates a block's statements as a fresh environment scope, so a
    /// branch-local `let` does not leak to the rest of the enclosing block. The
    /// pending guards travel with the environment: a branch-local slot's guard
    /// stays inside the branch, and a guard pending outside cannot be drained
    /// into the narrower scope.
    fn scoped_block(&mut self, block_id: BlockId, mode: Mode) -> HAssert {
        let stmts = self.arena[block_id].stmts.clone();
        let saved_env = self.env.clone();
        let saved_guards = std::mem::take(&mut self.univ_guards);
        let result = self.t_stmts(&stmts, mode);
        self.env = saved_env;
        self.univ_guards = saved_guards;
        result
    }

    /// The translation mode of a nested block — an `if` branch or a block
    /// statement — from the block's own kind and the enclosing mode: an
    /// `exists` block translates existentially, a `forall` block inside an
    /// existential context translates in the nested universal mode, and every
    /// other block inherits the enclosing mode.
    ///
    /// A reachability body is the exception on both counts and keeps its own
    /// mode throughout: its `@`s are choice parameters the enclosing function
    /// already planned, so neither a fresh existential binder nor a universal
    /// one can name them.
    fn branch_mode(&self, block_id: BlockId, outer: Mode) -> Mode {
        if outer.binds_choice_slots() {
            return outer;
        }
        match self.arena[block_id].block_kind {
            BlockKind::Exists => Mode::Exist,
            BlockKind::Forall if outer == Mode::Exist => Mode::UnivLvl,
            _ => outer,
        }
    }

    /// A `unique` block: some assignment of values to the block's own draws
    /// completes it, and every assignment that completes it is that one.
    ///
    /// ```text
    /// ∃x̄. typed(x̄) ∧ φ(x̄) ∧ ∀ȳ. (typed(ȳ) ∧ φ(ȳ)) → ȳ = x̄
    /// ```
    ///
    /// `φ` is the block read existentially, exactly as an `exists` block reads
    /// it, and the values `x̄` are the `let x: T = @;` statements written
    /// directly in the block. The second half is what an `exists` block does
    /// not say: it is the block read once more, over rival values, as the
    /// filter of a universal claim that every rival equals the value found.
    ///
    /// Both sets of variables are typed, for two different reasons. The value
    /// is typed because the prover picks it from every value there is, and a
    /// comparison between values of two classes is defined and false — so when
    /// no value of the declared type completes the block, the universal half
    /// holds trivially and an untyped value of another class could satisfy
    /// the first half on its own. A rival is typed because one of another
    /// class could complete the block the same way, or leave its conditions
    /// undefined, and could then be neither dismissed nor equated.
    ///
    /// A rival is ruled out only by a condition that is defined and false. One
    /// on which a call traps is not ruled out, so uniqueness over a function
    /// that traps on part of its domain is provable only where the block's own
    /// conditions fence that part off.
    ///
    /// Reading the block twice doubles the obligation at every level of
    /// nesting, which is why nesting is capped before either reading is built
    /// rather than left to the encoder's depth limit: depth grows by a few
    /// levels per `unique` while the work grows by a factor of two.
    fn unique_contribution(&mut self, block_id: BlockId, mode: Mode) -> HAssert {
        let location = self.arena[block_id].location;
        // Inside a body judged by running it, the run is the existential half:
        // the block's draws are choice parameters, its statements execute and
        // filter as they always did, and what the payload adds is the
        // universal half alone, about the slots the run drew into.
        let reach = mode.binds_choice_slots();
        let read_mode = if reach { Mode::Reach } else { Mode::Exist };
        if self.unique_nesting >= UNIQUE_NESTING_LIMIT {
            self.refuse_unique_nesting(location);
            return HAssert::True;
        }
        // A reachability body naming a 128-bit value was refused whole before
        // its translation started. Anywhere else, a block that names one is
        // refused once and not read: its second reading is the premise of
        // every rival, a negative position where a pinned 128-bit result can
        // rule a rival out instead of leaving the premise undefined, and its
        // values are compared with their rivals one machine word at a time.
        if !reach && let Some((at, number)) = self.first_wide_expression(block_id) {
            self.error(PCode::P004, at, wide_in_unique_block_message(number));
            return HAssert::True;
        }

        let before = self.diags.len();
        let mut scan = UniqueScan::new(UniqueScope::Block, reach);
        self.scan_unique_block(block_id, None, &mut scan);
        if scan.direct_draws == 0 && self.diags.len() == before {
            self.error(
                PCode::P020,
                location,
                "this `unique` block draws no value of its own, so there is nothing for it to \
                 single out and it claims no more than a plain block would — draw the value it \
                 should pin down directly in the block (`let x: i32 = @;`), or drop `unique` if \
                 success alone is the claim; a `let` bound to an expression is not a draw, and \
                 a draw inside a nested `exists` or `forall` block belongs to that block"
                    .to_string(),
            );
        }

        let count = level_count(scan.witnesses.len());
        let draws: Vec<ExprId> = scan
            .witnesses
            .iter()
            .map(|witness| witness.draw)
            .chain(scan.rejected.iter().map(|(draw, _)| *draw))
            .collect();
        let saved: Vec<Option<Prebound>> = draws
            .iter()
            .map(|draw| self.prebound.get(draw).copied())
            .collect();
        let outer_depth = self.depth;
        let outer_leaves = self.leaves_introduced;
        self.unique_nesting += 1;

        // The values: frame slots where a run drew them, fresh logical
        // variables at the next levels otherwise.
        let value_terms = self.prebind_values(&scan.witnesses, outer_depth, reach);
        let value_levels = if reach { 0 } else { count };
        self.depth = outer_depth + value_levels;

        let result = if self.diags.len() > before {
            // Already refused. The block is still read once so that whatever
            // else is wrong in it is reported in the same build; every draw the
            // scan decided is pre-bound, so none is diagnosed a second time or
            // charged to the leaf budget.
            for (draw, prebound) in &scan.rejected {
                self.prebound.insert(*draw, *prebound);
            }
            let _ = self.scoped_block(block_id, read_mode);
            HAssert::True
        } else {
            let found = self.scoped_block(block_id, read_mode);
            if self.diags.len() > before {
                // The function fails either way. Returning here is also what
                // keeps the nesting cap linear: the refusal of a too-deep
                // block is raised inside an enclosing first reading, and every
                // enclosing level then skips its second.
                HAssert::True
            } else {
                // The rival reading is logical whatever the first was. Read as
                // a run, a draw under a nested `exists` would be the slot the
                // run happened to fill, and the claim would only say that no
                // rival completes the block *with that same inner choice*.
                let rival_base = outer_depth + value_levels;
                self.prebind(&scan.witnesses, rival_base);
                self.depth = rival_base + count;
                // The two readings are sibling subtrees, so the second must not
                // be charged against the leaf budget on top of the first.
                self.leaves_introduced = outer_leaves;
                let rivals = self.scoped_block(block_id, Mode::Exist);
                if self.diags.len() > before {
                    HAssert::True
                } else {
                    let rival = rival_half(&scan.witnesses, rival_base, &value_terms, rivals);
                    if reach {
                        HAssert::and(found, rival)
                    } else {
                        unique_claim(&scan.witnesses, outer_depth, found, rival)
                    }
                }
            }
        };

        self.unique_nesting -= 1;
        self.depth = outer_depth;
        for (draw, previous) in draws.iter().zip(saved) {
            match previous {
                Some(prebound) => self.prebound.insert(*draw, prebound),
                None => self.prebound.remove(draw),
            };
        }
        result
    }

    /// Binds a `unique` scope's values for its first reading and returns the
    /// term each is read as: its choice parameter's slot in a body judged by
    /// running it, a logical variable at consecutive levels from `base`
    /// otherwise.
    fn prebind_values(
        &mut self,
        witnesses: &[UniqueWitness],
        base: u32,
        reach: bool,
    ) -> Vec<HTerm> {
        if reach {
            witnesses
                .iter()
                .map(|witness| {
                    let slot = self.choice_slot(witness.draw);
                    self.prebound.insert(witness.draw, Prebound::Slot(slot));
                    HTerm::Local(slot)
                })
                .collect()
        } else {
            self.prebind(witnesses, base);
            (base..)
                .take(witnesses.len())
                .map(HTerm::LVar)
                .collect()
        }
    }

    /// The values a `unique`-quantified function compares are the draws
    /// written directly in its body, so every other draw that belongs to the
    /// body is refused here, once, ahead of the translation — and each draw the
    /// scan decided is bound to its choice parameter's slot so the translation
    /// does not decide it again.
    fn scan_unique_body(&mut self, body: BlockId, location: Location) {
        let before = self.diags.len();
        let mut scan = UniqueScan::new(UniqueScope::Body, true);
        self.scan_unique_block(body, None, &mut scan);
        if scan.direct_draws == 0 && self.diags.len() == before {
            let name = self.fn_name.clone();
            self.error(
                PCode::P020,
                location,
                format!(
                    "`{name}` is `unique`-quantified but draws no value of its own, so there \
                     is nothing for it to single out and it claims no more than an `exists` \
                     function would — draw the value it should pin down directly in the \
                     function body (`let x: i32 = @;`), or make the function `exists` if \
                     existence alone is the claim; a `let` bound to an expression is not a \
                     draw, and a draw inside a nested `exists` block belongs to that block"
                ),
            );
        }
        let compared: Vec<u32> = scan
            .witnesses
            .iter()
            .map(|witness| self.choice_slot(witness.draw))
            .collect();
        debug_assert_eq!(
            self.reach.as_ref().map(|reach| {
                let entry = reach.plan.entry_arity() as usize;
                reach.plan.unique_visible_locs().split_off(entry)
            }),
            Some(compared),
            "the slots a `unique` function compares are decided twice — by the choice plan, \
             for the emitted record, and by this scan, for the diagnostics — and the two must \
             name the same draws"
        );
        let _ = self.prebind_values(&scan.witnesses, 0, true);
        for (draw, prebound) in scan.rejected {
            self.prebound.insert(draw, prebound);
        }
    }

    /// An existential `if` neither branch of which asserts anything. A `unique`
    /// block is translated once per statement of its claim, so the same `if`
    /// can arrive here twice and is reported once.
    fn refuse_claimless_existential_if(&mut self, location: Location) {
        let diagnostic = HassertDiagnostic::new(
            PCode::P022,
            location,
            self.module_path.to_vec(),
            "this `if` is read existentially and neither of its branches asserts anything, so \
             all it states is that its condition has a value — which a proof discharges without \
             reading the program whenever the condition cannot fail to have one; assert the \
             property in the branch it holds on, or remove the `if`"
                .to_string(),
        );
        if !self.diags.contains(&diagnostic) {
            self.diags.push(diagnostic);
        }
    }

    /// A `unique` block past the nesting limit.
    fn refuse_unique_nesting(&mut self, location: Location) {
        self.error(
            PCode::P021,
            location,
            format!(
                "`unique` blocks are nested {} deep here, and the limit is \
                 {UNIQUE_NESTING_LIMIT}: a `unique` block is stated once for its own value \
                 and once for every rival value, so each level doubles the obligation — \
                 state the inner claim in its own specification function, or use `exists` \
                 where existence alone is the claim",
                self.unique_nesting + 1
            ),
        );
    }

    /// Binds each of a `unique` block's values to consecutive levels from
    /// `base`, in source order.
    fn prebind(&mut self, witnesses: &[UniqueWitness], base: u32) {
        for (witness, level) in witnesses.iter().zip(base..) {
            self.prebound.insert(witness.draw, Prebound::Level(level));
        }
    }

    /// Finds the values a `unique` block singles out — the scalar
    /// `let x: T = @;` statements written directly in it — and refuses every
    /// other draw that belongs to the block.
    ///
    /// `nested` is `None` for the block's own statements and names the
    /// enclosing construct once the walk has gone into an `if` arm, an
    /// `assume` block or a plain block. The walk stops at a nested `exists`,
    /// `forall` or `unique` block or arm: a draw under its own quantifier is
    /// that quantifier's, and is simply part of what the block claims.
    ///
    /// A syntactic walk rather than something the translation notices as it
    /// goes, so that each refusal is raised once however many times the block
    /// is then read.
    fn scan_unique_block(
        &mut self,
        block_id: BlockId,
        nested: Option<UniqueNesting>,
        scan: &mut UniqueScan,
    ) {
        let arena = self.arena;
        for &stmt_id in &arena[block_id].stmts {
            match &arena[stmt_id].kind {
                Stmt::VarDef {
                    name, ty, value, ..
                } => {
                    let Some(value) = *value else { continue };
                    if matches!(arena[value].kind, Expr::Uzumaki) {
                        self.scan_unique_draw(*name, *ty, value, nested, scan);
                    } else {
                        self.scan_unique_expr(value, scan.scope);
                    }
                }
                Stmt::Assert { expr } | Stmt::Expr(expr) | Stmt::Return { expr } => {
                    self.scan_unique_expr(*expr, scan.scope);
                }
                Stmt::Assign { left, right } => {
                    self.scan_unique_expr(*left, scan.scope);
                    self.scan_unique_expr(*right, scan.scope);
                }
                Stmt::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    self.scan_unique_expr(*condition, scan.scope);
                    self.scan_unique_inner(*then_block, UniqueNesting::IfArm, scan);
                    if let Some(else_block) = else_block {
                        self.scan_unique_inner(*else_block, UniqueNesting::IfArm, scan);
                    }
                }
                Stmt::Block(inner) => {
                    self.scan_unique_inner(*inner, UniqueNesting::Block, scan);
                }
                Stmt::Loop { condition, body } => {
                    if let Some(condition) = condition {
                        self.scan_unique_expr(*condition, scan.scope);
                    }
                    self.scan_unique_inner(*body, UniqueNesting::Block, scan);
                }
                Stmt::ConstDef(def_id) => {
                    if let Def::Constant { value, .. } = &arena[*def_id].kind {
                        self.scan_unique_expr(*value, scan.scope);
                    }
                }
                Stmt::Break => {}
            }
        }
    }

    /// Continues the scan into a block nested in a `unique` block, unless the
    /// block is a quantifier of its own.
    fn scan_unique_inner(&mut self, block_id: BlockId, form: UniqueNesting, scan: &mut UniqueScan) {
        let form = match self.arena[block_id].block_kind {
            BlockKind::Exists | BlockKind::Forall | BlockKind::Unique => return,
            BlockKind::Assume => UniqueNesting::Assume,
            BlockKind::Regular => form,
        };
        self.scan_unique_block(block_id, Some(form), scan);
    }

    /// One `let … = @;` belonging to a `unique` block.
    fn scan_unique_draw(
        &mut self,
        name: IdentId,
        ty: TypeId,
        draw: ExprId,
        nested: Option<UniqueNesting>,
        scan: &mut UniqueScan,
    ) {
        let location = self.arena[draw].location;
        let rendered = TypeInfo::from_type_id(self.arena, ty).to_string();
        let aggregate = self.type_is_aggregate(ty);
        let wide = self.type_is_wide(ty);
        // What the refused draw is bound to while the rest of the block is
        // read for its other diagnostics: an aggregate's or a 128-bit value's
        // reads resolve silently, and a scalar takes a level nothing will ever
        // wrap.
        let planned = if scan.reach {
            self.reach
                .as_ref()
                .and_then(|reach| reach.plan.try_choice_slot(draw))
        } else {
            None
        };
        let stand_in = match (aggregate || wide, planned) {
            (true, _) => Prebound::Sentinel,
            (false, Some(slot)) => Prebound::Slot(slot),
            (false, None) => Prebound::Level(self.depth),
        };
        // How a refusal names what the draw belongs to, and where the draw
        // should go instead.
        let (owner, own, place) = match scan.scope {
            UniqueScope::Block => ("a `unique` block", "its own block", "the `unique` block"),
            UniqueScope::Body => (
                "a `unique`-quantified function",
                "the function body",
                "the function body",
            ),
        };
        if let Some(form) = nested {
            let name = self.arena[name].name.clone();
            let message = match form {
                UniqueNesting::IfArm => format!(
                    "`{name}` is drawn inside an `if` branch of {owner}: `unique` \
                     compares only the values drawn directly in {own}, and a value \
                     drawn on one branch is unconstrained whenever the other branch runs — \
                     declare `let {name}: {rendered} = @;` directly in {place}, \
                     before the `if`, and constrain it in every branch; if `{name}` should not \
                     count toward uniqueness, draw it inside a nested `exists` block instead"
                ),
                UniqueNesting::Assume | UniqueNesting::Block => {
                    let (inside, before) = if form == UniqueNesting::Assume {
                        ("an `assume` block", "`assume`")
                    } else {
                        ("a nested block", "block")
                    };
                    format!(
                        "`{name}` is drawn inside {inside} of {owner}: `unique` \
                         compares only the values drawn directly in {own}, so a second \
                         value of `{name}` would go unnoticed and the claim would silently \
                         weaken — declare `let {name}: {rendered} = @;` directly in \
                         {place}, before the {before}; if `{name}` should not count \
                         toward uniqueness, draw it inside a nested `exists` block instead"
                    )
                }
            };
            self.error(PCode::P019, location, message);
            scan.rejected.push((draw, stand_in));
            return;
        }
        scan.direct_draws += 1;
        if wide {
            // Never reached in practice: a `unique`-quantified function naming
            // a 128-bit value is refused whole before its translation starts,
            // and a `unique` block naming one before it is scanned. Kept so a
            // draw that did get here is bound silently rather than read as a
            // one-word value.
            scan.rejected.push((draw, stand_in));
            return;
        }
        if aggregate && scan.scope == UniqueScope::Body {
            // The ordinary `let` path refuses a compound choice in a body
            // judged by running it, in the wording for that judgment.
            return;
        }
        if aggregate {
            self.error(
                PCode::P008,
                location,
                format!(
                    "uzumaki (@) over compound type `{rendered}` cannot be a witness of a \
                     `unique` block yet: uniqueness is stated one scalar value at a time — draw \
                     one `@` per scalar component directly in the `unique` block (one `let` per \
                     field or element), or draw the whole value inside a nested `exists` block \
                     if only its existence matters"
                ),
            );
            scan.rejected.push((draw, stand_in));
            return;
        }
        if !self.type_is_scalar(ty) {
            // Neither a scalar nor an aggregate: the ordinary `let` path
            // refuses the type, and says why better than this scan could.
            return;
        }
        let declared = self.declared_domain(ty);
        let domain = self.admitted_domain(declared, location, "`@`");
        scan.witnesses.push(UniqueWitness {
            draw,
            width: self.declared_class(ty),
            domain,
        });
    }

    /// Refuses every `@` in an expression that belongs to a `unique` block:
    /// a draw nothing names takes no part in what the block compares.
    fn scan_unique_expr(&mut self, expr_id: ExprId, scope: UniqueScope) {
        let arena = self.arena;
        match &arena[expr_id].kind {
            Expr::Binary { left, right, .. } => {
                self.scan_unique_expr(*left, scope);
                self.scan_unique_expr(*right, scope);
            }
            Expr::ArrayIndexAccess { array, index } => {
                self.scan_unique_expr(*array, scope);
                self.scan_unique_expr(*index, scope);
            }
            Expr::PrefixUnary { expr, .. }
            | Expr::Parenthesized { expr }
            | Expr::ArithMode { expr, .. }
            | Expr::Cast { expr, .. }
            | Expr::MemberAccess { expr, .. }
            | Expr::TypeMemberAccess { expr, .. } => self.scan_unique_expr(*expr, scope),
            Expr::FunctionCall { function, args, .. } => {
                self.scan_unique_expr(*function, scope);
                for &(_, arg) in args {
                    self.scan_unique_expr(arg, scope);
                }
            }
            Expr::StructLiteral { fields, .. } => {
                for &(_, value) in fields {
                    self.scan_unique_expr(value, scope);
                }
            }
            Expr::ArrayLiteral { elements } => {
                for &element in elements {
                    self.scan_unique_expr(element, scope);
                }
            }
            Expr::ArrayRepeat { value, .. } => self.scan_unique_expr(*value, scope),
            Expr::Uzumaki => {
                let rendered = self
                    .ctx
                    .get_node_typeinfo(node_expr(expr_id))
                    .map_or_else(|| "T".to_string(), |info| info.to_string());
                let message = match scope {
                    UniqueScope::Block => format!(
                        "anonymous `@` in a `unique` block: `unique` compares only the \
                         values it names, so a second choice here would go unnoticed and the \
                         claim would silently weaken — bind it first (`let c: {rendered} = @;`) \
                         directly in the `unique` block so the choice counts, or move it \
                         inside a nested `exists` block if it should not count"
                    ),
                    UniqueScope::Body => format!(
                        "anonymous `@` in a `unique` spec function has no \
                         source-visible face: `unique` compares source-visible exit states, and \
                         a choice nothing names cannot distinguish them — bind it first \
                         (`let c: {rendered} = @;`) so the choice participates in uniqueness, \
                         or move it inside a nested `exists` block if it should not"
                    ),
                };
                self.error(PCode::P012, arena[expr_id].location, message);
            }
            Expr::Identifier(_)
            | Expr::NumberLiteral { .. }
            | Expr::BoolLiteral { .. }
            | Expr::StringLiteral { .. }
            | Expr::UnitLiteral
            | Expr::Type(_) => {}
        }
    }

    /// One `if` arm, read as exactly the block statement `<kind> { … }` standing
    /// alone in its own scope.
    ///
    /// An arm may carry any block kind, and going through the block dispatcher
    /// is what keeps the two spellings `if c <kind> { … }` and
    /// `if c { <kind> { … } }` from ever meaning different things: a kind the
    /// dispatcher rejects is rejected here, and a kind it gives a reading gets
    /// the same reading here.
    ///
    /// The pending guards are set aside around the call because they belong to
    /// the `if` statement as a whole — the caller drains them over both arms —
    /// and a block statement would otherwise drain them into one arm, or an
    /// `assume` arm absorb them into its filter.
    fn arm(&mut self, block_id: BlockId, mode: Mode) -> HAssert {
        let saved_guards = std::mem::take(&mut self.univ_guards);
        let contribution = self.t_block(block_id, &[], mode);
        self.univ_guards = saved_guards;
        contribution
    }

    /// The number class and signedness of an operand, read from its type exactly
    /// as `lower_binary_expression` reads the left operand's.
    fn operand_class(&self, expr: ExprId) -> (HNumType, bool) {
        let kind = self.ctx.get_node_typeinfo(node_expr(expr)).map(|t| t.kind);
        (num_class(kind.as_ref()), kind_is_unsigned(kind.as_ref()))
    }

    /// Whether an expression's recorded type is an unsigned number. An
    /// expression the checker left untyped reads signed, the same latitude
    /// [`Self::operand_class`] takes for its number class.
    fn expr_is_unsigned(&self, expr: ExprId) -> bool {
        kind_is_unsigned(
            self.ctx
                .get_node_typeinfo(node_expr(expr))
                .map(|t| t.kind)
                .as_ref(),
        )
    }

    /// The number class of an expression, defaulting to i32 with the same
    /// latitude [`Self::operand_class`] takes when no type was recorded.
    fn expr_class(&self, expr: ExprId) -> HNumType {
        num_class(
            self.ctx
                .get_node_typeinfo(node_expr(expr))
                .map(|t| t.kind)
                .as_ref(),
        )
    }

    /// The number class of a declared type.
    fn declared_class(&self, ty: TypeId) -> HNumType {
        num_class(Some(&TypeInfo::from_type_id(self.arena, ty).kind))
    }

    /// The declared value domain of a declared type — the domain twin of
    /// [`Self::declared_class`].
    fn declared_domain(&self, ty: TypeId) -> ScalarDomain {
        self.domain_of_kind(
            &TypeInfo::from_type_id(self.arena, ty).kind,
            self.module_path,
        )
    }

    /// The declared value domain of an expression's recorded type — the domain
    /// twin of [`Self::expr_class`], and the only resolver an *anonymous* `@`
    /// can use, since it has no annotation of its own and takes its domain from
    /// the parameter it is passed to. An expression the checker left untyped
    /// reads [`ScalarDomain::Full`], the same latitude [`Self::expr_class`]
    /// takes for its number class.
    fn expr_domain(&self, expr: ExprId) -> ScalarDomain {
        self.ctx
            .get_node_typeinfo(node_expr(expr))
            .map_or(ScalarDomain::Full, |info| {
                self.domain_of_kind(&info.kind, self.module_path)
            })
    }

    /// The domain a quantified introduction is translated under, refusing an
    /// uninhabited one first.
    ///
    /// `subject` names what is being quantified, in the reader's own words for
    /// the position — a parameter is not a `@`. The refusal is [`PCode::P015`],
    /// raised once per introduction; translation then continues over
    /// [`ScalarDomain::Full`], as it does after every diagnostic, because a
    /// diagnosed function contributes no obligation and the shape of the tree
    /// it would have produced no longer matters.
    fn admitted_domain(
        &mut self,
        domain: ScalarDomain,
        location: Location,
        subject: &str,
    ) -> ScalarDomain {
        if let ScalarDomain::Empty { enum_name } = &domain {
            let message = format!(
                "{subject} over enum `{enum_name}`, which has no variants, quantifies nothing: \
                 an uninhabited type has no value for the claim to range over, so the obligation \
                 would either say nothing or be unprovable for a reason that has nothing to do \
                 with the program — give `{enum_name}` at least one variant"
            );
            self.error(PCode::P015, location, message);
            return ScalarDomain::Full;
        }
        domain
    }

    /// Refuses every uninhabited enum an aggregate introduction's leaves would
    /// quantify, once each, in enumeration order.
    ///
    /// Per distinct enum rather than per leaf: `[Void; 64]` names one
    /// declaration to change, while a struct with two variantless fields names
    /// two mistakes and the author should see both.
    ///
    /// Only the *report* is centralized here. Unlike a scalar introduction —
    /// which takes [`Self::admitted_domain`]'s replacement domain and translates
    /// under it — a leaf's domain lives on the shape, which this walk does not
    /// rewrite, so the materializers still meet
    /// [`ScalarDomain::Empty`] and its constraint builder answers for it.
    fn admit_aggregate_leaves(&mut self, shape: &AggShape, location: Location, subject: &str) {
        let mut names = Vec::new();
        uninhabited_leaf_enums(shape, &mut names);
        for enum_name in names {
            self.admitted_domain(ScalarDomain::Empty { enum_name }, location, subject);
        }
    }

    /// The declared value domain of a type kind, as referenced from the file
    /// whose module path is `module_path` — the resolution scope matters for
    /// the reason it does in [`Self::kind_is_scalar_in`]: a bare enum name
    /// resolves relative to its referencing file.
    ///
    /// The two carriers that reach this pass disagree on how they spell an
    /// enum, which is why one function handles all three spellings: a *declared*
    /// annotation arrives as the bare name or the `::`-qualified path it was
    /// written as, while a *recorded* expression type arrives already resolved.
    /// A name that resolves to no enum is [`ScalarDomain::Full`] — whether it is
    /// a scalar at all is decided, and reported, elsewhere, and a second
    /// complaint here would double-report one mistake.
    fn domain_of_kind(&self, kind: &TypeInfoKind, module_path: &[String]) -> ScalarDomain {
        let resolved = match kind {
            TypeInfoKind::Bool => return ScalarDomain::BelowU { hi_excl: 2 },
            TypeInfoKind::Number(width) => return number_domain(*width),
            TypeInfoKind::Enum(name, key) => self
                .ctx
                .lookup_enum(key)
                .or_else(|| self.ctx.lookup_enum_in(name, module_path)),
            TypeInfoKind::Custom(name) => self.ctx.lookup_enum_in(name, module_path),
            TypeInfoKind::Qualified(path) => {
                let segments: Vec<String> = path.split("::").map(str::to_string).collect();
                self.ctx
                    .lookup_enum_by_qualified_path(&segments, module_path)
            }
            _ => None,
        };
        resolved.map_or(ScalarDomain::Full, |info| enum_tag_domain(&info))
    }

    /// Whether a declared type is a scalar the term language represents as one
    /// term (a bool, an integer of at most 64 bits, or an enum). A 128-bit
    /// integer is two, and every site that introduces one asks
    /// [`Self::type_is_wide`] first.
    fn type_is_scalar(&self, ty: TypeId) -> bool {
        self.kind_is_scalar_in(
            &TypeInfo::from_type_id(self.arena, ty).kind,
            self.module_path,
        )
    }

    /// Whether a declared type is a 128-bit integer.
    fn type_is_wide(&self, ty: TypeId) -> bool {
        wide_scalar_leaf(&TypeInfo::from_type_id(self.arena, ty).kind).is_some()
    }

    /// Whether an expression's recorded type is a scalar of one machine word.
    fn expr_is_scalar(&self, expr: ExprId) -> bool {
        self.ctx
            .get_node_typeinfo(node_expr(expr))
            .is_some_and(|info| self.kind_is_scalar_in(&info.kind, self.module_path))
    }

    /// Whether an expression's recorded type is a 128-bit integer.
    fn expr_is_wide(&self, expr: ExprId) -> bool {
        self.number_type_of(expr).and_then(wide_number).is_some()
    }

    /// Whether a type kind is a scalar as referenced from the file whose
    /// module path is `module_path` — the resolution scope matters because a
    /// bare enum name resolves relative to its referencing file, and a struct
    /// *field's* type resolves relative to the struct's defining file.
    fn kind_is_scalar_in(&self, kind: &TypeInfoKind, module_path: &[String]) -> bool {
        match kind {
            TypeInfoKind::Bool | TypeInfoKind::Enum(_, _) => true,
            TypeInfoKind::Number(number) => wide_number(*number).is_none(),
            TypeInfoKind::Custom(name) => self.ctx.lookup_enum_in(name, module_path).is_some(),
            TypeInfoKind::Qualified(path) => {
                let segments: Vec<String> = path.split("::").map(str::to_string).collect();
                self.ctx.qualified_path_is_enum(&segments, module_path)
            }
            _ => false,
        }
    }

    /// Whether a declared type spells an aggregate (an array or a struct),
    /// supported shape or not.
    fn type_is_aggregate(&self, ty: TypeId) -> bool {
        self.kind_is_aggregate(&TypeInfo::from_type_id(self.arena, ty).kind)
    }

    /// Whether an expression's recorded type is an aggregate.
    fn expr_is_aggregate(&self, expr: ExprId) -> bool {
        self.ctx
            .get_node_typeinfo(node_expr(expr))
            .is_some_and(|t| self.kind_is_aggregate(&t.kind))
    }

    /// Whether a type kind is an aggregate under any of its spellings —
    /// `Array`, resolved `Struct`, or a `Custom`/`Qualified` name that
    /// resolves to a struct. Spelling-total on purpose: a cross-module struct
    /// type must classify exactly like an unqualified one.
    fn kind_is_aggregate(&self, kind: &TypeInfoKind) -> bool {
        match kind {
            TypeInfoKind::Array(_, _) | TypeInfoKind::Struct(_, _) => true,
            _ => self.struct_info_of_kind(kind).is_some(),
        }
    }

    /// Resolves a type kind to the struct it names, across every spelling a
    /// struct type reaches this pass under: a resolved `Struct` by its
    /// canonical key, a bare `Custom` name relative to the current file, and a
    /// `::`-qualified path walked from the current file. A name that resolves
    /// to an enum is a scalar, never a struct.
    fn struct_info_of_kind(
        &self,
        kind: &TypeInfoKind,
    ) -> Option<inference_type_checker::StructInfo> {
        match kind {
            TypeInfoKind::Struct(_, key) => self.ctx.lookup_struct(key),
            TypeInfoKind::Custom(name) => {
                if self.ctx.lookup_enum_in(name, self.module_path).is_some() {
                    return None;
                }
                self.ctx.lookup_struct_in(name, self.module_path)
            }
            TypeInfoKind::Qualified(path) => {
                let segments: Vec<String> = path.split("::").map(str::to_string).collect();
                if self.ctx.qualified_path_is_enum(&segments, self.module_path) {
                    return None;
                }
                self.ctx
                    .lookup_struct_by_qualified_path(&segments, self.module_path)
            }
            _ => None,
        }
    }

    /// The leaf skeleton of a declared type, when it is in the supported
    /// aggregate surface — `None` for scalars and for out-of-surface shapes.
    fn agg_shape_of_type(&self, ty: TypeId) -> Option<AggShape> {
        self.agg_shape_of_kind(&TypeInfo::from_type_id(self.arena, ty).kind)
    }

    /// The leaf skeleton of a type kind, when it is in the supported aggregate
    /// surface: a scalar array of any rank, or a flat struct whose fields are
    /// scalars or 1-D scalar arrays — the same boundary analysis rules
    /// A027/A028 keep for the executable `@` unrolling, so the specification
    /// surface never exceeds the executable one.
    ///
    /// A zero-leaf shape (a field-less struct, a zero-length array) reports as
    /// out-of-surface rather than as an empty leaf list: the ⊤-absorbing
    /// constructors would silently collapse an empty introduction into a
    /// vacuous obligation, and A045 / the positive-array-length rule exclude
    /// those types from the executable surface anyway.
    fn agg_shape_of_kind(&self, kind: &TypeInfoKind) -> Option<AggShape> {
        let shape = if let TypeInfoKind::Array(elem, len) = kind {
            AggShape::Array(Box::new(self.scalar_array_shape(&elem.kind)?), *len)
        } else {
            let info = self.struct_info_of_kind(kind)?;
            self.flat_struct_shape(&info)?
        };
        (shape.leaf_count() > 0).then_some(shape)
    }

    /// The shape of a scalar array's element: scalar leaves at any rank; an
    /// element that is (or contains) a struct is out of the surface (A028).
    ///
    /// A leaf records the class its readouts ride in *and* the values its
    /// declared element type admits, resolved against the referencing file,
    /// because a leaf is materialized long after the declared type is out of
    /// reach and a narrow element that arrived carrying only its class would be
    /// quantified over the whole class.
    fn scalar_array_shape(&self, kind: &TypeInfoKind) -> Option<AggShape> {
        match kind {
            TypeInfoKind::Array(elem, len) => Some(AggShape::Array(
                Box::new(self.scalar_array_shape(&elem.kind)?),
                *len,
            )),
            _ if self.kind_is_scalar_in(kind, self.module_path) => Some(AggShape::Scalar(
                num_class(Some(kind)),
                self.domain_of_kind(kind, self.module_path),
            )),
            _ if wide_scalar_leaf(kind).is_some() => Some(AggShape::Wide),
            _ => None,
        }
    }

    /// The shape of a flat struct: fields in declaration order — the order
    /// `compute_struct_field_layout` also lays them out in, and the order the
    /// runtime unrolling enumerates — each a scalar or a 1-D scalar array.
    /// Field types resolve relative to the struct's *defining* file, exactly
    /// as the layout computation resolves them, and both halves of a
    /// leaf's record — the class and the values the declaration admits —
    /// resolve there, since an enum field named by a bare name means whatever
    /// that name means where the struct was written. A struct field or a
    /// multidimensional-array field puts the whole struct out of the surface
    /// (A027).
    fn flat_struct_shape(&self, info: &inference_type_checker::StructInfo) -> Option<AggShape> {
        let defining = self.ctx.module_path_of_scope(info.definition_scope_id);
        let mut fields = Vec::with_capacity(info.fields.len());
        for field in &info.fields {
            let kind = &field.type_info.kind;
            let shape = if self.kind_is_scalar_in(kind, &defining) {
                AggShape::Scalar(num_class(Some(kind)), self.domain_of_kind(kind, &defining))
            } else if wide_scalar_leaf(kind).is_some() {
                AggShape::Wide
            } else if let TypeInfoKind::Array(elem, len) = kind
                && self.kind_is_scalar_in(&elem.kind, &defining)
            {
                AggShape::Array(
                    Box::new(AggShape::Scalar(
                        num_class(Some(&elem.kind)),
                        self.domain_of_kind(&elem.kind, &defining),
                    )),
                    *len,
                )
            } else if let TypeInfoKind::Array(elem, len) = kind
                && wide_scalar_leaf(&elem.kind).is_some()
            {
                AggShape::Array(Box::new(AggShape::Wide), *len)
            } else {
                return None;
            };
            fields.push((field.name.clone(), shape));
        }
        Some(AggShape::Struct(fields))
    }

    /// Whether admitting `count` more quantified leaves would overrun the
    /// per-function budget. Checked before anything is materialized.
    fn leaf_budget_exceeded(&self, count: u32) -> bool {
        debug_assert!(
            count > 0,
            "zero-leaf aggregates are out of the supported surface (A045 rejects field-less \
             structs as value types; array lengths are positive), so an introduction always \
             brings at least one leaf"
        );
        self.leaves_introduced.saturating_add(count) > SPEC_FN_MAX_QUANTIFIED_LEAVES
    }

    /// Materializes a universal aggregate introduction: one fresh slot and one
    /// hypothesis per scalar leaf, in enumeration order.
    ///
    /// A leaf states the same hypothesis a scalar introduction of its declared
    /// element or field type would — its class and the values that type admits
    /// — which is why the leaf skeleton carries both: a narrow leaf reached
    /// through an aggregate is exactly as constrained as the same declaration
    /// written as a scalar.
    fn univ_agg_value(&mut self, shape: &AggShape) -> AggValue {
        match shape {
            AggShape::Scalar(width, domain) => {
                let slot = self.next_slot();
                self.push_univ_guard(slot, *width, domain);
                AggValue::Scalar(HTerm::Local(slot))
            }
            AggShape::Wide => AggValue::Wide(self.univ_wide_slots()),
            AggShape::Array(elem, len) => {
                AggValue::Array((0..*len).map(|_| self.univ_agg_value(elem)).collect())
            }
            AggShape::Struct(fields) => AggValue::Struct(
                fields
                    .iter()
                    .map(|(name, field)| (name.clone(), self.univ_agg_value(field)))
                    .collect(),
            ),
        }
    }

    /// Materializes a nested-universal aggregate introduction: consecutive
    /// absolute binder levels from `*next_level`, one per scalar leaf in
    /// enumeration order, each with the hypothesis its readers depend on.
    ///
    /// The hypotheses go through the pending channel, so the caller's
    /// [`HAssert::all`] wraps must enclose the translation that drains them.
    /// A leaf states its class and its declared domain, for the reason
    /// [`Self::univ_agg_value`] gives.
    fn univ_lvl_agg_value(&mut self, shape: &AggShape, next_level: &mut u32) -> AggValue {
        match shape {
            AggShape::Scalar(width, domain) => {
                let level = *next_level;
                *next_level += 1;
                self.push_lvar_guard(level, *width, domain);
                AggValue::Scalar(HTerm::LVar(level))
            }
            AggShape::Wide => {
                let level = *next_level;
                *next_level += 2;
                let (lo, hi) = (HTerm::LVar(level), HTerm::LVar(level + 1));
                self.univ_guards.push(typed_pair(&lo, &hi));
                AggValue::Wide(HWideOperand::pair(lo, hi))
            }
            AggShape::Array(elem, len) => AggValue::Array(
                (0..*len)
                    .map(|_| self.univ_lvl_agg_value(elem, next_level))
                    .collect(),
            ),
            AggShape::Struct(fields) => AggValue::Struct(
                fields
                    .iter()
                    .map(|(name, field)| (name.clone(), self.univ_lvl_agg_value(field, next_level)))
                    .collect(),
            ),
        }
    }

    /// Resolves an aggregate-position expression to its value tree: a bound
    /// aggregate, a field or constant-index read of one, a literal, or the result
    /// of a call. Any other expression keeps the diagnostics its scalar-position
    /// translation raises (a string literal's [`PCode::P002`], …) and resolves to
    /// the sentinel.
    fn agg_value(&mut self, expr: ExprId, mode: Mode) -> AggValue {
        if let Some(inner) = self.arena.transparent_inner(expr) {
            return self.agg_value(inner, mode);
        }
        if let Some(value) = self.module_const(expr) {
            return self.module_const_agg_value(expr, value);
        }
        match &self.arena[expr].kind {
            Expr::Identifier(ident_id) => {
                let binding = self.env.get(&self.arena[*ident_id].name);
                if let Some(Binding::Aggregate(value)) = binding.as_deref() {
                    self.repeat_value(value)
                } else {
                    self.error_non_scalar_expr(expr);
                    AggValue::Sentinel
                }
            }
            Expr::MemberAccess { .. } | Expr::ArrayIndexAccess { .. } => {
                self.access_chain(expr, mode)
            }
            Expr::ArrayLiteral { .. } | Expr::ArrayRepeat { .. } | Expr::StructLiteral { .. } => {
                self.literal_introduction(expr, mode)
            }
            Expr::FunctionCall { .. } => self.stored_result_call(expr, mode),
            _ => {
                let _ = self.term(expr, mode);
                AggValue::Sentinel
            }
        }
    }

    /// Resolves a whole field/index access chain against the value tree its
    /// base resolves to.
    ///
    /// The chain is walked outward from the base rather than folded inward per
    /// node, because a non-constant index does not resolve to a value at the
    /// step that reads it: it selects among the elements, and the steps after
    /// it apply to every candidate before the case split names one. `m[i][0]`
    /// is therefore one split over the rows with `[0]` applied inside it, not
    /// a split whose result is then indexed again.
    ///
    /// A chain over a module constant takes its constant steps inside the
    /// computed value first, so only what the rest of the chain reads becomes
    /// a value tree.
    fn access_chain(&mut self, expr: ExprId, mode: Mode) -> AggValue {
        let (base_expr, steps) = self.split_access_chain(expr);
        let bound = match &self.arena[base_expr].kind {
            Expr::Identifier(ident_id) => self.env.get(&self.arena[*ident_id].name),
            _ => None,
        };
        let built;
        let (base, rest) = if let Some(value) = self.module_const(base_expr) {
            let Some((value, at, taken)) = self.walk_const_steps(base_expr, value, &steps) else {
                return AggValue::Sentinel;
            };
            built = self.module_const_agg_value(at, value);
            (&built, &steps[taken..])
        } else if let Some(Binding::Aggregate(value)) = bound.as_deref() {
            (value, &steps[..])
        } else {
            built = self.agg_value(base_expr, mode);
            (&built, &steps[..])
        };
        let mut current = ChainValue::One(base);
        for step in rest {
            match self.walk_step(current, step, mode) {
                Some(next) => current = next,
                None => return AggValue::Sentinel,
            }
        }
        match current {
            ChainValue::One(value) => self.repeat_value(value),
            ChainValue::Split {
                index,
                class,
                candidates,
            } => self.symbolic_element(expr, &index, class, &candidates),
        }
    }

    /// Peels an access chain into the expression it reads from and its steps,
    /// outermost last. The grouping forms are transparent at every level.
    fn split_access_chain(&self, expr: ExprId) -> (ExprId, Vec<AccessStep>) {
        let mut steps = Vec::new();
        let mut current = expr;
        loop {
            if let Some(inner) = self.arena.transparent_inner(current) {
                current = inner;
                continue;
            }
            match &self.arena[current].kind {
                Expr::MemberAccess { expr: base, name } => {
                    steps.push(AccessStep::Field {
                        at: current,
                        name: *name,
                    });
                    current = *base;
                }
                Expr::ArrayIndexAccess { array, index } => {
                    steps.push(AccessStep::Index {
                        at: current,
                        index: *index,
                    });
                    current = *array;
                }
                _ => break,
            }
        }
        steps.reverse();
        (current, steps)
    }

    /// Walks one step of a chain. `None` means the step was rejected and its
    /// diagnostic recorded, or that the chain already carries a sentinel.
    fn walk_step<'v>(
        &mut self,
        current: ChainValue<'v>,
        step: &AccessStep,
        mode: Mode,
    ) -> Option<ChainValue<'v>> {
        if matches!(current.sample(), AggValue::Sentinel) {
            // Already reported where the aggregate was introduced.
            return None;
        }
        match *step {
            AccessStep::Field { at, name } => {
                let field = self.arena[name].name.clone();
                let position = match current.sample() {
                    AggValue::Struct(fields) => fields.iter().position(|(n, _)| *n == field),
                    _ => None,
                };
                let Some(position) = position else {
                    // A field read of a non-struct, or a field the struct does
                    // not have — ill-typed source the checker rejects before
                    // translation, kept as a diagnostic so a checker gap
                    // degrades softly.
                    self.error_non_scalar_expr(at);
                    return None;
                };
                Some(current.map(|value| field_child(value, position)))
            }
            AccessStep::Index { at, index } => {
                let AggValue::Array(children) = current.sample() else {
                    self.error_non_scalar_expr(at);
                    return None;
                };
                let len = children.len();
                match self.fold_const_index(index) {
                    Some(k) => {
                        let position = k.to_u128().and_then(|p| usize::try_from(p).ok());
                        let position = position.filter(|p| *p < len);
                        let Some(position) = position else {
                            return self.reject_out_of_bounds(index, k, len);
                        };
                        Some(current.map(|value| element_child(value, position)))
                    }
                    None => self.split_at_symbolic_index(&current, at, index, mode),
                }
            }
        }
    }

    /// A constant index outside the array: the same fact `A037` states for a
    /// direct-literal index, at the folded-constant path `A037`'s pattern
    /// cannot see — and the no-analysis code generation paths make this the
    /// only guard for either spelling.
    fn reject_out_of_bounds(
        &mut self,
        index: ExprId,
        k: ConstInt,
        len: usize,
    ) -> Option<ChainValue<'static>> {
        self.error(
            PCode::P014,
            self.arena[index].location,
            format!(
                "array index {k} is out of bounds for array of length {len}; valid indices are \
                 0..{len}"
            ),
        );
        None
    }

    /// A non-constant index inside an `exists`/`unique`-quantified body. Such
    /// a body is compiled and *reduced* by its own obligation, and code
    /// generation guards a non-constant index with a trap — so the access
    /// cannot be encoded as a claim about the body without changing what the
    /// claim says.
    ///
    /// The message states the consequence rather than the encoding limit,
    /// because the consequence is what makes this a rejection instead of a
    /// missing feature: a reachability judgment fixes the entry values before
    /// the choices range, so a trap the index reaches at some entry leaves
    /// that entry with no successful run at all.
    ///
    /// The remedy it offers is deliberately short of a call. A retained body
    /// does call executable functions, and the judgment reduces the whole
    /// activation — callee frames included — to a value stack, so an
    /// entry-derived index behind a call reaches the same trap and empties the
    /// same observation set. Sending an author there would route them into the
    /// failure this rejection exists to prevent, at a site the rule cannot see.
    fn reject_reach_dynamic_index(&mut self, index: ExprId) -> Option<ChainValue<'static>> {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        self.error(
            PCode::P016,
            self.arena[index].location,
            format!(
                "a non-constant array index has no place in {article} `{kind}`-quantified spec \
                 function: the compiled body traps on an index outside the array, and this \
                 function's obligation is a claim about running that very body — the judgment \
                 fixes the entry values first and only then lets the choices range, so an entry \
                 whose index trips the trap leaves no successful run at all and makes the claim \
                 false rather than narrowing it to the entries it admits; make the index \
                 constant, or move the access into a `forall`-bodied spec function, whose body \
                 no judgment reduces — moving it into an executable function this body calls \
                 does not escape the trap, because the judgment reduces the whole activation, \
                 the callee included"
            ),
        );
        None
    }

    /// Rejects arithmetic this specification body cannot carry, before the body
    /// is translated.
    ///
    /// Two rules under one code, keyed on the quantifier of the *function*
    /// rather than on where an expression sits inside it. A `forall` or plain
    /// body — a value-returning `fn` declared inside a `spec` block included,
    /// since it is translated into an obligation of its own — becomes a term,
    /// and a term's arithmetic is the wrapping machine operator with no second
    /// operator for an annotation to select, so either spelling is refused. An
    /// `exists`/`unique`-quantified body is compiled and reduced by its own
    /// obligation, so an operator whose effective mode traps is refused instead
    /// and the annotation that makes arithmetic modular is exactly the remedy.
    ///
    /// A nested `exists { }` block inside a `forall` function is not a
    /// reachability body: nothing reduces it, so an annotation written there is
    /// as meaningless as one written at the top of the same function and takes
    /// the first rule.
    fn reject_untranslatable_arithmetic(&mut self, body: BlockId) {
        let arena = self.arena;
        if self.reach.is_none() {
            let mut sites: Vec<(Location, &'static str, ExprId)> = Vec::new();
            Compiler::visit_body_expressions(arena, body, &mut |arena, expr_id| {
                if let Expr::ArithMode { mode, expr } = &arena[expr_id].kind {
                    sites.push((arena[expr_id].location, mode.spelling(), *expr));
                }
            });
            for (location, spelling, governed) in sites {
                let inner = peel_parentheses(arena, governed);
                let message = match &arena[inner].kind {
                    Expr::Cast { expr: operand, .. } => {
                        self.conversion_mode_in_payload_message(spelling, inner, *operand)
                    }
                    _ => arith_mode_in_payload_message(spelling, self.default_arith_mode),
                };
                self.error(PCode::P017, location, message);
            }
            return;
        }
        let mut sites: Vec<(ExprId, ModeSource)> = Vec::new();
        Compiler::visit_body_guarded_operators(
            arena,
            self.ctx,
            body,
            self.default_arith_mode,
            &mut |expr_id, _, source| sites.push((expr_id, source)),
        );
        for (expr_id, source) in sites {
            let message = self.trapping_arithmetic_in_reach_message(expr_id, source);
            self.error(PCode::P017, arena[expr_id].location, message);
        }
        self.reject_reachable_overflow_guards(body);
    }

    /// The [`PCode::P017`] message for a trapping operator written inline in a
    /// reachability body.
    ///
    /// Two clauses vary, and they vary independently. The opening names the
    /// operator the way the author wrote it, so it follows the innermost
    /// annotation governing it rather than the module's default: an operator
    /// under an explicit `checked(...)` is not unmarked, and telling its author
    /// to mark it would be describing a different program. The clause that says
    /// what arithmetic does elsewhere is the default's, so the sentence stays
    /// true when the language's default moves and only the expected strings have
    /// to. Under a wrapping default an unmarked operator carries no guard and
    /// never reaches here, so the unmarked opening belongs to a checked default
    /// alone.
    ///
    /// A conversion has a message of its own: it traps on a value its target
    /// cannot hold rather than on overflow, so the sentence that explains the
    /// trap names a different failure, though it offers the same remedy.
    fn trapping_arithmetic_in_reach_message(
        &self,
        expr_id: ExprId,
        source: ModeSource,
    ) -> String {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        let (op, type_node) = match &self.arena[expr_id].kind {
            Expr::Binary { op, left, .. } => (binary_operator_spelling(op), *left),
            Expr::Cast { expr, .. } => {
                return self.trapping_conversion_in_reach_message(expr_id, *expr, source);
            }
            _ => ("-", expr_id),
        };
        let ty = self.type_spelling(type_node);
        let rendered = render_expr(self.arena, expr_id);
        let opening = match source {
            ModeSource::AnAnnotation => "inside a `checked(...)` has no place in the body of",
            ModeSource::TheDefault => "has no place unmarked in the body of",
        };
        let elsewhere = if self.default_arith_mode == ArithMode::Checked {
            "arithmetic traps on overflow everywhere else in the language"
        } else {
            "a `checked(...)` here would emit a trap"
        };
        format!(
            "a `{op}` at `{ty}` {opening} {article} `{kind}`-quantified spec function: \
             {elsewhere}, and this is the one specification body the downstream judgment \
             reduces, so this operator's trap is the claim's trap — the judgment fixes an \
             arbitrary typed entry vector first and only then lets the choices range, so a trap \
             does not narrow the claim to the entries whose arithmetic fits: at every entry that \
             overflows here, no choice reaches an exit state, the observation set is empty, and \
             the theorem is false rather than restricted; in a `unique` body it is worse than \
             false, because a trapping choice shrinks the successful set and can make a \
             uniqueness claim hold for a reason the source does not state, and the Rocq \
             type-check gate sees neither outcome because it admits open proofs; write \
             `wrapping({rendered})` if this body's arithmetic is meant to be modular, which is \
             the only reading the obligation language can describe anyway, or move the claim to \
             a `forall`-bodied spec function, whose body no judgment reduces and where the same \
             expression is written unmarked"
        )
    }

    /// The [`PCode::P017`] message for a conversion that can lose a value,
    /// written inline in a reachability body and compiled checked — the
    /// conversion twin of [`Self::trapping_arithmetic_in_reach_message`], with
    /// the same two independently varying clauses and the same remedy:
    /// `wrapping(...)` around the whole conversion, which is the term the
    /// translator produces for it in any case.
    fn trapping_conversion_in_reach_message(
        &self,
        expr_id: ExprId,
        operand: ExprId,
        source: ModeSource,
    ) -> String {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        let target = self.type_spelling(expr_id);
        let from = self.type_spelling(operand);
        let rendered = render_expr(self.arena, expr_id);
        let opening = match source {
            ModeSource::AnAnnotation => "inside a `checked(...)` has no place in the body of",
            ModeSource::TheDefault => "has no place unmarked in the body of",
        };
        let elsewhere = if self.default_arith_mode == ArithMode::Checked {
            "a conversion that can lose a value traps on one its target cannot hold everywhere \
             else in the language"
        } else {
            "a `checked(...)` here would emit a trap"
        };
        format!(
            "an `as` conversion from `{from}` to `{target}`, `{rendered}`, {opening} {article} \
             `{kind}`-quantified spec function: {elsewhere}, and this is the one specification \
             body the downstream judgment reduces, so this conversion's trap is the claim's trap \
             — the judgment fixes an arbitrary typed entry vector first and only then lets the \
             choices range, so a trap does not narrow the claim to the entries whose `{from}` \
             value `{target}` can hold: at every entry where it cannot, no choice reaches an exit \
             state, the observation set is empty, and the theorem is false rather than \
             restricted; in a `unique` body it is worse than false, because a trapping choice \
             shrinks the successful set and can make a uniqueness claim hold for a reason the \
             source does not state, and the Rocq type-check gate sees neither outcome because it \
             admits open proofs; write `wrapping({rendered})` if this body means a value \
             `{target}` cannot hold to wrap into its range, which is the only reading the \
             obligation language can describe anyway, or move the claim to a `forall`-bodied spec \
             function, whose body no judgment reduces and where the same conversion is written \
             unmarked"
        )
    }

    /// The [`PCode::P017`] message for an annotation whose operand is a
    /// conversion, written in a body that becomes an obligation term — the
    /// conversion sibling of [`arith_mode_in_payload_message`], for the same
    /// mistake made over `as` instead of an arithmetic operator.
    ///
    /// The remedy states the fit the author meant the annotation to carry as
    /// an `assert` over the operand. Its bounds are where the target's range
    /// cuts the operand's, so each literal is a value of the operand's type,
    /// and a side the operand's own type already guarantees is left out — the
    /// condition always type-checks and never restates a tautology.
    fn conversion_mode_in_payload_message(
        &self,
        annotation: &str,
        cast: ExprId,
        operand: ExprId,
    ) -> String {
        let elsewhere = match self.default_arith_mode {
            ArithMode::Checked => {
                " and it is the one place in the language where a conversion does not trap on \
                 a value its target cannot hold,"
            }
            ArithMode::Wrapping => "",
        };
        let rendered = render_expr(self.arena, cast);
        let operand_text = render_expr(self.arena, operand);
        let target = self.type_spelling(cast);
        let fit = match (self.number_type_of(operand), self.number_type_of(cast)) {
            (Some(from), Some(to)) => fit_condition(&operand_text, from, to),
            _ => format!("{operand_text} fits `{target}`"),
        };
        format!(
            "`{annotation}(...)` has no meaning inside a specification body: an obligation's \
             conversions, like its arithmetic, are the wrapping machine operation and there is \
             no other one for it to denote — `{rendered}` translates to the bits of \
             `{operand_text}` wrapped into `{target}`, a mask, a sign extension, a `CVO_wrap` or \
             a `CVO_extend` at the operand width, or nothing at all when the two types share a \
             representation — so `checked({rendered})` and `wrapping({rendered})` translate to \
             the identical term and whichever you wrote would be silently dropped, leaving a \
             claim about the wrapped value; that is also what an unmarked `as` means \
             here,{elsewhere} because no term states that a value fits on its own; to claim that \
             `{operand_text}` fits `{target}`, state it — one `assume {{ assert({fit}); }}` over \
             the value it comes from, or the same `assert` in this body — and leave the \
             conversion whose fit you want proved in the executable function this specification \
             claims the realization of, where the trap is emitted and where `HA_app_ok` is what \
             carries it"
        )
    }

    /// The integer type recorded for `expr_id`, or `None` when it carries
    /// another type or none.
    fn number_type_of(&self, expr_id: ExprId) -> Option<NumberType> {
        match self.ctx.get_node_typeinfo(node_expr(expr_id)) {
            Some(TypeInfo {
                kind: TypeInfoKind::Number(number),
                ..
            }) => Some(number),
            _ => None,
        }
    }

    /// The type of `expr_id` as a reader writes it, or a description when the
    /// node carries none.
    fn type_spelling(&self, expr_id: ExprId) -> String {
        self.ctx
            .get_node_typeinfo(node_expr(expr_id))
            .map_or_else(|| "an integer type".to_string(), |info| info.to_string())
    }

    /// Rejects every call in this reachability body that reaches arithmetic
    /// trapping on overflow, wherever in the call graph it sits.
    ///
    /// The lexical rule above sees the operators written in the body; this one
    /// sees the ones the body reaches. The judgment reduces callee activations
    /// too, so the two describe one hazard and the interprocedural half is the
    /// one an author cannot spot by reading the body.
    fn reject_reachable_overflow_guards(&mut self, body: BlockId) {
        let arena = self.arena;
        let scope = CalleeScope {
            module_path: self.module_path,
            spec_name: Some(self.spec_name),
        };
        let mut calls: Vec<(ExprId, ExprId)> = Vec::new();
        Compiler::visit_body_expressions(arena, body, &mut |arena, expr_id| {
            if let Expr::FunctionCall { function, .. } = &arena[expr_id].kind {
                calls.push((expr_id, *function));
            }
        });
        let mut findings: Vec<(Location, GuardReason)> = Vec::new();
        for (call_id, function) in calls {
            // A spec-local callee is refused outright where the call is
            // translated (`P005`). Reporting what it reaches as well would add a
            // second error whose remedies both dead-end — the `forall` claim it
            // points to refuses the same call, and `wrapping(...)` in a spec
            // body is `P017` — for a call that has to go regardless.
            if matches!(
                self.resolve_callee(function),
                Err(CalleeError::SpecLocal { .. })
            ) {
                continue;
            }
            if let Some(reason) = self.guard_reach.reason_for_call(
                self.ctx,
                self.callee,
                self.externs,
                function,
                scope,
            ) {
                findings.push((arena[call_id].location, reason));
            }
        }
        for (location, reason) in findings {
            let message = self.reachable_guard_message(&reason);
            self.error(PCode::P018, location, message);
        }
    }

    /// The [`PCode::P018`] message, in the arm the finding calls for.
    ///
    /// Both arms name the call site and the far end of the path. A reader shown
    /// only one of the two cannot act: the call is where the rule fired and the
    /// arithmetic is what has to change.
    fn reachable_guard_message(&self, reason: &GuardReason) -> String {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        match reason {
            GuardReason::Guard {
                name,
                module_path,
                location,
            } => {
                let site = match file_label(module_path) {
                    Some(label) => format!("{label}:{}", location.start_line),
                    None => format!("line {}", location.start_line),
                };
                format!(
                    "this call from the body of {article} `{kind}`-quantified spec function \
                     reaches arithmetic that traps on overflow, or a conversion that traps on a \
                     value its target cannot hold, in `{name}` at {site}: the \
                     judgment reduces the callee's activation too, so that trap is this body's \
                     trap, and an entry value that trips it leaves no successful choice vector \
                     at all — the observation set is empty and the theorem is false rather than \
                     narrowed; the rule asks only whether such a site is reachable, not whether \
                     the value that reaches it comes from an entry, because the second question \
                     is dataflow this pass deliberately does not do and the first is enough to \
                     keep a false obligation out of the emitted `.v`, and a callee whose body \
                     code generation cannot see is counted as reaching one; claim `{name}`'s \
                     realization from a `forall`-bodied spec function instead, which is where \
                     such a trap is exactly what `HA_app_ok` is for — marking `{name}`'s \
                     own operators `wrapping(...)` also silences this, but it changes what \
                     `{name}` computes for every caller and in the shipped binary, so it is a \
                     decision about the program rather than about this specification"
                )
            }
            GuardReason::Unresolvable { spelling } => format!(
                "this call from the body of {article} `{kind}`-quantified spec function reaches \
                 a call whose callee code generation cannot resolve, {spelling}: a callee this \
                 pass cannot look inside is counted as containing arithmetic that traps on \
                 overflow, because the alternative is a false obligation shipping green through \
                 a Rocq gate that admits open proofs — the judgment reduces the callee's \
                 activation too, so a trap there is this body's trap, and an entry value that \
                 trips it leaves no successful choice vector at all, the observation set empty \
                 and the theorem false rather than narrowed; name a callee this module compiles, \
                 or claim the property from a `forall`-bodied spec function, whose body no \
                 judgment reduces"
            ),
        }
    }

    /// Takes the chain's one non-constant index step: the array's elements
    /// become the candidates a later case split chooses among.
    ///
    /// A reachability body has no such step. Its rejection leads, so a chain
    /// carrying two non-constant indices there reports the reason both are
    /// impossible rather than the encoding limit that would apply to a body
    /// where one of them is fine.
    fn split_at_symbolic_index<'v>(
        &mut self,
        current: &ChainValue<'v>,
        at: ExprId,
        index: ExprId,
        mode: Mode,
    ) -> Option<ChainValue<'v>> {
        if mode.binds_choice_slots() {
            return self.reject_reach_dynamic_index(index);
        }
        let candidates = match current {
            ChainValue::One(AggValue::Array(candidates)) => candidates.iter().collect(),
            ChainValue::One(_) => {
                unreachable!("the caller rejects an index step that does not read an array")
            }
            ChainValue::Split { .. } => {
                // A second non-constant index in one chain. The case split it
                // would need is the product of the two extents, which is the
                // only way one access can multiply an obligation's size — and
                // nothing in the supported idioms asks for it.
                self.error(
                    PCode::P002,
                    self.arena[at].location,
                    "an access chain with more than one non-constant index has no assertion \
                     encoding: each non-constant index defines the element by cases, and one \
                     obligation supports one such case split per chain; make all but one index \
                     constant, or assert over the constant-index elements directly"
                        .to_string(),
                );
                return None;
            }
        };
        // The index is translated once, before the element's binder is
        // allocated, so a witness the index expression itself introduces sits
        // outside the element's own.
        let class = num_class(
            self.ctx
                .get_node_typeinfo(node_expr(index))
                .map(|t| t.kind)
                .as_ref(),
        );
        let term = self.term(index, mode);
        Some(ChainValue::Split {
            index: term,
            class,
            candidates,
        })
    }

    /// Pins the element a non-constant index selects: a fresh binder defined
    /// by the index's range and one case per element.
    ///
    /// The range bound leads the definition — it is what a reader of a failing
    /// goal should meet first — and it is the single unsigned comparison
    /// `i <u N`: at unsigned width a negative index is a huge value, so there
    /// is no lower bound to add. An out-of-range index leaves the definition
    /// unsatisfiable, refuting the atom that reads the element; the element is
    /// defined only where it exists.
    fn symbolic_element(
        &mut self,
        chain: ExprId,
        index: &HTerm,
        class: HNumType,
        candidates: &[&AggValue],
    ) -> AggValue {
        if self.refuse_partial_element_in_negative_position(chain, index, candidates) {
            return AggValue::Sentinel;
        }
        // The definition spells the index once in its range bound and once per
        // case; only the first of those is the index as it was written.
        if !self.charge_nodes(index.node_count().saturating_mul(candidates.len())) {
            return AggValue::Sentinel;
        }
        if let Some(AggValue::Wide(_)) = candidates.first() {
            return self.symbolic_wide_element(index, class, candidates);
        }
        let mut leaves = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            match candidate {
                AggValue::Scalar(term) => leaves.push(self.repeat_term(term)),
                AggValue::Sentinel => return AggValue::Sentinel,
                AggValue::Wide(_) => unreachable!("sibling elements share one type"),
                AggValue::Array(_) | AggValue::Struct(_) => {
                    // The chain does not end at a scalar: a case split pins
                    // one value, and an aggregate element would need one
                    // binder per leaf of the selected sub-tree.
                    self.error(
                        PCode::P002,
                        self.arena[chain].location,
                        "an access chain whose non-constant index selects an aggregate has no \
                         assertion encoding: only a scalar leaf can be named by cases, and every \
                         candidate element here would itself be an aggregate — there is no single \
                         term to define; index through to a scalar (`m[i][0]`), or make the index \
                         constant"
                            .to_string(),
                    );
                    return AggValue::Sentinel;
                }
            }
        }
        let extent = index_const(class, leaves.len());
        let range = HAssert::nz(relop(class, HRelop::LtU, index.clone(), extent));
        let index = index.clone();
        let element = self.bind_witness(move |v| {
            let cases = leaves
                .into_iter()
                .enumerate()
                .map(|(case, leaf)| {
                    HAssert::imp(
                        HAssert::TermEq(index.clone(), index_const(class, case)),
                        HAssert::TermEq(v.clone(), leaf),
                    )
                })
                .collect();
            HAssert::and(range, conjoin(cases))
        });
        AggValue::Scalar(element)
    }

    /// Refuses, with [`PCode::P002`], an element about to be pinned in a
    /// negative position when the index, or one of the elements it could
    /// select, can fail to denote, and returns whether it did.
    ///
    /// There are two such positions: a universal `assume`, which is an
    /// antecedent, and a `unique` block, which is read again as the premise of
    /// every rival. The pinned element is a group `∃v. (def ∧ rest)` whose
    /// definition names the index and every candidate, with the hazard
    /// [`Self::refuse_partial_wide_in_antecedent`] describes. Where one of those
    /// terms does not denote — it applies a function that traps, or divides by
    /// zero — a `rest` false of every witness refutes the group: the assumption
    /// then excludes that input, or the premise that rival, instead of leaving
    /// the claim undefined there. A constant index is immune, because the one element it reads stays
    /// inside the atom that reads it. So is an index that always denotes into
    /// elements that always denote, such as a drawn index into a drawn array:
    /// the definition then has exactly one witness where the index is in range,
    /// and none where the element does not exist.
    fn refuse_partial_element_in_negative_position(
        &mut self,
        chain: ExprId,
        index: &HTerm,
        candidates: &[&AggValue],
    ) -> bool {
        let in_unique = self.unique_nesting > 0;
        if !in_unique && self.antecedent == 0 {
            return false;
        }
        let partial = term_may_fail(index)
            || candidates.iter().any(|candidate| match candidate {
                AggValue::Scalar(term) => term_may_fail(term),
                AggValue::Wide(operand) => operand_may_fail(operand),
                AggValue::Array(_) | AggValue::Struct(_) | AggValue::Sentinel => false,
            });
        if !partial {
            return false;
        }
        let ty = self
            .ctx
            .get_node_typeinfo(node_expr(chain))
            .map_or_else(|| "T".to_string(), |info| info.to_string());
        self.error(
            PCode::P002,
            self.arena[chain].location,
            partial_element_message(&ty, in_unique),
        );
        true
    }

    /// [`Self::symbolic_element`] over 128-bit elements: a fresh witness pair,
    /// both halves typed, pinned by the same range bound and one case per
    /// element, each case equating the pair half by half.
    fn symbolic_wide_element(
        &mut self,
        index: &HTerm,
        class: HNumType,
        candidates: &[&AggValue],
    ) -> AggValue {
        let mut leaves = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            match candidate {
                AggValue::Wide(operand) => {
                    if !self.charge_nodes(operand.node_count()) {
                        return AggValue::Sentinel;
                    }
                    leaves.push(self.operand_halves(operand));
                }
                AggValue::Sentinel => return AggValue::Sentinel,
                AggValue::Scalar(_) | AggValue::Array(_) | AggValue::Struct(_) => {
                    unreachable!("sibling elements share one type")
                }
            }
        }
        let extent = index_const(class, leaves.len());
        let range = HAssert::nz(relop(class, HRelop::LtU, index.clone(), extent));
        let index = index.clone();
        let pairs = self.bind_wide_witnesses(1, move |pairs| {
            let (v_lo, v_hi) = &pairs[0];
            let cases = leaves
                .into_iter()
                .enumerate()
                .map(|(case, (lo, hi))| {
                    HAssert::imp(
                        HAssert::TermEq(index.clone(), index_const(class, case)),
                        HAssert::and(
                            HAssert::TermEq(v_lo.clone(), lo),
                            HAssert::TermEq(v_hi.clone(), hi),
                        ),
                    )
                })
                .collect();
            HAssert::and(range, conjoin(cases))
        });
        let [(lo, hi)]: [HWidePair; 1] = pairs.try_into().expect("one pair was allocated");
        AggValue::Wide(HWideOperand::pair(lo, hi))
    }

    /// An array/struct literal in aggregate position: an introduction of
    /// scalar leaves, checked against the leaf budget from its recorded type
    /// *before* any child is translated. Out-of-surface literal shapes keep
    /// the pre-existing [`PCode::P002`] rejection.
    ///
    /// A literal's leaves are constants — they bind no variable and carry no
    /// typing guard — and still cost the full budget: a leafwise comparison
    /// nests one conjunct per leaf whichever side the leaf came from, and that
    /// nesting is what the budget bounds.
    fn literal_introduction(&mut self, expr: ExprId, mode: Mode) -> AggValue {
        let construct = match &self.arena[expr].kind {
            Expr::StructLiteral { .. } => "a struct literal",
            _ => "an array literal",
        };
        let Some(shape) = self
            .ctx
            .get_node_typeinfo(node_expr(expr))
            .and_then(|info| self.agg_shape_of_kind(&info.kind))
        else {
            // Its own call site rather than the shared no-encoding template:
            // a literal of a supported shape encodes now, so the template's
            // "has no encoding" would name a rule the language dropped, and
            // its "move the logic into an executable helper" remedy dead-ends:
            // a call can neither take nor return a value of this shape
            // (`P004`).
            self.error(
                PCode::P002,
                self.arena[expr].location,
                format!(
                    "{construct} of this shape has no assertion encoding: a literal becomes one \
                     term per scalar leaf, which reaches through arrays of scalars at any rank \
                     and structs whose fields are scalars or one-dimensional arrays of those, \
                     and no deeper; build the components you need as separate values"
                ),
            );
            return AggValue::Sentinel;
        };
        let count = shape.leaf_count();
        if self.leaf_budget_exceeded(count) {
            let rendered = self
                .ctx
                .get_node_typeinfo(node_expr(expr))
                .map_or_else(|| "this value".to_string(), |t| t.to_string());
            self.error(
                PCode::P013,
                self.arena[expr].location,
                format!(
                    "this `{rendered}` literal has {count} scalar leaves{}, and this \
                     specification already holds {} of the \
                     {SPEC_FN_MAX_QUANTIFIED_LEAVES} one function may hold: each leaf becomes a \
                     term of its own, a comparison against the value nests one conjunct per \
                     leaf, and the assertion encoding caps how deeply one obligation may nest; \
                     build a smaller value, or state the property over the elements it reads",
                    wide_leaf_note(shape.holds_wide()),
                    self.leaves_introduced,
                ),
            );
            return AggValue::Sentinel;
        }
        self.leaves_introduced += count;
        self.literal_value(expr, &shape, mode)
    }

    /// Builds a literal's value tree against its shape. Children are built in
    /// shape order — a struct literal's fields are reordered from source order
    /// to field-layout order, so one canonical leaf order holds everywhere;
    /// access is by name, so the reordering is unobservable.
    fn literal_value(&mut self, expr: ExprId, shape: &AggShape, mode: Mode) -> AggValue {
        match &self.arena[expr].kind {
            Expr::ArrayLiteral { elements } => {
                let elements = elements.clone();
                let AggShape::Array(elem_shape, len) = shape else {
                    self.error_non_scalar_expr(expr);
                    return AggValue::Sentinel;
                };
                debug_assert_eq!(
                    elements.len(),
                    *len as usize,
                    "a type-checked array literal has exactly its type's element count"
                );
                AggValue::Array(
                    elements
                        .iter()
                        .map(|element| self.literal_child(*element, elem_shape, mode))
                        .collect(),
                )
            }
            // The value is translated once and its tree copied into every
            // element, as the value is evaluated once and copied at run time:
            // a term with a pending witness is then one witness, not one per
            // element.
            Expr::ArrayRepeat { value, .. } => {
                let value = *value;
                let AggShape::Array(elem_shape, len) = shape else {
                    self.error_non_scalar_expr(expr);
                    return AggValue::Sentinel;
                };
                let element = self.literal_child(value, elem_shape, mode);
                let copies = (*len as usize).saturating_sub(1);
                if !self.charge_nodes(element.node_count().saturating_mul(copies)) {
                    return AggValue::Sentinel;
                }
                AggValue::Array(vec![element; *len as usize])
            }
            Expr::StructLiteral { fields, .. } => {
                let fields = fields.clone();
                let AggShape::Struct(field_shapes) = shape else {
                    self.error_non_scalar_expr(expr);
                    return AggValue::Sentinel;
                };
                let mut children = Vec::with_capacity(field_shapes.len());
                for (field_name, field_shape) in field_shapes {
                    let field_expr = fields
                        .iter()
                        .find(|(id, _)| self.arena[*id].name == *field_name)
                        .map_or_else(
                            || {
                                panic!(
                                    "struct literal reached hassert translation without field \
                                     `{field_name}` — the type checker rejects an incomplete \
                                     literal"
                                )
                            },
                            |&(_, field_expr)| field_expr,
                        );
                    children.push((
                        field_name.clone(),
                        self.literal_child(field_expr, field_shape, mode),
                    ));
                }
                AggValue::Struct(children)
            }
            _ => {
                self.error_non_scalar_expr(expr);
                AggValue::Sentinel
            }
        }
    }

    /// One literal child against its shape: a scalar child is an ordinary
    /// term (its witnesses pend as usual and scope over wherever the enclosing
    /// binding is read); a nested literal is part of the enclosing
    /// introduction, so it bypasses the budget re-count; anything else
    /// aggregate-shaped resolves as a value — a module constant or a call's result
    /// among them without a re-count either, its leaves being this literal's own.
    fn literal_child(&mut self, expr: ExprId, shape: &AggShape, mode: Mode) -> AggValue {
        let child = self.arena.peel_transparent(expr);
        match shape {
            AggShape::Scalar(..) => return AggValue::Scalar(self.term(child, mode)),
            AggShape::Wide => {
                return AggValue::Wide(self.with_counted_child(child, |s| s.wide(child, mode)));
            }
            AggShape::Array(..) | AggShape::Struct(_) => {}
        }
        match &self.arena[child].kind {
            Expr::ArrayLiteral { .. } | Expr::ArrayRepeat { .. } | Expr::StructLiteral { .. } => {
                self.literal_value(child, shape, mode)
            }
            _ => self.with_counted_child(child, |s| s.agg_value(child, mode)),
        }
    }

    /// Runs `f` with the leaves of `child` known to be counted already, see
    /// [`Self::counted_child`].
    fn with_counted_child<T>(&mut self, child: ExprId, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.counted_child.replace(child);
        let value = f(self);
        self.counted_child = outer;
        value
    }

    /// Folds an index expression to the integer it denotes: a number literal,
    /// an identifier inlined as a constant term (a `const` or a pure `let` of a
    /// literal), or arithmetic over operands that themselves fold. Any other
    /// index is non-constant.
    ///
    /// Arithmetic folds because an index the source computes from constants is
    /// as statically certain as one it writes out, and an index this returns
    /// `None` for is defined by cases instead — which for a certainly
    /// out-of-range index would bury an authoring error in an unprovable goal
    /// rather than name it.
    ///
    /// The result is the number the source names, read at its recorded type's
    /// signedness — not the bit pattern the term language carries it at, under
    /// which an unsigned index would fold to a negative number no reader could
    /// find in the program. [`ConstInt`] holds every width at either reading,
    /// so no intermediate result wraps unseen.
    ///
    /// An operation whose result leaves the width the source computes it at
    /// stays unfolded, as does one with no total reading (division by zero, and
    /// the bitwise and shift operators, whose meaning is a bit pattern rather
    /// than a number this fold could name). The symbolic path is the faithful
    /// answer there: the index becomes a closed term the assertion language
    /// evaluates at the source's own width, wrapping exactly where the source
    /// wraps.
    fn fold_const_index(&self, index: ExprId) -> Option<ConstInt> {
        // The grouping forms fold through: an index is evaluated at the source's
        // own machine width whichever spelling encloses it, so a `wrapping(…)`
        // around a constant index names the same element a bare one does. The
        // annotation is still refused where the obligation would carry it — the
        // term translation is what raises that — so folding here loses nothing.
        if let Some(inner) = self.arena.transparent_inner(index) {
            return self.fold_const_index(inner);
        }
        match &self.arena[index].kind {
            Expr::NumberLiteral { value } => {
                let Some(TypeInfoKind::Number(width)) =
                    self.ctx.get_node_typeinfo(node_expr(index)).map(|t| t.kind)
                else {
                    return None;
                };
                Some(number_value(width, value))
            }
            Expr::Identifier(ident_id) => {
                let binding = self.env.get(&self.arena[*ident_id].name);
                let Some(Binding::Term(HTerm::Const(constant))) = binding.as_deref() else {
                    return None;
                };
                Some(const_value(*constant, self.expr_is_unsigned(index)))
            }
            Expr::Binary { left, right, op } => {
                let left = self.fold_const_index(*left)?;
                let right = self.fold_const_index(*right)?;
                let folded = match op {
                    OperatorKind::Add => left.checked_add(right),
                    OperatorKind::Sub => left.checked_sub(right),
                    OperatorKind::Mul => left.checked_mul(right),
                    OperatorKind::Div => left.div_trunc(right),
                    OperatorKind::Mod => left.rem_trunc(right),
                    _ => None,
                }?;
                self.at_source_width(index, folded)
            }
            Expr::PrefixUnary {
                expr,
                op: UnaryOperatorKind::Neg,
            } => {
                let value = self.fold_const_index(*expr)?;
                self.at_source_width(index, -value)
            }
            _ => None,
        }
    }

    /// A folded value, kept only when the width the source computes it at can
    /// name it — an expression the checker left untyped names nothing, so it
    /// does not fold either.
    fn at_source_width(&self, expr: ExprId, value: ConstInt) -> Option<ConstInt> {
        let Some(TypeInfoKind::Number(width)) =
            self.ctx.get_node_typeinfo(node_expr(expr)).map(|t| t.kind)
        else {
            return None;
        };
        width_names(width, value).then_some(value)
    }

    /// An aggregate `==`/`!=` in assertion position: leafwise equality over
    /// the two value trees — the conjunction of per-leaf `term_eq` for
    /// equality; for inequality (and for a negated equality) the De Morgan
    /// dual, a disjunction of negated per-leaf equalities.
    ///
    /// Leafwise is the language rule: `==` compares values, and an
    /// aggregate's value is exactly its ordered scalar leaves. The executable
    /// lowering currently compares frame *pointers* for the same source
    /// expression, contradicting the language's value-copy semantics — a
    /// defect on the executable side, tracked separately, not a precedent
    /// this encoding follows. Aggregate comparison in *term* position stays
    /// rejected.
    fn aggregate_comparison(
        &mut self,
        left: ExprId,
        right: ExprId,
        negated: bool,
        mode: Mode,
    ) -> HAssert {
        let left_value = self.agg_value(left, mode);
        let right_value = self.agg_value(right, mode);
        let mut left_leaves = Vec::new();
        let mut right_leaves = Vec::new();
        if !self.collect_leaves(left_value, &mut left_leaves)
            || !self.collect_leaves(right_value, &mut right_leaves)
        {
            // A sentinel operand already carries its diagnostic; a claim
            // built over it would be about a value the source never defined.
            return HAssert::True;
        }
        debug_assert_eq!(
            left_leaves.len(),
            right_leaves.len(),
            "a type-checked aggregate comparison has operands of one shape"
        );
        let pairs = left_leaves.into_iter().zip(right_leaves);
        if negated {
            disjoin(
                pairs
                    .map(|(l, r)| HAssert::Not(Box::new(HAssert::TermEq(l, r))))
                    .collect(),
            )
        } else {
            conjoin(pairs.map(|(l, r)| HAssert::TermEq(l, r)).collect())
        }
    }

    /// Appends the scalar leaf terms of `value` in enumeration order. Returns
    /// `false` — leaving `out` unreliable — if a [`AggValue::Sentinel`] is
    /// anywhere in the tree, so the caller can fall silent instead of building
    /// a claim over an already-diagnosed value.
    fn collect_leaves(&mut self, value: AggValue, out: &mut Vec<HTerm>) -> bool {
        match value {
            AggValue::Scalar(term) => {
                out.push(term);
                true
            }
            AggValue::Wide(operand) => {
                let (lo, hi) = self.operand_halves(&operand);
                out.extend([lo, hi]);
                true
            }
            AggValue::Array(children) => children
                .into_iter()
                .all(|child| self.collect_leaves(child, out)),
            AggValue::Struct(fields) => fields
                .into_iter()
                .all(|(_, child)| self.collect_leaves(child, out)),
            AggValue::Sentinel => false,
        }
    }

    /// The non-scalar-in-term-position diagnostic, rendered from the
    /// expression's recorded type.
    ///
    /// An aggregate reaching here is a different mistake from a `()` or a
    /// function type reaching here, and gets a different message. Its type is
    /// perfectly nameable in a specification — it just is not a *term*, and the
    /// shared wording, which ends by listing the aggregates a specification
    /// names, would reject `[i32; 2]` while saying arrays of integers are
    /// nameable. An aggregate passed to a call does not arrive here: its leaves
    /// are the arguments ([`Self::application`]).
    /// The untyped fallback keeps the shared wording: nothing is known there,
    /// least of all that the value is an aggregate — and it is defensive, since
    /// the type checker records a type for every expression it accepts.
    fn error_non_scalar_expr(&mut self, expr: ExprId) {
        let message = match self.ctx.get_node_typeinfo(node_expr(expr)) {
            Some(info) if self.kind_is_aggregate(&info.kind) => aggregate_not_a_term_message(&info),
            Some(info) => non_scalar_term_message(&info),
            None => unknown_type_term_message(),
        };
        self.error(PCode::P004, self.arena[expr].location, message);
    }

    /// Renders the diagnostic message for a non-scalar type in term/parameter
    /// position.
    fn non_scalar_message(&self, ty: TypeId) -> String {
        non_scalar_term_message(&TypeInfo::from_type_id(self.arena, ty))
    }

    /// The 128-bit integer type `kind` is or holds as a leaf, looking through
    /// arrays and one level of struct fields — the aggregate surface a
    /// specification names. What the refusal of a reachability body keys on.
    fn wide_leaf(&self, kind: &TypeInfoKind) -> Option<NumberType> {
        let element = innermost_element(kind);
        wide_scalar_leaf(element).or_else(|| {
            self.struct_info_of_kind(element)?
                .fields
                .iter()
                .find_map(|field| wide_scalar_leaf(innermost_element(&field.type_info.kind)))
        })
    }

    /// Emits the right diagnostic for a `@` at a non-scalar type: [`PCode::P008`]
    /// for a compound (array/struct) type, [`PCode::P004`] otherwise. The
    /// `P008` wording is mode-aware — in a reachability body the reason a
    /// compound `@` is impossible is different (a choice arrives as one scalar
    /// parameter of the run the obligation is about), while a universal body
    /// reaches this at all only for a shape outside the representable surface.
    /// The universal wording says so: a compound `@` has an encoding now, so a
    /// message claiming it has none would name a rule the language dropped.
    ///
    /// Which of the two a type gets is decided by the spelling-total
    /// [`Self::kind_is_aggregate`], the same classifier that chooses the
    /// sentinel binding at the call site: a struct named through a
    /// `::`-qualified path is the same rejection as the unqualified spelling
    /// of the same struct, never a different diagnostic.
    fn emit_non_scalar_uzumaki(&mut self, ty: TypeId, location: Location, mode: Mode) {
        let type_info = TypeInfo::from_type_id(self.arena, ty);
        if self.kind_is_aggregate(&type_info.kind) {
            let rendered = type_info.to_string();
            let message = if mode.binds_choice_slots() {
                self.reach_uzumaki_message(&rendered)
            } else {
                format!(
                    "uzumaki (@) over compound type `{rendered}` quantifies a shape the \
                     assertion encoding cannot take apart: an aggregate becomes one quantified \
                     variable per scalar leaf, which reaches through arrays of scalars at any \
                     rank and structs whose fields are scalars or one-dimensional arrays of \
                     those, and no deeper; quantify the components you need individually"
                )
            };
            self.error(PCode::P008, location, message);
        } else {
            self.error(PCode::P004, location, self.non_scalar_message(ty));
        }
    }

    /// The reachability-body [`PCode::P008`] message, shared by the `let` form
    /// and the call-argument form so the two spellings of the same mistake read
    /// alike. Both remedies it offers are real: a component-wise `@` works here,
    /// and a `forall`-bodied spec function takes the aggregate whole.
    fn reach_uzumaki_message(&self, rendered: &str) -> String {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        format!(
            "uzumaki (@) over compound type `{rendered}` cannot be a reachability choice: this \
             is {article} `{kind}`-quantified spec function, whose obligation is about an actual \
             run of its own body — each choice arrives as one scalar parameter of that run, and \
             a `{rendered}` value lives in linear memory; bind one `@` per scalar component \
             here, or state the property in a `forall`-bodied spec function, where an aggregate \
             `@` quantifies one variable per scalar leaf"
        )
    }

    /// The `@` the pre-scan did not plan, reached in call-argument position of
    /// a reachability body. The pre-scan plans every scalar `@`, so an
    /// unplanned one is at a non-scalar type: a compound gets the reachability
    /// [`PCode::P008`] wording, anything else the standard non-scalar
    /// [`PCode::P004`] text.
    ///
    /// Only the compound arm is reachable from source; the other two are
    /// defensive and deliberately untested. A non-scalar, non-aggregate
    /// argument type would have to be a `string`, a `()` or a function type,
    /// none of which survives code generation's own value-type check to reach
    /// this pass, and an argument with no recorded type would be a type-checker
    /// gap. They stay as honest diagnostics rather than `unreachable!` so such
    /// a gap degrades into a message instead of aborting the compiler.
    fn emit_unplanned_reach_argument(&mut self, arg: ExprId) {
        let location = self.arena[arg].location;
        let kind = self.ctx.get_node_typeinfo(node_expr(arg)).map(|t| t.kind);
        match kind {
            Some(
                kind @ (TypeInfoKind::Array(_, _)
                | TypeInfoKind::Struct(_, _)
                | TypeInfoKind::Custom(_)),
            ) => {
                let message = self.reach_uzumaki_message(&kind.to_string());
                self.error(PCode::P008, location, message);
            }
            Some(kind) => {
                self.error(PCode::P004, location, non_scalar_term_message(&kind));
            }
            None => {
                self.error(PCode::P004, location, unknown_type_term_message());
            }
        }
    }

    /// The appended choice-parameter index of a scalar `@` in a reachability
    /// body, from the shared choice plan.
    ///
    /// A miss is a compiler bug, never a program error. Three sites classify
    /// "is this `@` scalar" today (`choice.rs`'s `plan_choice` and the
    /// compiler's `Expr::Uzumaki` arm from the recorded type; this
    /// translator's `type_is_scalar` from the declared type, with extra arms
    /// for enum-resolving `Custom`/`Qualified` names), so a scalar this pass
    /// sees that the plan lacks means those classifiers diverged. The view
    /// panics rather than inventing a slot; see [`ReachPlan::choice_slot`].
    fn choice_slot(&self, expr: ExprId) -> u32 {
        self.reach
            .as_ref()
            .expect("Mode::Reach requires a reachability context")
            .plan
            .choice_slot(expr)
    }

    /// The bare type name of a type expression, for enum resolution fallback.
    fn type_expr_name(&self, type_expr: ExprId) -> Option<String> {
        match &self.arena[type_expr].kind {
            Expr::Identifier(id) => Some(self.arena[*id].name.clone()),
            Expr::Type(ty_id) => match &self.arena[*ty_id].kind {
                inference_ast::nodes::TypeNode::Custom(id) => Some(self.arena[*id].name.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Charges a copy of `nodes` nodes to the function, *before* the caller
    /// makes it, and returns whether the copy may be made.
    ///
    /// Every place that writes a term it already has a second time calls this
    /// first: such copies are the only way an obligation outgrows its source.
    /// The caller that gets `false` answers with its usual error sentinel.
    ///
    /// Two of the bounds of [`SPEC_FN_MAX_OBLIGATION_NODES`] are held here. A
    /// copy larger than the budget is refused by its size alone, which is what
    /// makes a doubling chain cheap to refuse: its large copies are never made.
    /// A copy that fits is added to the copies made so far, and their sum is
    /// held to [`Self::copy_budget`]. The sum counts a copy when it is made,
    /// whether or not the obligation keeps it, because it costs the same memory
    /// and time either way; that is also why it is not held to the budget of
    /// the obligation, whose size it does not measure.
    ///
    /// [`PCode::P023`] is recorded by the charge that passes a bound, and only
    /// by that one.
    fn charge_nodes(&mut self, nodes: usize) -> bool {
        if self.oversized {
            return false;
        }
        if nodes > self.node_budget {
            self.refuse_oversized(Oversized::Obligation);
            return false;
        }
        self.nodes_copied = self.nodes_copied.saturating_add(nodes);
        if self.nodes_copied > self.copy_budget() {
            self.refuse_oversized(Oversized::Copies);
            return false;
        }
        true
    }

    /// Records [`PCode::P023`] at the specification function, once, in the
    /// wording of the bound that was passed.
    fn refuse_oversized(&mut self, bound: Oversized) {
        if self.oversized {
            return;
        }
        self.oversized = true;
        let message = match bound {
            Oversized::Obligation => oversized_obligation_message(&self.fn_name, self.node_budget),
            Oversized::Copies => excessive_copies_message(&self.fn_name, self.copy_budget()),
        };
        self.error(PCode::P023, self.fn_location, message);
    }

    /// One more copy of `term`, or the zero sentinel if the copy is refused.
    fn repeat_term(&mut self, term: &HTerm) -> HTerm {
        if self.charge_nodes(term.node_count()) {
            term.clone()
        } else {
            zero_sentinel()
        }
    }

    /// One more copy of `value`, or the sentinel if the copy is refused.
    fn repeat_value(&mut self, value: &AggValue) -> AggValue {
        if self.charge_nodes(value.node_count()) {
            value.clone()
        } else {
            AggValue::Sentinel
        }
    }

    /// [`wide_halves`] for a reader that keeps both halves. The sign word of a
    /// signed extension spells the extended term a second time, which makes a
    /// chain of such conversions double like a chain of `let`s.
    fn operand_halves(&mut self, operand: &HWideOperand) -> (HTerm, HTerm) {
        let repeated = match operand {
            HWideOperand::Ext { signed: true, of } => of.node_count(),
            HWideOperand::Ext32 { signed: true, of } => of.node_count().saturating_add(1),
            HWideOperand::Ext { signed: false, .. }
            | HWideOperand::Ext32 { signed: false, .. }
            | HWideOperand::Pair(..)
            | HWideOperand::Const(_) => 0,
        };
        if self.charge_nodes(repeated) {
            wide_halves(operand)
        } else {
            wide_halves(&wide_sentinel())
        }
    }

    fn next_slot(&mut self) -> u32 {
        let slot = self.slots;
        self.slots += 1;
        slot
    }

    /// The number of levels the binders pending at this point occupy.
    fn pending_len(&self) -> u32 {
        binder_levels(&self.pending)
    }

    /// Allocates the next pending binder and constrains it with what `define`
    /// builds over its own term — a value it is pinned to, or a domain it is
    /// bounded by.
    ///
    /// The binder takes the level just past every binder already in scope or
    /// pending, so it may be defined in terms of any of them but none of them in
    /// terms of it. A binder nothing constrains passes `HAssert::True`.
    fn bind_witness<F>(&mut self, define: F) -> HTerm
    where
        F: FnOnce(&HTerm) -> HAssert,
    {
        let witness = HTerm::LVar(self.depth + self.pending_len());
        let definition = define(&witness);
        self.pending.push(PendingBinder {
            quant: Binder::Ex,
            levels: 1,
            typings: Vec::new(),
            definition,
        });
        witness
    }

    /// Allocates `pairs` 128-bit witness pairs as one pending group, both
    /// halves of each typed `i64`, constrained together by what `define`
    /// builds over them — the definition of the operator result they pin.
    ///
    /// The pairs take consecutive levels just past every binder in scope or
    /// pending, low half first, so the definition may name any operand
    /// translated before it.
    fn bind_wide_witnesses<F>(&mut self, pairs: u32, define: F) -> Vec<HWidePair>
    where
        F: FnOnce(&[HWidePair]) -> HAssert,
    {
        let base = self.depth + self.pending_len();
        let witnesses: Vec<HWidePair> = (0..pairs)
            .map(|i| (HTerm::LVar(base + 2 * i), HTerm::LVar(base + 2 * i + 1)))
            .collect();
        let definition = define(&witnesses);
        self.pending.push(PendingBinder {
            quant: Binder::Ex,
            levels: 2 * pairs,
            typings: wide_typings(&witnesses),
            definition,
        });
        witnesses
    }

    /// Allocates a 128-bit variable as one pending group of two levels under
    /// `quant`, both halves typed `i64` and nothing else stated — an anonymous
    /// `@` passed for a 128-bit parameter.
    fn bind_wide_variable(&mut self, quant: Binder) -> HWideOperand {
        let base = self.depth + self.pending_len();
        let pair = (HTerm::LVar(base), HTerm::LVar(base + 1));
        self.pending.push(PendingBinder {
            quant,
            levels: 2,
            typings: wide_typings(std::slice::from_ref(&pair)),
            definition: HAssert::True,
        });
        HWideOperand::pair(pair.0, pair.1)
    }

    /// Allocates the next pending binder as a *universal* one, carrying the
    /// typing guard and the declared value domain its readers depend on.
    ///
    /// Both ride with the binder rather than through the `univ_guards` channel
    /// because this binder is wrapped around the enclosing statement's atom,
    /// while that channel drains around the statement — outside the wrap, where
    /// the variable is no longer bound.
    fn bind_universal(&mut self, width: HNumType, domain: &ScalarDomain) -> HTerm {
        let variable = HTerm::LVar(self.depth + self.pending_len());
        let definition = HAssert::and(
            HAssert::HasType(variable.clone(), width),
            domain.constraint(&variable),
        );
        self.pending.push(PendingBinder {
            quant: Binder::All,
            levels: 1,
            typings: Vec::new(),
            definition,
        });
        variable
    }

    /// Removes the binders allocated since `base` as one group.
    fn split_pending(&mut self, base: usize) -> PendingGroup {
        PendingGroup {
            base_level: self.depth + binder_levels(&self.pending[..base]),
            binders: self.pending.split_off(base),
        }
    }

    /// Runs `f` and takes away the *definitions* of every existential binder it
    /// introduced, returning them conjoined in allocation order.
    ///
    /// This is how a constraint reaches the arm that evaluates it. Only the
    /// definitions move: each binder stays pending with a `⊤` definition, so
    /// the levels allocated inside `f` remain valid and the `HA_ex`s still hoist
    /// to the enclosing atom. A binder left unconstrained that way is exactly
    /// right — on the arm the source skips, nothing reads it.
    ///
    /// A 128-bit group gives up its definition the same way and keeps its
    /// typing guards at the binders: they type the pair wherever it is bound,
    /// and the arm that receives the definition reads the pair through it.
    ///
    /// A *universal* binder keeps its definition where it is. That definition is
    /// a hypothesis — the typing guard and, at a narrow type, the values the
    /// declaration admits — and a hypothesis assumes rather than demands, so
    /// leaving it at the wrap costs the skipped arm nothing; moving it would
    /// turn the assumption into a conjunct the proof has to establish for every
    /// value.
    fn capture_definitions<T, F>(&mut self, f: F) -> (T, HAssert)
    where
        F: FnOnce(&mut Self) -> T,
    {
        let base = self.pending.len();
        let value = f(self);
        let taken: Vec<HAssert> = self.pending[base..]
            .iter_mut()
            .filter(|binder| binder.quant == Binder::Ex)
            .map(|binder| std::mem::replace(&mut binder.definition, HAssert::True))
            .collect();
        (value, conjoin(taken))
    }

    fn error(&mut self, code: PCode, location: Location, message: String) {
        self.diags.push(HassertDiagnostic::new(
            code,
            location,
            self.module_path.to_vec(),
            message,
        ));
    }

    /// The quantifier word of the body being translated, for a diagnostic that
    /// explains a restriction specific to reachability. Only a reachability
    /// body has one, and every message that interpolates it is raised on a
    /// path [`Mode::binds_choice_slots`] already guarded, so the fallback is
    /// unreachable rather than a default worth choosing.
    fn reach_kind(&self) -> &'static str {
        match &self.reach {
            Some(reach) if reach.unique => "unique",
            _ => "exists",
        }
    }

    fn error_no_encoding(&mut self, location: Location, construct: &str) {
        self.error(
            PCode::P002,
            location,
            format!(
                "{construct} has no encoding in the verification assertion language; remove it \
                 from the spec body or move the logic into an executable helper function"
            ),
        );
    }

    /// The one [`PCode::P007`] message, raised from the block form and from the
    /// `if`-branch form alike. The restriction it reports is specific to a
    /// reachability body — inside a `forall`/plain one the same nesting binds
    /// a universal logical variable per `@` and translates — so the wording
    /// names the quantifier that makes it impossible rather than the shape.
    fn error_reach_forall(&mut self, location: Location) {
        let kind = self.reach_kind();
        let article = quantifier_article(kind);
        self.error(
            PCode::P007,
            location,
            format!(
                "a `forall` block has no encoding inside {article} `{kind}`-quantified spec \
                 function: this function's obligation is about one actual run of its own body, \
                 where every `@` is a choice that run makes, so there is no way to also range \
                 over all values inside it; move the universal claim into its own \
                 `forall`-bodied spec function"
            ),
        );
    }

    fn error_call(&mut self, function: ExprId, reason: &str) {
        let name = self.call_display_name(function);
        self.error(
            PCode::P005,
            self.arena[function].location,
            format!("call to `{name}` cannot be used in a specification term ({reason})"),
        );
    }

    /// Raises the diagnostic a [`CalleeError`] stands for: [`PCode::P005`]
    /// with its reason, or [`PCode::P011`] for an `exists`/`unique`-quantified
    /// spec callee.
    fn emit_callee_error(&mut self, function: ExprId, error: &CalleeError) {
        match error {
            CalleeError::NotApplicable(reason) => self.error_call(function, reason),
            CalleeError::SpecLocal { spec, struct_name } => {
                let name = self.call_display_name(function);
                // What has to move is whatever the `spec` block declares: the
                // function itself, or the struct an associated function belongs to.
                let rule = "an obligation can apply only functions that module contains";
                let reason = match struct_name {
                    None => format!(
                        "`{name}` is declared inside spec `{spec}`, so it is not part of the \
                         module the obligations are about, and {rule}; move `{name}` out of the \
                         `spec` block to file scope, where it is compiled into the module and an \
                         obligation can apply it"
                    ),
                    Some(struct_name) => format!(
                        "`{name}` belongs to struct `{struct_name}`, which is declared inside spec \
                         `{spec}`, so `{name}` is not part of the module the obligations are \
                         about, and {rule}; move struct `{struct_name}` out of the `spec` block to \
                         file scope, where its functions are compiled into the module and an \
                         obligation can apply `{name}`"
                    ),
                };
                self.error_call(function, &reason);
            }
            CalleeError::ReachabilitySpec { kind } => {
                let name = self.call_display_name(function);
                let article = quantifier_article(kind);
                self.error(
                    PCode::P011,
                    self.arena[function].location,
                    format!(
                        "call to `{name}` is not allowed: `{name}` is {article} \
                         `{kind}`-quantified spec function, and its obligation is a claim about \
                         running its own body with its own choices — there is no predicate to \
                         apply here; state the property you want directly in this body, or move \
                         the shared part into a file-scope function that both spec functions can \
                         call"
                    ),
                );
            }
        }
    }

    /// A readable callee name for a diagnostic: the identifier the call names,
    /// without any `Type::` or receiver part.
    fn call_display_name(&self, function: ExprId) -> String {
        match &self.arena[function].kind {
            Expr::Identifier(id) => self.arena[*id].name.clone(),
            Expr::MemberAccess { name, .. } | Expr::TypeMemberAccess { name, .. } => {
                self.arena[*name].name.clone()
            }
            _ => "<anonymous>".to_string(),
        }
    }
}

// ----- free helpers -----------------------------------------------------
//
// Diagnostic messages live at their call sites — `diag.rs` carries codes and
// their rationale, never text. The few message builders below are the
// exception, and the rule for joining them is narrow: a wording moves here only
// when the *same fact* is stated from more than one site, so that the sites
// cannot drift apart on it. A wording used once stays where it is raised, even
// when it is long, because that is where a reader looks for it.

/// A distinct signed-relop selector, so [`signed_relop`] reads clearly.
#[derive(Clone, Copy)]
enum Ordered {
    Lt,
    Le,
    Gt,
    Ge,
}
use Ordered::{Ge, Gt, Le, Lt};

/// The [`PCode::P017`] message for either annotation written in a body that
/// becomes an obligation term.
///
/// One text for both spellings. The identical-term fact answers both mistakes at
/// once — an author who wrote `checked` believes the claim gains
/// overflow-freedom, one who wrote `wrapping` believes they are opting out of
/// something — so splitting it in two would repeat the same sentence under one
/// code.
///
/// The clause about what unmarked operators mean here is produced from the
/// `default` the module is being compiled at rather than from the compiled-in
/// constant. The two differ only under the test-only override, which is the one
/// thing that could make this message describe one language while the
/// reachability wording beside it describes another.
///
/// Under a checked default a specification body is the one place unmarked
/// arithmetic does not trap, which is a surprise worth naming. Under a wrapping
/// default it is what unmarked arithmetic does everywhere, so the sentence has
/// nothing further to say and stops: a message that described the language the
/// compiler will have instead of the one it has would be read as a promise.
fn arith_mode_in_payload_message(annotation: &str, default: ArithMode) -> String {
    let elsewhere = match default {
        ArithMode::Checked => {
            " and it is the one place in the language where they do not trap on overflow,"
        }
        ArithMode::Wrapping => "",
    };
    format!(
        "`{annotation}(...)` has no meaning inside a specification body: an obligation's \
         arithmetic is the wrapping machine operator and there is no other one for it to denote \
         to — the term for `a * b` is `T_binop ... BOI_mul`, which is `Wasm_int.int_mul`, \
         modular at the operand width — so `checked(a * b)` and `wrapping(a * b)` translate to \
         the identical term and whichever you wrote would be silently dropped, leaving a claim \
         about the wrapped value; that is also what unmarked `+`, `-`, `*` and `as` mean \
         here,{elsewhere} because a bound on the true mathematical result is not statable at any \
         width; state the range over the operands instead — one \
         `assume {{ assert(lo <= a && a <= hi); }}` per operand — and leave the arithmetic whose \
         overflow you want proved absent in the executable function this specification claims \
         the realization of, where the trap is emitted and where `HA_app_ok` is what carries it"
    )
}

/// The expression under any number of grouping parentheses.
fn peel_parentheses(arena: &AstArena, mut expr: ExprId) -> ExprId {
    while let Expr::Parenthesized { expr: inner } = &arena[expr].kind {
        expr = *inner;
    }
    expr
}

/// The condition under which `operand`, a value of `from`, is one `to` holds,
/// written as source: the bounds of `to` cut to those of `from`, keeping only a
/// side `from` does not already guarantee. Both sides are kept when neither
/// constrains, which a conversion that can lose a value never produces.
fn fit_condition(operand: &str, from: NumberType, to: NumberType) -> String {
    let (source, target) = (from.range(), to.range());
    let lo = (*source.start()).max(*target.start());
    let hi = (*source.end()).min(*target.end());
    match (lo > *source.start(), hi < *source.end()) {
        (true, false) => format!("{lo} <= {operand}"),
        (false, true) => format!("{operand} <= {hi}"),
        (true, true) | (false, false) => format!("{lo} <= {operand} && {operand} <= {hi}"),
    }
}

/// The source spelling of a binary operator, for a diagnostic that quotes back
/// the operator the author wrote.
fn binary_operator_spelling(op: &OperatorKind) -> &'static str {
    match op {
        OperatorKind::Add => "+",
        OperatorKind::Sub => "-",
        OperatorKind::Mul => "*",
        OperatorKind::Div => "/",
        OperatorKind::Mod => "%",
        OperatorKind::Pow => "**",
        OperatorKind::And => "&&",
        OperatorKind::Or => "||",
        OperatorKind::Eq => "==",
        OperatorKind::Ne => "!=",
        OperatorKind::Lt => "<",
        OperatorKind::Le => "<=",
        OperatorKind::Gt => ">",
        OperatorKind::Ge => ">=",
        OperatorKind::BitAnd => "&",
        OperatorKind::BitOr => "|",
        OperatorKind::BitXor => "^",
        OperatorKind::Shl => "<<",
        OperatorKind::Shr => ">>",
    }
}

/// The source spelling of a prefix unary operator.
fn unary_operator_spelling(op: &UnaryOperatorKind) -> &'static str {
    match op {
        UnaryOperatorKind::Neg => "-",
        UnaryOperatorKind::Not => "!",
        UnaryOperatorKind::BitNot => "~",
    }
}

/// An expression written back out as source, from the arena.
///
/// A diagnostic that says "write `wrapping(x)` instead" has to name an `x` the
/// parser accepts, so the spelling comes from the nodes the author wrote rather
/// than from a type the checker recorded — a recorded type renders in a
/// vocabulary the grammar does not have. Every `Expr` variant is covered, so a
/// nested call or projection inside the arithmetic comes back whole.
fn render_expr(arena: &AstArena, expr_id: ExprId) -> String {
    match &arena[expr_id].kind {
        Expr::Binary { left, right, op } => format!(
            "{} {} {}",
            render_expr(arena, *left),
            binary_operator_spelling(op),
            render_expr(arena, *right)
        ),
        Expr::PrefixUnary { expr, op } => format!(
            "{}{}",
            unary_operator_spelling(op),
            render_expr(arena, *expr)
        ),
        Expr::Parenthesized { expr } => format!("({})", render_expr(arena, *expr)),
        Expr::Cast { expr, ty } => format!(
            "{} as {}",
            render_expr(arena, *expr),
            TypeInfo::from_type_id(arena, *ty)
        ),
        Expr::ArithMode { mode, expr } => {
            format!("{}({})", mode.spelling(), render_expr(arena, *expr))
        }
        Expr::MemberAccess { expr, name } => {
            format!("{}.{}", render_expr(arena, *expr), arena[*name].name)
        }
        Expr::TypeMemberAccess { expr, name } => {
            format!("{}::{}", render_expr(arena, *expr), arena[*name].name)
        }
        Expr::ArrayIndexAccess { array, index } => format!(
            "{}[{}]",
            render_expr(arena, *array),
            render_expr(arena, *index)
        ),
        Expr::FunctionCall { function, args, .. } => {
            let args: Vec<String> = args
                .iter()
                .map(|(label, arg)| match label {
                    Some(label) => {
                        format!("{}: {}", arena[*label].name, render_expr(arena, *arg))
                    }
                    None => render_expr(arena, *arg),
                })
                .collect();
            format!("{}({})", render_expr(arena, *function), args.join(", "))
        }
        Expr::StructLiteral { name, fields } => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(field, value)| {
                    format!("{}: {}", arena[*field].name, render_expr(arena, *value))
                })
                .collect();
            format!("{} {{ {} }}", arena[*name].name, fields.join(", "))
        }
        Expr::ArrayLiteral { elements } => {
            let elements: Vec<String> =
                elements.iter().map(|e| render_expr(arena, *e)).collect();
            format!("[{}]", elements.join(", "))
        }
        Expr::ArrayRepeat { value, count } => format!(
            "[{}; {}]",
            render_expr(arena, *value),
            render_expr(arena, *count)
        ),
        Expr::Identifier(ident_id) => arena[*ident_id].name.clone(),
        Expr::NumberLiteral { value } => value.clone(),
        Expr::BoolLiteral { value } => value.to_string(),
        Expr::StringLiteral { value } => format!("\"{value}\""),
        Expr::UnitLiteral => "()".to_string(),
        Expr::Uzumaki => "@".to_string(),
        Expr::Type(type_id) => TypeInfo::from_type_id(arena, *type_id).to_string(),
    }
}

/// The indefinite article a quantifier word takes when a diagnostic names it:
/// *an* `exists`-quantified function, *a* `unique`-quantified one. A reader
/// speaks the word even though it renders in backticks, so the article follows
/// its sound — which is why the two words are spelled out here rather than
/// tested for a leading vowel letter, the rule that gets `unique` wrong. The
/// only producers are [`SpecFnTranslator::reach_kind`] and
/// [`SpecFnTranslator::reachability_kind`], both of which yield `"exists"` or
/// `"unique"`.
fn quantifier_article(kind: &str) -> &'static str {
    match kind {
        "exists" => "an",
        _ => "a",
    }
}

/// The one wording for a type with no place in a specification term, rendered
/// from whichever spelling of the type the site has to hand.
///
/// The tail names the *whole* representable surface rather than the scalar part
/// of it. Aggregates became nameable when the leaf encoding landed, so a message
/// claiming that only scalars can appear would now be read as a rule the
/// language does not have — the parameter site accepts `[i32; 3]` and rejects
/// `[Point; 2]`, and the reason is the shape, not aggregation. Naming the
/// supported shapes is also the whole remedy: there is nothing to rewrite for a
/// `()` or a function type, and for an over-deep aggregate the fix is to
/// flatten it.
fn non_scalar_term_message(ty: &impl std::fmt::Display) -> String {
    format!("type `{ty}` cannot appear in a specification term; {TERM_SURFACE}")
}

/// The diagnostic for a 128-bit value in a position that takes one machine
/// word — an array index — distinct from [`non_scalar_term_message`] because
/// that one's surface description counts the integers among what a term can
/// be.
fn wide_in_word_position_message(number: NumberType) -> String {
    format!(
        "type `{}` cannot appear in this position of a specification term yet: a 128-bit \
         integer is two machine words, and this position takes a single one — tracked under \
         issue #568; convert the value to a 64-bit type with `as` first",
        number.as_str()
    )
}

/// The [`PCode::P002`] diagnostic for a shift of a 128-bit value.
fn wide_shift_message(op: &str, number: NumberType) -> String {
    format!(
        "`{op}` on `{}` has no encoding in a specification term yet: a 128-bit shift moves bits \
         across two machine words under a count masked to 0..=127, and the proof vocabulary has \
         no shift for that pair — tracked under issue #568; for a constant count `k`, multiply \
         by the literal 2^k instead of `<< k`, divide an unsigned value by 2^k instead of \
         `>> k`, or keep the low bits with `&` and a mask; for a variable count, move the shift \
         into a file-scope function that returns the shifted value and call it",
        number.as_str()
    )
}

/// The [`PCode::P004`] diagnostic for a 128-bit value anywhere in an
/// `exists`/`unique`-quantified body.
fn wide_in_reach_message(number: NumberType, kind: &str) -> String {
    let article = quantifier_article(kind);
    format!(
        "type `{}` cannot appear in {article} `{kind}`-quantified spec function yet: its \
         obligation is checked against the frame a real run reaches, and a 128-bit value there \
         is two machine words that reachability translation does not represent — tracked under \
         issue #567; state the property in a `forall`-bodied spec function, where a 128-bit \
         value is two quantified 64-bit leaves, or use 64-bit values in this body",
        number.as_str()
    )
}

/// The [`PCode::P004`] diagnostic for a 128-bit value anywhere in a `unique`
/// block of a `forall` body.
fn wide_in_unique_block_message(number: NumberType) -> String {
    format!(
        "type `{}` cannot appear in a `unique` block yet: the block is read a second time as the \
         premise every rival must satisfy, where a 128-bit result's separate definition could \
         rule a rival out instead of leaving the premise undefined, and drawn values are \
         compared with their rivals one machine word at a time — tracked under issue #567; move \
         the 128-bit computation outside the `unique` block, or draw 64-bit values in it",
        number.as_str()
    )
}

/// Why a 128-bit result pinned inside an assumption could fail to denote.
#[derive(Clone, Copy)]
enum WidePartiality {
    /// A `/` or `%`, undefined where the division traps.
    Division,
    /// A total operator over an operand that can trap.
    Operand,
}

/// The [`PCode::P002`] diagnostic for a 128-bit result pinned inside a
/// universal `assume` by a definition that can fail to denote.
fn wide_in_antecedent_message(op: &str, number: NumberType, partiality: WidePartiality) -> String {
    let ty = number.as_str();
    let (what, trap, rewrite) = match partiality {
        WidePartiality::Division => (
            "a 128-bit division",
            "the division traps",
            format!("assert(d != 0); }} let q: {ty} = n / d; assume {{ assert(q > 3);"),
        ),
        WidePartiality::Operand => (
            "a 128-bit operation over a value that can trap, as a call can,",
            "computing that value traps",
            format!("assert(x != 0); }} let s: {ty} = f(x) + 1; assume {{ assert(s > 3);"),
        ),
    };
    format!(
        "`{op}` on `{ty}` has no encoding inside an assumption yet: {what} names its result by a \
         separate definition, and where {trap} that definition would rule the input out instead \
         of leaving the assumption undefined — tracked under issue #568; state the guard first \
         and bind the result outside the assumption, as in `assume {{ {rewrite} }}`"
    )
}

/// The [`PCode::P002`] diagnostic for an element of type `ty` read at a
/// non-constant index inside a `unique` block, or else a universal `assume`,
/// when the index or one of the elements it could select can fail to denote.
///
/// A value a `unique` block draws does not exist outside it, so there the
/// element cannot always be read earlier, and the message offers a split on the
/// index as well.
fn partial_element_message(ty: &str, in_unique: bool) -> String {
    let (place, harm, remedy) = if in_unique {
        (
            "a `unique` block",
            "could rule a rival out instead of leaving its premise undefined",
            "read the element before the block if nothing the block draws decides it, or branch \
             on the index and read each element at a constant one, as in `if i == 0 { assert(a[0] \
             > 0); }`"
                .to_string(),
        )
    } else {
        (
            "an assumption",
            "would rule the input out instead of leaving the assumption undefined",
            format!(
                "read the element before the assumption, as in `let v: {ty} = a[i];`, and state \
                 the assumption over `v`"
            ),
        )
    };
    format!(
        "an element read at a non-constant index has no encoding inside {place} when the index or \
         one of the elements can fail to have a value: the read names the element by a separate \
         definition over the index and every element it could be, and where one of them has no \
         value — a call that traps, a division by zero — that definition {harm}; {remedy}"
    )
}

/// Whether a term can fail to denote over typed inputs: it divides by something
/// that could make the division trap, or it applies a function, whose body may
/// trap.
fn term_may_fail(term: &HTerm) -> bool {
    match term {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => false,
        HTerm::App(..) => true,
        HTerm::Binop(_, op, a, b) => {
            let division_may_trap = match op {
                HBinop::DivS | HBinop::DivU | HBinop::RemS | HBinop::RemU => !safe_divisor(b),
                HBinop::Add
                | HBinop::Sub
                | HBinop::Mul
                | HBinop::And
                | HBinop::Or
                | HBinop::Xor
                | HBinop::Shl
                | HBinop::ShrS
                | HBinop::ShrU => false,
            };
            division_may_trap || term_may_fail(a) || term_may_fail(b)
        }
        HTerm::Relop(_, _, a, b) => term_may_fail(a) || term_may_fail(b),
        HTerm::Cvt(_, of) => term_may_fail(of),
        HTerm::WideRel(_, a, b) => operand_may_fail(a) || operand_may_fail(b),
    }
}

/// Whether no dividend makes a division by this term trap: it is a constant
/// other than zero and other than `-1`, by which the smallest signed value has
/// no quotient. An unsigned division by the word of `-1` is safe as well, and
/// is counted as one that can trap: no specification needs it told apart.
fn safe_divisor(divisor: &HTerm) -> bool {
    match divisor {
        HTerm::Const(HConst::I32(value)) => !matches!(value, 0 | -1),
        HTerm::Const(HConst::I64(value)) => !matches!(value, 0 | -1),
        _ => false,
    }
}

/// Whether a 128-bit operand reads a term that can fail to denote.
fn operand_may_fail(operand: &HWideOperand) -> bool {
    operand.terms().any(term_may_fail)
}

/// Which bound of [`SPEC_FN_MAX_OBLIGATION_NODES`] a specification function
/// passed. [`PCode::P023`] has a message for each, because what is true of one
/// is not true of the other.
#[derive(Clone, Copy)]
enum Oversized {
    /// The obligation is over the budget, or one copy is and would put it
    /// there.
    Obligation,
    /// The copies together are over [`SPEC_FN_COPY_FACTOR`] times the budget,
    /// which says nothing about the size of the obligation.
    Copies,
}

/// The [`PCode::P023`] message for the specification function `name` whose
/// obligation, or one term copied into it, is over `budget` nodes.
///
/// The parentheses around `<expr>` are part of the remedy: `==` binds tighter
/// than `&`, `|` and `^`, so without them `v == a ^ b` compares `v` with `a`.
fn oversized_obligation_message(name: &str, budget: usize) -> String {
    format!(
        "the obligation of `{name}` is too large: a specification `let` names a term rather than \
         storing a value, so every read of the name repeats the whole term, a call that returns \
         a struct, an array or a 128-bit integer is one term per scalar leaf or 64-bit half and \
         repeats its arguments in each, and a `let` or a call that reads an earlier one repeats \
         that too; variables, constants, operators, comparisons, conversions, calls and their \
         arguments all count toward the limit of {budget}; bind the repeated value once with a \
         quantified variable, as in `let v: T = @; assume {{ assert(v == (<expr>)); }}`, where \
         the struct or array a call returns needs a `let` of its own first and is compared by \
         that name, or state the property in several spec functions"
    )
}

/// The [`PCode::P023`] message for the specification function `name` whose
/// translation copies more than `copy_budget` nodes in all.
///
/// It does not call the obligation large: a copy made for a `let` that only
/// another `let` reads is counted, and the obligation may be a fraction of the
/// copies. The remedy is the one [`oversized_obligation_message`] gives, since
/// a quantified variable is one node to read whatever it was equated with.
fn excessive_copies_message(name: &str, copy_budget: usize) -> String {
    format!(
        "the translation of `{name}` copies too much: a specification `let` names a term rather \
         than storing a value, so every read of the name copies the whole term, and the copies \
         made for this function add up to more than the limit of {copy_budget} variables, \
         constants, operators, comparisons, conversions, calls and arguments, however small the \
         obligation they leave; bind the repeated value once with a quantified variable, as in \
         `let v: T = @; assume {{ assert(v == (<expr>)); }}`, or state the property in several \
         spec functions"
    )
}

/// The comparison `op` over 128-bit operands of the given signedness, or
/// `None` for an operator that is not a comparison.
fn wide_relation(op: &OperatorKind, signed: bool) -> Option<HWideRel> {
    Some(match (op, signed) {
        (OperatorKind::Eq, _) => HWideRel::Eq,
        (OperatorKind::Ne, _) => HWideRel::Ne,
        (OperatorKind::Lt, false) => HWideRel::LtU,
        (OperatorKind::Lt, true) => HWideRel::LtS,
        (OperatorKind::Le, false) => HWideRel::LeU,
        (OperatorKind::Le, true) => HWideRel::LeS,
        (OperatorKind::Gt, false) => HWideRel::GtU,
        (OperatorKind::Gt, true) => HWideRel::GtS,
        (OperatorKind::Ge, false) => HWideRel::GeU,
        (OperatorKind::Ge, true) => HWideRel::GeS,
        (
            OperatorKind::Add
            | OperatorKind::Sub
            | OperatorKind::Mul
            | OperatorKind::Div
            | OperatorKind::Mod
            | OperatorKind::Pow
            | OperatorKind::BitAnd
            | OperatorKind::BitOr
            | OperatorKind::BitXor
            | OperatorKind::Shl
            | OperatorKind::Shr
            | OperatorKind::And
            | OperatorKind::Or,
            _,
        ) => return None,
    })
}

/// The 128-bit constant with the two's-complement bits of `value`.
fn wide_constant(value: ConstInt) -> HWideOperand {
    let (lo, hi) = value.twos_complement_halves();
    HWideOperand::Const(HWideBits::from_words(lo, hi))
}

/// The zero constant a refused 128-bit value is read as, so one mistake
/// yields one message — the 128-bit twin of [`zero_sentinel`].
fn wide_sentinel() -> HWideOperand {
    HWideOperand::constant(0)
}

/// The element type an array kind ultimately holds, or `kind` itself when it
/// is no array.
fn innermost_element(mut kind: &TypeInfoKind) -> &TypeInfoKind {
    while let TypeInfoKind::Array(element, _) = kind {
        kind = &element.kind;
    }
    kind
}

/// The type of `kind` when it is a 128-bit integer.
fn wide_scalar_leaf(kind: &TypeInfoKind) -> Option<NumberType> {
    match kind {
        TypeInfoKind::Number(number) => wide_number(*number),
        _ => None,
    }
}

/// `number`, when it is one of the 128-bit integer types, which no term
/// represents.
fn wide_number(number: NumberType) -> Option<NumberType> {
    match number {
        NumberType::I128 | NumberType::U128 => Some(number),
        NumberType::I8
        | NumberType::I16
        | NumberType::I32
        | NumberType::I64
        | NumberType::U8
        | NumberType::U16
        | NumberType::U32
        | NumberType::U64 => None,
    }
}

/// [`non_scalar_term_message`] for a site whose expression the type checker left
/// untyped, where naming the type is not an option.
fn unknown_type_term_message() -> String {
    format!("type of this value cannot appear in a specification term; {TERM_SURFACE}")
}

/// The diagnostic for an aggregate read whole where a scalar term is required.
/// Distinct from [`non_scalar_term_message`] because the type is not
/// the problem: a specification names this very type, just never as one value.
fn aggregate_not_a_term_message(ty: &impl std::fmt::Display) -> String {
    format!(
        "type `{ty}` is an aggregate, and a term is one scalar value: a specification names an \
         aggregate by its scalar leaves rather than as a value of its own, so there is nothing \
         here for the whole of it to denote; name the component you mean, such as `a[0]` or \
         `p.x`"
    )
}

/// The representable surface, as one clause both messages above end with.
///
/// The rank asymmetry is real and must be spelled out: an array of scalars
/// nests to any depth, while a struct field may be a scalar or a
/// one-dimensional array of scalars and no deeper — the same boundary analysis
/// rules A027/A028 draw for the executable aggregate `@`, which this surface is
/// deliberately equal to. A tail that said "such arrays" for the struct case
/// would name `[[i32; 2]; 2]` as a legal field while rejecting the struct that
/// has one.
const TERM_SURFACE: &str = "a term is a bool, an integer, or an enum value, and the only \
                            aggregates a specification names are arrays of those at any rank \
                            and structs whose fields are those or one-dimensional arrays of \
                            those";

fn signed_relop(unsigned: bool, op: Ordered) -> HRelop {
    match (op, unsigned) {
        (Lt, false) => HRelop::LtS,
        (Lt, true) => HRelop::LtU,
        (Le, false) => HRelop::LeS,
        (Le, true) => HRelop::LeU,
        (Gt, false) => HRelop::GtS,
        (Gt, true) => HRelop::GtU,
        (Ge, false) => HRelop::GeS,
        (Ge, true) => HRelop::GeU,
    }
}

fn binop(ty: HNumType, op: HBinop, l: HTerm, r: HTerm) -> HTerm {
    HTerm::Binop(ty, op, Box::new(l), Box::new(r))
}

fn relop(ty: HNumType, op: HRelop, l: HTerm, r: HTerm) -> HTerm {
    HTerm::Relop(ty, op, Box::new(l), Box::new(r))
}

/// A scalar module constant's computed value as the constant code generation
/// emits for it: the low 32 or 64 bits of the two's-complement value, a `bool`
/// as 0 or 1, an enum as its tag. A 128-bit integer is no one term (it is a
/// [`wide_constant`]); its type comes back as the error, for the caller to
/// refuse.
#[allow(clippy::cast_possible_truncation)]
fn const_scalar_term(value: &ConstValue) -> Result<HTerm, NumberType> {
    Ok(HTerm::Const(match value {
        ConstValue::Int { value, number } => {
            let (low, _) = value.twos_complement_halves();
            match number {
                NumberType::I64 | NumberType::U64 => HConst::I64(low.cast_signed()),
                NumberType::I8
                | NumberType::I16
                | NumberType::I32
                | NumberType::U8
                | NumberType::U16
                | NumberType::U32 => HConst::I32((low as u32).cast_signed()),
                NumberType::I128 | NumberType::U128 => return Err(*number),
            }
        }
        ConstValue::Bool(value) => HConst::I32(i32::from(*value)),
        ConstValue::Enum { tag } => HConst::I32(tag.cast_signed()),
        ConstValue::Array(_) | ConstValue::Repeat { .. } | ConstValue::Struct(_) => {
            unreachable!("a compound constant is a value tree, never one term")
        }
    }))
}

/// The clause a [`PCode::P013`] message adds after its leaf count when the
/// value holds a 128-bit integer, which the count includes twice.
fn wide_leaf_note(holds_wide: bool) -> &'static str {
    if holds_wide {
        " (a 128-bit integer counts as two, one per 64-bit half)"
    } else {
        ""
    }
}

/// Whether a module constant's value holds a 128-bit leaf.
fn const_holds_wide(value: &ConstValue) -> bool {
    match value {
        ConstValue::Int { number, .. } => wide_number(*number).is_some(),
        ConstValue::Bool(_) | ConstValue::Enum { .. } => false,
        ConstValue::Array(elements) => elements.first().is_some_and(const_holds_wide),
        ConstValue::Repeat { value, .. } => const_holds_wide(value),
        ConstValue::Struct(fields) => fields.iter().any(|(_, field)| const_holds_wide(field)),
    }
}

/// The number of scalar leaves in a module constant's value, saturating like
/// [`AggShape::leaf_count`]. Read off the computed value without visiting a
/// repeated element more than once, and without visiting more than the first
/// element of a list, whose elements share one type.
fn const_leaf_count(value: &ConstValue) -> u32 {
    match value {
        ConstValue::Int { number, .. } if wide_number(*number).is_some() => 2,
        ConstValue::Int { .. } | ConstValue::Bool(_) | ConstValue::Enum { .. } => 1,
        ConstValue::Array(elements) => elements.first().map_or(0, |first| {
            const_leaf_count(first)
                .saturating_mul(u32::try_from(elements.len()).unwrap_or(u32::MAX))
        }),
        ConstValue::Repeat { value, count } => const_leaf_count(value).saturating_mul(*count),
        ConstValue::Struct(fields) => fields.iter().fold(0u32, |acc, (_, field)| {
            acc.saturating_add(const_leaf_count(field))
        }),
    }
}

/// A module constant's computed value as an aggregate value tree, its scalar
/// leaves the terms [`const_scalar_term`] gives them and its 128-bit leaves
/// constants.
fn const_agg_value(value: &ConstValue) -> AggValue {
    match value {
        ConstValue::Int { value, number } if wide_number(*number).is_some() => {
            AggValue::Wide(wide_constant(*value))
        }
        ConstValue::Int { .. } | ConstValue::Bool(_) | ConstValue::Enum { .. } => {
            const_scalar_term(value).map_or(AggValue::Sentinel, AggValue::Scalar)
        }
        ConstValue::Array(elements) => {
            AggValue::Array(elements.iter().map(const_agg_value).collect())
        }
        ConstValue::Repeat { value, count } => {
            let element = const_agg_value(value);
            AggValue::Array(vec![element; *count as usize])
        }
        ConstValue::Struct(fields) => AggValue::Struct(
            fields
                .iter()
                .map(|(name, field)| (name.clone(), const_agg_value(field)))
                .collect(),
        ),
    }
}

fn zero_sentinel() -> HTerm {
    HTerm::Const(HConst::I32(0))
}

/// An index constant at the class the chain's index term rides in, so the
/// range comparison and the per-case equalities are well-typed at the width
/// the index itself was translated at.
///
/// Every value passed here is an array extent or a position within one, and an
/// array that reached a value tree is inside the per-function leaf budget — so
/// the width conversion is an invariant of the introduction rules rather than a
/// case to handle.
fn index_const(class: HNumType, value: usize) -> HTerm {
    let value = i64::try_from(value).expect("an array extent is within the spec leaf budget");
    HTerm::Const(match class {
        HNumType::I32 => HConst::I32(
            i32::try_from(value).expect("an array extent is within the spec leaf budget"),
        ),
        HNumType::I64 => HConst::I64(value),
    })
}

/// The field at `position` of a struct candidate. A candidate of another shape
/// carries a sentinel from its own introduction — siblings of one element type
/// cannot differ in shape.
fn field_child(value: &AggValue, position: usize) -> &AggValue {
    match value {
        AggValue::Struct(fields) => fields
            .get(position)
            .map_or(&AggValue::Sentinel, |(_, child)| child),
        _ => &AggValue::Sentinel,
    }
}

/// The element at `position` of an array candidate, on the same terms as
/// [`field_child`].
fn element_child(value: &AggValue, position: usize) -> &AggValue {
    match value {
        AggValue::Array(children) => children.get(position).unwrap_or(&AggValue::Sentinel),
        _ => &AggValue::Sentinel,
    }
}

/// The constant a number literal denotes at the width recorded for it, chosen
/// exactly as code generation lowers the same literal: every width below 64 bits
/// rides in an `i32` constant, and an unsigned value is reinterpreted as the
/// signed constant with the same bit pattern. A 128-bit width is no one
/// constant, and answers `None`.
fn number_const(width: NumberType, value: &str) -> Option<HConst> {
    Some(match width {
        // `i8` and `i16` are read at `i32` width, the same latitude code
        // generation takes: whether the value fits the narrower type is the
        // literal-range analysis rule's call, and it has already made it.
        NumberType::I8 | NumberType::I16 | NumberType::I32 => HConst::I32(parse_at(value, width)),
        NumberType::U8 => HConst::I32(i32::from(parse_at::<u8>(value, width))),
        NumberType::U16 => HConst::I32(i32::from(parse_at::<u16>(value, width))),
        NumberType::U32 => HConst::I32(parse_at::<u32>(value, width).cast_signed()),
        NumberType::I64 => HConst::I64(parse_at(value, width)),
        NumberType::U64 => HConst::I64(parse_at::<u64>(value, width).cast_signed()),
        NumberType::I128 | NumberType::U128 => return None,
    })
}

/// The number a literal names, read at the width recorded for it. This is the
/// value the author wrote; [`number_const`] is the same literal as the *term*
/// encoding carries it, which for an unsigned width is a different number with
/// the same bit pattern — the constant to compute with, never the one to name
/// back to the author.
fn number_value(width: NumberType, value: &str) -> ConstInt {
    match width {
        NumberType::I8 | NumberType::I16 | NumberType::I32 => {
            ConstInt::from(parse_at::<i32>(value, width))
        }
        NumberType::U8 => ConstInt::from(parse_at::<u8>(value, width)),
        NumberType::U16 => ConstInt::from(parse_at::<u16>(value, width)),
        NumberType::U32 => ConstInt::from(parse_at::<u32>(value, width)),
        NumberType::I64 => ConstInt::from(parse_at::<i64>(value, width)),
        NumberType::U64 => ConstInt::from(parse_at::<u64>(value, width)),
        NumberType::I128 => ConstInt::from(parse_at::<i128>(value, width)),
        NumberType::U128 => ConstInt::from(parse_at::<u128>(value, width)),
    }
}

/// Whether a width can name a number, at the same reading [`number_value`]
/// gives: an unsigned width names from zero up, a signed one names its
/// two's-complement range.
///
/// The bounds are the type's own, so a value this pass folds and a literal the
/// analysis rules measure are held against one table.
fn width_names(width: NumberType, value: ConstInt) -> bool {
    width.range().contains(&value)
}

/// A literal's text read at the width recorded for it. A value that does not fit
/// that width has already been rejected by the literal-range analysis rule, so a
/// parse failure here is a compiler bug — silently reading `0` instead would make
/// the obligation constrain a constant the program never produces.
fn parse_at<T: std::str::FromStr>(value: &str, width: NumberType) -> T {
    value.parse().unwrap_or_else(|_| {
        panic!(
            "literal `{value}` does not parse at `{}`, the type recorded for it",
            width.as_str()
        )
    })
}

/// The `emit_sub_i32_narrowing` mirror: truncates an i32 result to a sub-word
/// width. Signed widths sign-extend by `shl`/`shr_s`; unsigned widths mask.
fn narrow(term: HTerm, kind: Option<&TypeInfoKind>) -> HTerm {
    let Some(TypeInfoKind::Number(number)) = kind else {
        return term;
    };
    match number {
        NumberType::I8 => sign_extend(term, 24),
        NumberType::I16 => sign_extend(term, 16),
        NumberType::U8 => mask(term, 0xFF),
        NumberType::U16 => mask(term, 0xFFFF),
        // The machine widths need no narrowing, and a 128-bit term is refused
        // before it is built.
        NumberType::I32
        | NumberType::I64
        | NumberType::I128
        | NumberType::U32
        | NumberType::U64
        | NumberType::U128 => term,
    }
}

fn sign_extend(term: HTerm, shift: i32) -> HTerm {
    binop(
        HNumType::I32,
        HBinop::ShrS,
        binop(
            HNumType::I32,
            HBinop::Shl,
            term,
            HTerm::Const(HConst::I32(shift)),
        ),
        HTerm::Const(HConst::I32(shift)),
    )
}

fn mask(term: HTerm, bits: i32) -> HTerm {
    binop(
        HNumType::I32,
        HBinop::And,
        term,
        HTerm::Const(HConst::I32(bits)),
    )
}

/// Whether the operator narrows a sub-word result, matching the exclusion list
/// in `lower_binary_expression` (relations, `%`, `&&`/`||`, `>>` do not).
/// `&&`/`||` are excluded because they never reach the narrowing tail — they
/// leave [`SpecFnTranslator::binary`] as a witness before it.
fn narrows(op: &OperatorKind) -> bool {
    matches!(
        op,
        OperatorKind::Add
            | OperatorKind::Sub
            | OperatorKind::Mul
            | OperatorKind::Div
            | OperatorKind::BitAnd
            | OperatorKind::BitOr
            | OperatorKind::BitXor
            | OperatorKind::Shl
    )
}

/// Whether a type kind is one of the unsigned number widths — the widths whose
/// values the term language carries at their signed bit pattern, so that both
/// the choice of relational operator and the reading back of a constant depend
/// on it. An unrecorded type reads signed.
fn kind_is_unsigned(kind: Option<&TypeInfoKind>) -> bool {
    matches!(
        kind,
        Some(TypeInfoKind::Number(
            NumberType::U8
                | NumberType::U16
                | NumberType::U32
                | NumberType::U64
                | NumberType::U128
        ))
    )
}

/// The number class a scalar's values ride in: `i64` and `u64` at 64 bits,
/// every other scalar — bool, enums, and the sub-word integer widths — at 32.
///
/// A 128-bit integer answers the class of each of its two words. No term of
/// one is ever built — it is refused where it would be — so the answer is read
/// only beside a refusal already recorded, by a translation whose obligation
/// is discarded.
fn num_class(kind: Option<&TypeInfoKind>) -> HNumType {
    let Some(TypeInfoKind::Number(number)) = kind else {
        return HNumType::I32;
    };
    match number {
        NumberType::I64 | NumberType::U64 | NumberType::I128 | NumberType::U128 => HNumType::I64,
        NumberType::I8
        | NumberType::I16
        | NumberType::I32
        | NumberType::U8
        | NumberType::U16
        | NumberType::U32 => HNumType::I32,
    }
}

/// The set of values a declared scalar type may hold, as the constraint that
/// characterizes it over one term — the companion of [`num_class`], which
/// answers only which class the values ride in.
///
/// The sets are exactly those code generation's normalization of a draw
/// produces, so an obligation and the body it constrains range over the same
/// values. The paired table is `emit_uzumaki_domain_constraint` in
/// `crate::compiler`, and the two must move together; the instruction that
/// realizes a domain differs per row (a mask for `u8`, `u16` and `bool`, a
/// `shl`/`shr_s` pair for the sign-extending widths, an `i32.rem_u N` for an
/// enum tag), so it is the *set* that pairs the tables, not the shape of the
/// code.
///
/// Two properties of the shapes below are load-bearing rather than cosmetic,
/// both dictated by the hypotheses the downstream narrow-idiom lemmas take:
///
/// * **Signedness follows the normalization, not the source spelling.** The
///   widths whose normalization zero-extends (`u8`, `u16`, `bool`, an enum tag)
///   are bounded *unsigned*; the widths whose normalization sign-extends (`i8`,
///   `i16`) take a *signed* pair. A signed guard against an unsigned bound, or
///   the reverse, is an obligation no lemma consumes — and one that no green
///   translation gate can see, since a false antecedent type-checks exactly as
///   well as a true one.
/// * **The upper bound is strict, at the domain's exclusive top**, and a signed
///   width states both of its bounds: there is no range predicate in the
///   assertion language, so a one-sided signed bound characterizes nothing.
#[derive(Clone)]
enum ScalarDomain {
    /// Every value of the term's class: `i32`, `u32`, `i64`, `u64`.
    Full,
    /// `x <u hi_excl` — the zero-extending widths, `bool`, and enum tags.
    BelowU { hi_excl: i32 },
    /// `lo_incl <=s x /\ x <s hi_excl` — the sign-extending widths.
    BetweenS { lo_incl: i32, hi_excl: i32 },
    /// Uninhabited: an enum declared with no variants, named so the refusal can
    /// point at the declaration that has to change.
    Empty { enum_name: String },
}

impl ScalarDomain {
    /// The assertion characterizing this domain over the term `x`, or `⊤` where
    /// the declaration admits everything its class holds.
    ///
    /// Every domain predicate compares at `i32`: no narrow type is 64-bit, so a
    /// bound is only ever stated about a value riding the 32-bit class.
    fn constraint(&self, x: &HTerm) -> HAssert {
        match *self {
            // ⊤ for both, for different reasons. A full-width declaration
            // admits every value of its class, so there is nothing left to say
            // about it; an uninhabited one has no honest constraint at all —
            // `⊥` would discharge every claim over it for the wrong reason, and
            // any inhabited bound would be a lie. Saying nothing keeps a
            // diagnosed function's obligation from silently hardening, and
            // refusing the introduction is a diagnostic's job rather than a
            // constraint builder's.
            //
            // `Empty` arrives here from the aggregate-leaf channel and only
            // from there. A scalar introduction is handed `Full` in place of an
            // uninhabited domain at the refusal, while a leaf's domain lives on
            // the shape the refusal walked, which that walk does not rewrite —
            // so the leaf is materialized from it afterwards, still `Empty`.
            ScalarDomain::Full | ScalarDomain::Empty { .. } => HAssert::True,
            ScalarDomain::BelowU { hi_excl } => HAssert::nz(relop(
                HNumType::I32,
                HRelop::LtU,
                x.clone(),
                HTerm::Const(HConst::I32(hi_excl)),
            )),
            ScalarDomain::BetweenS { lo_incl, hi_excl } => HAssert::and(
                HAssert::nz(relop(
                    HNumType::I32,
                    HRelop::LeS,
                    HTerm::Const(HConst::I32(lo_incl)),
                    x.clone(),
                )),
                HAssert::nz(relop(
                    HNumType::I32,
                    HRelop::LtS,
                    x.clone(),
                    HTerm::Const(HConst::I32(hi_excl)),
                )),
            ),
        }
    }
}

/// The value domain of an integer width: the sub-word widths at the set their
/// normalization produces — a mask for the zero-extending ones, a `shl`/`shr_s`
/// pair for the sign-extending ones — and the full widths unconstrained.
fn number_domain(width: NumberType) -> ScalarDomain {
    match width {
        NumberType::U8 => ScalarDomain::BelowU { hi_excl: 256 },
        NumberType::U16 => ScalarDomain::BelowU { hi_excl: 65536 },
        NumberType::I8 => ScalarDomain::BetweenS {
            lo_incl: -128,
            hi_excl: 128,
        },
        NumberType::I16 => ScalarDomain::BetweenS {
            lo_incl: -32768,
            hi_excl: 32768,
        },
        // A 128-bit integer is refused as a term before a domain is stated
        // over one; it is listed with the unconstrained widths only to keep
        // this match total.
        NumberType::I32
        | NumberType::U32
        | NumberType::I64
        | NumberType::U64
        | NumberType::I128
        | NumberType::U128 => ScalarDomain::Full,
    }
}

/// The value domain of an enum: its zero-based variant tags, `0..variants-1`.
/// An enum with no variants is uninhabited. An enum with more variants than an
/// `i32` tag can index has no layout to speak of, so nothing narrower than the
/// class is honest to state about it.
fn enum_tag_domain(info: &inference_type_checker::EnumInfo) -> ScalarDomain {
    match i32::try_from(info.variants.len()) {
        Ok(0) => ScalarDomain::Empty {
            enum_name: info.name.clone(),
        },
        Ok(count) => ScalarDomain::BelowU { hi_excl: count },
        Err(_) => ScalarDomain::Full,
    }
}

/// The level offset a binder count contributes. A specification body cannot
/// approach `u32::MAX` binders — the arena would have run out of expressions
/// first — so the conversion is an invariant, not a case to handle.
fn level_count(count: usize) -> u32 {
    u32::try_from(count).expect("a specification body cannot introduce 2^32 binders")
}

/// Right-folds assertions into one conjunction, `⊤` for none:
/// `a₀ ∧ (a₁ ∧ (… ∧ aₙ))`.
fn conjoin(assertions: Vec<HAssert>) -> HAssert {
    assertions
        .into_iter()
        .rev()
        .fold(HAssert::True, |acc, assertion| HAssert::and(assertion, acc))
}

/// Right-folds assertions into one disjunction, `⊥` for none:
/// `a₀ ∨ (a₁ ∨ (… ∨ aₙ))`. The primitive `Or` node, not the ⊤-absorbing smart
/// constructor: the clauses here are never `⊤`, and the fold must not collapse.
fn disjoin(assertions: Vec<HAssert>) -> HAssert {
    assertions
        .into_iter()
        .rev()
        .reduce(|acc, assertion| HAssert::Or(Box::new(assertion), Box::new(acc)))
        .unwrap_or(HAssert::False)
}

/// The uninhabited enums a leaf skeleton would quantify, in enumeration order
/// and once per name.
fn uninhabited_leaf_enums(shape: &AggShape, out: &mut Vec<String>) {
    match shape {
        AggShape::Scalar(_, ScalarDomain::Empty { enum_name }) => {
            if !out.iter().any(|name| name == enum_name) {
                out.push(enum_name.clone());
            }
        }
        AggShape::Scalar(..) | AggShape::Wide => {}
        AggShape::Array(elem, _) => uninhabited_leaf_enums(elem, out),
        AggShape::Struct(fields) => {
            for (_, field) in fields {
                uninhabited_leaf_enums(field, out);
            }
        }
    }
}

/// How deep `unique` blocks may nest. Each level reads its block twice, so the
/// work doubles per level while the tree deepens by only a few nodes; the cap
/// is what bounds the work, since the encoder's depth limit would be reached
/// only long after.
const UNIQUE_NESTING_LIMIT: u32 = 3;

/// What a `unique` block has decided a `let … = @;` is bound to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prebound {
    /// The logical variable at this absolute level; the block wraps the
    /// binder itself.
    Level(u32),
    /// The frame slot of the choice parameter the run drew the value into —
    /// what a draw is in a body judged by running it.
    Slot(u32),
    /// A refused aggregate draw, whose reads resolve silently so one mistake
    /// stays one message.
    Sentinel,
}

/// Where, inside a `unique` block, a draw that is not directly in it sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UniqueNesting {
    IfArm,
    Assume,
    Block,
}

/// What a scan for `unique` values is a scan of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UniqueScope {
    Block,
    Body,
}

impl UniqueScan {
    fn new(scope: UniqueScope, reach: bool) -> Self {
        Self {
            scope,
            reach,
            witnesses: Vec::new(),
            rejected: Vec::new(),
            direct_draws: 0,
        }
    }
}

/// One value a `unique` block singles out.
struct UniqueWitness {
    /// The `@` of its `let`.
    draw: ExprId,
    width: HNumType,
    domain: ScalarDomain,
}

/// What a scan of a `unique` block found.
struct UniqueScan {
    /// Whether the scan is of a `unique` block or of the body of a
    /// `unique`-quantified function, which decides only how a refusal reads.
    scope: UniqueScope,
    /// Whether the draws being scanned are choice parameters of a run.
    reach: bool,
    witnesses: Vec<UniqueWitness>,
    /// Refused `let … = @;` draws, with what each is bound to while the rest
    /// of the block is read for its other diagnostics.
    rejected: Vec<(ExprId, Prebound)>,
    /// How many `let … = @;` statements sit directly in the block, refused or
    /// not — what tells a block that draws nothing from one whose only draw
    /// was already refused.
    direct_draws: u32,
}

/// What a `unique` scope's values are known to be at `terms`: each of its
/// class, within the values its declaration admits.
fn typed_all(witnesses: &[UniqueWitness], terms: &[HTerm]) -> HAssert {
    conjoin(
        witnesses
            .iter()
            .zip(terms)
            .map(|(witness, term)| typed(term, witness.width, &witness.domain))
            .collect(),
    )
}

/// The universal half of a `unique` claim: every typed assignment of rival
/// values that completes the scope — `rivals`, read over logical variables at
/// levels `rival_base ..` — is the assignment `values`.
fn rival_half(
    witnesses: &[UniqueWitness],
    rival_base: u32,
    values: &[HTerm],
    rivals: HAssert,
) -> HAssert {
    let rival_terms: Vec<HTerm> = (rival_base..)
        .take(witnesses.len())
        .map(HTerm::LVar)
        .collect();
    let same = conjoin(
        rival_terms
            .iter()
            .zip(values)
            .map(|(rival, value)| HAssert::TermEq(rival.clone(), value.clone()))
            .collect(),
    );
    witnesses.iter().fold(
        HAssert::imp(
            HAssert::and(typed_all(witnesses, &rival_terms), rivals),
            same,
        ),
        |acc, _| HAssert::All(Box::new(acc)),
    )
}

/// A `unique` block's whole claim where nothing runs: the values, bound at
/// levels `value_base ..` and typed, complete the block (`found`), and `rival`
/// — which sits inside their binders — holds.
fn unique_claim(
    witnesses: &[UniqueWitness],
    value_base: u32,
    found: HAssert,
    rival: HAssert,
) -> HAssert {
    let values: Vec<HTerm> = (value_base..)
        .take(witnesses.len())
        .map(HTerm::LVar)
        .collect();
    witnesses.iter().fold(
        HAssert::and(typed_all(witnesses, &values), HAssert::and(found, rival)),
        |acc, _| HAssert::Ex(Box::new(acc)),
    )
}

/// What a quantified variable is known to be: a value of its numeric class,
/// within the values its declaration admits.
///
/// Every quantified introduction states this, whichever quantifier binds it. A
/// universal variable assumes it, because an obligation is evaluated over
/// valuations nothing else constrains. An existential one has to *satisfy* it,
/// because the prover picks the witness from every value there is, not from
/// the declared type: a comparison between values of two different classes is
/// defined and false rather than undefined, so a witness of the wrong class
/// would satisfy any conjunction of conditions that hold when a comparison is
/// false, and a claim no value of the declared type meets would be provable.
///
/// A domain that says nothing beyond the class contributes nothing, because
/// [`HAssert::and`] absorbs the `⊤` its constraint builds.
fn typed(term: &HTerm, width: HNumType, domain: &ScalarDomain) -> HAssert {
    HAssert::and(
        HAssert::HasType(term.clone(), width),
        domain.constraint(term),
    )
}

/// What one existential leaf of an aggregate introduction must satisfy: the
/// levels it occupies — one, or two for a 128-bit leaf — and one typing guard
/// per level, which [`quantify_group`] keeps or drops for the leaf as a whole.
struct LeafBound {
    base_level: u32,
    levels: u32,
    typings: Vec<HAssert>,
}

/// Materializes an existential aggregate introduction: consecutive absolute
/// binder levels starting at `*next_level`, one per scalar leaf and two per
/// 128-bit leaf, in enumeration order.
///
/// Each leaf's levels and the typing — class and declared value domain — its
/// witnesses must satisfy are appended to `bounds`, in allocation order, so
/// the caller can wrap the binders with the typing each witness has to
/// satisfy. The bounds travel rather than being re-derived from the level
/// range because the caller must not have to reconstruct which leaf
/// of a mixed-type aggregate got which level — a bound attached to the wrong
/// witness constrains the wrong variable and nothing about the emitted tree
/// looks wrong.
fn exist_agg_value(
    shape: &AggShape,
    next_level: &mut u32,
    bounds: &mut Vec<LeafBound>,
) -> AggValue {
    match shape {
        AggShape::Scalar(width, domain) => {
            let level = *next_level;
            *next_level += 1;
            bounds.push(LeafBound {
                base_level: level,
                levels: 1,
                typings: vec![typed(&HTerm::LVar(level), *width, domain)],
            });
            AggValue::Scalar(HTerm::LVar(level))
        }
        AggShape::Wide => {
            let level = *next_level;
            *next_level += 2;
            let pair = (HTerm::LVar(level), HTerm::LVar(level + 1));
            bounds.push(LeafBound {
                base_level: level,
                levels: 2,
                typings: wide_typings(std::slice::from_ref(&pair)),
            });
            AggValue::Wide(HWideOperand::pair(pair.0, pair.1))
        }
        AggShape::Array(elem, len) => AggValue::Array(
            (0..*len)
                .map(|_| exist_agg_value(elem, next_level, bounds))
                .collect(),
        ),
        AggShape::Struct(fields) => AggValue::Struct(
            fields
                .iter()
                .map(|(name, field)| (name.clone(), exist_agg_value(field, next_level, bounds)))
                .collect(),
        ),
    }
}

/// A stored constant read back as the number its type names. An unsigned
/// constant rides in the term language at its signed bit pattern, so reading it
/// as the source spelled it undoes that reinterpretation.
fn const_value(constant: HConst, unsigned: bool) -> ConstInt {
    match (constant, unsigned) {
        (HConst::I32(v), false) => ConstInt::from(v),
        (HConst::I32(v), true) => ConstInt::from(v.cast_unsigned()),
        (HConst::I64(v), false) => ConstInt::from(v),
        (HConst::I64(v), true) => ConstInt::from(v.cast_unsigned()),
    }
}

/// Wraps `body` in the quantifier `quant` binding the variable at absolute
/// `level`, attaching `definition` at the polarity that quantifier reads it in.
///
/// The two quantifiers attach their definitions differently, because the
/// definitions mean different things: an existential binder is *pinned* or
/// *bounded* by its constraint, so the constraint is a conjunct the witness has
/// to satisfy, while a universal binder is *typed and bounded* by its guard, an
/// assumption its readers depend on and therefore an antecedent. Both readings
/// keep the definition inside its own binder, which is what lets the variable
/// appear in it at all.
///
/// Copying either shape into the other position is unsound, which is why this
/// decision lives in one place. An existential definition in antecedent
/// position is silently vacuous: the prover picks a value that refutes it and
/// discharges the whole obligation without ever reaching the body.
///
/// A binder whose variable does not occur in `body` is emitted *without* its
/// definition. A definition pins or bounds a value, so keeping one for a
/// variable nothing reads would turn a specification that claims nothing into a
/// claim — `let unused: bool = 10 / x == 0 || true;` alone must stay `HA_true`,
/// and a range bound over an unread choice would be just as trivially true
/// while no longer looking vacuous. Only the definition is dropped, never the
/// binder: dropping the binder would shift the level of every binder allocated
/// inside it. [`HAssert::ex`]/[`HAssert::all`] collapse the resulting
/// `∃x. ⊤`/`∀x. ⊤` away.
fn quantify(quant: Binder, level: u32, definition: HAssert, body: HAssert) -> HAssert {
    quantify_group(quant, level, 1, Vec::new(), definition, body)
}

/// [`quantify`] for a group of `levels` consecutive binders from `base_level`
/// that one definition constrains together, each level with the typing guard
/// of the same index in `typings` (none for a scalar binder, whose definition
/// carries its typing).
///
/// The vacuity rule is the group's, not each binder's: if the body reads any
/// level of the group, the definition and *every* typing guard are kept;
/// only when it reads none are they all dropped. A per-binder rule would
/// drop the definition of `n / H` whenever the quotient's high half — the
/// innermost level — goes unread, and with it the only thing tying the low
/// half to `n`.
///
/// An existential group nests one binder per level, each typing guard
/// inside its own binder, the definition after the last:
/// `∃lo. (lo : i64 ∧ ∃hi. (hi : i64 ∧ (def ∧ body)))` — the shape the
/// verifier's `wide_exists` opens. A universal group binds every level first
/// and assumes the typings together:
/// `∀lo. ∀hi. ((lo : i64 ∧ hi : i64 ∧ def) → body)`, the shape its
/// `hdenote_wide` opens.
fn quantify_group(
    quant: Binder,
    base_level: u32,
    levels: u32,
    typings: Vec<HAssert>,
    definition: HAssert,
    body: HAssert,
) -> HAssert {
    let read = (base_level..base_level + levels).any(|level| assert_mentions_level(&body, level));
    match quant {
        Binder::Ex => {
            let mut typings: Vec<Option<HAssert>> = typings.into_iter().map(Some).collect();
            let mut acc = if read {
                HAssert::and(definition, body)
            } else {
                body
            };
            for index in (0..levels as usize).rev() {
                let typing = if read {
                    typings.get_mut(index).and_then(Option::take)
                } else {
                    None
                };
                acc = HAssert::ex(HAssert::and(typing.unwrap_or(HAssert::True), acc));
            }
            acc
        }
        Binder::All => {
            let inner = if read {
                HAssert::imp(HAssert::and(conjoin(typings), definition), body)
            } else {
                body
            };
            (0..levels).fold(inner, |acc, _| HAssert::all(acc))
        }
    }
}

/// Wraps `body` in one quantifier per entry of `binders`, which occupy levels
/// `base_level ..` in allocation order. Folding innermost-first puts the
/// first-allocated binder outermost, so a later definition may name an earlier
/// binder: `∃v₀. (def₀ ∧ ∃v₁. (def₁ ∧ … ∧ body))`, and it lets one dropped
/// definition cascade outward. Each binder attaches through
/// [`quantify_group`], which holds the polarity and vacuity rules, a 128-bit
/// group as one unit.
fn wrap_binders(body: HAssert, group: PendingGroup) -> HAssert {
    let PendingGroup {
        binders,
        base_level,
    } = group;
    let mut level = base_level + binder_levels(&binders);
    let mut acc = body;
    for binder in binders.into_iter().rev() {
        level -= binder.levels;
        acc = quantify_group(
            binder.quant,
            level,
            binder.levels,
            binder.typings,
            binder.definition,
            acc,
        );
    }
    acc
}

/// The levels `binders` occupy together.
fn binder_levels(binders: &[PendingBinder]) -> u32 {
    binders.iter().map(|binder| binder.levels).sum()
}

/// The typing guards of 128-bit pairs, one per half in level order: both
/// halves of every pair are `i64`. Load-bearing rather than hygiene: the
/// verifier's division forms are undefined, and its remainder forms
/// refutable, over a divisor whose halves are not `i64` values.
fn wide_typings(pairs: &[HWidePair]) -> Vec<HAssert> {
    pairs
        .iter()
        .flat_map(|(lo, hi)| {
            [
                HAssert::HasType(lo.clone(), HNumType::I64),
                HAssert::HasType(hi.clone(), HNumType::I64),
            ]
        })
        .collect()
}

/// Both halves of a 128-bit pair typed `i64`, as one hypothesis: what a
/// universal introduction of one assumes.
fn typed_pair(lo: &HTerm, hi: &HTerm) -> HAssert {
    HAssert::and(
        HAssert::HasType(lo.clone(), HNumType::I64),
        HAssert::HasType(hi.clone(), HNumType::I64),
    )
}

/// The two `i64` terms of a 128-bit operand, low half first, without a
/// witness: a pair is its halves, a constant its two words, and an extension
/// the extended term over the sign word — the sign bit of the `i64` term
/// spread by `shr_s 63` for a signed extension, zero for an unsigned one.
fn wide_halves(operand: &HWideOperand) -> (HTerm, HTerm) {
    match operand {
        HWideOperand::Pair(lo, hi) => ((**lo).clone(), (**hi).clone()),
        HWideOperand::Const(bits) => (
            HTerm::Const(HConst::I64(bits.lo().cast_signed())),
            HTerm::Const(HConst::I64(bits.hi().cast_signed())),
        ),
        HWideOperand::Ext { signed, of } => extended_halves(*signed, (**of).clone()),
        HWideOperand::Ext32 { signed, of } => {
            let extend = if *signed {
                HCvt::ExtendS
            } else {
                HCvt::ExtendU
            };
            extended_halves(*signed, HTerm::Cvt(extend, of.clone()))
        }
    }
}

/// The halves of the `i64` term `lo` extended to 128 bits.
fn extended_halves(signed: bool, lo: HTerm) -> (HTerm, HTerm) {
    let hi = if signed {
        binop(
            HNumType::I64,
            HBinop::ShrS,
            lo.clone(),
            HTerm::Const(HConst::I64(63)),
        )
    } else {
        HTerm::Const(HConst::I64(0))
    };
    (lo, hi)
}

/// Whether `assertion` reads the logical variable bound at absolute `level`.
/// Levels are position-independent, so no shifting is needed under `HA_ex`.
fn assert_mentions_level(assertion: &HAssert, level: u32) -> bool {
    match assertion {
        HAssert::True | HAssert::False => false,
        HAssert::Not(inner) | HAssert::Ex(inner) | HAssert::All(inner) => {
            assert_mentions_level(inner, level)
        }
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            assert_mentions_level(l, level) || assert_mentions_level(r, level)
        }
        HAssert::TermEq(a, b) => term_mentions_level(a, level) || term_mentions_level(b, level),
        HAssert::HasType(t, _) | HAssert::Defined(t) => term_mentions_level(t, level),
        HAssert::AppOk(_, args) => args.iter().any(|t| term_mentions_level(t, level)),
        HAssert::WideDef(def) => def.terms().any(|t| term_mentions_level(t, level)),
        HAssert::WideDiv(form) => form.terms().any(|t| term_mentions_level(t, level)),
    }
}

fn term_mentions_level(term: &HTerm, level: u32) -> bool {
    match term {
        HTerm::LVar(l) => *l == level,
        HTerm::Const(_) | HTerm::Local(_) => false,
        HTerm::App(_, args) => args.iter().any(|t| term_mentions_level(t, level)),
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            term_mentions_level(l, level) || term_mentions_level(r, level)
        }
        HTerm::Cvt(_, operand) => term_mentions_level(operand, level),
        HTerm::WideRel(_, a, b) => a
            .terms()
            .chain(b.terms())
            .any(|t| term_mentions_level(t, level)),
    }
}

fn node_expr(expr: ExprId) -> inference_ast::ids::NodeId {
    inference_ast::ids::NodeId::Expr(expr)
}

/// Rewrites logical-variable levels to de Bruijn indices, descending under each
/// binder — `HA_ex` and `Hall` alike, since both bind index 0 in their body.
fn lower_assert(assertion: &HAssert, depth: u32) -> HAssert {
    match assertion {
        HAssert::True => HAssert::True,
        HAssert::False => HAssert::False,
        HAssert::Not(inner) => HAssert::Not(Box::new(lower_assert(inner, depth))),
        HAssert::And(l, r) => HAssert::And(
            Box::new(lower_assert(l, depth)),
            Box::new(lower_assert(r, depth)),
        ),
        HAssert::Imp(l, r) => HAssert::Imp(
            Box::new(lower_assert(l, depth)),
            Box::new(lower_assert(r, depth)),
        ),
        HAssert::Or(l, r) => HAssert::Or(
            Box::new(lower_assert(l, depth)),
            Box::new(lower_assert(r, depth)),
        ),
        HAssert::Ex(body) => HAssert::Ex(Box::new(lower_assert(body, depth + 1))),
        HAssert::All(body) => HAssert::All(Box::new(lower_assert(body, depth + 1))),
        HAssert::TermEq(a, b) => HAssert::TermEq(lower_term(a, depth), lower_term(b, depth)),
        HAssert::HasType(t, ty) => HAssert::HasType(lower_term(t, depth), *ty),
        HAssert::Defined(t) => HAssert::Defined(lower_term(t, depth)),
        HAssert::AppOk(f, args) => HAssert::AppOk(
            f.clone(),
            args.iter().map(|t| lower_term(t, depth)).collect(),
        ),
        HAssert::WideDef(def) => {
            HAssert::WideDef(Box::new(def.map_terms(|t| lower_term(t, depth))))
        }
        HAssert::WideDiv(form) => HAssert::wide_div(form.map_terms(|t| lower_term(t, depth))),
    }
}

fn lower_term(term: &HTerm, depth: u32) -> HTerm {
    match term {
        // An out-of-scope level is a bookkeeping bug in this pass, not a
        // program error, and there is no honest index to fall back on: the
        // subtraction would wrap to a `T_lvar` naming a variable that does not
        // exist, which the codec and the printer would both pass through.
        HTerm::LVar(level) => {
            assert!(
                *level < depth,
                "logical variable level {level} is not bound at depth {depth}"
            );
            HTerm::LVar(depth - 1 - level)
        }
        HTerm::Const(_) | HTerm::Local(_) => term.clone(),
        HTerm::App(f, args) => HTerm::App(
            f.clone(),
            args.iter().map(|t| lower_term(t, depth)).collect(),
        ),
        HTerm::Binop(ty, op, l, r) => binop(*ty, *op, lower_term(l, depth), lower_term(r, depth)),
        HTerm::Relop(ty, op, l, r) => relop(*ty, *op, lower_term(l, depth), lower_term(r, depth)),
        HTerm::Cvt(op, operand) => HTerm::Cvt(*op, Box::new(lower_term(operand, depth))),
        HTerm::WideRel(op, a, b) => HTerm::WideRel(
            *op,
            a.map_terms(|t| lower_term(t, depth)),
            b.map_terms(|t| lower_term(t, depth)),
        ),
    }
}

/// The literal contract at its edges, none of which a translated program can
/// reach: a well-typed program has no untyped literal, no literal whose value
/// overflows its own type, and no literal at a non-numeric type. Each state is
/// provoked directly here. The two that are compiler-bug invariants are caught
/// with `catch_unwind` rather than declared with `#[should_panic]`, and the panic
/// hook is left alone so no process-global state is touched.
#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use inference_ast::nodes::ExprData;
    use inference_type_checker::TypeCheckerBuilder;

    use super::*;
    use crate::EmittableFunctions;

    /// The text of a caught panic. Both `expect` and a formatted `panic!` deliver
    /// a `String`; the other arms keep an unexpected payload from reading as an
    /// empty message and failing an assertion for the wrong reason.
    fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
        if let Some(text) = payload.downcast_ref::<String>() {
            return text.clone();
        }
        if let Some(text) = payload.downcast_ref::<&str>() {
            return (*text).to_string();
        }
        "<non-string panic payload>".to_string()
    }

    /// A one-spec program plus a number-literal expression belonging to no
    /// definition. The type checker walks definitions, never the arena, so the
    /// orphan is a literal the surrounding context has no type for — the state a
    /// type-checked program cannot produce.
    fn context_with_orphan_literal() -> (TypedContext, ExprId) {
        let parsed = inference_parser::parse("spec S { fn f() forall { assert(1 > 0); } }");
        assert!(
            parsed.errors.is_empty(),
            "parse errors: {:?}",
            parsed.errors
        );
        let mut arena = parsed.arena;
        let orphan = arena.exprs.alloc(ExprData {
            location: Location::default(),
            kind: Expr::NumberLiteral {
                value: "7".to_string(),
            },
        });
        let ctx = TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed")
            .typed_context();
        (ctx, orphan)
    }

    /// A literal with no recorded type is a typing gap in an earlier phase, not a
    /// program error: denoting it `i32` would bake a constant into a proof
    /// obligation that the compiled program never computes.
    #[test]
    fn literal_without_a_recorded_type_aborts_translation() {
        let (ctx, orphan) = context_with_orphan_literal();
        assert!(
            ctx.get_node_typeinfo(node_expr(orphan)).is_none(),
            "an expression reachable from no definition must stay untyped, or this test \
             exercises nothing"
        );

        let buckets = EmittableFunctions::default();
        let callee = CalleeIndex::build(ctx.arena(), &buckets);
        let externs = ctx.extern_index();
        let guard_reach = GuardReach::default();
        let mut translator = SpecFnTranslator::new(
            &ctx,
            &[],
            "S",
            &callee,
            externs,
            &guard_reach,
            ArithMode::DEFAULT,
        );
        let unwound = catch_unwind(AssertUnwindSafe(|| translator.number_literal(orphan, "7")));
        let payload = unwound.expect_err("an untyped literal must abort translation");
        let text = panic_text(payload.as_ref());
        assert!(
            text.contains("without a recorded type"),
            "the abort must name the missing type, got: {text}"
        );
    }

    /// The other side of that contract: a literal whose recorded type is not a
    /// number is a *program* error, so it keeps its `P004` diagnostic and a zero
    /// sentinel instead of aborting. The type checker rejects such a program long
    /// before translation, so the type is stamped onto the orphan directly.
    #[test]
    fn literal_at_a_non_numeric_type_stays_a_diagnostic() {
        let (mut ctx, orphan) = context_with_orphan_literal();
        ctx.register_test_node_type(node_expr(orphan), TypeInfo::boolean());

        let buckets = EmittableFunctions::default();
        let callee = CalleeIndex::build(ctx.arena(), &buckets);
        let externs = ctx.extern_index();
        let guard_reach = GuardReach::default();
        let mut translator = SpecFnTranslator::new(
            &ctx,
            &[],
            "S",
            &callee,
            externs,
            &guard_reach,
            ArithMode::DEFAULT,
        );
        assert_eq!(
            translator.number_literal(orphan, "7"),
            zero_sentinel(),
            "a non-numeric literal contributes the zero sentinel, not a constant"
        );
        let diagnostics = translator.take_diagnostics();
        assert_eq!(
            diagnostics.len(),
            1,
            "exactly one diagnostic, got: {diagnostics:?}"
        );
        let rendered = diagnostics[0].to_string();
        assert!(
            rendered.contains("error[P004]")
                && rendered.contains("cannot appear in a specification term"),
            "the non-numeric literal must keep its P004 diagnostic, got: {rendered}"
        );
    }

    /// Runs `test` on a translator whose budget is `budget` nodes, over a
    /// program with no specification: for the tests that charge copies
    /// directly.
    fn with_charging_translator(budget: usize, test: impl FnOnce(&mut SpecFnTranslator<'_>)) {
        let (ctx, _) = context_with_orphan_literal();
        let buckets = EmittableFunctions::default();
        let callee = CalleeIndex::build(ctx.arena(), &buckets);
        let externs = ctx.extern_index();
        let guard_reach = GuardReach::default();
        let mut translator = SpecFnTranslator::new(
            &ctx,
            &[],
            "S",
            &callee,
            externs,
            &guard_reach,
            ArithMode::DEFAULT,
        )
        .with_node_budget(budget);
        test(&mut translator);
    }

    /// One copy may be as large as the budget and no larger. The refusal is
    /// reported once, as an obligation that is too large, and the function
    /// stays refused: a caller may charge a product it computed without knowing
    /// whether an earlier copy was refused already.
    #[test]
    fn a_copy_larger_than_the_budget_is_refused_and_reported_once() {
        with_charging_translator(SPEC_FN_MAX_OBLIGATION_NODES, |translator| {
            assert!(translator.charge_nodes(SPEC_FN_MAX_OBLIGATION_NODES));
            assert!(translator.charge_nodes(0));
            assert!(!translator.charge_nodes(SPEC_FN_MAX_OBLIGATION_NODES + 1));
            assert_eq!(
                translator.nodes_copied(),
                SPEC_FN_MAX_OBLIGATION_NODES,
                "a refused copy is not made, so it is not counted"
            );
            assert!(!translator.charge_nodes(usize::MAX));
            assert!(!translator.charge_nodes(1));
            assert!(!translator.charge_nodes(0));
            let term = binop(HNumType::I32, HBinop::Add, zero_sentinel(), zero_sentinel());
            assert_eq!(translator.repeat_term(&term), zero_sentinel());
            let diagnostics = translator.take_diagnostics();
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            let rendered = diagnostics[0].to_string();
            assert!(rendered.contains("error[P023]"), "{rendered}");
            assert!(rendered.contains("is too large"), "{rendered}");
            assert!(rendered.contains("the limit of 65536;"), "{rendered}");
            assert!(!rendered.contains("copies too much"), "{rendered}");
        });
    }

    /// Copies that each fit are added up, and their sum may be
    /// [`SPEC_FN_COPY_FACTOR`] times the budget and no more. One node past it
    /// is refused once, as a translation that copies too much, which is not a
    /// claim about the obligation.
    #[test]
    fn copies_past_their_own_limit_are_refused_and_reported_once() {
        with_charging_translator(SPEC_FN_MAX_OBLIGATION_NODES, |translator| {
            let limit = SPEC_FN_COPY_FACTOR * SPEC_FN_MAX_OBLIGATION_NODES;
            assert_eq!(limit, 1_048_576);
            for copy in 0..SPEC_FN_COPY_FACTOR {
                assert!(
                    translator.charge_nodes(SPEC_FN_MAX_OBLIGATION_NODES),
                    "copy {copy} of a term as large as the budget"
                );
            }
            assert_eq!(translator.nodes_copied(), limit);
            assert!(translator.charge_nodes(0), "exactly the limit still fits");
            assert!(!translator.charge_nodes(1));
            assert!(!translator.charge_nodes(1));
            assert!(!translator.charge_nodes(0));
            let term = binop(HNumType::I32, HBinop::Add, zero_sentinel(), zero_sentinel());
            assert_eq!(translator.repeat_term(&term), zero_sentinel());
            let diagnostics = translator.take_diagnostics();
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            let rendered = diagnostics[0].to_string();
            assert!(rendered.contains("error[P023]"), "{rendered}");
            assert!(rendered.contains("copies too much"), "{rendered}");
            assert!(rendered.contains("the limit of 1048576 variables"), "{rendered}");
            assert!(!rendered.contains("is too large"), "{rendered}");
        });
    }

    /// The limit on the copies follows a budget set by hand, and a budget at
    /// the top of `usize` saturates in that limit and in the running sum, and
    /// refuses nothing.
    #[test]
    fn the_copy_limit_follows_the_budget_and_saturates() {
        with_charging_translator(100, |translator| {
            assert_eq!(translator.copy_budget(), SPEC_FN_COPY_FACTOR * 100);
        });
        with_charging_translator(usize::MAX, |translator| {
            assert_eq!(translator.copy_budget(), usize::MAX);
            assert!(translator.charge_nodes(usize::MAX));
            assert!(translator.charge_nodes(usize::MAX));
            assert_eq!(translator.nodes_copied(), usize::MAX);
            let diagnostics = translator.take_diagnostics();
            assert_eq!(diagnostics.len(), 0, "{diagnostics:?}");
        });
    }

    /// `i8` and `i16` are read at `i32` width, so a value that overflows the
    /// narrower type yields its constant here rather than aborting — rejecting it
    /// is the literal-range rule's job, and code generation's own literal table
    /// takes the same latitude. Pinned so the two tables cannot drift apart
    /// unnoticed.
    #[test]
    fn sub_word_signed_widths_are_read_at_i32_width() {
        assert_eq!(number_const(NumberType::I8, "200"), Some(HConst::I32(200)));
        assert_eq!(number_const(NumberType::I16, "40000"), Some(HConst::I32(40000)));
    }

    /// One literal has two readings, and the pair must not be confused:
    /// [`number_const`] is the term encoding, where an unsigned value rides at
    /// its signed bit pattern, while [`number_value`] is the number the source
    /// names — the only one a diagnostic may quote back. The all-ones patterns
    /// alone would not discriminate, so each width also takes a value where the
    /// two readings differ without being `-1`.
    #[test]
    fn a_literal_reads_one_way_as_a_term_and_another_as_a_number() {
        assert_eq!(number_const(NumberType::U32, "4294967295"), Some(HConst::I32(-1)));
        assert_eq!(
            number_value(NumberType::U32, "4294967295").to_i128(),
            Some(4_294_967_295)
        );
        assert_eq!(
            number_const(NumberType::U32, "2147483648"),
            Some(HConst::I32(i32::MIN))
        );
        assert_eq!(
            number_value(NumberType::U32, "2147483648").to_i128(),
            Some(2_147_483_648)
        );
        assert_eq!(
            number_const(NumberType::U64, "18446744073709551615"),
            Some(HConst::I64(-1))
        );
        assert_eq!(
            number_value(NumberType::U64, "18446744073709551615").to_i128(),
            Some(i128::from(u64::MAX))
        );
        // Signed widths and the small unsigned widths read alike both ways.
        assert_eq!(
            number_value(NumberType::I32, "-2147483648").to_i128(),
            Some(i128::from(i32::MIN))
        );
        assert_eq!(
            number_value(NumberType::I64, "-9223372036854775808").to_i128(),
            Some(i128::from(i64::MIN))
        );
        assert_eq!(number_value(NumberType::U8, "255").to_i128(), Some(255));
        assert_eq!(
            number_value(NumberType::U16, "65535").to_i128(),
            Some(65535)
        );
    }

    /// The same reinterpretation in reverse, for a constant already stored as a
    /// term: it reads back at the signedness of the type that named it.
    #[test]
    fn a_stored_constant_reads_back_at_its_declared_signedness() {
        let read = |constant, unsigned| const_value(constant, unsigned).to_i128();
        assert_eq!(read(HConst::I32(-1), true), Some(i128::from(u32::MAX)));
        assert_eq!(read(HConst::I32(-1), false), Some(-1));
        assert_eq!(read(HConst::I64(-1), true), Some(i128::from(u64::MAX)));
        assert_eq!(read(HConst::I64(-1), false), Some(-1));
        assert_eq!(read(HConst::I32(255), true), Some(255));
    }

    /// Each width's parse is an invariant too: the literal-range rule accepted
    /// the value at this width, so a failure to parse it is a compiler bug and
    /// must not silently denote zero. One case per distinct arm of the table.
    #[test]
    fn value_that_overflows_its_recorded_width_aborts_translation() {
        for (width, value) in [
            (NumberType::I32, "2147483648"),
            (NumberType::U8, "300"),
            (NumberType::U16, "70000"),
            (NumberType::U32, "5000000000"),
            (NumberType::I64, "9223372036854775808"),
            (NumberType::U64, "-1"),
        ] {
            match catch_unwind(|| number_const(width, value)) {
                Err(payload) => {
                    let text = panic_text(payload.as_ref());
                    assert!(
                        text.contains(value) && text.contains(width.as_str()),
                        "the abort must name the literal and the width recorded for it, got: \
                         {text}"
                    );
                }
                Ok(constant) => panic!(
                    "`{value}` at `{}` must abort, got {constant:?}",
                    width.as_str()
                ),
            }
        }
    }

    /// The leaf classes of `shape` beside the leaf terms of `value`, which was
    /// materialized from it, each with its path from `name`.
    fn named_leaves(
        shape: &AggShape,
        value: &AggValue,
        name: &str,
        out: &mut Vec<(String, HNumType, HTerm)>,
    ) {
        match (shape, value) {
            (AggShape::Scalar(class, _), AggValue::Scalar(term)) => {
                out.push((name.to_string(), *class, term.clone()));
            }
            (AggShape::Wide, AggValue::Wide(operand)) => {
                let (lo, hi) = wide_halves(operand);
                out.push((format!("{name}.lo"), HNumType::I64, lo));
                out.push((format!("{name}.hi"), HNumType::I64, hi));
            }
            (AggShape::Array(element, _), AggValue::Array(children)) => {
                for (index, child) in children.iter().enumerate() {
                    named_leaves(element, child, &format!("{name}.{index}"), out);
                }
            }
            (AggShape::Struct(shapes), AggValue::Struct(fields)) => {
                for ((field, shape), (_, value)) in shapes.iter().zip(fields) {
                    named_leaves(shape, value, &format!("{name}.{field}"), out);
                }
            }
            _ => panic!("a value has the structure of the shape it came from"),
        }
    }

    /// A call's result of `shape` is built from its words in the order of `named`,
    /// the leaves of a value called `v`, over paths that start at the value itself.
    fn assert_a_result_is_built_in_this_order(
        shape: &AggShape,
        named: &[(String, HNumType, HTerm)],
    ) {
        let mut terms = named.iter().map(|(_, _, term)| term.clone());
        let mut built = Vec::new();
        named_leaves(shape, &shape.value_of(&mut terms), "v", &mut built);
        assert_eq!(built, named, "`value_of` takes the leaves in that order");
        assert_eq!(terms.next(), None, "and takes every one of them");
        let words = shape.result_words();
        assert_eq!(words.len(), shape.leaf_count() as usize);
        for (((word, path, class), named), ordinal) in words.iter().zip(named).zip(0..) {
            assert_eq!(*word, AdapterWord::ResultWord(ordinal));
            assert_eq!((&format!("v.{path}"), class), (&named.0, &named.1));
        }
    }

    /// An adapter takes an aggregate argument as one parameter per leaf, and an
    /// obligation applies it to the leaves [`SpecFnTranslator::collect_leaves`] lists. The
    /// two enumerations are written independently, and one that disagreed would
    /// pass a field in another field's place without a diagnostic, so they are
    /// held together leaf by leaf over every kind of shape a specification can
    /// name. A result's words are asked for by position and named by path, so the
    /// same comparison covers them.
    #[test]
    fn an_adapter_takes_leaves_in_the_order_an_obligation_passes_them() {
        const TYPES: &str = "enum Color { Red, Green } \
            struct Flat { a: u8; b: i64; c: bool; d: i16; e: Color; \
                f: u32; g: i8; h: u16; i: u64; j: i32; } \
            struct WithArrays { n: u8; bytes: [i8; 3]; words: [u64; 2]; \
                hues: [Color; 2]; last: bool; } \
            struct Mix { flag: u8; small: i16; on: bool; wide: u128; } \
            struct Wides { n: u32; pair: [i128; 2]; m: i64; } \
            struct Inner { x: u8; y: u64; } \
            struct Outer { a: u32; inner: Inner; b: u8; } \
            struct Grid { cells: [[u8; 2]; 2]; }";
        let leaves_of = |ty: &str| {
            let parsed = inference_parser::parse(&format!("{TYPES} fn f(v: {ty}) {{ }}"));
            assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
            let ctx = TypeCheckerBuilder::build_typed_context(parsed.arena)
                .expect("type checking should succeed")
                .typed_context();
            let arena = ctx.arena();
            let ty = ctx
                .function_def_ids()
                .iter()
                .find_map(|def| match &arena[*def].kind {
                    Def::Function { args, .. } => match &args[0].kind {
                        ArgKind::Named { ty, .. } => Some(*ty),
                        _ => None,
                    },
                    _ => None,
                })
                .expect("`f` declares `v`");
            let kind = TypeInfo::from_type_id(arena, ty).kind;
            let adapter: Vec<(String, HNumType)> =
                crate::spec_adapter::Region::of(&kind, "v", &ctx, &[])
                    .expect("the type has a layout")
                    .leaves
                    .iter()
                    .map(|leaf| {
                        let class = match leaf.val_type() {
                            wasm_encoder::ValType::I32 => HNumType::I32,
                            wasm_encoder::ValType::I64 => HNumType::I64,
                            other => panic!("no leaf has the class {other:?}"),
                        };
                        (leaf.name.clone(), class)
                    })
                    .collect();

            let callee = CalleeIndex::build(arena, &EmittableFunctions::default());
            let guard_reach = GuardReach::default();
            let mut translator = SpecFnTranslator::new(
                &ctx,
                &[],
                "S",
                &callee,
                ctx.extern_index(),
                &guard_reach,
                ArithMode::DEFAULT,
            );
            let obligation = translator.agg_shape_of_type(ty).map(|shape| {
                let value = translator.univ_agg_value(&shape);
                let mut named = Vec::new();
                named_leaves(&shape, &value, "v", &mut named);
                let mut collected = Vec::new();
                assert!(translator.collect_leaves(value, &mut collected));
                let terms: Vec<HTerm> = named.iter().map(|(_, _, term)| term.clone()).collect();
                assert_eq!(terms, collected, "the named walk follows `collect_leaves`");

                assert_a_result_is_built_in_this_order(&shape, &named);
                named.into_iter().map(|(name, class, _)| (name, class)).collect::<Vec<_>>()
            });
            (adapter, obligation)
        };

        for (ty, count) in [
            ("Flat", 10),
            ("WithArrays", 9),
            ("Mix", 5),
            ("Wides", 6),
            ("Inner", 2),
            ("[bool; 1]", 1),
            ("[u8; 5]", 5),
            ("[i64; 3]", 3),
            ("[Color; 4]", 4),
            ("[u128; 2]", 4),
            ("[[i16; 3]; 2]", 6),
            ("[[i128; 2]; 2]", 8),
            ("[[[u32; 2]; 2]; 2]", 8),
        ] {
            let (adapter, obligation) = leaves_of(ty);
            assert_eq!(adapter.len(), count, "`{ty}`");
            assert_eq!(Some(adapter), obligation, "`{ty}`");
        }

        // A specification cannot name a value of these shapes, so no obligation
        // passes one; the adapter's side is the layout's order all the same.
        for (ty, names) in [
            ("Outer", vec!["v.a", "v.inner.x", "v.inner.y", "v.b"]),
            ("[Inner; 2]", vec!["v.0.x", "v.0.y", "v.1.x", "v.1.y"]),
            ("Grid", vec!["v.cells.0.0", "v.cells.0.1", "v.cells.1.0", "v.cells.1.1"]),
        ] {
            let (adapter, obligation) = leaves_of(ty);
            assert_eq!(obligation, None, "`{ty}`");
            assert!(adapter.iter().map(|(name, _)| name).eq(&names), "`{ty}`: {adapter:?}");
        }
    }

    /// The two signedness predicates in this crate answer the same question the
    /// same way, at every width.
    ///
    /// They were written independently and neither calls the other:
    /// `kind_is_unsigned` decides which relational operator an obligation's term
    /// carries and how a constant is read back, while
    /// `Compiler::is_unsigned_type` decides which machine instruction an
    /// operator lowers to and, now, which overflow guard it takes. A width they
    /// disagreed about would emit a guard testing one signedness under an
    /// obligation stating the other, and nothing else in the tree would notice.
    #[test]
    fn both_signedness_predicates_agree_at_every_width() {
        for &number in NumberType::ALL {
            let kind = TypeInfoKind::Number(number);
            assert_eq!(
                kind_is_unsigned(Some(&kind)),
                crate::compiler::Compiler::is_unsigned_type(&kind),
                "the two signedness predicates disagree at {number:?}"
            );
        }
        // The obligation side additionally has to answer for a node whose type
        // was never recorded, where it reads signed.
        assert!(!kind_is_unsigned(None));
    }

    /// The values this pass will name at a width are exactly the values that
    /// width holds.
    ///
    /// The predicate carried its own copy of the eight widths' bounds while the
    /// literal-range analysis rule carried another, and both decide whether a
    /// program compiles: a bound read one way here and another way there would
    /// let a constant this pass folds disagree with the literal the rule
    /// measured. The boundary is walked at each end of each width, because a
    /// copy off by one is what a spot check misses.
    #[test]
    fn the_named_values_are_exactly_the_range() {
        for number in NumberType::ALL {
            let range = number.range();
            let name = number.as_str();
            assert!(width_names(*number, *range.start()), "`{name}` minimum");
            assert!(width_names(*number, *range.end()), "`{name}` maximum");
            let one = ConstInt::from(1);
            assert!(
                !width_names(*number, range.start().checked_sub(one).unwrap()),
                "`{name}` below its minimum"
            );
            match range.end().checked_add(one) {
                Some(above) => {
                    assert!(!width_names(*number, above), "`{name}` above its maximum");
                }
                None => assert_eq!(
                    (*number, *range.end()),
                    (NumberType::U128, ConstInt::MAX),
                    "only `u128::MAX` is the largest value held, so nothing is above it"
                ),
            }
        }
    }
}
