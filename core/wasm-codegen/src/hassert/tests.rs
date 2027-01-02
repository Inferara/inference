//! Unit tests for the specification-to-`hassert` translation.
//!
//! Each test parses inline source, type-checks it, collects the emittable
//! buckets in proof mode, and runs [`translate_spec_fns`](super::translate_spec_fns)
//! directly — deliberately *without* compiling the bodies to WASM. Driving the
//! pass in isolation is what lets a case that would otherwise abort code
//! generation first (a `**`, which the lowerer refuses, a construct with no
//! encoding) still be exercised for its diagnostic, and keeps every structural
//! assertion about the produced obligation independent of byte emission.
#![allow(clippy::similar_names)] // the expected-tree builders use short, related names

use inference_ast::arena::AstArena;
use inference_ast::nodes::ArithMode;
use inference_hassert::{
    HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HSpecMap, HTerm, HWideOperand,
    HWideRel, ReachMeta, SpecKind,
};
use inference_type_checker::TypeCheckerBuilder;
use inference_type_checker::typed_context::TypedContext;

use crate::errors::CodegenError;
use crate::target::CompilationMode;
use crate::{EmittableFunctions, collect_emittable_functions};

use super::adapter::SpecTranslation;

// ----- harness ----------------------------------------------------------

fn type_check(source: &str) -> TypedContext {
    let parsed = inference_parser::parse(source);
    assert!(
        parsed.errors.is_empty(),
        "parse errors: {:?}",
        parsed.errors
    );
    TypeCheckerBuilder::build_typed_context(parsed.arena)
        .expect("type checking should succeed")
        .typed_context()
}

fn type_check_multi(files: &[(Vec<&str>, &str)]) -> TypedContext {
    let mut arena = AstArena::default();
    for (module_path, source) in files {
        let module_path: Vec<String> = module_path.iter().map(|s| (*s).to_string()).collect();
        let parsed = inference_parser::parse_into(arena, source, module_path);
        assert!(
            parsed.errors.is_empty(),
            "parse errors: {:?}",
            parsed.errors
        );
        arena = parsed.arena;
    }
    TypeCheckerBuilder::build_typed_context(arena)
        .expect("multi-file type checking should succeed")
        .typed_context()
}

fn buckets_of(ctx: &TypedContext) -> EmittableFunctions {
    let mut buckets = EmittableFunctions::default();
    for source_file in ctx.source_files() {
        collect_emittable_functions(
            ctx.arena(),
            &source_file.defs,
            &source_file.module_path,
            CompilationMode::Proof,
            &mut buckets,
        )
        .expect("collecting emittable functions should succeed");
    }
    buckets
}

/// Translates a type-checked program, returning its obligations and the rendered
/// diagnostics. The plans are built by the same two passes production code
/// generation runs, so the pass sees exactly what it would see in a real
/// proof-mode build.
fn translate(ctx: &TypedContext) -> (HSpecMap, Vec<String>) {
    translate_under(ctx, ArithMode::DEFAULT)
}

/// How far above every ordinary specification the obligation size budget has to
/// stay.
const NODE_BUDGET_MARGIN: usize = 16;

/// What to do about a specification that eats into [`NODE_BUDGET_MARGIN`].
const NODE_BUDGET_MARGIN_ADVICE: &str = "a specification in the test suite now takes more than a \
     sixteenth of what `SPEC_FN_MAX_OBLIGATION_NODES` allows: in its obligation, in one term it \
     copies, or in its copies together, as the diagnostic says. If it is that large on purpose, \
     raise the constant to at least sixteen times what the specification takes and update the \
     measurement beside it; if not, find what repeats a term it did not repeat before";

/// [`translate`] with the language's default arithmetic mode set to `default`,
/// for the diagnostics whose text depends on what an unmarked operator means.
///
/// Every source is translated under a sixteenth of the size budget a build
/// uses, which scales all three of its bounds, so that each of them is also
/// evidence that the budget is nowhere near what a specification takes. A test
/// about the budget itself passes its own to [`translate_within`].
fn translate_under(ctx: &TypedContext, default: ArithMode) -> (HSpecMap, Vec<String>) {
    rendered(translation_of(ctx, default))
}

/// Everything the pass produces for a type-checked program, under the budget
/// [`translate_under`] describes.
fn translation_of(ctx: &TypedContext, default: ArithMode) -> SpecTranslation {
    let budget = super::SPEC_FN_MAX_OBLIGATION_NODES / NODE_BUDGET_MARGIN;
    let translation = translation_within(ctx, default, budget);
    let refused: Vec<String> = translation
        .diagnostics
        .iter()
        .map(ToString::to_string)
        .filter(|d| d.contains("error[P023]"))
        .collect();
    assert!(refused.is_empty(), "{NODE_BUDGET_MARGIN_ADVICE}: {refused:?}");
    translation
}

/// [`translate_under`] with the size of one obligation, and of one term copied
/// into it, capped at `node_budget`, and the copies together at sixteen times
/// that.
fn translate_within(
    ctx: &TypedContext,
    default: ArithMode,
    node_budget: usize,
) -> (HSpecMap, Vec<String>) {
    rendered(translation_within(ctx, default, node_budget))
}

/// The obligations and the rendered diagnostics of a translation, whose every
/// applied adapter must have been asked of code generation.
fn rendered(translation: SpecTranslation) -> (HSpecMap, Vec<String>) {
    let applied = crate::applied_obligation_symbols(&translation.hspecs);
    let requested: Vec<&str> = translation
        .adapters
        .applied(&applied)
        .map(|(_, _, request)| request.symbol.as_str())
        .collect();
    for symbol in applied.iter().filter(|symbol| symbol.contains('$')) {
        assert!(
            requested.contains(&symbol.as_str()),
            "an obligation applies `{symbol}`, which was never asked of code generation"
        );
    }
    let diagnostics = translation
        .diagnostics
        .iter()
        .map(ToString::to_string)
        .collect();
    (translation.hspecs, diagnostics)
}

/// [`translation_of`] with the size of one obligation capped at `node_budget`.
fn translation_within(
    ctx: &TypedContext,
    default: ArithMode,
    node_budget: usize,
) -> SpecTranslation {
    let buckets = buckets_of(ctx);
    let choice_plans = crate::choice::plan_choice_lowering(ctx, &buckets);
    let reach_plans = super::reach::reachability_plans(ctx, &buckets, &choice_plans)
        .expect("the reachability view should accept every translation-test body");
    super::translate_spec_fns(ctx, &buckets, &reach_plans, default, node_budget)
}

/// Translates single-file source expected to raise no diagnostics.
fn ok(source: &str) -> HSpecMap {
    let ctx = type_check(source);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    map
}

/// [`ok`] with the language's default arithmetic mode set to `default`, for the
/// bodies one polarity accepts and the other refuses.
fn ok_under(source: &str, default: ArithMode) -> HSpecMap {
    let ctx = type_check(source);
    let (map, diagnostics) = translate_under(&ctx, default);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    map
}

/// Translates single-file source expected to raise diagnostics, returning them
/// joined into one string.
fn err(source: &str) -> String {
    let ctx = type_check(source);
    let (_, diagnostics) = translate(&ctx);
    assert!(!diagnostics.is_empty(), "expected diagnostics but got none");
    diagnostics.join("\n")
}

/// [`err`] with the language's default arithmetic mode set to `default`.
fn err_under(source: &str, default: ArithMode) -> String {
    let ctx = type_check(source);
    let (_, diagnostics) = translate_under(&ctx, default);
    assert!(!diagnostics.is_empty(), "expected diagnostics but got none");
    diagnostics.join("\n")
}

/// The single obligation of a spec that has exactly one.
fn sole_obligation(map: &HSpecMap, spec: &str) -> HAssert {
    let entries = map.get(spec).unwrap_or_else(|| {
        panic!(
            "no spec `{spec}`; have {:?}",
            map.keys().collect::<Vec<_>>()
        )
    });
    assert_eq!(
        entries.len(),
        1,
        "expected exactly one obligation for `{spec}`"
    );
    entries[0].hassert.clone()
}

/// The obligation of the spec free function whose symbol is `symbol`.
fn obligation_named(map: &HSpecMap, spec: &str, symbol: &str) -> HAssert {
    let entries = map.get(spec).unwrap_or_else(|| panic!("no spec `{spec}`"));
    entries
        .iter()
        .find(|e| e.fn_symbol == HFnRef(symbol.to_string()))
        .unwrap_or_else(|| panic!("no obligation `{symbol}` in spec `{spec}`"))
        .hassert
        .clone()
}

/// Every function symbol an obligation applies, in first-encounter order with
/// duplicates removed — the names that must resolve against the emitted
/// module's name section.
fn applied_symbols(a: &HAssert) -> Vec<String> {
    fn walk_assert(a: &HAssert, acc: &mut Vec<String>) {
        match a {
            HAssert::True | HAssert::False => {}
            HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => walk_assert(x, acc),
            HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
                walk_assert(l, acc);
                walk_assert(r, acc);
            }
            HAssert::TermEq(l, r) => {
                walk_term(l, acc);
                walk_term(r, acc);
            }
            HAssert::HasType(t, _) | HAssert::Defined(t) => walk_term(t, acc),
            HAssert::AppOk(f, args) => {
                acc.push(f.0.clone());
                for arg in args {
                    walk_term(arg, acc);
                }
            }
            HAssert::WideDef(def) => {
                for t in def.terms() {
                    walk_term(t, acc);
                }
            }
            HAssert::WideDiv(form) => {
                for t in form.terms() {
                    walk_term(t, acc);
                }
            }
        }
    }
    fn walk_term(t: &HTerm, acc: &mut Vec<String>) {
        match t {
            HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
            HTerm::App(f, args) => {
                acc.push(f.0.clone());
                for arg in args {
                    walk_term(arg, acc);
                }
            }
            HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
                walk_term(l, acc);
                walk_term(r, acc);
            }
            HTerm::Cvt(_, operand) => walk_term(operand, acc),
            HTerm::WideRel(_, a, b) => {
                for t in a.terms().chain(b.terms()) {
                    walk_term(t, acc);
                }
            }
        }
    }
    let mut acc = Vec::new();
    walk_assert(a, &mut acc);
    acc.dedup();
    acc
}

/// Translates one spec free function whose body is `body`, wrapped in the
/// boilerplate `spec S { fn f() <body> }`, and returns its obligation. `prelude`
/// is emitted ahead of the spec (helper functions, enums, …).
fn obligation_of(prelude: &str, body: &str) -> HAssert {
    let source = format!("{prelude}\nspec S {{\n  fn f() {body}\n}}\n");
    sole_obligation(&ok(&source), "S")
}

// ----- expected-tree builders (primitive, independent of the pass) ------

fn i32c(v: i32) -> HTerm {
    HTerm::Const(HConst::I32(v))
}
fn i64c(v: i64) -> HTerm {
    HTerm::Const(HConst::I64(v))
}
fn local(n: u32) -> HTerm {
    HTerm::Local(n)
}
fn lvar(n: u32) -> HTerm {
    HTerm::LVar(n)
}
fn app(name: &str, args: Vec<HTerm>) -> HTerm {
    HTerm::App(HFnRef(name.to_string()), args)
}
fn bin(ty: HNumType, op: HBinop, l: HTerm, r: HTerm) -> HTerm {
    HTerm::Binop(ty, op, Box::new(l), Box::new(r))
}
fn rel(ty: HNumType, op: HRelop, l: HTerm, r: HTerm) -> HTerm {
    HTerm::Relop(ty, op, Box::new(l), Box::new(r))
}

fn not(a: HAssert) -> HAssert {
    HAssert::Not(Box::new(a))
}
fn and(a: HAssert, b: HAssert) -> HAssert {
    HAssert::And(Box::new(a), Box::new(b))
}
fn imp(a: HAssert, b: HAssert) -> HAssert {
    HAssert::Imp(Box::new(a), Box::new(b))
}
fn or(a: HAssert, b: HAssert) -> HAssert {
    HAssert::Or(Box::new(a), Box::new(b))
}
fn ex(a: HAssert) -> HAssert {
    HAssert::Ex(Box::new(a))
}
fn all(a: HAssert) -> HAssert {
    HAssert::All(Box::new(a))
}
fn teq(a: HTerm, b: HTerm) -> HAssert {
    HAssert::TermEq(a, b)
}
fn hastype(t: HTerm, ty: HNumType) -> HAssert {
    HAssert::HasType(t, ty)
}
fn nz(t: HTerm) -> HAssert {
    not(teq(t, i32c(0)))
}
fn eqz(t: HTerm) -> HAssert {
    teq(t, i32c(0))
}

/// The typing guard universal slot `n` carries at the common i32 width — the
/// antecedent every positive-position read of that slot sits under.
fn guard(n: u32) -> HAssert {
    hastype(local(n), HNumType::I32)
}

/// The class a slot declared at `decl_ty` is guarded at.
fn guard_width(decl_ty: &str) -> HNumType {
    if matches!(decl_ty, "i64" | "u64") {
        HNumType::I64
    } else {
        HNumType::I32
    }
}

/// The bound a declaration at `decl_ty` puts on the term `x`, or `None` where
/// the declaration admits every value of the class its readouts ride in.
///
/// The per-type domain table this file checks emission against, and
/// deliberately spelled out from the primitive builders above rather than
/// routed through the pass's own resolver — see the harness note: an
/// expectation that asks production code what to expect cannot fail when
/// production code is wrong. Every test below that pins a domain restates
/// these rows literally; this helper is what the multi-slot expectations
/// assemble from, not a single source the tests defer to.
fn domain_of(decl_ty: &str, x: &HTerm) -> Option<HAssert> {
    let x = || x.clone();
    match decl_ty {
        "bool" => Some(nz(ltu(x(), i32c(2)))),
        "u8" => Some(nz(ltu(x(), i32c(256)))),
        "u16" => Some(nz(ltu(x(), i32c(65536)))),
        "i8" => Some(and(nz(les(i32c(-128), x())), nz(lts(x(), i32c(128))))),
        "i16" => Some(and(nz(les(i32c(-32768), x())), nz(lts(x(), i32c(32768))))),
        "i32" | "u32" | "i64" | "u64" => None,
        other => panic!("no declared domain is recorded here for `{other}`"),
    }
}

/// The one hypothesis an introduction of `x` declared at `decl_ty` contributes:
/// its typing guard conjoined with the values its declaration admits, or the
/// bare typing guard where the declaration admits the whole class.
fn hypothesis_of(decl_ty: &str, x: &HTerm) -> HAssert {
    let typing = hastype(x.clone(), guard_width(decl_ty));
    match domain_of(decl_ty, x) {
        Some(bound) => and(typing, bound),
        None => typing,
    }
}

/// An existential binder over a draw declared at `decl_ty`, read by `body` at
/// index 0: the witness has to be a value of the declared class within the
/// declared domain, stated as a conjunct inside its own binder.
fn exd(decl_ty: &str, body: HAssert) -> HAssert {
    ex(and(hypothesis_of(decl_ty, &lvar(0)), body))
}

/// The antecedent one slot declared at `decl_ty` sits under.
fn guard_of(decl_ty: &str, n: u32) -> HAssert {
    hypothesis_of(decl_ty, &local(n))
}

/// The antecedent the guard drain builds over `slots` in introduction order:
/// one right fold across the single hypothesis each slot contributes. That is
/// not the same tree as conjoining the slots pairwise, so the fold is spelled
/// out rather than assembled from per-slot antecedents.
fn guards_of(slots: &[(&str, u32)]) -> HAssert {
    slots
        .iter()
        .map(|(decl_ty, n)| guard_of(decl_ty, *n))
        .rev()
        .reduce(|acc, hypothesis| and(hypothesis, acc))
        .expect("every slot contributes at least its typing guard")
}

// convenience relop/binop shorthands at i32/signed (the common width)
fn eqs(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::Eq, l, r)
}
fn gts(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::GtS, l, r)
}
fn lts(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::LtS, l, r)
}
fn les(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::LeS, l, r)
}
fn ges(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::GeS, l, r)
}
fn rems(l: HTerm, r: HTerm) -> HTerm {
    bin(HNumType::I32, HBinop::RemS, l, r)
}

// ----- 1. the canonical prime obligation --------------------------------

/// The single most important test: the `PrimeExample` source spec must produce
/// the obligation wasm-verifier's `theories/examples/PrimeExample.v` states as
/// `prime_hspec1` — including the two argument-typing guards fused into the
/// antecedents the source's `assume`s already build, which is what makes the
/// obligation dischargeable under the verifier's strictified `ValidSpec` — with
/// one addition that example predates: the existential witness is typed inside
/// its own binder, because the prover would otherwise be free to pick a witness
/// outside the declared class.
#[test]
fn canonical_prime_spec_matches_prime_hspec1() {
    let source = "\
fn is_prime(n: i32) -> bool {
  return n > 1;
}

spec prime_properties {
  fn prime_spec() forall {
    let n: i32 = @;
    assume { assert(n > 1); }
    if is_prime(n) {
      let m: i32 = @;
      assume { assert(m > 1 && m < n); }
      assert(n % m > 0);
    } else exists {
      let m: i32 = @;
      assume { assert(m > 1 && m < n); }
      assert(n % m == 0);
    }
  }
}
";
    let map = ok(source);
    let obligation = obligation_named(&map, "prime_properties", "prime_properties.prime_spec");

    let n = || local(0);
    let m_then = || local(1);
    let m_ex = || lvar(0);
    let one = || i32c(1);
    let is_prime = || app("is_prime", vec![n()]);

    let expected = imp(
        and(guard(0), nz(gts(n(), one()))),
        and(
            imp(
                nz(is_prime()),
                imp(
                    and(
                        guard(1),
                        and(nz(gts(m_then(), one())), nz(lts(m_then(), n()))),
                    ),
                    nz(gts(rems(n(), m_then()), i32c(0))),
                ),
            ),
            imp(
                teq(is_prime(), i32c(0)),
                exd(
                    "i32",
                    and(
                        and(nz(gts(m_ex(), one())), nz(lts(m_ex(), n()))),
                        teq(rems(n(), m_ex()), i32c(0)),
                    ),
                ),
            ),
        ),
    );
    assert_eq!(obligation, expected);
}

// ----- 2. op / atom coverage --------------------------------------------

/// `assert(<lhs op rhs> == <cmp>)` in universal mode is `nz(relop Eq lhs_term
/// cmp_term)` under both slots' typing guards; this returns `lhs_term` for a
/// two-slot body so each operator's width/signedness/narrowing can be pinned in
/// isolation.
fn lhs_term_of_binary(decl_ty: &str, op: &str) -> HTerm {
    // Parenthesize the operation so it is not re-associated against `==`; `term`
    // unwraps the parentheses, so the extracted term is the bare operation.
    let body = format!(
        "forall {{ let a: {decl_ty} = @; let b: {decl_ty} = @; assert((a {op} b) == a); }}"
    );
    let obligation = obligation_of("", &body);
    let HAssert::Imp(antecedent, claim) = obligation else {
        panic!("expected a guarded implication, got {obligation:?}");
    };
    assert_eq!(
        *antecedent,
        guards_of(&[(decl_ty, 0), (decl_ty, 1)]),
        "both universal slots must state their declared width and domain"
    );
    // `nz(relop Eq lhs rhs)`; the outer relop width is the operand width (I64 for
    // 64-bit operands), which is irrelevant here — only `lhs` is under test.
    match *claim {
        HAssert::Not(inner) => match *inner {
            HAssert::TermEq(HTerm::Relop(_, HRelop::Eq, lhs, _), _) => *lhs,
            other => panic!("expected nz(relop Eq ..), got {other:?}"),
        },
        other => panic!("expected nz(..), got {other:?}"),
    }
}

#[test]
fn binops_pick_width_and_signedness_from_left_operand() {
    assert_eq!(
        lhs_term_of_binary("i32", "/"),
        bin(HNumType::I32, HBinop::DivS, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("u32", "/"),
        bin(HNumType::I32, HBinop::DivU, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("i64", "/"),
        bin(HNumType::I64, HBinop::DivS, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("u64", "/"),
        bin(HNumType::I64, HBinop::DivU, local(0), local(1))
    );
    // Remainder and shift take signedness but are not narrowed at any width.
    assert_eq!(
        lhs_term_of_binary("u32", "%"),
        bin(HNumType::I32, HBinop::RemU, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("u64", ">>"),
        bin(HNumType::I64, HBinop::ShrU, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("i64", ">>"),
        bin(HNumType::I64, HBinop::ShrS, local(0), local(1))
    );
    // Bitwise operators.
    assert_eq!(
        lhs_term_of_binary("i32", "^"),
        bin(HNumType::I32, HBinop::Xor, local(0), local(1))
    );
    assert_eq!(
        lhs_term_of_binary("i32", "<<"),
        bin(HNumType::I32, HBinop::Shl, local(0), local(1))
    );
}

#[test]
fn sub_word_arithmetic_is_narrowed_but_mod_is_not() {
    // i8 add: sign-extend via (x << 24) >>s 24.
    let expected_i8 = bin(
        HNumType::I32,
        HBinop::ShrS,
        bin(
            HNumType::I32,
            HBinop::Shl,
            bin(HNumType::I32, HBinop::Add, local(0), local(1)),
            i32c(24),
        ),
        i32c(24),
    );
    assert_eq!(lhs_term_of_binary("i8", "+"), expected_i8);

    // u8 add: zero-extend via x & 0xFF.
    let expected_u8 = bin(
        HNumType::I32,
        HBinop::And,
        bin(HNumType::I32, HBinop::Add, local(0), local(1)),
        i32c(0xFF),
    );
    assert_eq!(lhs_term_of_binary("u8", "+"), expected_u8);

    // u16 add: x & 0xFFFF.
    let expected_u16 = bin(
        HNumType::I32,
        HBinop::And,
        bin(HNumType::I32, HBinop::Add, local(0), local(1)),
        i32c(0xFFFF),
    );
    assert_eq!(lhs_term_of_binary("u16", "+"), expected_u16);

    // %, at a sub-word width, is not narrowed.
    assert_eq!(
        lhs_term_of_binary("u8", "%"),
        bin(HNumType::I32, HBinop::RemU, local(0), local(1))
    );
}

#[test]
fn relational_operators_carry_width_and_signedness() {
    // `a < b` for u32 is a GtU-family LtU comparison at i32 width.
    let body = "forall { let a: u32 = @; let b: u32 = @; assert(a < b); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            nz(rel(HNumType::I32, HRelop::LtU, local(0), local(1)))
        )
    );
    let body = "forall { let a: i64 = @; let b: i64 = @; assert(a >= b); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                hastype(local(0), HNumType::I64),
                hastype(local(1), HNumType::I64)
            ),
            nz(rel(HNumType::I64, HRelop::GeS, local(0), local(1)))
        )
    );
}

#[test]
fn unary_operators_mirror_codegen() {
    // Negation: 0 - x (i32, no narrowing at i32).
    let body = "forall { let a: i32 = @; assert(-a == a); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            nz(rel(
                HNumType::I32,
                HRelop::Eq,
                bin(HNumType::I32, HBinop::Sub, i32c(0), local(0)),
                local(0),
            ))
        )
    );
    // Bitwise not: x ^ -1 (i32).
    let body = "forall { let a: i32 = @; assert(~a == a); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            nz(rel(
                HNumType::I32,
                HRelop::Eq,
                bin(HNumType::I32, HBinop::Xor, local(0), i32c(-1)),
                local(0),
            ))
        )
    );
    // Term-position `!x` is the i32.eqz form (relop Eq x 0).
    let body = "forall { let a: bool = @; assert(!a == a); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard_of("bool", 0),
            nz(rel(
                HNumType::I32,
                HRelop::Eq,
                rel(HNumType::I32, HRelop::Eq, local(0), i32c(0)),
                local(0),
            ))
        )
    );
}

/// The constant a literal of type `decl_ty` denotes. A typed `let` fixes the
/// literal's width and the pure-let inlines its constant, so the right-hand side
/// of the comparison is the parsed constant itself.
fn literal_const_of(decl_ty: &str, literal: &str) -> HTerm {
    let body =
        format!("forall {{ let m: {decl_ty} = {literal}; let a: {decl_ty} = @; assert(a == m); }}");
    let obligation = obligation_of("", &body);
    let HAssert::Imp(antecedent, claim) = obligation else {
        panic!("expected a guarded implication, got {obligation:?}");
    };
    // Only `a` takes a slot: a pure `let` inlines its constant and is unguarded.
    assert_eq!(*antecedent, guard_of(decl_ty, 0));
    match *claim {
        HAssert::Not(inner) => match *inner {
            HAssert::TermEq(HTerm::Relop(_, HRelop::Eq, _, rhs), _) => *rhs,
            other => panic!("expected nz(relop Eq ..), got {other:?}"),
        },
        other => panic!("expected nz(..), got {other:?}"),
    }
}

#[test]
fn literals_parse_per_width_including_cast_signed() {
    // Every width below 64 bits rides in an i32 constant: signed widths at their
    // most negative value, unsigned widths at their maximum.
    assert_eq!(literal_const_of("i8", "-128"), i32c(-128));
    assert_eq!(literal_const_of("i16", "-32768"), i32c(-32768));
    assert_eq!(literal_const_of("i32", "-2147483648"), i32c(i32::MIN));
    assert_eq!(literal_const_of("u8", "255"), i32c(255));
    assert_eq!(literal_const_of("u16", "65535"), i32c(65535));
    // 64-bit widths take an i64 constant.
    assert_eq!(literal_const_of("i64", "5"), i64c(5));
    assert_eq!(
        literal_const_of("i64", "9223372036854775807"),
        i64c(i64::MAX)
    );
    assert_eq!(
        literal_const_of("i64", "-9223372036854775808"),
        i64c(i64::MIN)
    );
    // An unsigned value is the signed constant with the same bit pattern. The
    // maxima alone would not discriminate — every all-ones pattern is -1 at any
    // width — so each also takes the value one past its signed maximum, which is
    // where a wrong-width reinterpretation would show.
    assert_eq!(literal_const_of("u32", "4294967295"), i32c(-1));
    assert_eq!(literal_const_of("u32", "2147483648"), i32c(i32::MIN));
    assert_eq!(literal_const_of("u64", "18446744073709551615"), i64c(-1));
    assert_eq!(
        literal_const_of("u64", "9223372036854775808"),
        i64c(i64::MIN)
    );
    // bool literal.
    let body = "forall { let m: bool = true; let a: bool = @; assert(a == m); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard_of("bool", 0),
            nz(rel(HNumType::I32, HRelop::Eq, local(0), i32c(1)))
        )
    );
}

#[test]
fn enum_variant_lowers_to_its_tag_constant() {
    let body = "forall { let c: Color = @; assert(c == Color::Blue); }";
    let obligation = obligation_of("enum Color { Red, Green, Blue }", body);
    assert_eq!(
        obligation,
        imp(
            and(guard(0), nz(ltu(local(0), i32c(3)))),
            nz(rel(HNumType::I32, HRelop::Eq, local(0), i32c(2)))
        )
    );
}

// ----- 3. boolean structure ---------------------------------------------

#[test]
fn conjunction_splits_and_disjunction_is_or() {
    let body = "forall { let a: i32 = @; let b: i32 = @; assert(a > 0 && b > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            and(nz(gts(local(0), i32c(0))), nz(gts(local(1), i32c(0))))
        )
    );
    let body = "forall { let a: i32 = @; let b: i32 = @; assert(a > 0 || b > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            or(nz(gts(local(0), i32c(0))), nz(gts(local(1), i32c(0))))
        )
    );
}

#[test]
fn negation_of_a_comparison_is_the_zero_equality() {
    let body = "forall { let a: i32 = @; assert(!(a > 0)); }";
    assert_eq!(
        obligation_of("", body),
        imp(guard(0), eqz(gts(local(0), i32c(0))))
    );
}

#[test]
fn equality_is_non_strict_universally_and_strict_existentially() {
    // Universal `==` is nz(relop Eq ..).
    let body = "forall { let a: i32 = @; let b: i32 = @; assert(a == b); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            nz(rel(HNumType::I32, HRelop::Eq, local(0), local(1)))
        )
    );
    // Existential `==` is strict term_eq. The universal `n` is guarded in the
    // antecedent; the witness is typed inside its own binder.
    let body = "forall { let n: i32 = @; exists { let m: i32 = @; assert(m == n); } }";
    assert_eq!(
        obligation_of("", body),
        imp(guard(0), exd("i32", teq(lvar(0), local(0))))
    );
}

/// `!=` carries no `HA_defined` conjunct of its own. Both sides denoting is
/// exactly what the verifier's strictified negated equality already demands, so
/// an emitted conjunct would restate the relop's own definedness — including on
/// the `T_app`-bearing side, which is the case the conjunct used to single out.
#[test]
fn disequality_is_a_bare_negated_relop_like_every_comparison() {
    let body = "forall { let a: i32 = @; let b: i32 = @; assert(a != b); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            nz(rel(HNumType::I32, HRelop::Ne, local(0), local(1)))
        )
    );
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { let a: i32 = @; assert(g(a) != a); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            nz(rel(
                HNumType::I32,
                HRelop::Ne,
                app("g", vec![local(0)]),
                local(0)
            ))
        )
    );
}

// ----- 4. short-circuit `&&`/`||` as terms -------------------------------

/// The constraint a term-position `l || r` pins its fresh witness `v` with:
/// `Hor (l ≠ 0 ∧ v = 1) (l = 0 ∧ v = r)`, naming the same two cases the
/// compiled `if l != 0 then 1 else r` branches on.
fn or_witness(v: HTerm, l: HTerm, r: HTerm) -> HAssert {
    or(
        and(nz(l.clone()), teq(v.clone(), i32c(1))),
        and(eqz(l), teq(v, r)),
    )
}

/// The dual for `l && r`: `Hor (l ≠ 0 ∧ v = r) (l = 0 ∧ v = 0)`, mirroring
/// `if l != 0 then r else 0`.
fn and_witness(v: HTerm, l: HTerm, r: HTerm) -> HAssert {
    or(
        and(nz(l.clone()), teq(v.clone(), r)),
        and(eqz(l), teq(v, i32c(0))),
    )
}

/// [`or_witness`] where the right operand introduced a constraint of its own,
/// conjoined *inside* the arm that evaluates that operand. Kept as a separate
/// builder rather than an `⊤` argument to [`or_witness`], so the two shapes stay
/// distinguishable: the pass absorbs an `⊤` conjunct away, and a test that let
/// the two collapse into one spelling could no longer tell them apart.
fn or_witness_with(v: HTerm, l: HTerm, right: HAssert, r: HTerm) -> HAssert {
    or(
        and(nz(l.clone()), teq(v.clone(), i32c(1))),
        and(eqz(l), and(right, teq(v, r))),
    )
}

/// The term language is strict and has no conditional, so a term-position `||`
/// cannot be an eager `T_binop`: `x == 0 || 10 / x == 10 / x` is true for every
/// `i32` yet an eager encoding demands the quotient at `x = 0` and turns it into
/// a refutable claim. The operator is a fresh `HA_ex`-bound witness instead,
/// pinned by a two-armed constraint over the value the compiled code branches to.
#[test]
fn term_position_or_binds_a_pinned_witness() {
    let body = "forall { let a: i32 = @; let b: i32 = @; assert((a == 0 || b == 0) == true); }";
    let v = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            ex(and(
                or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                nz(eqs(v(), i32c(1)))
            ))
        )
    );
}

/// The `&&` dual, whose skipped arm pins the witness to `0` rather than `1`.
#[test]
fn term_position_and_binds_a_pinned_witness() {
    let body = "forall { let a: i32 = @; let b: i32 = @; assert((a == 0 && b == 0) == true); }";
    let v = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            ex(and(
                and_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                nz(eqs(v(), i32c(1)))
            ))
        )
    );
}

/// The case that separates the correct encoding from the plausible wrong one.
/// When the right operand is itself short-circuit, its constraint must sit
/// *inside* the outer operator's `eqz` arm: that arm is the only one where the
/// source evaluates it, so a constraint hoisted above the disjunction would be
/// demanded on the arm the program skips — the original bug, one level up.
///
/// The two binders and their levels are pinned with it: the inner witness is
/// allocated first and so binds outermost, leaving the outer operator's witness
/// at index 0 and the inner one at index 1 where the constraint reads them.
#[test]
fn a_short_circuit_right_operands_constraint_stays_inside_the_arm_that_evaluates_it() {
    let body = "forall { let a: i32 = @; let b: i32 = @; let c: i32 = @; \
                assert((a == 0 || b == 0 && c == 0) == true); }";
    let outer = || lvar(0);
    let inner = || lvar(1);
    let inner_def = || and_witness(inner(), eqs(local(1), i32c(0)), eqs(local(2), i32c(0)));
    let guards = || and(guard(0), and(guard(1), guard(2)));
    let claim = || nz(eqs(outer(), i32c(1)));

    assert_eq!(
        obligation_of("", body),
        imp(
            guards(),
            ex(ex(and(
                or_witness_with(outer(), eqs(local(0), i32c(0)), inner_def(), inner()),
                claim()
            )))
        )
    );

    // Spelled out because it is the shape a hoist produces and the reason the
    // capture exists: the same tree with the inner constraint lifted above the
    // outer disjunction, where `c` is demanded even when `a` already decided the
    // result. Everything else about the two trees is identical.
    let hoisted = imp(
        guards(),
        ex(ex(and(
            inner_def(),
            and(
                or_witness(outer(), eqs(local(0), i32c(0)), inner()),
                claim(),
            ),
        ))),
    );
    assert_ne!(obligation_of("", body), hoisted);
}

/// A *left* operand is evaluated unconditionally, so its constraint keeps the
/// unconditional placement every other operand position gets — at its own
/// binder, not inside an arm. Left-associative chains (`a || b || c`) are all
/// left operands, so none of them takes the conditional treatment.
#[test]
fn a_left_operands_constraint_is_unconditional_at_its_own_binder() {
    let body = "forall { let a: i32 = @; let b: i32 = @; let c: i32 = @; \
                assert(((a == 0 || b == 0) || c == 0) == true); }";
    // The left `||`'s witness binds outermost: index 0 under its own binder,
    // index 1 once the outer operator's binder is entered.
    let left_at_1 = || lvar(0);
    let left_at_2 = || lvar(1);
    let outer = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(
                or_witness(left_at_1(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                ex(and(
                    or_witness(outer(), left_at_2(), eqs(local(2), i32c(0))),
                    nz(eqs(outer(), i32c(1)))
                ))
            ))
        )
    );
}

/// Two independent witnesses in one `assert`. Levels are absolute while the
/// emitted `T_lvar`s are de Bruijn indices, so an off-by-one in the final
/// level-to-index pass shows here as the first witness escaping its binder: it
/// is read at index 1 from inside the second binder and at index 0 outside it.
#[test]
fn two_witnesses_in_one_assert_index_correctly() {
    let body = "forall { let a: i32 = @; let b: i32 = @; let c: i32 = @; let d: i32 = @; \
                assert((a == 0 || b == 0) == (c == 0 || d == 0)); }";
    let first_at_1 = || lvar(0);
    let first_at_2 = || lvar(1);
    let second = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), and(guard(2), guard(3)))),
            ex(and(
                or_witness(first_at_1(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                ex(and(
                    or_witness(second(), eqs(local(2), i32c(0)), eqs(local(3), i32c(0))),
                    nz(eqs(first_at_2(), second()))
                ))
            ))
        )
    );
}

/// Assertion position already splits `&&`/`||` into `HA_and`/`Hor`, and the same
/// placement rule applies to what the split's right side brings with it: a
/// witness constraint from the right operand rides into that operand's own arm.
/// The binder itself still hoists to the statement's atom, so on the arm the
/// source skips it is bound but unconstrained — which is sound, because nothing
/// there reads it.
#[test]
fn an_assertion_position_operator_carries_its_right_constraint_into_its_own_arm() {
    let v = || lvar(0);
    let def = || or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0)));
    let claim = || nz(eqs(v(), i32c(1)));
    let guards = || and(guard(0), guard(1));
    let left = || nz(gts(local(0), i32c(0)));

    let body = "forall { let a: i32 = @; let b: i32 = @; \
                assert(a > 0 && (a == 0 || b == 0) == true); }";
    assert_eq!(
        obligation_of("", body),
        imp(guards(), ex(and(left(), and(def(), claim()))))
    );

    let body = "forall { let a: i32 = @; let b: i32 = @; \
                assert(a > 0 || (a == 0 || b == 0) == true); }";
    assert_eq!(
        obligation_of("", body),
        imp(guards(), ex(or(left(), and(def(), claim()))))
    );
}

/// `!` over a term-position short-circuit takes the falsiness of the *witness*,
/// leaving the constraint untouched — the operator's own encoding does not
/// change with the polarity it is read in.
#[test]
fn negating_a_term_position_short_circuit_negates_only_the_witness() {
    let v = || lvar(0);
    let guards = || and(guard(0), guard(1));
    let operands = || (eqs(local(0), i32c(0)), eqs(local(1), i32c(0)));

    let body = "forall { let a: i32 = @; let b: i32 = @; assert(!((a == 0 || b == 0) == true)); }";
    let (l, r) = operands();
    assert_eq!(
        obligation_of("", body),
        imp(
            guards(),
            ex(and(or_witness(v(), l, r), eqz(eqs(v(), i32c(1)))))
        )
    );

    let body = "forall { let a: i32 = @; let b: i32 = @; assert(!((a == 0 && b == 0) == true)); }";
    let (l, r) = operands();
    assert_eq!(
        obligation_of("", body),
        imp(
            guards(),
            ex(and(and_witness(v(), l, r), eqz(eqs(v(), i32c(1)))))
        )
    );
}

/// The falsiness dual moves a right operand's constraint exactly as the positive
/// translation does. De Morgan swaps which connective the arm sits under, so a
/// capture implemented on one side only would leak the constraint out of its arm
/// as soon as the assertion appeared under a `!`.
#[test]
fn the_falsiness_dual_moves_a_right_constraint_too() {
    let v = || lvar(0);
    let def = || or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0)));
    let claim = || eqz(eqs(v(), i32c(1)));
    let guards = || and(guard(0), guard(1));
    let left = || eqz(gts(local(0), i32c(0)));

    // ¬(p ∧ q) becomes ¬p ∨ (C_q ∧ ¬q).
    let body = "forall { let a: i32 = @; let b: i32 = @; \
                assert(!(a > 0 && (a == 0 || b == 0) == true)); }";
    assert_eq!(
        obligation_of("", body),
        imp(guards(), ex(or(left(), and(def(), claim()))))
    );

    // ¬(p ∨ q) becomes ¬p ∧ (C_q ∧ ¬q).
    let body = "forall { let a: i32 = @; let b: i32 = @; \
                assert(!(a > 0 || (a == 0 || b == 0) == true)); }";
    assert_eq!(
        obligation_of("", body),
        imp(guards(), ex(and(left(), and(def(), claim()))))
    );
}

/// A pure `let` is where the inlined term is *read*, not where it is claimed, so
/// its witness binder scopes over the rest of the block. The pending slot guards
/// drain ahead of the binder rather than inside it: the constraint reads the very
/// slots they type, so `HA_ex (guard → …)` would pin a value at slots nothing has
/// typed yet — the escape the guards exist to close. Chained bindings nest in
/// source order.
#[test]
fn a_witness_bound_by_a_pure_let_scopes_over_the_rest_under_its_guards() {
    let body = "forall { let a: i32 = @; let b: i32 = @; \
                let ok: bool = a == 0 || b == 0; assert(ok); }";
    let v = || lvar(0);
    let obligation = obligation_of("", body);
    assert_eq!(
        obligation,
        imp(
            and(guard(0), guard(1)),
            ex(and(
                or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                nz(v())
            ))
        )
    );
    // Stated on its own so the nesting order cannot be lost in a future
    // regeneration of the tree above: guard outside, binder inside.
    assert!(
        matches!(&obligation, HAssert::Imp(_, consequent) if matches!(**consequent, HAssert::Ex(_))),
        "the slot guards must dominate the binder, not sit inside it: {obligation:?}"
    );

    // Two bindings: the second binder nests inside the first, and the first is
    // still read at the deeper level.
    let body = "forall { let a: i32 = @; let b: i32 = @; let p: bool = a == 0 || b == 0; \
                let q: bool = a > 0 && b > 0; assert(p); assert(q); }";
    let p_at_1 = || lvar(0);
    let p_at_2 = || lvar(1);
    let q = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), guard(1)),
            ex(and(
                or_witness(p_at_1(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                ex(and(
                    and_witness(q(), gts(local(0), i32c(0)), gts(local(1), i32c(0))),
                    and(nz(p_at_2()), nz(q()))
                ))
            ))
        )
    );
}

/// A block-local `const` binds a witness exactly like a pure `let` does — same
/// scoping over the rest of the block, same guard drain ahead of the binder.
#[test]
fn a_witness_bound_by_a_const_scopes_over_the_rest_like_a_pure_let() {
    let body = "forall { let a: i32 = @; const k: bool = 1 == 0 || 2 == 0; \
                assert(k); assert(a > 0); }";
    let v = || lvar(0);
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            ex(and(
                or_witness(v(), eqs(i32c(1), i32c(0)), eqs(i32c(2), i32c(0))),
                and(nz(v()), nz(gts(local(0), i32c(0))))
            ))
        )
    );
}

/// An `if` condition is translated once and read on both arms, so one binder
/// wraps the whole contribution and the constraint appears once. An encoding
/// that rebuilt the condition per arm would duplicate the whole two-armed
/// constraint and, with it, every trap-guarding operand inside it.
#[test]
fn a_witness_in_an_if_condition_is_bound_once_over_both_arms() {
    let v = || lvar(0);
    let def = || or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0)));
    let guards = || and(guard(0), guard(1));

    let body = "forall { let a: i32 = @; let b: i32 = @; \
                if a == 0 || b == 0 { assert(a > 0); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guards(),
            ex(and(def(), imp(nz(v()), nz(gts(local(0), i32c(0))))))
        )
    );

    let body = "forall { let a: i32 = @; let b: i32 = @; \
                if a == 0 || b == 0 { assert(a > 0); } else { assert(b > 0); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guards(),
            ex(and(
                def(),
                and(
                    imp(nz(v()), nz(gts(local(0), i32c(0)))),
                    imp(eqz(v()), nz(gts(local(1), i32c(0))))
                )
            ))
        )
    );
}

/// A pinned witness and a prover-chosen `@` are both `HA_ex` binders and share
/// one allocation order, so an existential body that introduces both must
/// interleave their levels rather than keep two counters. The `@` binder is
/// emitted without a definition — pinning it would be the opposite of what `@`
/// means — while the witness keeps its own.
#[test]
fn an_existential_witness_and_a_call_argument_uzumaki_interleave_by_level() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    // Three binders, outermost first: `m`, the anonymous call-argument `@`, and
    // the witness. Read from the innermost point they are indices 2, 1 and 0.
    let m = || lvar(2);
    let anon = || lvar(1);
    let v = || lvar(0);

    // Term position: the constraint stays at the witness's own binder.
    let body = "forall { let n: i32 = @; exists { let m: i32 = @; \
                assert((g(@) > 0 || m == 0) == true); } }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            exd(
                "i32",
                exd(
                    "i32",
                    ex(and(
                        or_witness(v(), gts(app("g", vec![anon()]), i32c(0)), eqs(m(), i32c(0))),
                        teq(v(), i32c(1))
                    ))
                )
            )
        )
    );

    // Assertion position: the witness's constraint moves into the `HA_and`'s
    // right arm, leaving its binder bare; the two draws keep their typing.
    let body = "forall { let n: i32 = @; exists { let m: i32 = @; \
                assert(g(@) > 0 && (m == 0 || n == 0) == true); } }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            exd(
                "i32",
                exd(
                    "i32",
                    ex(and(
                        nz(gts(app("g", vec![anon()]), i32c(0))),
                        and(
                            or_witness(v(), eqs(m(), i32c(0)), eqs(local(0), i32c(0))),
                            teq(v(), i32c(1))
                        )
                    ))
                )
            )
        )
    );
}

/// A definition pins a value, so keeping one for a variable the payload never
/// reads would turn a specification that claims nothing into a refutable claim.
/// The binder still survives — dropping it would shift the level of every binder
/// allocated inside it — but its definition does not.
#[test]
fn a_witness_nothing_reads_is_emitted_without_its_constraint() {
    // Nothing follows the binding, so the whole body claims nothing: the
    // `∃x. ⊤` the wrap leaves behind collapses, and a specification function
    // that collapses to `⊤` is rejected instead of emitted.
    let source = "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; \
                  let unused: bool = a == 0 || b == 0; } }";
    let dropped = err(source);
    assert!(dropped.contains("error[P010]"), "{dropped}");

    // An unrelated later claim keeps the binder but not the definition, so the
    // divide the source guards against is never demanded.
    let body = "forall { let a: i32 = @; let b: i32 = @; \
                let unused: bool = a == 0 || b == 0; assert(a > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(and(guard(0), guard(1)), ex(nz(gts(local(0), i32c(0)))))
    );
}

/// A witness in call-argument position is the `T_app`'s argument, so the applied
/// term names the binder rather than restating the operator.
#[test]
fn a_witness_passed_as_a_call_argument_is_the_t_app_argument() {
    let prelude = "fn h(x: bool) -> i32 { return 1; }";
    let body = "forall { let a: i32 = @; let b: i32 = @; assert(h(a == 0 || b == 0) == 1); }";
    let v = || lvar(0);
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            and(guard(0), guard(1)),
            ex(and(
                or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                nz(eqs(app("h", vec![v()]), i32c(1)))
            ))
        )
    );
}

/// A bare call statement claims `HA_app_ok`, and a witness in its arguments
/// wraps that atom alone: the binder is committed and discharged inside the
/// statement that allocated it, never handed to the next one.
#[test]
fn a_call_statements_witness_wraps_its_own_app_ok_atom() {
    let prelude = "fn h(x: bool) -> i32 { return 1; }";
    let body = "forall { let a: i32 = @; let b: i32 = @; \
                h(a == 0 || b == 0); assert(a > 0); }";
    let v = || lvar(0);
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            and(guard(0), guard(1)),
            and(
                ex(and(
                    or_witness(v(), eqs(local(0), i32c(0)), eqs(local(1), i32c(0))),
                    HAssert::AppOk(HFnRef("h".to_string()), vec![v()])
                )),
                nz(gts(local(0), i32c(0)))
            )
        )
    );
}

/// An expression translated only for its diagnostics contributes no claim, so
/// nothing wraps the binders it introduced and they are dropped with the term.
/// Left pending they would be wrapped around a *later* statement's atom, at a
/// depth where their levels name something else — which is why the assertion
/// here is on the following statement's obligation.
#[test]
fn a_discarded_expression_leaks_no_binder_into_the_next_statement() {
    let body = "forall { let a: i32 = @; let b: i32 = @; a == 0 || b == 0; assert(a > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(and(guard(0), guard(1)), nz(gts(local(0), i32c(0))))
    );

    // The same for a returned expression. `return` is reachable only in a plain
    // (`Regular`) body, where analysis permits a statement after it.
    let source = "spec S { fn f(p: i32) -> bool { return p == 0 || p == 1; assert(p > 0); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(guard(0), nz(gts(local(0), i32c(0))))
    );
}

// ----- 5. bindings, slots, scoping --------------------------------------

#[test]
fn pure_let_is_inlined_as_a_term() {
    let body = "forall { let a: i32 = @; let s: i32 = a + 1; assert(s > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            nz(gts(
                bin(HNumType::I32, HBinop::Add, local(0), i32c(1)),
                i32c(0)
            ))
        )
    );
}

#[test]
fn let_of_call_inlines_the_application() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { let a: i32 = @; let c: i32 = g(a); assert(c > 0); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(guard(0), nz(gts(app("g", vec![local(0)]), i32c(0))))
    );
}

#[test]
fn params_take_slots_and_interleaved_pure_lets_do_not() {
    let source = "\
spec S {
  fn f(p: i32) forall {
    let a: i32 = @;
    let t: i32 = p + a;
    let b: i32 = @;
    assert(b > t);
  }
}
";
    // p = slot 0, a = slot 1, t = inlined term, b = slot 2. All three guards are
    // still pending at the assert, and drain there in introduction order.
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(
                local(2),
                bin(HNumType::I32, HBinop::Add, local(0), local(1))
            ))
        )
    );
}

#[test]
fn branch_local_binding_does_not_leak_to_the_enclosing_block() {
    let source = "\
spec S {
  fn f() forall {
    let a: i32 = @;
    if a > 0 {
      let b: i32 = @;
      assert(b > 5);
    }
    assert(a > 3);
  }
}
";
    // `b` is a branch-local slot 1; the outer `a` (slot 0) is still bound for the
    // trailing assert after the branch scope is restored. `b`'s guard is scoped
    // to the consequent it was introduced in, while `a`'s spans the whole `if`.
    let expected = imp(
        guard(0),
        and(
            imp(
                nz(gts(local(0), i32c(0))),
                imp(guard(1), nz(gts(local(1), i32c(5)))),
            ),
            nz(gts(local(0), i32c(3))),
        ),
    );
    assert_eq!(sole_obligation(&ok(source), "S"), expected);
}

#[test]
fn block_local_const_is_inlined() {
    let body = "forall { let a: i32 = @; const k: i32 = 3; assert(a > k); }";
    assert_eq!(
        obligation_of("", body),
        imp(guard(0), nz(gts(local(0), i32c(3))))
    );
}

// ----- 6. existentials / de Bruijn --------------------------------------

#[test]
fn single_existential_binds_lvar_zero() {
    let body = "forall { let n: i32 = @; exists { let m: i32 = @; assert(m > n); } }";
    assert_eq!(
        obligation_of("", body),
        imp(guard(0), exd("i32", nz(gts(lvar(0), local(0)))))
    );
}

#[test]
fn two_existentials_with_an_assert_between_index_correctly() {
    let body =
        "forall { exists { let a: i32 = @; assert(a > 0); let b: i32 = @; assert(b > a); } }";
    // Outer binder = a (index 1 at the inner use), inner = b (index 0).
    let expected = exd(
        "i32",
        and(
            nz(gts(lvar(0), i32c(0))),
            exd("i32", nz(gts(lvar(0), lvar(1)))),
        ),
    );
    assert_eq!(obligation_of("", body), expected);
}

#[test]
fn pure_let_capturing_an_existential_reindexes_at_a_deeper_use() {
    let body =
        "forall { exists { let a: i32 = @; let t: i32 = a + 1; let b: i32 = @; assert(b > t); } }";
    // b is the inner binder (index 0); a, captured by `t`, is index 1 at the
    // deeper use — the level-based reindex the finalize pass performs.
    let expected = exd(
        "i32",
        exd(
            "i32",
            nz(gts(
                lvar(0),
                bin(HNumType::I32, HBinop::Add, lvar(1), i32c(1)),
            )),
        ),
    );
    assert_eq!(obligation_of("", body), expected);
}

#[test]
fn uzumaki_as_a_call_argument_in_exists_binds_a_fresh_lvar() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { exists { assert(g(@) > 0); } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd("i32", nz(gts(app("g", vec![lvar(0)]), i32c(0))))
    );
}

#[test]
fn assume_inside_exists_is_a_conjunct() {
    let body = "forall { exists { let m: i32 = @; assume { assert(m > 0); } assert(m < 10); } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            and(nz(gts(lvar(0), i32c(0))), nz(lts(lvar(0), i32c(10))))
        )
    );
}

// ----- 7. if forms -------------------------------------------------------

#[test]
fn universal_if_without_else_is_a_single_guarded_implication() {
    let body = "forall { let n: i32 = @; if n > 0 { assert(n > 1); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            imp(nz(gts(local(0), i32c(0))), nz(gts(local(0), i32c(1))))
        )
    );
}

#[test]
fn universal_if_else_is_a_guard_pair() {
    let body = "forall { let n: i32 = @; if n > 0 { assert(n > 1); } else { assert(n < 0); } }";
    let cond = || gts(local(0), i32c(0));
    let expected = imp(
        guard(0),
        and(
            imp(nz(cond()), nz(gts(local(0), i32c(1)))),
            imp(eqz(cond()), nz(lts(local(0), i32c(0)))),
        ),
    );
    assert_eq!(obligation_of("", body), expected);
}

#[test]
fn existential_if_is_a_strict_disjunction() {
    let body = "forall { exists { let n: i32 = @; if n > 0 { assert(n > 1); } } }";
    let cond = || gts(lvar(0), i32c(0));
    let expected = exd(
        "i32",
        or(and(nz(cond()), nz(gts(lvar(0), i32c(1)))), eqz(cond())),
    );
    assert_eq!(obligation_of("", body), expected);
}

#[test]
fn if_condition_may_be_a_call_result() {
    let prelude = "fn is_even(x: i32) -> bool { return x > 0; }";
    let body = "forall { let n: i32 = @; if is_even(n) { assert(n > 0); } }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            imp(
                nz(app("is_even", vec![local(0)])),
                nz(gts(local(0), i32c(0)))
            )
        )
    );
}

// ----- 8. calls ----------------------------------------------------------

/// Asserts that `diagnostics` is exactly the one `P005` refusing an application
/// of `name`, declared inside spec `spec`, and returns it.
fn sole_spec_local_refusal(diagnostics: &[String], name: &str, spec: &str) -> String {
    assert_eq!(
        diagnostics.len(),
        1,
        "expected exactly the spec-local refusal, got: {diagnostics:?}"
    );
    let diagnostic = diagnostics[0].clone();
    assert!(diagnostic.contains("error[P005]"), "{diagnostic}");
    assert!(
        diagnostic.contains(&format!("call to `{name}` cannot be used in a specification term")),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains(&format!("inside spec `{spec}`")),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("out of the `spec` block"),
        "the refusal must name the remedy: {diagnostic}"
    );
    diagnostic
}

/// A specification sibling is not a callee an obligation can apply. Both
/// functions state a property of their own — a sibling that only computes is
/// `P010` before it could be a callee — so the helper is a legitimate
/// specification; what is refused is applying it, because a function declared in
/// a `spec` block is not part of the module the obligations are about.
///
/// The refusal used to be a `T_app` by the sibling's folded key (`S.helper`),
/// which no function in the emitted module carries: code generation reported
/// success and the proof translation then failed.
#[test]
fn a_spec_sibling_cannot_be_applied_by_an_obligation() {
    let source = "\
spec S {
  fn helper(n: i32) -> i32 {
    assert(n > 0);
    return n;
  }
  fn prop() forall {
    let a: i32 = @;
    assert(helper(a) == a);
  }
}
";
    let ctx = type_check(source);
    let (map, diagnostics) = translate(&ctx);
    let refusal = sole_spec_local_refusal(&diagnostics, "helper", "S");
    assert!(
        refusal.contains("move `helper` out of the `spec` block"),
        "{refusal}"
    );
    // The helper's own obligation is unaffected; only the application is refused.
    assert_eq!(
        obligation_named(&map, "S", "S.helper"),
        imp(guard(0), nz(gts(local(0), i32c(0))))
    );
    let applied: Vec<String> = map
        .values()
        .flatten()
        .flat_map(|entry| applied_symbols(&entry.hassert))
        .collect();
    assert!(
        applied.is_empty(),
        "no obligation may apply a spec sibling: {applied:?}"
    );
}

/// The refusal holds wherever the sibling is applied from: every position that
/// translates a call into a term or an `HA_app_ok`, under every quantifier that
/// produces an obligation. Each source raises the one `P005` and nothing else.
///
/// The arithmetic `exists` row is the one that could double up: a reachability
/// body's calls are also checked for what they reach (`P018`), and the helper's
/// `n + 1` traps on overflow. That finding is suppressed for a call that has to
/// go regardless, since both of its remedies dead-end on this callee.
#[test]
fn a_spec_sibling_is_refused_from_every_application_position() {
    const VALUE: &str = "fn h(n: i32) -> i32 { assert(n == n); return n; }";
    const VOID: &str = "fn v(n: i32) { assert(n == n); }";
    const WRAPPING: &str = "fn h(n: i32) -> i32 { assert(n == n); return n + 1; }";
    let rows: [(&str, &str, &str, &str); 13] = [
        ("forall term", VALUE, "fn p() forall { let a: i32 = @; assert(h(a) == a); }", "h"),
        ("let binding", VALUE, "fn p() forall { let y: i32 = h(3); assert(y == 3); }", "h"),
        ("statement call", VOID, "fn p() forall { let a: i32 = @; v(a); assert(a == a); }", "v"),
        ("plain caller", VALUE, "fn p() { assert(h(3) == 3); }", "h"),
        ("return only", VALUE, "fn p() -> i32 { return h(3); }", "h"),
        ("if branch", VALUE, "fn p() forall { let a: i32 = @; if a > 0 { assert(h(a) == a); } }", "h"),
        (
            "short-circuit operand",
            VALUE,
            "fn p() forall { let a: i32 = @; assert(a > 0 && h(a) == a); }",
            "h",
        ),
        ("call argument", VALUE, "fn p() forall { assert(top(h(1)) == 1); }", "h"),
        ("exists term", VALUE, "fn p() exists { let a: i32 = @; assert(h(a) == 3); }", "h"),
        ("exists statement", VOID, "fn p() exists { let a: i32 = @; v(a); assert(a == 3); }", "v"),
        ("unique term", VALUE, "fn p() unique { let a: i32 = @; assert(h(a) == 3); }", "h"),
        ("exists if branch", VALUE, "fn p() exists { let a: i32 = @; if a > 0 { assert(h(a) == 3); } }", "h"),
        (
            "exists arithmetic helper",
            WRAPPING,
            "fn p() exists { let a: i32 = @; assert(h(a) == 3); }",
            "h",
        ),
    ];
    for (row, sibling, caller, name) in rows {
        let source =
            format!("fn top(n: i32) -> i32 {{ return n; }}\nspec S {{\n  {sibling}\n  {caller}\n}}\n");
        let ctx = type_check(&source);
        let (_, diagnostics) = translate(&ctx);
        assert_eq!(
            diagnostics.len(),
            1,
            "{row}: expected exactly the spec-local refusal, got: {diagnostics:?}"
        );
        sole_spec_local_refusal(&diagnostics, name, "S");
    }
}

/// A spec in a sub-file is refused the same way, naming the spec as its author
/// wrote it rather than by its file-folded key.
#[test]
fn a_sub_file_spec_sibling_is_refused_by_its_bare_spec_name() {
    let ctx = type_check_multi(&[
        (vec![], "use lib::{add};\npub fn main() -> i32 { return add(1, 2); }\n"),
        (
            vec!["lib"],
            "pub fn add(x: i32, y: i32) -> i32 { return x + y; }\nspec Checks {\n  fn seven() \
             -> i32 { let x: i32 = 7; assert(x == 7); return x; }\n  fn prop() forall { \
             assert(seven() == 7); }\n}\n",
        ),
    ]);
    let (_, diagnostics) = translate(&ctx);
    let refusal = sole_spec_local_refusal(&diagnostics, "seven", "Checks");
    assert!(!refusal.contains("lib_Checks"), "{refusal}");
}

/// An associated function of a struct declared inside the spec is refused for
/// the same reason, and the remedy names the struct, which is what has to move.
/// It used to read "does not resolve to a function this module defines", which
/// sent its author looking for a typo.
#[test]
fn a_spec_inner_associated_function_is_refused_naming_its_struct() {
    let source = "\
spec S {
  struct Box {
    v: i32;
    fn twice(v: i32) -> i32 { return v + v; }
  }
  fn prop() forall {
    let a: i32 = @;
    assert(Box::twice(a) == a + a);
  }
}
";
    let ctx = type_check(source);
    let (_, diagnostics) = translate(&ctx);
    let refusal = sole_spec_local_refusal(&diagnostics, "twice", "S");
    assert!(refusal.contains("struct `Box`"), "{refusal}");
    assert!(!refusal.contains("does not resolve"), "{refusal}");
}

/// The soundness half of the refusal. A spec-local function's `name`-section
/// symbol is its bare name, and an unrelated program function may carry the same
/// one: here the entry file's own `compute`. Had the sibling been applied by that
/// bare symbol, the proof translation — which drops specification functions from
/// an applied symbol's candidates — would have resolved it to the entry file's
/// `compute` and proved a claim about the wrong function. The call is refused
/// instead, so no obligation names `compute` at all.
#[test]
fn a_spec_sibling_is_refused_even_where_its_bare_name_is_carried() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib::checks;\npub fn compute(n: i32) -> i32 { return n + n; }\npub fn main() -> \
             i32 { return compute(1); }\n",
        ),
        (
            vec!["lib", "checks"],
            "spec Checks {\n  fn compute(n: i32) -> i32 { assert(n == n); return n; }\n  fn prop() \
             forall { let a: i32 = @; assert(compute(a) == a); }\n}\n",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    sole_spec_local_refusal(&diagnostics, "compute", "Checks");
    let applied: Vec<String> = map
        .values()
        .flatten()
        .flat_map(|entry| applied_symbols(&entry.hassert))
        .collect();
    assert!(applied.is_empty(), "{applied:?}");
}

/// A spec sibling wins over a same-named item import, exactly as code generation
/// resolves the call — so the call is refused as spec-local rather than applied
/// as the imported function it does not lower to.
#[test]
fn a_spec_sibling_shadowing_an_import_is_refused_not_applied_as_the_import() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib::{add};\npub fn main() -> i32 { return add(1, 2); }\nspec S {\n  fn add(a: i32, \
             b: i32) -> i32 { assert(a == a); return a + b; }\n  fn prop() forall { let a: i32 = \
             @; assert(add(a, 0) == a); }\n}\n",
        ),
        (
            vec!["lib"],
            "pub fn add(x: i32, y: i32) -> i32 { return x + y; }\n",
        ),
    ]);
    let (_, diagnostics) = translate(&ctx);
    sole_spec_local_refusal(&diagnostics, "add", "S");
}

/// What the refusal leaves alone: a file-scope function is still applied, from a
/// universal body and from a reachability body alike — the latter's body is the
/// one the judgment reduces, and the callee it reaches is in the module.
#[test]
fn a_file_scope_function_is_still_applied_from_every_quantifier() {
    for body in [
        "forall { let a: i32 = @; assert(top(a) == a); }",
        "exists { let a: i32 = @; assert(top(a) == 3); }",
    ] {
        let source =
            format!("fn top(n: i32) -> i32 {{ return n; }}\nspec S {{\n  fn p() {body}\n}}\n");
        let map = ok(&source);
        assert_eq!(
            applied_symbols(&sole_obligation(&map, "S")),
            vec!["top".to_string()],
            "{body}"
        );
    }
}

#[test]
fn cross_file_qualified_callee_carries_its_defining_path() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib::{add};\nspec S {\n  fn f() forall {\n    let a: i32 = @;\n    assert(add(a, a) == a);\n  }\n}\n",
        ),
        (
            vec!["lib"],
            "pub fn add(x: i32, y: i32) -> i32 {\n  return x + y;\n}\n",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(
        sole_obligation(&map, "S"),
        imp(
            guard(0),
            nz(rel(
                HNumType::I32,
                HRelop::Eq,
                app("lib.add", vec![local(0), local(0)]),
                local(0),
            ))
        )
    );
}

// ----- 9. simplification -------------------------------------------------

/// The ⊤-absorbing fold is what makes "empty", "binds but never claims" and
/// "only computes" one family rather than three shapes to enumerate: each folds
/// to exactly `HA_true`. That collapse is no longer observable as an emitted
/// obligation, so it is observed through the rejection it now produces.
#[test]
fn assert_free_and_empty_bodies_fold_to_the_rejected_vacuous_obligation() {
    let empty = err("spec S { fn f() forall { } }");
    assert!(empty.contains("error[P010]"), "{empty}");
    // A slot with nothing left to read it guards nothing: the pending guard is
    // dropped rather than left dangling over a `⊤` claim.
    let unread = err("spec S { fn f() forall { let a: i32 = @; } }");
    assert!(unread.contains("error[P010]"), "{unread}");
    // A plain (Regular) spec free function folds to `⊤` the same way.
    let computed = err("spec S { fn f() -> i32 { return 0; } }");
    assert!(computed.contains("error[P010]"), "{computed}");
}

#[test]
fn assume_then_assert_has_no_trailing_conjunction_with_true() {
    let body = "forall { let n: i32 = @; assume { assert(n > 0); } assert(n > 1); }";
    // The slot's guard fuses into the `assume` antecedent; the fold leaves no
    // `∧ ⊤` behind it.
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), nz(gts(local(0), i32c(0)))),
            nz(gts(local(0), i32c(1)))
        )
    );
}

// ----- 10. universal-slot typing guards ----------------------------------

/// Both a named and an ignored parameter take a guarded slot. A guard on a slot
/// no payload reads is inert, and emitting one uniformly keeps slot numbering
/// out of a use analysis.
#[test]
fn parameter_slots_are_guarded_whether_named_or_ignored() {
    let source = "spec S { fn f(p: i32, _: i32) forall { assert(p > 0); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(and(guard(0), guard(1)), nz(gts(local(0), i32c(0))))
    );
}

/// A parameter's guard fuses into the antecedent a following `assume` builds,
/// exactly as a `let`-introduced slot's does.
#[test]
fn parameter_guard_fuses_with_a_following_assume() {
    let source = "spec S { fn f(p: i32) forall { assume { assert(p > 0); } assert(p > 1); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), nz(gts(local(0), i32c(0)))),
            nz(gts(local(0), i32c(1)))
        )
    );
}

/// Several slots pending at one `assume` fuse in introduction order, the guards
/// first and the source filter innermost.
#[test]
fn several_slot_guards_fuse_with_one_assume() {
    let body =
        "forall { let a: i32 = @; let b: i32 = @; assume { assert(a > b); } assert(a > 0); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), nz(gts(local(0), local(1))))),
            nz(gts(local(0), i32c(0)))
        )
    );
}

/// An anonymous slot taken by a `@` in call-argument position is guarded like a
/// named one, and joins the drain of the statement that introduced it.
#[test]
fn uzumaki_in_call_argument_position_takes_a_guarded_slot() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { assert(g(@) > 0); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(guard(0), nz(gts(app("g", vec![local(0)]), i32c(0))))
    );
    // An anonymous slot has no declared type, so the width comes from the type
    // recorded for the argument — a 64-bit parameter position guards at i64.
    let prelude = "fn h(x: i64) -> i64 { return x; }";
    let body = "forall { assert(h(@) > 0); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            hastype(local(0), HNumType::I64),
            nz(rel(
                HNumType::I64,
                HRelop::GtS,
                app("h", vec![local(0)]),
                i64c(0)
            ))
        )
    );
}

/// A `@` inside a *pure* `let`'s right-hand side takes its slot there, but the
/// guard waits for the next structural statement, so it scopes over the uses of
/// the inlined term rather than over the `let` alone.
#[test]
fn uzumaki_inside_a_pure_let_drains_at_the_next_statement() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { let t: i32 = g(@); assert(t > 0); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(guard(0), nz(gts(app("g", vec![local(0)]), i32c(0))))
    );
}

/// One guard covers every later reader of its slot, not merely the next
/// statement: the drain runs before the rest of the block is translated, so a
/// deeper structural statement cannot capture the guard into a narrower scope.
#[test]
fn one_guard_dominates_every_later_assert() {
    let body = "forall { let a: i32 = @; assert(a > 0); assert(a < 10); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            and(nz(gts(local(0), i32c(0))), nz(lts(local(0), i32c(10))))
        )
    );
}

/// A bare nested block is a structural statement like any other: the guards
/// pending at it drain over both the block's own contribution and the rest of
/// the enclosing body, so a slot introduced before the block dominates a reader
/// inside it *and* a later sibling. The nested block never captures the guard
/// into its own narrower scope.
#[test]
fn a_bare_nested_block_drains_pending_guards() {
    let body = "forall { let a: i32 = @; { assert(a > 0); } assert(a < 10); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            and(nz(gts(local(0), i32c(0))), nz(lts(local(0), i32c(10))))
        )
    );
}

/// A bare call statement contributes an `HA_app_ok` obligation, and it is
/// structural, so the slots it passes are typed by the guards it drains before
/// the call is claimed to be defined.
#[test]
fn a_bare_call_statement_is_a_guarded_app_ok() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let body = "forall { let a: i32 = @; g(a); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            HAssert::AppOk(HFnRef("g".to_string()), vec![local(0)])
        )
    );
}

/// The declared type fixes both halves of a slot's hypothesis. The width: only
/// `i64`/`u64` guard at 64 bits, while bool, enums, and every sub-word integer
/// ride i32. And the value domain: every type but the four full widths admits
/// fewer values than its class holds, and says so.
#[test]
fn slot_guards_state_the_declared_width_and_domain() {
    for decl_ty in ["bool", "i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"] {
        let body = format!("forall {{ let x: {decl_ty} = @; assert(x == x); }}");
        let obligation = obligation_of("", &body);
        let HAssert::Imp(antecedent, _) = obligation else {
            panic!("expected a guarded implication for `{decl_ty}`, got {obligation:?}");
        };
        assert_eq!(
            *antecedent,
            guard_of(decl_ty, 0),
            "the hypothesis a `{decl_ty}` slot carries"
        );
    }
    // An enum slot is its i32 tag, below the variant count.
    let body = "forall { let c: Color = @; assert(c == Color::Red); }";
    assert_eq!(
        obligation_of("enum Color { Red, Green, Blue }", body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(3)))),
            nz(rel(HNumType::I32, HRelop::Eq, local(0), i32c(0)))
        )
    );
}

/// The shape a knowingly false specification emits. Downstream, wasm-verifier's
/// strictified `ValidSpec` rejects the unguarded form of this payload outright
/// and discharges the guarded one only against a real interpretation of `f`;
/// its `theories/examples/with_spec.v` carries the two as a negative/positive
/// pair.
#[test]
fn a_false_spec_emits_the_guarded_shape() {
    let prelude = "fn foo(x: i32) -> i32 { return x; }";
    let body = "forall { let x: i32 = @; assert(foo(x) == 42); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guard(0),
            nz(rel(
                HNumType::I32,
                HRelop::Eq,
                app("foo", vec![local(0)]),
                i32c(42)
            ))
        )
    );
}

/// Collects the slots an antecedent states a typing for, walking the `And` spine
/// the drain builds.
fn guarded_slots(antecedent: &HAssert, into: &mut Vec<u32>) {
    match antecedent {
        HAssert::HasType(HTerm::Local(slot), _) => into.push(*slot),
        HAssert::And(l, r) => {
            guarded_slots(l, into);
            guarded_slots(r, into);
        }
        _ => {}
    }
}

/// Records every universal slot `assertion` reads in positive position without a
/// dominating typing guard.
///
/// This is an over-approximation of the emitter's own discipline, not a semantic
/// check: an `Imp` contributes the `HasType` conjuncts of its antecedent to the
/// guarded set of its consequent and is not itself descended into, since an
/// antecedent is a hypothesis whose own reads are discharged by refuting it.
/// Every other connective passes the guarded set through unchanged.
fn unguarded_reads(assertion: &HAssert, guarded: &[u32], out: &mut Vec<u32>) {
    match assertion {
        // A constant reads nothing, and a typing or definedness atom states a
        // slot's premise rather than relying on one.
        HAssert::True | HAssert::False | HAssert::HasType(_, _) | HAssert::Defined(_) => {}
        HAssert::Not(inner) | HAssert::Ex(inner) | HAssert::All(inner) => {
            unguarded_reads(inner, guarded, out);
        }
        HAssert::And(l, r) | HAssert::Or(l, r) => {
            unguarded_reads(l, guarded, out);
            unguarded_reads(r, guarded, out);
        }
        HAssert::Imp(antecedent, consequent) => {
            let mut extended = guarded.to_vec();
            guarded_slots(antecedent, &mut extended);
            unguarded_reads(consequent, &extended, out);
        }
        HAssert::TermEq(a, b) => {
            unguarded_term_reads(a, guarded, out);
            unguarded_term_reads(b, guarded, out);
        }
        HAssert::AppOk(_, args) => {
            for arg in args {
                unguarded_term_reads(arg, guarded, out);
            }
        }
        HAssert::WideDef(def) => {
            for t in def.terms() {
                unguarded_term_reads(t, guarded, out);
            }
        }
        HAssert::WideDiv(form) => {
            for t in form.terms() {
                unguarded_term_reads(t, guarded, out);
            }
        }
    }
}

fn unguarded_term_reads(term: &HTerm, guarded: &[u32], out: &mut Vec<u32>) {
    match term {
        HTerm::Local(slot) if !guarded.contains(slot) => out.push(*slot),
        HTerm::Local(_) | HTerm::Const(_) | HTerm::LVar(_) => {}
        HTerm::App(_, args) => {
            for arg in args {
                unguarded_term_reads(arg, guarded, out);
            }
        }
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            unguarded_term_reads(l, guarded, out);
            unguarded_term_reads(r, guarded, out);
        }
        HTerm::Cvt(_, operand) => unguarded_term_reads(operand, guarded, out),
        HTerm::WideRel(_, a, b) => {
            for t in a.terms().chain(b.terms()) {
                unguarded_term_reads(t, guarded, out);
            }
        }
    }
}

/// Whatever a spec body's shape, no positive-position read of a universal slot
/// escapes its typing guard. The matrix crosses every way a slot is introduced
/// (parameter named and ignored, `let`, bare call argument, call argument inside
/// a pure `let`) with every place the drain can land (assert, chained asserts,
/// `assume`, `if`/`else`, a branch-local slot, an exists arm).
///
/// The short-circuit rows are the ones a witness can break. A witness constraint
/// reads the slots it compares, and it is planted at a binder rather than at a
/// statement's claim, so a drain that ran on the wrong side of the binder would
/// leave those reads under no guard at all. [`unguarded_reads`] walks `HA_ex`
/// transparently, so the binder is not itself a hiding place: an escaped read
/// inside one is reported like any other.
#[test]
fn every_universal_slot_read_is_dominated_by_its_guard() {
    let sources = [
        "spec S { fn f(p: i32, q: i32) forall { assert(p > q); } }",
        "spec S { fn f(p: i32, _: i32) forall { assert(p > 0); } }",
        "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; assert(a > b); } }",
        "spec S { fn f() forall { let a: i32 = @; assert(a > 0); assert(a < 10); } }",
        "spec S { fn f() forall { let a: i32 = @; assume { assert(a > 0); } assert(a > 1); } }",
        "spec S { fn f(p: i32) forall { let a: i32 = @; assume { assert(a > p); } assert(a > 0); } }",
        "spec S { fn f() forall { let a: i32 = @; if a > 0 { assert(a > 1); } else { assert(a < 0); } } }",
        "spec S { fn f() forall { let a: i32 = @; if a > 0 { let b: i32 = @; assert(b > a); } assert(a > 3); } }",
        "spec S { fn f() forall { let n: i32 = @; exists { let m: i32 = @; assert(m > n); } } }",
        "fn g(x: i32) -> i32 { return x; }\nspec S { fn f() forall { assert(g(@) > 0); } }",
        "fn g(x: i32) -> i32 { return x; }\nspec S { fn f() forall { let t: i32 = g(@); assert(t > 0); } }",
        "fn g(x: i32) -> i32 { return x; }\nspec S { fn f() forall { let a: i32 = @; assert(g(a) != a); } }",
        // A witness bound by a pure `let`, reading one slot and then two: a
        // pure `let` is not structural, so the guards it drains are drained
        // nowhere else.
        "spec S { fn f() forall { let a: i32 = @; let ok: bool = a == 0 || a > 5; assert(ok); } }",
        "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; let ok: bool = a > 0 || b > 0; assert(ok); } }",
        // A witness in a `const` initializer takes the same drain.
        "spec S { fn f() forall { let a: i32 = @; const k: bool = 1 == 0 || 2 == 0; assert(k); assert(a > 0); } }",
        // A witness in an `if` condition, where the binder wraps both arms.
        "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; if a == 0 || b == 0 { assert(a > 0); } else { assert(b > 0); } } }",
        // A witness inside a nested block, whose atom is wrapped one level in
        // while the guards drain at the enclosing statement.
        "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; { assert((a == 0 || b == 0) == true); } assert(a < 10); } }",
        // A witness in a branch body, reading a branch-local slot and an outer one.
        "spec S { fn f() forall { let a: i32 = @; if a > 0 { let b: i32 = @; assert((b == 0 || a == 0) == true); } assert(a < 10); } }",
        // A witness reading an anonymous call-argument slot alongside a named one.
        "fn g(x: i32) -> i32 { return x; }\nspec S { fn f() forall { let a: i32 = @; assert((g(@) == 0 || a == 0) == true); } }",
        // A witness whose guards were already drained by a preceding `assume`.
        "spec S { fn f(p: i32) forall { assume { assert(p > 0); } let ok: bool = p == 0 || p > 1; assert(ok); } }",
        // A witness inside an `assume` body, where the binder lands in the
        // antecedent the guards lead.
        "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; assume { assert((a == 0 || b == 0) == true); } assert(a > 0); } }",
    ];
    for source in sources {
        for entries in ok(source).values() {
            for entry in entries {
                let mut unguarded = Vec::new();
                unguarded_reads(&entry.hassert, &[], &mut unguarded);
                assert!(
                    unguarded.is_empty(),
                    "slots {unguarded:?} are read with no dominating guard in `{source}`; \
                     obligation: {:?}",
                    entry.hassert
                );
            }
        }
    }
}

/// The checker above must be able to fail, or the matrix proves nothing: the
/// pre-guard shape of a claim, and a guard over the wrong slot, are both caught.
#[test]
fn the_domination_checker_catches_an_unguarded_read() {
    let mut bare = Vec::new();
    unguarded_reads(&nz(gts(local(0), i32c(0))), &[], &mut bare);
    assert_eq!(bare, vec![0]);

    let mut mismatched = Vec::new();
    unguarded_reads(
        &imp(guard(1), nz(gts(local(0), i32c(0)))),
        &[],
        &mut mismatched,
    );
    assert_eq!(mismatched, vec![0]);
}

// ----- 11. diagnostics --------------------------------------------------

#[test]
fn p001_rejects_an_assume_bodied_spec_function() {
    let e = err("spec S { fn f() assume { let x: i32 = @; assert(x > 0); } } ");
    assert!(e.contains("error[P001]"), "{e}");
    assert!(
        e.contains("has an `assume` body") && e.contains("`assume` is not a quantifier"),
        "the message must explain why an assume body states no property: {e}"
    );
}

#[test]
fn p002_rejects_constructs_without_an_encoding() {
    let loop_src = "spec S { fn f() forall { let n: i32 = @; loop { assert(n > 0); } } }";
    assert!(err(loop_src).contains("error[P002]"));
    let break_src = "spec S { fn f() forall { let n: i32 = @; break; assert(n > 0); } }";
    assert!(err(break_src).contains("error[P002]"));
}

/// `loop` has its own message: the constructs sharing `error_no_encoding` have
/// no substitute to point at, while a loop's whole purpose — saying something
/// about every element — is exactly what quantifying says directly.
#[test]
fn p002_points_a_loop_at_the_quantifier_idiom() {
    let e = err("spec S { fn f() forall { let n: i32 = @; loop { assert(n > 0); } } }");
    assert!(
        e.contains(
            "`loop` has no encoding in the verification assertion language: a loop states a \
             property only through an invariant this translation cannot infer"
        ) && e.contains("constrain the index in an `assume` block"),
        "{e}"
    );
}

/// The shared `error_no_encoding` template still serves every other construct;
/// lifting `loop` out of it must not have reworded its neighbours.
#[test]
fn the_shared_no_encoding_template_is_unchanged() {
    let e = err("spec S { fn f() forall { let n: i32 = @; break; assert(n > 0); } }");
    assert!(
        e.contains(
            "`break` has no encoding in the verification assertion language; remove it \
             from the spec body or move the logic into an executable helper function"
        ),
        "{e}"
    );
}

#[test]
fn p003_rejects_reassignment() {
    let src = "spec S { fn f() forall { let a: i32 = @; let mut b: i32 = a; b = b + 1; assert(b > 0); } }";
    assert!(err(src).contains("error[P003]"));
}

/// The `P003` decision is permanent, so the message states a rule rather than a
/// gap: nothing in it should read as "not yet".
#[test]
fn p003_states_a_rule_rather_than_a_schedule() {
    let e = err(
        "spec S { fn f() forall { let a: i32 = @; let mut b: i32 = a; b = b + 1; assert(b > 0); } }",
    );
    assert!(
        e.contains(
            "reassignment has no place in a specification body: a specification names values, \
             not storage"
        ) && e.contains("bind a new `let` for the new value"),
        "{e}"
    );
    assert!(
        !e.contains("not supported") && !e.contains("not yet"),
        "a permanent rule must not be worded as a pending feature: {e}"
    );
}

/// A parameter of a supported aggregate shape now leaf-expands; what stays
/// `P004` is the out-of-surface shape — here an array of structs, the same
/// boundary A028 draws for the executable `@`.
#[test]
fn p004_rejects_an_out_of_surface_compound_parameter() {
    let src = "\
struct P { x: i32; }
spec S { fn f(ps: [P; 2]) forall { let n: i32 = @; assert(n > 0); } }
";
    let e = err(src);
    assert!(e.contains("error[P004]"), "{e}");
    assert!(
        e.contains(
            "type `[P; 2]` cannot appear in a specification term; a term is a bool, an \
             integer, or an enum value, and the only aggregates a specification names are \
             arrays of those at any rank and structs whose fields are those or one-dimensional \
             arrays of those"
        ),
        "P004 must name the whole representable surface, not the scalar part of it: {e}"
    );
}

/// The surface clause has to be exact about rank, because the two aggregate
/// kinds differ: an array of scalars nests to any depth, a struct field may be
/// a scalar or a one-dimensional array of scalars and no deeper. A struct with
/// a multidimensional array field is rejected, so the clause must not name that
/// field shape as legal.
#[test]
fn the_surface_clause_does_not_promise_a_multidimensional_struct_field() {
    let deep = err("\
struct Deep { grid: [[i32; 2]; 2]; tag: i32; }
spec S { fn f(d: Deep) forall { let n: i32 = @; assert(n > 0); } }
");
    assert!(deep.contains("error[P004]"), "{deep}");
    assert!(
        deep.contains("structs whose fields are those or one-dimensional arrays of those"),
        "{deep}"
    );

    // The rank claim the same clause makes for arrays is the permissive one,
    // and it is true: a rank-3 scalar array is in surface.
    let rank_three = "spec S { fn f() forall { let m: [[[i32; 2]; 2]; 2] = @; \
                      assert(m[0][0][0] >= m[0][0][0]); } }";
    let _ = ok(rank_three);
}

/// An aggregate read whole where a term is required is a different mistake from
/// an unrepresentable type, and says so. Passing an aggregate to a call is the
/// commonest way to arrive: the compiled callee takes a pointer, so the symbol
/// a `T_app` names could not be applied to leaves.
#[test]
fn an_aggregate_in_term_position_is_told_it_is_not_a_term() {
    let e = err("\
spec S { fn f() forall { let a: [i32; 2] = @; let same: bool = a == a; assert(same); } }
");
    assert!(e.contains("error[P004]"), "{e}");
    assert!(
        e.contains(
            "type `[i32; 2]` is an aggregate, and a term is one scalar value: a specification \
             names an aggregate by its scalar leaves rather than as a value of its own"
        ) && e.contains("name the component you mean"),
        "{e}"
    );
    assert!(
        !e.contains("the only aggregates a specification names"),
        "the surface enumeration would contradict this very rejection: {e}"
    );
}

#[test]
fn p005_rejects_unbound_extern_and_nondeterministic_callees() {
    let extern_src = "\
external fn ext(x: i32) -> i32;
spec S { fn f() forall { let a: i32 = @; assert(ext(a) == a); } }
";
    let e = err(extern_src);
    assert!(e.contains("error[P005]"), "{e}");
    assert!(
        e.contains("no `use … from` binding"),
        "the rejection must name what is missing — a binding, not the extern itself: {e}"
    );

    let nondet_src = "\
fn helper() -> i32 {
  let x: i32 = @;
  return x;
}
spec S { fn f() forall { let a: i32 = @; assert(helper() == a); } }
";
    assert!(err(nondet_src).contains("error[P005]"));
}

/// A *bound* `external fn` is a legitimate specification subject: the static
/// merge splices its body into the emitted module, so the obligation applies it
/// under the name the merge gives that body.
#[test]
fn a_bound_extern_applies_under_its_merged_symbol() {
    let map = ok("\
external fn double(x: i32) -> i32;
use { double } from mathlib;
spec S { fn f() forall { let a: i32 = @; assert(double(a) == a + a); } }
");
    let applied = applied_symbols(&sole_obligation(&map, "S"));
    assert_eq!(
        applied,
        vec!["mathlib::double".to_string()],
        "the obligation must apply the extern under the linker's merged-body name"
    );
}

/// A *host* extern is bound, and still not a specification subject. Its body
/// arrives from the embedder at run time and is never spliced into the emitted
/// module, so the merged symbol a linked extern applies under would name a
/// function the artifact an obligation is about does not define.
///
/// The rejection must not reuse the unbound extern's wording: this declaration
/// is bound, and telling its author to add a `use … from` clause would send
/// them to write the clause they already wrote.
///
/// Driven directly at this layer because the pipeline refuses a proof-mode
/// build carrying host imports before code generation is reached, so nothing
/// through the CLI arrives here — and an arm with no test of its own rots.
#[test]
fn a_host_extern_is_refused_as_a_specification_subject() {
    let e = err("\
external fn clock_ms() -> i32;
use { clock_ms } from host::env;
spec S { fn f() forall { let a: i32 = @; assert(clock_ms() == a); } }
");
    assert!(e.contains("error[P005]"), "{e}");
    assert!(
        e.contains(
            "it is a host import, whose body the embedder supplies at run time, so nothing in \
             the artifact an obligation is about implements it"
        ),
        "{e}"
    );
    assert!(
        e.contains("which this translation cannot do yet"),
        "a host contract may one day be admitted as an assumption, so the message must not \
         read as the settled rule: {e}"
    );
    assert!(
        !e.contains("no `use … from` binding"),
        "the declaration is bound; the rejection is about who supplies the body: {e}"
    );
}

/// An extern bound under a `::`-joined logical module keeps that module in its
/// symbol: the merged name is per source module, not per export field, because
/// two modules may export the same field.
#[test]
fn a_bound_extern_keeps_its_logical_module_in_the_symbol() {
    let map = ok("\
external fn hash(x: i32) -> i32;
use { hash } from crypto::digest;
spec S { fn f() forall { let a: i32 = @; assert(hash(a) == a); } }
");
    assert_eq!(
        applied_symbols(&sole_obligation(&map, "S")),
        vec!["crypto::digest::hash".to_string()]
    );
}

/// Resolution is by *declaration*, not by name. A spec-inner `external fn`
/// shadows a same-named bound one at file scope, and it is unbound — so the
/// call inside that spec is rejected, while the identical call in a sibling
/// spec resolves to the bound declaration.
///
/// A name-keyed lookup passes the first half of this and fails the second: it
/// would hand the inner declaration the outer one's origin and emit an
/// obligation naming a merged body the call does not reach. Reachable here
/// because this harness runs no analysis — through the full pipeline `A024`
/// rejects the call first.
#[test]
fn a_spec_inner_extern_shadows_the_bound_one_of_the_same_name() {
    let shadowed = "\
external fn probe(x: i32) -> i32;
use { probe } from sensors;
spec Inner {
  external fn probe(x: i32) -> i32;
  fn f() forall { let a: i32 = @; assert(probe(a) == a); }
}
";
    let e = err(shadowed);
    assert!(e.contains("error[P005]"), "{e}");
    assert!(
        e.contains("no `use … from` binding"),
        "the spec-inner declaration is the one in scope, and it is unbound: {e}"
    );

    let sibling = "\
external fn probe(x: i32) -> i32;
use { probe } from sensors;
spec Inner {
  external fn probe(x: i32) -> i32;
  fn g() forall { let a: i32 = @; assert(a == a + 0); }
}
spec Outer { fn f() forall { let a: i32 = @; assert(probe(a) == a); } }
";
    let map = ok(sibling);
    assert_eq!(
        applied_symbols(&sole_obligation(&map, "Outer")),
        vec!["sensors::probe".to_string()],
        "the sibling spec sees only the bound file-scope declaration"
    );
}

/// An `external fn` is visible only in the file that declares it, so a bare
/// name written in two files means two declarations and each file's obligation
/// names its own.
///
/// The scope key is `(defining file, enclosing spec)`, and this pins the file
/// half of it: without that component the index holds one `scale` for the whole
/// program, and one of the two specs states an obligation about the *other*
/// library — a body its call never reaches, which still resolves post-link and
/// elaborates under `coqc`, so nothing downstream would notice.
///
/// The two declarations are bound to different libraries because that is what
/// makes the mix-up visible at all: bound to the same one, the wrong answer and
/// the right answer are the same string. A local function of the same name
/// cannot serve as the witness — a top-level function sharing a bare name with a
/// top-level `external fn` anywhere in the program is rejected outright.
///
/// Code generation resolves this very program through this very index, so the
/// obligation and the emitted call name one function. That agreement is what
/// makes the assertions below worth having: were the two keyed differently, this
/// test would pin the correct reading of a call compiled as something else.
#[test]
fn an_extern_in_one_file_does_not_capture_a_sibling_files_call() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use side;\nexternal fn scale(x: i32) -> i32;\nuse { scale } from libA;\nspec \
             MainSpec { fn f() forall { let a: i32 = @; assert(scale(a) == a); } }\n",
        ),
        (
            vec!["side"],
            "external fn scale(x: i32) -> i32;\nuse { scale } from libB;\nspec SideSpec { fn f() \
             forall { let a: i32 = @; assert(scale(a) == a); } }\n",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(
        applied_symbols(&sole_obligation(&map, "MainSpec")),
        vec!["libA::scale".to_string()],
        "the entry file's spec names the declaration its own file bound"
    );
    assert_eq!(
        applied_symbols(&sole_obligation(&map, "side_SideSpec")),
        vec!["libB::scale".to_string()],
        "the sibling's spec names the declaration its own file bound"
    );
}

/// The invariant that lets callee resolution check externs before defined
/// functions: a spec-inner function may not shadow a top-level one of the same
/// name, external or not, so a name is one or the other and the order decides
/// nothing.
///
/// Pinned here rather than left to the type checker's own suite because it is
/// this pass that depends on it: were the rule relaxed, a file-scope extern
/// would hide the spec-sibling function that shadows it, and the obligation
/// would name a body the call does not reach.
#[test]
fn a_spec_inner_function_cannot_shadow_a_top_level_name() {
    for source in [
        "external fn probe(x: i32) -> i32;\nuse { probe } from sensors;\nspec S {\n  fn probe(x: \
         i32) -> i32 { return x; }\n  fn f() forall { let a: i32 = @; assert(probe(a) == a); }\n}",
        "fn probe(x: i32) -> i32 { return x; }\nspec S {\n  fn probe(x: i32) -> i32 { return x; }\n \
         fn f() forall { let a: i32 = @; assert(probe(a) == a); }\n}",
    ] {
        let parsed = inference_parser::parse(source);
        assert!(
            parsed.errors.is_empty(),
            "parse errors: {:?}",
            parsed.errors
        );
        let error = TypeCheckerBuilder::build_typed_context(parsed.arena)
            .err()
            .expect("a spec-inner function shadowing a top-level name must be rejected");
        assert!(
            error.to_string().contains("shadows a top-level function"),
            "the rejection must be the shadowing rule, got: {error}"
        );
    }
}

/// The second invariant the extern symbol rests on: an `external fn`
/// *declaration* is bound to at most one module.
///
/// An obligation names the module its declaration was bound to, and a call is
/// emitted against the import that same declaration registered. Both are
/// answers about a declaration, so both stay well defined exactly as long as a
/// *declaration* has one module — not as long as a *name* does. Two files may
/// each declare `scale` and bind it to a different library; the declarations
/// are distinct, so the program is legal and each obligation names its own
/// module. The rule is per file: one file naming one field from two modules is
/// still the conflict, and is covered by the binding pass's own tests.
#[test]
fn one_extern_declaration_is_bound_to_one_module() {
    let mut arena = AstArena::default();
    for (module_path, source) in [
        (
            "a",
            "external fn scale(x: i32) -> i32;\nuse { scale } from libA;\npub fn ua(x: i32) -> \
             i32 { return scale(x); }\n",
        ),
        (
            "b",
            "external fn scale(x: i32) -> i32;\nuse { scale } from libB;\npub fn ub(x: i32) -> \
             i32 { return scale(x); }\n",
        ),
    ] {
        let parsed = inference_parser::parse_into(arena, source, vec![module_path.to_string()]);
        assert!(
            parsed.errors.is_empty(),
            "parse errors: {:?}",
            parsed.errors
        );
        arena = parsed.arena;
    }
    let ctx = TypeCheckerBuilder::build_typed_context(arena)
        .expect("two files may each bind their own declaration to their own module")
        .typed_context();
    let index = ctx.extern_index();
    let in_a = index
        .lookup_top_level(&["a".to_string()], "scale")
        .expect("file `a` declares `scale`");
    let in_b = index
        .lookup_top_level(&["b".to_string()], "scale")
        .expect("file `b` declares `scale`");
    assert_ne!(
        in_a, in_b,
        "the fixture must declare two distinct `scale`s, or this test proves nothing"
    );
    assert_eq!(
        ctx.extern_origin_by_decl(in_a).map(|o| o.logical_module),
        Some("libA".to_string())
    );
    assert_eq!(
        ctx.extern_origin_by_decl(in_b).map(|o| o.logical_module),
        Some("libB".to_string())
    );
}

/// A bare statement call to a bound extern becomes `HA_app_ok` under the same
/// symbol — the void-result path through the same resolution.
///
/// Asserted structurally rather than by the applied-symbol list, because that
/// list cannot tell `HA_app_ok f τs` from a `T_app f τs` buried in some other
/// atom, and those are different claims: one says the call is defined, the
/// other names its result.
#[test]
fn a_bound_extern_statement_call_becomes_app_ok() {
    let map = ok("\
external fn emit(x: i32);
use { emit } from telemetry;
spec S { fn f() forall { let a: i32 = @; emit(a); } }
");
    assert_eq!(
        sole_obligation(&map, "S"),
        imp(
            guard(0),
            HAssert::AppOk(HFnRef("telemetry::emit".to_string()), vec![local(0)])
        )
    );
}

/// A `@` at a supported aggregate shape now leaf-expands; what stays `P008`
/// is the out-of-surface shape — an array of structs (`A028`'s boundary),
/// reachable here because this harness runs no analysis.
#[test]
fn p008_rejects_an_out_of_surface_compound_uzumaki() {
    let src = "\
struct P { x: i32; }
spec S { fn f() forall { let ps: [P; 2] = @; let n: i32 = @; assert(n > 0); } }
";
    let e = err(src);
    assert!(e.contains("error[P008]"), "{e}");
    // The universal wording names the *shape* restriction, not a missing
    // encoding: a compound `@` encodes now, so "has no assertion encoding"
    // would state a rule the language no longer has.
    assert!(
        e.contains(
            "uzumaki (@) over compound type `[P; 2]` quantifies a shape the assertion encoding \
             cannot take apart"
        ) && e.contains("structs whose fields are scalars or one-dimensional arrays of those"),
        "{e}"
    );
    assert!(!e.contains("has no assertion encoding"), "{e}");
}

#[test]
fn p009_rejects_a_quantified_spec_method() {
    let src = "\
spec S {
  struct T {
    x: i32;
    fn m(self) forall {
      let y: i32 = @;
      assert(y > 0);
    }
  }
}
";
    assert!(err(src).contains("error[P009]"));
}

#[test]
fn every_diagnostic_is_collected_before_failing() {
    // An out-of-surface compound parameter (P004) and a loop (P002) in the
    // same body.
    let src = "\
struct P { x: i32; }
spec S { fn f(ps: [P; 2]) forall { let n: i32 = @; loop { } } }
";
    let e = err(src);
    assert!(e.contains("error[P004]"), "{e}");
    assert!(e.contains("error[P002]"), "{e}");
}

// ----- 12. the assertion-spine depth budget -------------------------------

/// A boolean chain of `n` operators, right-nested with explicit parentheses:
/// `a == 0 || (a == 1 || (… || a == n))`. Right nesting is the expensive shape,
/// because each operator's constraint is planted inside the previous one's
/// skipped arm rather than beside it.
fn nested_or_chain(n: usize) -> String {
    let mut expr = format!("a == {n}");
    for k in (0..n).rev() {
        expr = format!("a == {k} || ({expr})");
    }
    format!("spec S {{ fn f() forall {{ let a: i32 = @; assert(({expr}) == true); }} }}")
}

/// The same chain written the way a program actually writes one — no
/// parentheses, so the grammar left-associates it and every operator is a *left*
/// operand of the next.
fn flat_or_chain(n: usize) -> String {
    let mut expr = "a == 0".to_string();
    for k in 1..=n {
        expr = format!("{expr} || a == {k}");
    }
    format!("spec S {{ fn f() forall {{ let a: i32 = @; assert(({expr}) == true); }} }}")
}

/// Runs the whole code generator in proof mode on a compiler-sized stack.
///
/// The pre-encode payload gate lives in code generation, not in the translation
/// pass, so these cases cannot be driven through [`obligation_of`]. Deeply
/// nested source also needs more stack than the test harness hands a thread —
/// the parser and the type checker descend once per level — so the pipeline runs
/// on [`inference_parser::MIN_COMPILE_STACK`], the same reservation
/// `inference::with_compiler_stack` makes for a real compile. Without it these
/// cases would abort the process on a stack overflow long before reaching the
/// behaviour under test.
fn proof_codegen(source: String) -> Result<usize, CodegenError> {
    std::thread::Builder::new()
        .stack_size(inference_parser::MIN_COMPILE_STACK)
        .spawn(move || {
            let ctx = type_check(&source);
            crate::codegen(
                &ctx,
                "depth",
                crate::CodegenOptions {
                    target: crate::Target::Wasm32,
                    mode: CompilationMode::Proof,
                    opt_level: crate::Target::Wasm32.default_opt_level(),
                    features: crate::EmitFeatures::default(),
                    layout: crate::MemoryLayout::default(),
                    bounds_checks: crate::BoundsChecks::All,
                },
            )
            .map(|output| output.wasm().len())
            .map_err(|e| {
                e.downcast::<CodegenError>()
                    .expect("code generation reports its own error type")
            })
        })
        .expect("spawning the compiler-sized thread")
        .join()
        .expect("the compiler-sized thread must not panic")
}

/// A term-position `&&`/`||` now spends assertion-spine levels rather than term
/// levels, and the two are budgeted separately: a term tree starts a fresh
/// counter at every assertion atom, while the spine accumulates. Each operator
/// costs three spine levels for its constraint plus one for its binder, so a
/// chain long enough to matter is far shorter than it used to be — measured, a
/// right-nested chain of 63 operators is the longest that fits and 64 is the
/// first that does not.
///
/// Overrunning must be an error naming the obligation, not a truncated payload:
/// the encoder is infallible, so an over-deep tree would otherwise serialize
/// into a section the codec's own decoder rejects downstream.
#[test]
fn an_over_deep_boolean_chain_is_rejected_by_name() {
    let err = proof_codegen(nested_or_chain(80))
        .expect_err("a chain past the payload depth cap must not be emitted");
    assert!(
        matches!(
            err,
            CodegenError::HspecTreeTooDeep { ref spec, ref function, max }
                if spec == "S" && function == "S.f" && max == inference_hassert::MAX_TREE_DEPTH
        ),
        "expected the depth cap to be reported against the obligation, got: {err:?}"
    );
}

/// A `unique` block reads its body twice and wraps each of its values in two
/// binders, so it reaches the payload depth cap sooner than the same draws in
/// an `exists` block would. Past the cap it is the same named error, not a
/// panic and not a truncated payload.
#[test]
fn an_over_deep_unique_block_is_rejected_by_name() {
    fn unique_with(values: usize) -> String {
        let mut body = String::new();
        for k in 0..values {
            body.push_str(&format!("let v{k}: i32 = @; assert(v{k} == {k}); "));
        }
        format!("spec S {{ fn f() forall {{ unique {{ {body} }} }} }}")
    }
    assert!(
        proof_codegen(unique_with(40)).is_ok(),
        "forty values fit under the cap"
    );
    let err = proof_codegen(unique_with(200))
        .expect_err("a `unique` block past the payload depth cap must not be emitted");
    assert!(
        matches!(
            err,
            CodegenError::HspecTreeTooDeep { ref spec, ref function, max }
                if spec == "S" && function == "S.f" && max == inference_hassert::MAX_TREE_DEPTH
        ),
        "expected the depth cap to be reported against the obligation, got: {err:?}"
    );
}

/// The budget still covers chains of the length a specification plausibly
/// carries: a 32-clause right-nested chain — the expensive nesting — and a
/// 64-clause flat one, the shape source is actually written in, both compile.
#[test]
fn a_realistic_boolean_chain_still_compiles() {
    let nested = proof_codegen(nested_or_chain(32))
        .expect("a 32-operator right-nested chain must stay inside the payload depth cap");
    assert!(nested > 0, "code generation produced an empty module");
    let flat = proof_codegen(flat_or_chain(64))
        .expect("a 64-operator left-associated chain must stay inside the payload depth cap");
    assert!(flat > 0, "code generation produced an empty module");
}

// ----- 13. helper and property roles ------------------------------------

/// The explanation every vacuity report carries between its diagnosis and its
/// remedy. Asserting it apart from the two keeps the per-construct checks on the
/// clauses that actually differ.
const VACUOUS: &str = "so its obligation is the vacuous `HA_true` that any proof discharges \
                       without reading the program";

/// Asserts that `rest` — the text completing `spec S { fn f() … }`, a body
/// optionally preceded by a return type — is rejected as a vacuous obligation,
/// and returns the rendered diagnostic for a wording check.
fn vacuous(rest: &str) -> String {
    let rendered = err(&format!("spec S {{ fn f() {rest} }}"));
    assert!(
        rendered.contains("error[P010]"),
        "expected a vacuity report for `{rest}`, got: {rendered}"
    );
    rendered
}

/// A specification function that only computes states no property at all,
/// however the computation is written: a returned value, a chain of pure `let`s,
/// a block-local `const`, or nothing whatsoever. Each is a helper, and a helper
/// belongs at file scope where a specification can still apply it as a `T_app`.
#[test]
fn a_spec_function_that_only_computes_is_rejected() {
    for rest in [
        "{ }",
        "-> i32 { return 0; }",
        "{ let a: i32 = 1; let b: i32 = a + 2; }",
        "{ const K: i32 = 7; }",
    ] {
        vacuous(rest);
    }
}

/// Quantifying a body is not itself a claim. A `forall` that binds values and
/// never constrains them — or one whose only statement is an expression
/// evaluated for nothing — claims exactly as much as an empty one.
#[test]
fn a_quantified_body_that_binds_but_never_claims_is_rejected() {
    for rest in [
        "forall { }",
        "forall { let a: i32 = @; }",
        "forall { let n: i32 = @; n + 1; }",
    ] {
        vacuous(rest);
    }
}

/// Nesting rescues nothing: a bare block, a further quantifier, an inline
/// non-deterministic block, and an `if` whose arms are both vacuous all fold
/// through the same ⊤-absorbing constructors as the flat shapes do.
#[test]
fn nesting_does_not_rescue_a_body_that_claims_nothing() {
    for rest in [
        "forall { { } }",
        "forall { forall { } }",
        "forall { exists { let m: i32 = @; } }",
        "forall { let n: i32 = @; if n > 0 { } else { } }",
    ] {
        vacuous(rest);
    }
}

/// An `assume` builds an antecedent over the statements that follow it, so one
/// with nothing after it folds to `Imp(p, ⊤) = ⊤`. This is the family the body
/// shape alone would misjudge — the filter is written, translated, and then
/// absorbed — which is why the check reads the translated obligation instead.
#[test]
fn a_trailing_assume_is_absorbed_into_a_vacuous_obligation() {
    for rest in [
        "{ assume { assert(1 > 0); } }",
        "forall { let n: i32 = @; assume { assert(n > 0); } }",
    ] {
        vacuous(rest);
    }
}

/// The remedy names the construct the body actually wrote, so a quantified body,
/// an inline non-deterministic block, and a plain computation each get the fix
/// that applies to them rather than one generic sentence.
#[test]
fn the_vacuity_report_names_the_construct_the_body_wrote() {
    let quantified = vacuous("forall { let a: i32 = @; }");
    assert!(
        quantified.contains("spec function `f` is `forall`-quantified but asserts nothing"),
        "{quantified}"
    );
    assert!(
        quantified.contains("add an `assert` over the values it binds"),
        "{quantified}"
    );
    assert!(quantified.contains(VACUOUS), "{quantified}");

    let assumed = vacuous("{ assume { assert(1 > 0); } }");
    assert!(
        assumed.contains("spec function `f` claims nothing after its `assume` block"),
        "{assumed}"
    );
    assert!(
        assumed.contains("add an `assert` after the `assume` block"),
        "{assumed}"
    );

    let existential = vacuous("{ exists { let m: i32 = @; } }");
    assert!(
        existential.contains("spec function `f` claims nothing after its `exists` block"),
        "{existential}"
    );
    assert!(
        existential.contains("add an `assert` after the `exists` block"),
        "{existential}"
    );

    let computed = vacuous("-> i32 { return 0; }");
    assert!(
        computed.contains("spec function `f` only computes a value and states no property"),
        "{computed}"
    );
    // Moving the function out leads: a helper an obligation applies has to live
    // at file scope, so the `assert` remedy is the second one, for a function
    // that is meant to be a specification of its own.
    assert!(
        computed.contains(
            "if it is a helper, move `f` out of the `spec` block to file scope, where obligations \
             can apply it (none can apply a function declared in a `spec` block); if it is meant \
             to be a specification in its own right, assert a property about the computation"
        ),
        "{computed}"
    );
    assert!(computed.contains(VACUOUS), "{computed}");
}

/// A body that states a property keeps its obligation, whatever else it does. A
/// bare call statement counts: `HA_app_ok` claims the application is realized,
/// which is a property of the program rather than a value the specification
/// computes for itself.
#[test]
fn a_body_that_states_a_property_keeps_its_obligation() {
    assert_eq!(
        obligation_of("", "forall { let n: i32 = @; assert(n > 0); }"),
        imp(guard(0), nz(gts(local(0), i32c(0))))
    );
    let source = "spec S { fn f() -> i32 { assert(1 > 0); return 0; } }";
    assert_eq!(sole_obligation(&ok(source), "S"), nz(gts(i32c(1), i32c(0))));
    assert_eq!(
        obligation_of("fn side() -> i32 { return 1; }", "forall { side(); }"),
        HAssert::AppOk(HFnRef("side".to_string()), vec![])
    );
}

/// Nothing in the fold recognizes a tautology, so an `assert` contributes a
/// non-⊤ conjunct even for a claim that holds of every program. A body carrying
/// one is therefore never vacuous — the wording reserved for a tautology-only
/// specification has no free-function witness, and the case it describes is the
/// one a *method* reaches.
#[test]
fn a_tautological_assert_is_still_a_real_obligation() {
    assert_eq!(
        sole_obligation(&ok("spec S { fn f() { assert(1 > 0); } }"), "S"),
        nz(gts(i32c(1), i32c(0)))
    );
}

/// The vacuity check runs only on a function that is otherwise clean, so a body
/// already rejected for a construct with no encoding reports that construct — not
/// the `⊤` its abandoned translation happened to leave behind.
#[test]
fn an_earlier_diagnostic_suppresses_the_vacuity_report() {
    let looped = err("spec S { fn f() forall { loop { } } }");
    assert!(looped.contains("error[P002]"), "{looped}");
    assert!(!looped.contains("P010"), "{looped}");

    let compound = err("struct P { x: i32; }\nspec S { fn f(ps: [P; 2]) forall { } }");
    assert!(compound.contains("error[P004]"), "{compound}");
    assert!(!compound.contains("P010"), "{compound}");
}

/// The verdict is per function. A vacuous sibling is reported by name without
/// taking the obligation of a function that does state a property with it, so the
/// remaining specification still says what it always said.
#[test]
fn a_vacuous_sibling_does_not_take_a_real_obligation_with_it() {
    let source = "spec S { fn a() forall { } fn b() forall { let n: i32 = @; assert(n > 0); } }";
    let ctx = type_check(source);
    let (map, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P010]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains("spec function `a`"),
        "{diagnostics:?}"
    );
    assert_eq!(
        obligation_named(&map, "S", "S.b"),
        imp(guard(0), nz(gts(local(0), i32c(0))))
    );
}

/// Completes `spec S { struct T { x: i32; fn m(self) … } }` with `rest` — a
/// body, optionally preceded by a return type or a quantifier — giving the
/// method shape whose helper exemption the reports below delimit.
fn spec_method(rest: &str) -> String {
    format!("spec S {{ struct T {{ x: i32; fn m(self) {rest} }} }}")
}

/// The message a plain method that loses an assertion is reported with.
const METHOD_STATES_A_PROPERTY: &str = "spec method `T.m` states a property, but a spec method \
                                        carries no verification obligation — move the property \
                                        into a `forall` spec function";

/// Asserts that the method `T.m` written as `rest` is reported for losing an
/// assertion.
fn method_states_a_property(rest: &str) {
    let rendered = err(&spec_method(rest));
    assert!(
        rendered.contains("error[P009]"),
        "method `{rest}`: {rendered}"
    );
    assert!(
        rendered.contains(METHOD_STATES_A_PROPERTY),
        "method `{rest}`: {rendered}"
    );
}

/// Asserts that the method `T.m` written as `rest` is left alone.
fn method_is_a_silent_helper(rest: &str) {
    let map = ok(&spec_method(rest));
    assert!(
        map.is_empty(),
        "method `{rest}`: a spec method contributes no obligation, got {map:?}"
    );
}

/// A specification method carries no obligation, so an `assert` written in one
/// is dropped without a trace. It is reported instead, wherever the `assert`
/// sits: at the top of the body, or inside a non-deterministic block within it.
#[test]
fn a_plain_spec_method_that_states_a_property_is_reported() {
    method_states_a_property("{ assert(1 > 0); }");
    method_states_a_property("{ exists { let y: i32 = @; assert(y > 0); } }");
}

/// A plain method is reported only when an assertion is actually lost, so a
/// non-deterministic block that asserts nothing is left alone — however it is
/// written, wherever it sits, and whatever it binds. Writing `forall` is an
/// intent marker for wording a message, never on its own a stated property.
#[test]
fn a_plain_spec_method_whose_nondet_block_asserts_nothing_is_not_reported() {
    for rest in [
        "{ forall { } }",
        "{ exists { let y: i32 = @; } }",
        "{ assume { } }",
        "{ unique { } }",
        "{ forall { exists { } } }",
        "{ if self.x > 0 { forall { } } }",
    ] {
        method_is_a_silent_helper(rest);
    }
}

/// The exemption is the missing assertion, not the non-deterministic block: an
/// `assert` the block encloses is reported however deeply it nests, and so is
/// one that merely follows the block, or that sits in a block a branch guards —
/// the shapes the first marker alone points away from.
#[test]
fn an_assert_around_a_nondet_block_in_a_plain_spec_method_is_reported() {
    for rest in [
        "{ forall { assert(self.x > 0); } }",
        "{ forall { exists { assert(self.x > 0); } } }",
        "{ assume { assert(self.x > 0); } }",
        "{ forall { } assert(self.x > 0); }",
        "{ if self.x > 0 { forall { assert(self.x > 0); } } }",
        "{ if self.x > 0 { } else { forall { assert(self.x < 0); } } }",
    ] {
        method_states_a_property(rest);
    }
}

/// The helper role a free function lost is exactly the one a method keeps: a
/// method that only computes claims nothing, carries no obligation either way,
/// and is left alone.
#[test]
fn a_spec_method_that_only_computes_stays_a_silent_helper() {
    method_is_a_silent_helper("-> i32 { return 1; }");
}

/// A quantified method keeps the report it always had, naming the quantifier —
/// distinct wording from the one a plain method that claims a property gets, so
/// the two cases stay tellable apart. The quantifier is the obligation, so the
/// report does not wait for an `assert` the way a plain body's does.
#[test]
fn a_quantified_spec_method_keeps_its_own_report() {
    for rest in ["forall { let y: i32 = @; assert(y > 0); }", "forall { }"] {
        let rendered = err(&spec_method(rest));
        assert!(
            rendered.contains("error[P009]"),
            "method `{rest}`: {rendered}"
        );
        assert!(
            rendered.contains(
                "spec method `T.m` is `forall`-quantified; a quantified spec method carries a \
                 proof obligation that cannot yet be translated to a verification assertion — \
                 move the property into a `forall` spec function"
            ),
            "method `{rest}`: {rendered}"
        );
    }
}

// ----- 14. reachability obligations (exists/unique bodies) ----------------

/// The single entry of a spec that has exactly one, kind included.
fn sole_entry(map: &HSpecMap, spec: &str) -> inference_hassert::HSpecEntry {
    let entries = map.get(spec).unwrap_or_else(|| {
        panic!(
            "no spec `{spec}`; have {:?}",
            map.keys().collect::<Vec<_>>()
        )
    });
    assert_eq!(entries.len(), 1, "expected exactly one entry for `{spec}`");
    entries[0].clone()
}

/// Walks an assertion and fails on any `HA_has_type`: a reachability payload
/// denotes against the frame an actual execution reaches, where every slot
/// carries its runtime type, so a stated typing has no place in it.
fn assert_no_typing_guards(h: &HAssert) {
    match h {
        HAssert::True
        | HAssert::False
        | HAssert::TermEq(_, _)
        | HAssert::AppOk(_, _)
        | HAssert::Defined(_)
        | HAssert::WideDef(_)
        | HAssert::WideDiv(_) => {}
        HAssert::HasType(t, ty) => {
            panic!(
                "a reachability payload must carry no typing guard, found HasType({t:?}, {ty:?})"
            )
        }
        HAssert::Not(inner) | HAssert::Ex(inner) | HAssert::All(inner) => {
            assert_no_typing_guards(inner);
        }
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            assert_no_typing_guards(l);
            assert_no_typing_guards(r);
        }
    }
}

/// An `exists` body translates operationally: the entry parameter and the
/// named choice both read their own frame slots, with no binder and no typing
/// guard, and the entry carries the reachability kind with its metadata.
#[test]
fn an_exists_body_binds_its_choices_to_frame_slots() {
    let map = ok("spec S { fn f(x: i32) exists { let n: i32 = @; assert(n > x); } }");
    let entry = sole_entry(&map, "S");
    assert_eq!(entry.hassert, nz(gts(local(1), local(0))));
    assert_no_typing_guards(&entry.hassert);
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta {
            entry_arity: 1,
            visible_locs: vec![0, 1],
        })
    );
}

/// A `unique` body translates exactly like an `exists` one — only the kind
/// differs — and `==` takes the strict `term_eq` the existential path uses.
#[test]
fn a_unique_body_translates_like_exists_under_its_own_kind() {
    let map = ok("spec S { fn f() unique { let n: i32 = @; assert(n == 7); } }");
    let entry = sole_entry(&map, "S");
    assert_eq!(entry.hassert, teq(local(0), i32c(7)));
    assert_eq!(
        entry.kind,
        SpecKind::Unique(ReachMeta {
            entry_arity: 0,
            visible_locs: vec![0],
        })
    );
}

/// Nested `assume` and `exists` blocks are conjuncts of a reachability body:
/// their statements translate in the same mode, so the nested block's named
/// choice still reads its hoisted choice parameter (and joins `visible_locs`).
#[test]
fn nested_assume_and_exists_blocks_are_conjuncts_in_a_reach_body() {
    let map = ok("spec S {
        fn f(x: i32) exists {
          assume { assert(x > 0); }
          exists {
            let n: i32 = @;
            assert(n > x);
          }
          assert(x < 100);
        }
      }");
    let entry = sole_entry(&map, "S");
    assert_eq!(
        entry.hassert,
        and(
            nz(gts(local(0), i32c(0))),
            and(nz(gts(local(1), local(0))), nz(lts(local(0), i32c(100)))),
        )
    );
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta {
            entry_arity: 1,
            visible_locs: vec![0, 1],
        })
    );
}

/// An `if` in a reachability body is the strict disjunction of guarded
/// conjunctions the existential path builds, so a non-denoting condition
/// cannot fabricate a reached exit.
#[test]
fn a_reach_if_is_a_strict_disjunction_of_guarded_conjunctions() {
    let map = ok(
        "spec S { fn f(x: i32) exists { if x > 0 { assert(x == 1); } else { assert(x == 2); } } }",
    );
    let cond = || gts(local(0), i32c(0));
    assert_eq!(
        sole_entry(&map, "S").hassert,
        or(
            and(nz(cond()), teq(local(0), i32c(1))),
            and(eqz(cond()), teq(local(0), i32c(2))),
        )
    );
}

/// An anonymous call-argument `@` in an `exists` body reads its own choice
/// parameter — no `HA_ex` binder — and stays out of `visible_locs`: only what
/// the source names is part of the observable face.
#[test]
fn an_anonymous_choice_in_an_exists_body_reads_its_parameter() {
    let map = ok("fn g(v: i32) -> i32 { return v; }
        spec S { fn f(x: i32) exists { assert(g(@) == x); } }");
    let entry = sole_entry(&map, "S");
    assert_eq!(entry.hassert, teq(app("g", vec![local(1)]), local(0)));
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta {
            entry_arity: 1,
            visible_locs: vec![0],
        })
    );
}

/// A pure `let` is inlined as its term on the reachability path exactly as on
/// the universal one, occupies no payload slot, and stays out of
/// `visible_locs`.
///
/// The initializer is marked modular because this is a retained body, where an
/// operator that traps is what `P017` refuses; the annotation is inert in the
/// payload the test is about.
#[test]
fn a_pure_let_is_inlined_and_stays_out_of_visible_locs() {
    let map = ok(
        "spec S { fn f() exists { let n: i32 = @; let t: i32 = wrapping(n + 1); \
         assert(t > 0); } }",
    );
    let entry = sole_entry(&map, "S");
    assert_eq!(
        entry.hassert,
        nz(gts(
            bin(HNumType::I32, HBinop::Add, local(0), i32c(1)),
            i32c(0)
        ))
    );
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta {
            entry_arity: 0,
            visible_locs: vec![0],
        })
    );
}

/// `HA_ex` survives in a reachability payload for exactly one purpose: the
/// pinned witness of a short-circuit `&&`/`||`, whose machinery is
/// mode-independent. The `@`s themselves never bind one.
#[test]
fn a_short_circuit_witness_keeps_its_binder_in_a_reach_body() {
    let map = ok("spec S { fn f(x: i32) exists { let ok: bool = x == 0 || x > 5; assert(ok); } }");
    let entry = sole_entry(&map, "S");
    let taken = || nz(eqs(local(0), i32c(0)));
    let skipped = || eqz(eqs(local(0), i32c(0)));
    assert_eq!(
        entry.hassert,
        ex(and(
            or(
                and(taken(), teq(lvar(0), i32c(1))),
                and(skipped(), teq(lvar(0), gts(local(0), i32c(5)))),
            ),
            nz(lvar(0)),
        ))
    );
    assert_no_typing_guards(&entry.hassert);
}

/// One spec holding all three kinds: the forall sibling keeps its universal
/// entry (typing guard included), and each reachability sibling carries its
/// own kind — the partition downstream selects theorems by.
#[test]
fn mixed_kind_siblings_carry_their_own_kinds() {
    let map = ok("spec S {
        fn a() forall { let n: i32 = @; assert(n >= n); }
        fn e() exists { let n: i32 = @; assert(n > 0); }
        fn u() unique { let n: i32 = @; assert(n == 1); }
      }");
    let entries = map.get("S").expect("spec S");
    assert_eq!(entries.len(), 3, "one entry per free function");
    let by_symbol = |name: &str| {
        entries
            .iter()
            .find(|e| e.fn_symbol == HFnRef(name.to_string()))
            .unwrap_or_else(|| panic!("no entry `{name}`"))
    };
    let meta = || ReachMeta {
        entry_arity: 0,
        visible_locs: vec![0],
    };
    assert_eq!(by_symbol("S.a").kind, SpecKind::Forall);
    assert_eq!(by_symbol("S.e").kind, SpecKind::Exists(meta()));
    assert_eq!(by_symbol("S.u").kind, SpecKind::Unique(meta()));
    assert!(
        matches!(by_symbol("S.a").hassert, HAssert::Imp(_, _)),
        "the universal sibling keeps its guarded shape"
    );
    assert_no_typing_guards(&by_symbol("S.e").hassert);
    assert_no_typing_guards(&by_symbol("S.u").hassert);
}

/// The vacuity verdict applies to reachability bodies unchanged: an `exists`
/// body that asserts nothing collapses to `⊤` and is reported as `P010` — not
/// `P001`, which no longer covers `exists`.
#[test]
fn a_vacuous_exists_body_is_p010_not_p001() {
    let e = err("spec S { fn f() exists { let n: i32 = @; } }");
    assert!(e.contains("error[P010]"), "{e}");
    assert!(
        e.contains("is `exists`-quantified but asserts nothing"),
        "{e}"
    );
    assert!(
        !e.contains("P001"),
        "P001 must not fire for an exists body: {e}"
    );
}

/// A spec body calling an `exists`/`unique` sibling is `P011` — and
/// specifically not `P005`, whose non-deterministic-body arm sits *after* the
/// reachability carve-out on the resolve path and would otherwise swallow it
/// with the wrong wording and remedy.
#[test]
fn p011_rejects_a_call_to_a_reachability_spec_function() {
    let from_forall = err("spec S {
        fn e() exists { let n: i32 = @; assert(n > 0); }
        fn f() forall { let a: i32 = @; e(); assert(a >= a); }
      }");
    assert!(from_forall.contains("error[P011]"), "{from_forall}");
    assert!(
        from_forall.contains("call to `e` is not allowed")
            && from_forall.contains("`exists`-quantified spec function"),
        "{from_forall}"
    );
    assert!(
        !from_forall.contains("P005"),
        "P011 must pre-empt the non-det-body P005: {from_forall}"
    );

    let from_exists = err("spec S {
        fn u() unique { let n: i32 = @; assert(n == 1); }
        fn f() exists { u(); assert(1 == 1); }
      }");
    assert!(from_exists.contains("error[P011]"), "{from_exists}");
    assert!(
        from_exists.contains("is a `unique`-quantified spec function"),
        "{from_exists}"
    );
    assert!(!from_exists.contains("P005"), "{from_exists}");
}

/// Every message that names a quantifier takes the article the word is spoken
/// with — `unique` reads as a consonant despite its leading vowel letter, so a
/// leading-vowel test would write "an `unique`" at each of these sites.
///
/// Both quantifiers are pinned at all four families. The article helper's
/// fallback is `"a"`, so only the `exists` arm can regress silently, and P011
/// is the family where such a regression would otherwise leave the suite green.
#[test]
fn a_named_quantifier_takes_its_spoken_article() {
    let call = err("spec S {
        fn u() unique { let n: i32 = @; assert(n == 1); }
        fn f() exists { u(); assert(1 == 1); }
      }");
    let uzumaki =
        err("spec S { fn f() unique { let a: [i32; 2] = @; let n: i32 = @; assert(n > 0); } }");
    let parameter = err("spec S { fn f(a: [i32; 2]) unique { let c: i32 = @; assert(c > 0); } }");
    let nested = err("spec S { fn f() unique { let n: i32 = @; forall { assert(n > 0); } } }");
    for message in [&call, &uzumaki, &parameter, &nested] {
        assert!(message.contains("a `unique`-quantified"), "{message}");
        assert!(!message.contains("an `unique`"), "{message}");
    }

    let exists_call = err("spec S {
        fn e() exists { let n: i32 = @; assert(n > 0); }
        fn f() forall { let a: i32 = @; e(); assert(a >= a); }
      }");
    let exists_uzumaki =
        err("spec S { fn f() exists { let a: [i32; 2] = @; let n: i32 = @; assert(n > 0); } }");
    let exists_parameter =
        err("spec S { fn f(a: [i32; 2]) exists { let c: i32 = @; assert(c > 0); } }");
    let exists_nested =
        err("spec S { fn f() exists { let n: i32 = @; forall { assert(n > 0); } } }");
    for message in [
        &exists_call,
        &exists_uzumaki,
        &exists_parameter,
        &exists_nested,
    ] {
        assert!(message.contains("an `exists`-quantified"), "{message}");
        assert!(!message.contains(" a `exists`"), "{message}");
    }
}

/// A compound `@` in *call-argument* position of a reachability body is the
/// second spelling of the same mistake, and reads the same: the pre-scan plans
/// only scalar choices, so an unplanned argument lands on its own emit path.
///
/// Analysis rule A014 rejects this spelling first whenever analysis runs, but
/// the corpus and unit pipelines go parse → typecheck → codegen without it, so
/// the translator's own rejection is the only guard there — the same reason
/// `P014` exists beside A037.
#[test]
fn a_compound_argument_uzumaki_in_a_reach_body_reads_like_the_let_form() {
    let src = "fn g(v: [i32; 2]) -> i32 { return v[0]; }
        spec S { fn f() exists { assert(g(@) == 0); } }";
    let e = err(src);
    assert!(e.contains("error[P008]"), "{e}");
    assert!(
        e.contains(
            "uzumaki (@) over compound type `[i32; 2]` cannot be a reachability choice: this \
             is an `exists`-quantified spec function"
        ) && e.contains("state the property in a `forall`-bodied spec function"),
        "{e}"
    );
}

/// The same rejection reaches the term translator through the same resolve
/// path. A reachability callee is void by construction (the no-return rule),
/// so no value-demanding position can hold one in a type-correct program; the
/// term path's reachable door is a parenthesized expression statement, which
/// is read as a term for its diagnostics — the callee resolves before its
/// result is classified, so the carve-out fires there exactly as it does for
/// a bare statement call.
#[test]
fn p011_fires_on_the_term_path_too() {
    let e = err("spec S {
        fn e() exists { let n: i32 = @; assert(n > 0); }
        fn f() forall { let a: i32 = @; (e()); assert(a >= a); }
      }");
    assert!(e.contains("error[P011]"), "{e}");
    assert!(!e.contains("P005"), "{e}");
}

/// An anonymous `@` argument is rejected in a `unique` body (`P012`): it is
/// excluded from the source-visible observation, so distinct choices nothing
/// names would collapse into one observation — while the same shape in an
/// `exists` body stays accepted, where the exclusion cannot change whether
/// the observation set is non-empty.
#[test]
fn p012_rejects_an_anonymous_choice_in_a_unique_body_only() {
    let unique = err("fn g(v: i32) -> i32 { return v; }
        spec S { fn f() unique { let n: i32 = @; assert(g(@) == n); } }");
    assert!(unique.contains("error[P012]"), "{unique}");
    assert!(
        unique.contains("anonymous `@` in a `unique` spec function")
            && unique.contains("bind it first"),
        "{unique}"
    );

    let exists = ok("fn g(v: i32) -> i32 { return v; }
        spec S { fn f() exists { let n: i32 = @; assert(g(@) == n); } }");
    assert_eq!(
        sole_entry(&exists, "S").hassert,
        teq(app("g", vec![local(1)]), local(0))
    );
}

/// A compound `@` in a reachability body keeps `P008` but explains the
/// reachability-specific impossibility: this quantifier's obligation is about
/// one actual run, whose choices arrive one scalar at a time. The wording must
/// name the quantifier — the identical declaration leaf-expands in a `forall`
/// body — and must offer the `forall`-bodied alternative.
#[test]
fn p008_speaks_reachability_for_a_compound_choice_in_a_reach_body() {
    let e =
        err("spec S { fn f() exists { let arr: [i32; 2] = @; let n: i32 = @; assert(n > 0); } }");
    assert!(e.contains("error[P008]"), "{e}");
    assert!(
        e.contains(
            "uzumaki (@) over compound type `[i32; 2]` cannot be a reachability choice: this \
             is an `exists`-quantified spec function"
        ) && e.contains("each choice arrives as one scalar parameter of that run")
            && e.contains("state the property in a `forall`-bodied spec function"),
        "{e}"
    );
}

/// The same rejection in a `unique` body names *its* quantifier, with the
/// article the word takes when spoken.
#[test]
fn p008_names_the_unique_quantifier_in_a_unique_body() {
    let e =
        err("spec S { fn f() unique { let arr: [i32; 2] = @; let n: i32 = @; assert(n > 0); } }");
    assert!(
        e.contains("this is a `unique`-quantified spec function"),
        "{e}"
    );
}

/// A nested `forall` block keeps `P007` inside a reachability body: its
/// statements would have to read as implications, and the compiled body the
/// obligation is about reads them as filters.
#[test]
fn a_nested_forall_block_keeps_its_rejection_in_a_reach_body() {
    let forall = err("spec S { fn f() exists { let n: i32 = @; forall { assert(n > 0); } } }");
    assert!(forall.contains("error[P007]"), "{forall}");
}

/// The highest-risk invariant, checked end to end: the payload's `T_local`
/// indices must equal the compiled function's actual parameter layout. The
/// same source runs through real proof-mode code generation; the emitted type
/// section (via its name entries) pins where each parameter sits, and the
/// obligation attached to the same output must read exactly those indices —
/// entry parameter at 0, named choice at 1, anonymous choice at 2.
#[test]
fn reach_payload_slots_match_the_compiled_parameter_layout() {
    let source = "\
fn g(a: i32, b: bool) -> i32 {
  if b {
    return a;
  }
  return 0;
}

spec S {
  fn f(x: i32) exists {
    let c: i64 = @;
    assume { assert(c > 0); }
    assert(g(x, @) == x);
  }
}
";
    let ctx = type_check(source);
    let output = crate::codegen(
        &ctx,
        "align",
        crate::CodegenOptions {
            target: crate::Target::Wasm32,
            mode: CompilationMode::Proof,
            opt_level: crate::Target::Wasm32.default_opt_level(),
            features: crate::EmitFeatures::default(),
            layout: crate::MemoryLayout::default(),
            bounds_checks: crate::BoundsChecks::All,
        },
    )
    .expect("proof-mode codegen should succeed");

    // The compiled layout: the declared parameter, then the choices in source
    // order, i64/i32 by declared class.
    let wat = wasmprinter::print_bytes(output.wasm()).expect("WAT print should succeed");
    let flat = wat.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("(param $x i32) (param $c i64) (param $__choice1 i32)"),
        "the compiled signature must be entry + named choice + anonymous choice:\n{flat}"
    );

    // The payload attached to the same output reads exactly those indices.
    let entry = sole_entry(output.hspecs(), "S");
    assert_eq!(
        entry.hassert,
        and(
            nz(rel(HNumType::I64, HRelop::GtS, local(1), i64c(0))),
            teq(app("g", vec![local(0), local(2)]), local(0)),
        )
    );
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta {
            entry_arity: 1,
            visible_locs: vec![0, 1],
        })
    );
}

// ----- 15. aggregate values (leaf encoding) -------------------------------

/// The issue's acceptance shape: a compound `@` binds one guarded universal
/// slot per scalar leaf, and a constant-index read is that leaf's term.
#[test]
fn aggregate_uzumaki_binds_one_guarded_slot_per_leaf() {
    assert_eq!(
        obligation_of("", "forall { let a: [i32; 3] = @; assert(a[0] <= a[0]); }"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(rel(HNumType::I32, HRelop::LeS, local(0), local(0)))
        )
    );
}

/// A multi-rank scalar array enumerates row-major — the same order the
/// runtime unrolling walks — so `m[i][j]` is leaf `i * cols + j`.
#[test]
fn multi_rank_array_leaves_enumerate_row_major() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let m: [[i32; 2]; 2] = @; assert(m[1][0] > m[0][1]); }"
        ),
        imp(
            and(guard(0), and(guard(1), and(guard(2), guard(3)))),
            nz(gts(local(2), local(1)))
        )
    );
}

/// Struct leaves follow field-layout order (declaration order), each guarded
/// at its own width, and a 1-D scalar-array field contributes its elements in
/// place — the mixed chain `r.row[k]` lands on the right leaf.
#[test]
fn struct_uzumaki_leaves_follow_field_layout_order_and_widths() {
    let prelude = "struct Rec { lo: i32; wide: i64; row: [i32; 2]; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { let r: Rec = @; assert(r.wide > 0); assert(r.row[1] >= r.row[0]); }"
        ),
        imp(
            and(
                guard(0),
                and(hastype(local(1), HNumType::I64), and(guard(2), guard(3)))
            ),
            and(
                nz(rel(HNumType::I64, HRelop::GtS, local(1), i64c(0))),
                nz(rel(HNumType::I32, HRelop::GeS, local(3), local(2)))
            )
        )
    );
}

/// A compound parameter takes one slot and one guard per leaf, ahead of the
/// parameters declared after it, so slot numbers stay source-aligned.
#[test]
fn compound_parameter_binds_leaf_slots_before_later_parameters() {
    let source = "spec S { fn all_ge(a: [i32; 3], b: i32) forall { assert(a[0] >= b); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), and(guard(1), and(guard(2), guard(3)))),
            nz(rel(HNumType::I32, HRelop::GeS, local(0), local(3)))
        )
    );
}

/// An ignored compound parameter consumes and guards its leaf slots exactly
/// like a named one — uniformity keeps later slot numbers source-aligned.
#[test]
fn ignored_compound_parameter_still_consumes_and_guards_its_leaf_slots() {
    let source = "spec S { fn f(_: [i32; 2], b: i32) forall { assert(b > 0); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(2), i32c(0)))
        )
    );
}

/// A struct parameter leaf-expands like a struct `@`.
#[test]
fn struct_parameter_binds_leaf_slots() {
    let source = "\
struct Pt { x: i32; y: i32; }
spec S { fn f(p: Pt) forall { assert(p.x == p.y); } }
";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(and(guard(0), guard(1)), nz(eqs(local(0), local(1))))
    );
}

/// Three aggregate and scalar `@`s in one body number their slots by leaf, in
/// declaration order, across the boundaries between them: the array's three
/// elements, then the struct's `i32` and `i64` fields at their declared widths,
/// then the `bool` with its narrow domain bound.
///
/// This is the payload half of a pair. The compiled signature for the same body
/// is pinned by `aggregate_leaves_expand_in_layout_order` in
/// `crate::choice_lowering_tests`, which asserts a six-parameter choice suffix
/// in exactly this order. The two numberings agreeing here is a coincidence of
/// this body rather than a rule — a `@` nested inside a block costs a choice
/// parameter and binds a logical variable instead of a slot, so they diverge in
/// general and the payload must never be renumbered to follow the frame.
#[test]
fn mixed_aggregate_and_scalar_uzumaki_number_their_slots_by_leaf() {
    let prelude = "struct Pt { x: i32; y: i64; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { let a: [i32; 3] = @; let p: Pt = @; let b: bool = @; \
             assert(b || a[0] == 0 || p.x == 0); }"
        ),
        imp(
            and(
                guard(0),
                and(
                    guard(1),
                    and(
                        guard(2),
                        and(
                            guard(3),
                            and(
                                hastype(local(4), HNumType::I64),
                                and(guard(5), nz(ltu(local(5), i32c(2))))
                            )
                        )
                    )
                )
            ),
            or(
                or(nz(local(5)), nz(eqs(local(0), i32c(0)))),
                nz(eqs(local(3), i32c(0)))
            )
        )
    );
}

/// A cross-module struct type behaves exactly like an unqualified one: the
/// `lib::Pair` spelling resolves through the qualified-path lookup and
/// leaf-expands, both as a parameter and as a `@`.
#[test]
fn cross_module_struct_types_leaf_expand_like_unqualified_ones() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nspec S {\n  fn f(p: lib::Pair) forall {\n    assert(p.a == p.b);\n  }\n  fn g() forall {\n    let q: lib::Pair = @;\n    assert(q.b >= q.a);\n  }\n}\n",
        ),
        (vec!["lib"], "pub struct Pair { a: i32; b: i32; }\n"),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(
        obligation_named(&map, "S", "S.f"),
        imp(and(guard(0), guard(1)), nz(eqs(local(0), local(1))))
    );
    assert_eq!(
        obligation_named(&map, "S", "S.g"),
        imp(
            and(guard(0), guard(1)),
            nz(rel(HNumType::I32, HRelop::GeS, local(1), local(0)))
        )
    );
}

/// An aggregate `@` inside an `assume`/`exists` context binds one nested
/// `HA_ex` per leaf, levels in enumeration order.
#[test]
fn aggregate_uzumaki_in_an_exists_block_binds_nested_ex_binders() {
    let body = "forall { let n: i32 = @; exists { let a: [i32; 2] = @; assert(a[0] == n && a[1] == a[0]); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            exd(
                "i32",
                exd("i32", and(teq(lvar(1), local(0)), teq(lvar(0), lvar(1))))
            )
        )
    );
}

/// An array literal is a value tree: a constant-index read of it is the
/// element's own translated term.
#[test]
fn array_literal_elements_resolve_by_constant_index() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let v: [i32; 3] = [1, 2, 3]; assert(v[1] == 2); }"
        ),
        nz(eqs(i32c(2), i32c(2)))
    );
}

/// A repeated array literal is the value tree of its value copied into every
/// element, so any constant index reads the value's own term.
#[test]
fn array_repeat_elements_resolve_to_the_value() {
    assert_eq!(
        obligation_of("", "forall { let v: [i32; 4] = [7; 4]; assert(v[3] == 7); }"),
        nz(eqs(i32c(7), i32c(7)))
    );
    assert_eq!(
        obligation_of(
            "",
            "forall { let m: [[i32; 2]; 3] = [[1, 2]; 3]; assert(m[2][1] == 2); }"
        ),
        nz(eqs(i32c(2), i32c(2)))
    );
}

/// A struct literal's fields reorder from source order to field-layout order;
/// access is by name, so the reordering is unobservable.
#[test]
fn struct_literal_fields_resolve_by_name_across_reordering() {
    let prelude = "struct Pt { x: i32; y: i32; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { let p: Pt = Pt { y: 5, x: 4 }; assert(p.x < p.y); }"
        ),
        nz(lts(i32c(4), i32c(5)))
    );
}

/// Nested literals are part of the enclosing introduction and resolve through
/// constant-index chains.
#[test]
fn nested_array_literal_resolves_through_a_constant_chain() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let m: [[i32; 2]; 2] = [[1, 2], [3, 4]]; assert(m[1][0] == 3); }"
        ),
        nz(eqs(i32c(3), i32c(3)))
    );
}

/// A block-local `const` at an aggregate type binds a value tree like a pure
/// `let`.
#[test]
fn aggregate_const_binds_a_value_tree() {
    assert_eq!(
        obligation_of(
            "",
            "forall { const C: [i32; 2] = [7, 8]; assert(C[0] == 7); }"
        ),
        nz(eqs(i32c(7), i32c(7)))
    );
}

/// An aggregate copy (`let b: T = a;`) clones the bound value tree —
/// value-copy semantics make the pure inlining exact.
#[test]
fn aggregate_copy_clones_the_bound_value() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 2] = @; let b: [i32; 2] = a; assert(b[1] == a[1]); }"
        ),
        imp(and(guard(0), guard(1)), nz(eqs(local(1), local(1))))
    );
}

/// Aggregate `==` in assertion position is the leafwise conjunction of
/// per-leaf `term_eq`, in leaf enumeration order.
#[test]
fn aggregate_equality_is_a_leafwise_conjunction() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 2] = @; let b: [i32; 2] = @; assert(a == b); }"
        ),
        imp(
            and(guard(0), and(guard(1), and(guard(2), guard(3)))),
            and(teq(local(0), local(2)), teq(local(1), local(3)))
        )
    );
}

/// Aggregate `!=` is the De Morgan dual — a disjunction of negated per-leaf
/// equalities — and a negated `==` flips to the same shape.
#[test]
fn aggregate_inequality_and_negated_equality_are_the_leafwise_dual() {
    let expected = imp(
        and(guard(0), and(guard(1), and(guard(2), guard(3)))),
        or(not(teq(local(0), local(2))), not(teq(local(1), local(3)))),
    );
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 2] = @; let b: [i32; 2] = @; assert(a != b); }"
        ),
        expected
    );
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 2] = @; let b: [i32; 2] = @; assert(!(a == b)); }"
        ),
        expected
    );
}

/// An aggregate compared against a literal reads the literal's leaf terms.
#[test]
fn aggregate_equality_against_a_literal_uses_its_leaf_terms() {
    let prelude = "struct Pt { x: i32; y: i32; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { let p: Pt = @; assert(p == Pt { x: 1, y: 2 }); }"
        ),
        imp(
            and(guard(0), guard(1)),
            and(teq(local(0), i32c(1)), teq(local(1), i32c(2)))
        )
    );
}

/// Aggregate comparison in *term* position stays rejected: an aggregate is
/// not a term.
#[test]
fn aggregate_comparison_in_term_position_stays_rejected() {
    let src = "\
spec S { fn f() forall { let a: [i32; 2] = @; let b: [i32; 2] = @; let t: bool = a == b; assert(t); } }
";
    let e = err(src);
    assert!(e.contains("error[P004]"), "{e}");
}

/// A folded-constant in-range index resolves like a literal one.
#[test]
fn folded_constant_index_resolves_in_range() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 3] = @; const K: i32 = 2; assert(a[K] > 0); }"
        ),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(2), i32c(0)))
        )
    );
}

/// A folded-constant out-of-bounds index is `P014` — the same fact A037
/// states for the direct-literal spelling, at the path A037's pattern cannot
/// see.
#[test]
fn p014_rejects_a_folded_constant_out_of_bounds_index() {
    let src =
        "spec S { fn f() forall { let a: [i32; 3] = @; const K: i32 = 5; assert(a[K] > 0); } }";
    let e = err(src);
    assert!(e.contains("error[P014]"), "{e}");
    assert!(
        e.contains("array index 5 is out of bounds for array of length 3; valid indices are 0..3"),
        "{e}"
    );
}

/// An in-range unsigned constant index resolves too: reading the fold at the
/// index's own signedness must not cost the positive path.
#[test]
fn folded_unsigned_constant_index_resolves_in_range() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 3] = @; const K: u32 = 2; assert(a[K] > 0); }"
        ),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(2), i32c(0)))
        )
    );
}

/// `P014` names the index the source wrote. An unsigned constant rides in the
/// term language at its signed bit pattern, and reporting that pattern would
/// name a number found nowhere in the program.
#[test]
fn p014_names_an_unsigned_index_as_the_source_wrote_it() {
    let out_of_bounds = |declaration: &str| {
        err(&format!(
            "spec S {{ fn f() forall {{ let a: [i32; 3] = @; {declaration} \
             assert(a[K] > 0); }} }}"
        ))
    };
    // All ones at 32 bits, which reads back as `-1` when read signed.
    let max = out_of_bounds("const K: u32 = 4294967295;");
    assert!(max.contains("error[P014]"), "{max}");
    assert!(
        max.contains("array index 4294967295 is out of bounds for array of length 3"),
        "{max}"
    );
    // One past the signed maximum, where a signed reading shows as `i32::MIN`
    // instead — a different wrong number, so the two cases discriminate.
    let past_signed_max = out_of_bounds("const K: u32 = 2147483648;");
    assert!(
        past_signed_max.contains("array index 2147483648 is out of bounds for array of length 3"),
        "{past_signed_max}"
    );
    // The widest index a program can name still reports whole.
    let widest = out_of_bounds("const K: u64 = 18446744073709551615;");
    assert!(
        widest.contains("array index 18446744073709551615 is out of bounds for array of length 3"),
        "{widest}"
    );
    // An unsigned index small enough to read the same either way.
    let small = out_of_bounds("const K: u32 = 5;");
    assert!(
        small.contains("array index 5 is out of bounds for array of length 3"),
        "{small}"
    );
    // A signed index keeps reading signed.
    let signed = out_of_bounds("const K: i32 = 7;");
    assert!(
        signed.contains("array index 7 is out of bounds for array of length 3"),
        "{signed}"
    );
}

/// This harness runs no analysis, so a direct-literal OOB index (A037's case)
/// reaches the translator too; `P014` is the only guard on this path.
#[test]
fn p014_also_guards_the_direct_literal_spelling_on_no_analysis_paths() {
    let src = "spec S { fn f() forall { let a: [i32; 3] = @; assert(a[5] > 0); } }";
    let e = err(src);
    assert!(e.contains("error[P014]"), "{e}");
}

/// An index computed from constants is as statically certain as one written
/// out, so it is folded and reported the same way. Left symbolic it would be
/// defined by cases against a closed term nothing satisfies — an unprovable
/// goal in place of a diagnostic.
#[test]
fn p014_rejects_an_out_of_bounds_arithmetic_index() {
    let e = err("spec S { fn f() forall { let a: [i32; 2] = @; assert(a[1 + 1] == 0); } }");
    assert!(e.contains("error[P014]"), "{e}");
    assert!(
        e.contains("array index 2 is out of bounds for array of length 2; valid indices are 0..2"),
        "{e}"
    );
}

/// The same for arithmetic over a named constant, which A037 cannot see even
/// with analysis on.
#[test]
fn p014_rejects_an_out_of_bounds_index_computed_from_a_constant() {
    let e = err(
        "spec S { fn f() forall { let a: [i32; 2] = @; const K: i32 = 1; assert(a[K + 1] == 0); } }",
    );
    assert!(e.contains("error[P014]"), "{e}");
    assert!(
        e.contains("array index 2 is out of bounds for array of length 2; valid indices are 0..2"),
        "{e}"
    );
}

/// An in-range arithmetic index descends to its element like any other
/// constant — the fold must not cost the positive path a real term and hand
/// back a case split instead.
#[test]
fn an_in_range_arithmetic_index_descends_to_its_element() {
    assert_eq!(
        obligation_of("", "forall { let a: [i32; 3] = @; assert(a[0 + 1] > 0); }"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(1), i32c(0)))
        )
    );
}

/// Arithmetic at an unsigned index type folds at that type's own reading, so
/// an in-range result descends and an out-of-range one is named as the source
/// computes it.
#[test]
fn an_unsigned_arithmetic_index_folds_at_its_own_signedness() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: [i32; 3] = @; const K: u32 = 1; assert(a[K + 1] > 0); }"
        ),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(2), i32c(0)))
        )
    );
    let e = err(
        "spec S { fn f() forall { let a: [i32; 3] = @; const K: u32 = 2; \
         assert(a[K * 2] > 0); } }",
    );
    assert!(e.contains("error[P014]"), "{e}");
    assert!(
        e.contains("array index 4 is out of bounds for array of length 3"),
        "{e}"
    );
}

/// Arithmetic the source's own width would wrap is not folded: the symbolic
/// path carries that wrap faithfully, and guessing an unwrapped number would
/// name an index the program never computes.
#[test]
fn arithmetic_that_wraps_its_width_is_left_to_the_case_split() {
    let source = "forall { let a: [i32; 2] = @; const K: u32 = 4294967295; \
                  assert(a[K + 1] == a[0]); }";
    // `K + 1` wraps to `0` at `u32`, which is in range — so no `P014`, and the
    // index is defined by cases over a closed term the assertion language
    // evaluates at the same width.
    let obligation = obligation_of("", source);
    let index = bin(HNumType::I32, HBinop::Add, i32c(-1), i32c(1));
    let definition = element_def(&index, &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation,
        imp(
            and(guard(0), guard(1)),
            ex(and(definition, nz(eqs(lvar(0), local(0)))))
        )
    );
}

/// An operation with no reading as a number stays unfolded rather than being
/// guessed at: a bitwise operator names a bit pattern, not a number the fold
/// could resolve to an element. A division by zero never arrives here to be
/// folded — the type checker rejects it — so the fold's guard against it is
/// defensive only.
#[test]
fn an_undecidable_index_operation_is_left_to_the_case_split() {
    let shift = obligation_of(
        "",
        "forall { let a: [i32; 2] = @; assert(a[1 << 1] == a[0]); }",
    );
    let index = bin(HNumType::I32, HBinop::Shl, i32c(1), i32c(1));
    assert_eq!(
        shift,
        imp(
            and(guard(0), guard(1)),
            ex(and(
                element_def(&index, &lvar(0), &[local(0), local(1)]),
                nz(eqs(lvar(0), local(0)))
            ))
        )
    );
}

// ----- 15a. the cumulative leaf budget (P013) ----------------------------

/// A single introduction past the cap is `P013`, reported from the type
/// before anything is materialized.
#[test]
fn p013_rejects_a_single_oversized_uzumaki() {
    let src = "spec S { fn f() forall { let big: [i32; 65] = @; assert(big[0] > 0); } }";
    let e = err(src);
    assert!(e.contains("error[P013]"), "{e}");
    assert!(
        e.contains(
            "uzumaki (@) over compound type `[i32; 65]` quantifies 65 scalar leaves, and this \
             specification already holds 0 of the 64 one function may hold"
        ),
        "{e}"
    );
}

/// The budget is a per-function running total: introductions each under the
/// cap still cross it together, and the report lands on the crossing
/// introduction with the cumulative context — never on the encoder backstop.
#[test]
fn p013_reports_the_crossing_introduction_cumulatively() {
    let src = "spec S { fn f(a: [i32; 40], b: [i32; 40]) forall { assert(a[0] == b[0]); } }";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(
        diagnostics.len(),
        1,
        "the sentinel keeps later reads silent: {diagnostics:?}"
    );
    assert!(diagnostics[0].contains("error[P013]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "parameter `b` of type `[i32; 40]` contributes 40 scalar leaves, and this \
             specification already holds 40 of the 64 one function may hold"
        ),
        "{diagnostics:?}"
    );
}

/// A literal introduction counts against the same budget, with its own
/// remedy wording — and its own reason: a literal's leaves are constants, so
/// the message names the nesting they cost rather than the quantified
/// variables and typing guards they never create.
#[test]
fn p013_counts_literal_introductions_against_the_same_budget() {
    let src = "\
spec S { fn f() forall { let a: [i32; 60] = @; let v: [i32; 8] = [1, 2, 3, 4, 5, 6, 7, 8]; assert(v[0] == a[0]); } }
";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P013]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "this `[i32; 8]` literal has 8 scalar leaves, and this specification already \
             holds 60 of the 64 one function may hold: each leaf becomes a term of its \
             own, a comparison against the value nests one conjunct per leaf, and the \
             assertion encoding caps how deeply one obligation may nest; build a smaller \
             value, or state the property over the elements it reads"
        ),
        "{diagnostics:?}"
    );
    assert!(
        !diagnostics[0].contains("quantified variable"),
        "a literal's leaves bind no variables: {diagnostics:?}"
    );
}

/// Through the whole code generator, a budget overrun is the named `P013`
/// rejection, never the encoder's `HspecTreeTooDeep` backstop — the failure
/// the cumulative cap exists to preempt.
#[test]
fn budget_overrun_never_reaches_the_encoder_backstop() {
    let source = "spec S { fn f(a: [i32; 64], b: [i32; 64], c: [i32; 64], d: [i32; 64]) \
                  forall { assert(a[0] == b[0]); } }"
        .to_string();
    let err = proof_codegen(source).expect_err("an over-budget spec must fail code generation");
    match err {
        CodegenError::UntranslatableSpec(details) => {
            assert!(details.contains("error[P013]"), "{details}");
        }
        other => panic!("expected UntranslatableSpec carrying P013, got: {other:?}"),
    }
}

/// Exactly the cap in one function still translates — the budget bounds the
/// guard chain, and 64 guards fit the encoder with room for the claim.
#[test]
fn a_full_budget_introduction_still_translates() {
    let source = "spec S { fn f(a: [i32; 64]) forall { assert(a[0] == a[63]); } }".to_string();
    let size = proof_codegen(source)
        .expect("a spec at exactly the leaf budget must survive the whole code generator");
    assert!(size > 0, "code generation produced an empty module");
}

// ----- 15b. sentinels, out-of-surface shapes, kept rejections -------------

/// One rejected aggregate yields exactly one diagnostic: every later read of
/// the sentinel resolves silently instead of cascading into further errors.
#[test]
fn a_rejected_aggregate_is_reported_exactly_once() {
    let src = "\
struct P { x: i32; }
spec S { fn f() forall { let ps: [P; 2] = @; assert(ps[0].x > 0 && ps[1].x > 0); } }
";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(
        diagnostics.len(),
        1,
        "the sentinel must keep reads of a rejected aggregate silent: {diagnostics:?}"
    );
    assert!(diagnostics[0].contains("error[P008]"), "{diagnostics:?}");
}

/// The same one-mistake-one-message discipline for an out-of-surface
/// parameter.
#[test]
fn a_rejected_parameter_is_reported_exactly_once() {
    let src = "\
struct P { x: i32; }
spec S { fn f(ps: [P; 2]) forall { assert(ps[0].x == 1); } }
";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P004]"), "{diagnostics:?}");
}

/// A struct containing a struct field is out of the surface on every path —
/// `@` (P008) and parameter (P004) — the boundary A027 draws for the
/// executable unrolling.
#[test]
fn struct_in_struct_stays_rejected_on_every_path() {
    let prelude = "struct In { v: i32; }\nstruct Out { a: In; }\n";
    let via_uzumaki = err(&format!(
        "{prelude}spec S {{ fn f() forall {{ let o: Out = @; assert(o.a.v > 0); }} }}"
    ));
    assert!(via_uzumaki.contains("error[P008]"), "{via_uzumaki}");
    let via_parameter = err(&format!(
        "{prelude}spec S {{ fn f(o: Out) forall {{ assert(o.a.v > 0); }} }}"
    ));
    assert!(via_parameter.contains("error[P004]"), "{via_parameter}");
}

/// The `::`-qualified spelling of a struct is rejected exactly like the
/// unqualified spelling of the same struct: an out-of-surface `@` is `P008`
/// under both, because one spelling-total classifier answers for every way a
/// struct type can be named. A partial classifier here would hand the
/// cross-module spelling the `P004` the byte-identical single-file shape does
/// not get.
#[test]
fn a_qualified_struct_uzumaki_is_rejected_like_the_unqualified_one() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use geom;\nspec S {\n  fn f() forall {\n    let o: geom::Outer = @;\n    \
             assert(o.a.v > 0);\n  }\n}\n",
        ),
        (
            vec!["geom"],
            "pub struct In { v: i32; }\npub struct Outer { a: In; }\n",
        ),
    ]);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P008]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "uzumaki (@) over compound type `geom::Outer` quantifies a shape the assertion \
             encoding cannot take apart"
        ),
        "{diagnostics:?}"
    );
}

/// The call-argument spelling of a compound reachability choice classifies the
/// same way as the `let` spelling, for every way a struct type can be named.
/// The two sites read the type from different places — the `let` from its
/// declaration, the argument from the checker's record for the `@` — so a
/// classifier that agreed only on the unqualified spelling would hand the
/// cross-module one the term-surface `P004` instead of the reachability `P008`.
#[test]
fn a_qualified_struct_argument_uzumaki_in_a_reach_body_is_rejected_like_the_let_form() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use geom;\nfn take(o: geom::Outer) -> i32 { return o.a.v; }\nspec S {\n  \
             fn f() exists {\n    assert(take(@) == 0);\n  }\n}\n",
        ),
        (
            vec!["geom"],
            "pub struct In { v: i32; }\npub struct Outer { a: In; }\n",
        ),
    ]);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P008]"), "{diagnostics:?}");
    // The rendered type is pinned, not just the code: the two sites read the
    // type from different places, so a classifier that agreed on the code
    // while the argument form rendered a bare `Outer` would still be two
    // messages for one mistake.
    assert!(
        diagnostics[0].contains(
            "uzumaki (@) over compound type `geom::Outer` cannot be a reachability choice"
        ),
        "{diagnostics:?}"
    );
}

/// An out-of-surface declared type keeps its right-hand side's own `P002`:
/// the aggregate binding translates the literal as a term, and a literal has
/// no term encoding. Both bindings that take that path — the `let` and the
/// block-local `const` — are pinned, because routing either shape-miss
/// through the non-scalar diagnostic would silently downgrade the message to
/// `P004` with the rest of the suite still green.
#[test]
fn an_out_of_surface_literal_keeps_the_pre_existing_p002() {
    let one_p002 = |binding: &str| {
        let src = format!(
            "struct P {{ x: i32; }}\nspec S {{ fn f() forall {{ {binding} \
             assert(ps[0].x == 1); }} }}\n"
        );
        let ctx = type_check(&src);
        let (_, diagnostics) = translate(&ctx);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(diagnostics[0].contains("error[P002]"), "{diagnostics:?}");
        assert!(
            diagnostics[0].contains(
                "an array literal has no encoding in the verification assertion language"
            ),
            "{diagnostics:?}"
        );
    };
    one_p002("let ps: [P; 2] = [P { x: 1 }, P { x: 2 }];");
    one_p002("const ps: [P; 2] = [P { x: 1 }, P { x: 2 }];");
}

/// A repeat of an out-of-surface element type takes the same path as a list
/// and names itself in the same `P002`.
#[test]
fn an_out_of_surface_repeat_keeps_the_p002() {
    let src = "struct P { x: i32; }\nspec S { fn f() forall { let ps: [P; 2] = [P { x: 1 }; 2]; \
               assert(ps[0].x == 1); } }\n";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P002]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "a repeated array literal has no encoding in the verification assertion language"
        ),
        "{diagnostics:?}"
    );
}

/// The other way an out-of-surface literal is reached — as an operand of an
/// aggregate comparison, where no declared type screens it first — states the
/// shape restriction rather than borrowing the shared no-encoding template. A
/// literal of a supported shape encodes now, so "has no encoding" would name a
/// rule the language dropped, and the template's "move the logic into an
/// executable helper" remedy dead-ends on a compound result.
#[test]
fn an_out_of_surface_literal_operand_states_the_shape_restriction() {
    let src = "\
struct P { x: i32; }
spec S { fn f(a: [P; 2]) forall { assert(a == [P { x: 1 }, P { x: 2 }]); } }
";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    // Two independent mistakes, two messages: `P004` for the out-of-surface
    // parameter and `P002` for the literal. The count is the assertion that
    // matters — this is the one body exercising the sentinel discipline with
    // two mistakes at once, so a parameter that started cascading into the
    // comparison would show up here as a third message and nowhere else.
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    let joined = diagnostics.join("\n");
    assert!(joined.contains("error[P004]"), "{joined}");
    assert!(joined.contains("error[P002]"), "{joined}");
    assert!(
        joined.contains("an array literal of this shape has no assertion encoding")
            && joined.contains("build the components you need as separate values"),
        "{joined}"
    );
}

/// A struct with a multidimensional-array field is out of the surface too
/// (A027 permits only 1-D scalar-array fields).
#[test]
fn struct_with_multidim_array_field_stays_rejected() {
    let src = "\
struct M { g: [[i32; 2]; 2]; }
spec S { fn f(m: M) forall { assert(m.g[0][0] > 0); } }
";
    let e = err(src);
    assert!(e.contains("error[P004]"), "{e}");
}

/// A field-less struct type-checks (A045 rejects it only under analysis, and
/// this harness runs none), and an empty leaf list would silently ⊤-collapse
/// an introduction — so the zero-leaf shape is classified out of the surface
/// and keeps the pre-existing rejections instead.
#[test]
fn a_zero_leaf_struct_is_out_of_the_surface_on_every_path() {
    let prelude = "struct E { }\n";
    let via_parameter = err(&format!(
        "{prelude}spec S {{ fn f(e: E) forall {{ let n: i32 = @; assert(n > 0); }} }}"
    ));
    assert!(via_parameter.contains("error[P004]"), "{via_parameter}");
    let via_uzumaki = err(&format!(
        "{prelude}spec S {{ fn f() forall {{ let e: E = @; let n: i32 = @; assert(n > 0); }} }}"
    ));
    assert!(via_uzumaki.contains("error[P008]"), "{via_uzumaki}");
}

/// A zero-length array never reaches the translator at all: the type checker
/// rejects the type, which is what keeps the other zero-leaf spelling
/// unreachable.
#[test]
fn a_zero_length_array_is_rejected_by_the_type_checker() {
    let parsed = inference_parser::parse("spec S { fn f(a: [i32; 0]) forall { assert(1 > 0); } }");
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert!(
        TypeCheckerBuilder::build_typed_context(parsed.arena).is_err(),
        "a zero-length array type must be rejected before translation"
    );
}

/// Reachability mode keeps both rejections: a compound parameter stays
/// `P004` and a compound `@` stays `P008` (reachability wording). The
/// parameter rejection is load-bearing alignment, not conservatism: the
/// downstream judgment reads the k-th choice at frame slot `entry_arity + k`,
/// so every declared parameter must keep costing exactly one payload slot —
/// leaf expansion would misalign every choice after it.
#[test]
fn reach_mode_keeps_compound_parameter_and_uzumaki_rejections() {
    let param =
        err("spec S { fn f(a: [i32; 2], x: i32) exists { let c: i32 = @; assert(x == c); } }");
    assert!(param.contains("error[P004]"), "{param}");
    assert!(
        param.contains(
            "parameter `a` of type `[i32; 2]` cannot appear in an `exists`-quantified spec \
             function"
        ) && param.contains("is one pointer local"),
        "the reach-mode P004 must name the quantifier, since the same declaration \
         leaf-expands in a `forall` body: {param}"
    );

    let uzumaki = err("spec S { fn f(x: i32) exists { let a: [i32; 2] = @; assert(x > 0); } }");
    assert!(uzumaki.contains("error[P008]"), "{uzumaki}");
    assert!(
        uzumaki.contains("cannot be a reachability choice"),
        "the reachability P008 wording must stay unchanged: {uzumaki}"
    );
}

/// A `@` bound after a compound parameter takes the next slot past the
/// parameter's leaves — source alignment holds across the expansion.
#[test]
fn uzumaki_after_a_compound_parameter_takes_the_next_leaf_slot() {
    let source = "spec S { fn f(a: [i32; 2]) forall { let n: i32 = @; assert(n > a[1]); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(gts(local(2), local(1)))
        )
    );
}

/// A short-circuit witness inside a literal element scopes over the rest of
/// the block through the same `scoped_over_rest` path a pure `let`'s witness
/// takes: the binder wraps everything that can read the bound aggregate, and
/// the slot guards pending at the binding drain around it.
#[test]
fn witness_inside_a_literal_element_scopes_over_the_rest() {
    let body = "forall { let p: bool = @; let q: bool = @; \
                let flags: [bool; 2] = [p && q, p]; assert(flags[0] == flags[1]); }";
    let witness_def = or(
        and(nz(local(0)), teq(lvar(0), local(1))),
        and(eqz(local(0)), teq(lvar(0), i32c(0))),
    );
    assert_eq!(
        obligation_of("", body),
        imp(
            guards_of(&[("bool", 0), ("bool", 1)]),
            ex(and(witness_def, nz(eqs(lvar(0), local(0)))))
        )
    );
}

// ----- 15c. non-constant index access (bounded iteration) -----------------

fn ltu(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::LtU, l, r)
}

/// The constraint a non-constant index pins its element with: the unsigned
/// range bound as the *first* conjunct, then one implication per element.
/// Built independently of the pass, so a change to either half shows up as a
/// tree mismatch rather than as a silently different obligation.
fn element_def(index: &HTerm, witness: &HTerm, leaves: &[HTerm]) -> HAssert {
    let extent = i32::try_from(leaves.len()).expect("test extents are small");
    let cases = leaves
        .iter()
        .enumerate()
        .rev()
        .fold(HAssert::True, |acc, (case, leaf)| {
            let case = i32::try_from(case).expect("test extents are small");
            HAssert::and(
                imp(
                    teq(index.clone(), i32c(case)),
                    teq(witness.clone(), leaf.clone()),
                ),
                acc,
            )
        });
    and(nz(ltu(index.clone(), i32c(extent))), cases)
}

/// A non-constant index binds one witness for the element, defined by the
/// index's unsigned range and one case per element of the array.
#[test]
fn a_non_constant_index_pins_its_element_by_cases() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; assert(a[i] > 0); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// The range bound leads the definition. A reader of a failing goal meets the
/// condition under which the element is defined before the case analysis that
/// says which element it is, so the ordering is pinned on its own rather than
/// only inside a whole-tree compare.
#[test]
fn the_range_bound_is_the_first_conjunct_of_the_definition() {
    let body = "forall { let a: [i32; 3] = @; let i: i32 = @; assert(a[i] > 0); }";
    let HAssert::Imp(_, consequent) = obligation_of("", body) else {
        panic!("a body with slot guards states them as an antecedent");
    };
    let HAssert::Ex(atom) = *consequent else {
        panic!("a non-constant index binds a witness");
    };
    let HAssert::And(definition, _) = *atom else {
        panic!("the witness definition is conjoined with the claim");
    };
    let HAssert::And(range, _) = *definition else {
        panic!("the definition is the range bound and the case split");
    };
    assert_eq!(*range, nz(ltu(local(3), i32c(3))));
}

/// The issue's bounded-iteration acceptance shape, end to end through the
/// translator: an array `@`, an index `@`, a range `assume`, and a claim about
/// the element at that index. Each of the two reads binds its own witness,
/// both pinned to the same element.
#[test]
fn the_bounded_iteration_idiom_translates() {
    let body = "forall { let a: [i32; 3] = @; let i: i32 = @; \
                assume { assert(0 <= i && i < 3); } assert(a[i] == a[i]); }";
    let leaves = [local(0), local(1), local(2)];
    // Both witnesses read as de Bruijn index 0 inside their own binder.
    let definition = || element_def(&local(3), &lvar(0), &leaves);
    let filter = and(
        nz(rel(HNumType::I32, HRelop::LeS, i32c(0), local(3))),
        nz(lts(local(3), i32c(3))),
    );
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(guard(1), and(guard(2), and(guard(3), filter)))
            ),
            ex(and(
                definition(),
                ex(and(definition(), nz(eqs(lvar(1), lvar(0)))))
            ))
        )
    );
}

/// Constant steps of a chain descend eagerly, so `m[1][j]` splits over the
/// already-selected row alone — one case per element of that row, not per
/// element of the matrix.
#[test]
fn constant_steps_descend_before_the_non_constant_one() {
    let body = "forall { let m: [[i32; 2]; 2] = @; let j: i32 = @; assert(m[1][j] > 0); }";
    let definition = element_def(&local(4), &lvar(0), &[local(2), local(3)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(guard(1), and(guard(2), and(guard(3), guard(4))))
            ),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// A constant step *after* the non-constant one applies inside the split:
/// `m[i][0]` is one case per row, each case naming that row's first element —
/// not a split whose result is indexed again.
#[test]
fn a_constant_step_after_the_non_constant_one_applies_inside_the_split() {
    let body = "forall { let m: [[i32; 2]; 2] = @; let i: i32 = @; assert(m[i][0] > 0); }";
    let definition = element_def(&local(4), &lvar(0), &[local(0), local(2)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(guard(1), and(guard(2), and(guard(3), guard(4))))
            ),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// A struct field selects the array before the index splits it.
#[test]
fn a_field_step_precedes_the_non_constant_index() {
    let prelude = "struct Rec { lo: i32; row: [i32; 2]; }";
    let body = "forall { let r: Rec = @; let k: i32 = @; assert(r.row[k] > 0); }";
    let definition = element_def(&local(3), &lvar(0), &[local(1), local(2)]);
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            and(guard(0), and(guard(1), and(guard(2), guard(3)))),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// A literal's elements are constants, and a non-constant index over them
/// splits on those constants — the encoding does not care where a leaf came
/// from.
#[test]
fn a_non_constant_index_reads_a_literal_by_cases() {
    let body = "forall { let v: [i32; 2] = [7, 8]; let i: i32 = @; assert(v[i] > 0); }";
    let definition = element_def(&local(0), &lvar(0), &[i32c(7), i32c(8)]);
    assert_eq!(
        obligation_of("", body),
        imp(guard(0), ex(and(definition, nz(gts(lvar(0), i32c(0))))))
    );
}

/// Two non-constant indices in one chain are rejected: the split would be the
/// product of the two extents, and one obligation carries one split per chain.
#[test]
fn two_non_constant_indices_in_one_chain_are_rejected() {
    let src = "spec S { fn f() forall { let m: [[i32; 2]; 2] = @; let i: i32 = @; \
               let j: i32 = @; assert(m[i][j] > 0); } }";
    let e = err(src);
    assert!(e.contains("error[P002]"), "{e}");
    assert!(
        e.contains(
            "an access chain with more than one non-constant index has no assertion encoding: \
             each non-constant index defines the element by cases, and one obligation supports \
             one such case split per chain; make all but one index constant, or assert over the \
             constant-index elements directly"
        ),
        "{e}"
    );
}

/// A chain that ends on an aggregate is rejected with its own message: a case
/// split pins one value, and an aggregate element would need one binder per
/// leaf of the selected sub-tree. The remedy names the shape that works, since
/// indexing itself does encode and moving the access into a helper would only
/// meet `P004` on the aggregate argument.
#[test]
fn a_non_constant_index_onto_an_aggregate_is_rejected() {
    let src = "spec S { fn f() forall { let m: [[i32; 2]; 2] = @; let i: i32 = @; \
               let row: [i32; 2] = m[i]; assert(row[0] > 0); } }";
    let e = err(src);
    assert!(e.contains("error[P002]"), "{e}");
    assert!(
        e.contains(
            "an access chain whose non-constant index selects an aggregate has no assertion \
             encoding: only a scalar leaf can be named by cases, and every candidate element here \
             would itself be an aggregate — there is no single term to define; index through to a \
             scalar (`m[i][0]`), or make the index constant"
        ),
        "{e}"
    );
}

/// The constraint rides into the arm that evaluates the access, exactly like
/// any other witness constraint: in the right operand of `&&` it joins the
/// conjunct the source only evaluates when the left one holds.
#[test]
fn a_non_constant_index_in_a_conjunction_rides_into_its_arm() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; assert(i == 0 && a[i] > 0); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(
                nz(eqs(local(2), i32c(0))),
                and(definition, nz(gts(lvar(0), i32c(0))))
            ))
        )
    );
}

/// The same in the right operand of `||`, where the arm is the one the source
/// reaches only when the left disjunct fails.
#[test]
fn a_non_constant_index_in_a_disjunction_rides_into_its_arm() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; assert(i > 1 || a[i] > 0); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(or(
                nz(gts(local(2), i32c(1))),
                and(definition, nz(gts(lvar(0), i32c(0))))
            ))
        )
    );
}

/// In falsiness position the same movement happens through the De Morgan
/// dual: negating `x || a[i] > 0` puts the access in the second conjunct.
#[test]
fn a_non_constant_index_moves_with_its_arm_in_falsiness_position() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; assert(!(i > 1 || a[i] > 0)); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(
                eqz(gts(local(2), i32c(1))),
                and(definition, eqz(gts(lvar(0), i32c(0))))
            ))
        )
    );
}

/// In *both* polarities the definition is **conjoined** with the claim, never
/// made its antecedent. That is what makes an out-of-range index refute the
/// atom rather than discharge it vacuously: the range bound is demanded
/// alongside the claim, so no index outside `0..N` satisfies the existential.
/// The element is defined only where it exists — a definedness rule, not a
/// mirror of any runtime check.
#[test]
fn an_out_of_range_index_refutes_the_atom_in_both_polarities() {
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    let claim_shape = |source_assert: &str, claim: HAssert| {
        let body = format!("forall {{ let a: [i32; 2] = @; let i: i32 = @; {source_assert} }}");
        assert_eq!(
            obligation_of("", &body),
            imp(
                and(guard(0), and(guard(1), guard(2))),
                ex(and(definition.clone(), claim))
            )
        );
    };
    claim_shape("assert(a[i] > 0);", nz(gts(lvar(0), i32c(0))));
    claim_shape("assert(!(a[i] > 0));", eqz(gts(lvar(0), i32c(0))));
}

/// Inside an `assume` block the access translates the same way; the block's
/// existential statement semantics change what the atom becomes, not how the
/// element is defined.
#[test]
fn a_non_constant_index_under_assume_keeps_its_definition() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; \
                assume { assert(a[i] > 0); } assert(i >= 0); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(
                    guard(1),
                    and(guard(2), ex(and(definition, nz(gts(lvar(0), i32c(0))))))
                )
            ),
            nz(rel(HNumType::I32, HRelop::GeS, local(2), i32c(0)))
        )
    );
}

/// An element that divides has no value where its divisor is zero, and neither
/// has one read at an index that divides, so inside an `assume` it cannot be
/// named by a definition of its own: the assumption would exclude that input.
/// Outside one, or read before it, it is accepted, and so is a constant index,
/// which names nothing. A division that cannot trap is no reason to refuse.
#[test]
fn a_non_constant_index_under_assume_refuses_an_element_that_can_trap() {
    let diagnostics = |body: &str| {
        let source = format!("spec S {{\n  fn f() {body}\n}}\n");
        translate(&type_check(&source)).1
    };
    for body in [
        "forall { let n: i32 = @; let d: i32 = @; let i: u32 = @; \
         assume { assert([n / d, 1][i] > 0); } assert(n > 0); }",
        "forall { let n: i32 = @; let d: i32 = @; let i: u32 = @; let a: [i32; 2] = [1, n % d]; \
         assume { assert(a[i] > 0); } assert(n > 0); }",
        "forall { let n: u32 = @; let d: u32 = @; let i: u32 = @; \
         let a: [u128; 2] = [(n / d) as u128, 1]; \
         assume { assert(a[i] > 0); } assert(n > 0); }",
        // The index divides, into elements that always exist.
        "forall { let n: u32 = @; let d: u32 = @; let a: [i32; 2] = @; \
         assume { assert(a[n / d] > 0); } assert(n > 0); }",
        "forall { let n: i32 = @; let d: i32 = @; let a: [i32; 2] = @; \
         assume { assert(a[n % d + 1] > 0); } assert(n > 0); }",
        "forall { let n: u32 = @; let d: u32 = @; let a: [u128; 2] = @; \
         assume { assert(a[n / d] > 0); } assert(n > 0); }",
        // The smallest `i32` has no quotient by -1.
        "forall { let n: i32 = @; let a: [i32; 2] = @; \
         assume { assert(a[n / -1] > 0); } assert(n > 0); }",
    ] {
        let refused = diagnostics(body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(
            refused[0].contains("error[P002]: an element read at a non-constant index has no \
                                 encoding inside an assumption"),
            "{body}: {refused:?}"
        );
    }
    for body in [
        "forall { let n: i32 = @; let d: i32 = @; let i: u32 = @; let a: [i32; 2] = [n / d, 1]; \
         assert(a[i] > 0); }",
        "forall { let n: i32 = @; let d: i32 = @; let i: u32 = @; let a: [i32; 2] = [n / d, 1]; \
         let v: i32 = a[i]; assume { assert(v > 0); } assert(n > 0); }",
        "forall { let n: i32 = @; let d: i32 = @; let a: [i32; 2] = [n / d, 1]; \
         assume { assert(a[0] > 0); } assert(n > 0); }",
        "forall { let n: i32 = @; let d: i32 = @; let i: u32 = @; let a: [i32; 2] = [n + d, 1]; \
         assume { assert(a[i] > 0); } assert(n > 0); }",
        // No division by these constants traps, in the index or in an element.
        "forall { let i: u32 = @; let a: [i32; 2] = @; \
         assume { assert(a[i % 2] > 0); } assert(i > 0); }",
        "forall { let lo: u32 = @; let hi: u32 = @; let a: [u128; 4] = @; \
         assume { assert(a[(lo + hi) / 2] > 0); } assert(lo > 0); }",
        "forall { let n: i64 = @; let i: u32 = @; let a: [i64; 2] = [n / -3, n % 7]; \
         assume { assert(a[i] > 0); } assert(n > 0); }",
        "forall { let k: u8 = @; let a: [i32; 2] = @; \
         assume { assert(a[k % 2] > 0); } assert(k > 0); }",
    ] {
        assert_eq!(diagnostics(body), [""; 0], "{body}");
    }
}

/// A pure `let` of an element scopes the witness over the rest of the block,
/// where the inlined term is read — the `scoped_over_rest` path a
/// short-circuit witness already takes.
#[test]
fn an_element_bound_by_a_pure_let_scopes_over_the_rest() {
    let body = "forall { let a: [i32; 2] = @; let i: i32 = @; let x: i32 = a[i]; \
                assert(x > 0); }";
    let definition = element_def(&local(2), &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// In an existential context the leaves are logical variables rather than
/// slots, and the element's own binder takes the level past them.
#[test]
fn a_non_constant_index_in_an_exists_block_splits_over_lvar_leaves() {
    let body = "forall { let n: i32 = @; exists { let a: [i32; 2] = @; let i: i32 = @; \
                assert(a[i] == n); } }";
    // Inside the four binders the array's leaves read as indices 3 and 2, the
    // index variable as 1, and the element's own witness as 0.
    let definition = element_def(&lvar(1), &lvar(0), &[lvar(3), lvar(2)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            exd(
                "i32",
                exd(
                    "i32",
                    exd("i32", ex(and(definition, teq(lvar(0), local(0)))))
                )
            )
        )
    );
}

/// The index's own numeric class carries into the range bound and the case
/// equalities, so a wider index type stays well-typed. (Analysis rule A019
/// rejects a 64-bit index before this in a real build; this harness runs no
/// analysis, which is exactly why the translator must still be total here.)
#[test]
fn the_index_class_carries_into_the_range_bound() {
    let body = "forall { let a: [i32; 2] = @; let i: i64 = @; assert(a[i] > 0); }";
    let index = || local(2);
    let definition = and(
        nz(rel(HNumType::I64, HRelop::LtU, index(), i64c(2))),
        HAssert::and(
            imp(teq(index(), i64c(0)), teq(lvar(0), local(0))),
            imp(teq(index(), i64c(1)), teq(lvar(0), local(1))),
        ),
    );
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), hastype(local(2), HNumType::I64))),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// An index carries its own signedness into the comparison the source writes,
/// while the element's range bound is unsigned whatever the index type is.
///
/// Nothing downstream can catch a wrong choice here: the type guard records
/// only the width, so `u32` and `i32` indices are indistinguishable in the
/// payload apart from these operator spellings, and the range reasoning is
/// sound only when the source comparison and the range bound agree about which
/// values are in range.
#[test]
fn an_index_comparison_carries_the_index_types_signedness() {
    let unsigned = obligation_of(
        "",
        "forall { let a: [i32; 2] = @; let i: u32 = @; assert(i > 1 || a[i] > 0); }",
    );
    let signed = obligation_of(
        "",
        "forall { let a: [i32; 2] = @; let i: i32 = @; assert(i > 1 || a[i] > 0); }",
    );
    let element = |guard_of_index: HTerm| {
        ex(HAssert::or(
            nz(guard_of_index),
            and(
                element_def(&local(2), &lvar(0), &[local(0), local(1)]),
                nz(gts(lvar(0), i32c(0))),
            ),
        ))
    };
    assert_eq!(
        unsigned,
        imp(
            and(guard(0), and(guard(1), guard(2))),
            element(rel(HNumType::I32, HRelop::GtU, local(2), i32c(1)))
        )
    );
    assert_eq!(
        signed,
        imp(
            and(guard(0), and(guard(1), guard(2))),
            element(gts(local(2), i32c(1)))
        )
    );
}

/// A non-constant index over an aggregate reachability mode already rejected
/// adds no second message: the sentinel swallows the read, so one mistake
/// still yields one diagnostic.
#[test]
fn a_non_constant_index_on_a_rejected_aggregate_stays_silent() {
    let src = "spec S { fn f(x: i32) exists { let a: [i32; 2] = @; let i: i32 = @; \
               assert(a[i] == x); } }";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(
        diagnostics.len(),
        1,
        "only the rejected compound `@` may be reported: {diagnostics:?}"
    );
    assert!(diagnostics[0].contains("error[P008]"), "{diagnostics:?}");
}

// ----- 15d. non-constant index in a reachability body (P016) --------------

/// The shape `P016` exists for: an index read from an *entry* parameter of an
/// `exists`-quantified function. Code generation guards the access with a
/// trap, and the reachability judgment fixes the entry vector before letting
/// the choices range — so at `i = 2` every choice traps, the observation set
/// is empty, and the obligation is **false** rather than restricted to the
/// entries whose index is in range. The Rocq gate admits open proofs, so it
/// would ship such an obligation green.
#[test]
fn p016_rejects_an_entry_derived_index_in_an_exists_body() {
    let e = err("spec S { fn f(i: i32) exists { let a: [i32; 2] = [1, 2]; assert(a[i] == 1); } }");
    assert!(e.contains("error[P016]"), "{e}");
    assert!(
        e.contains(
            "a non-constant array index has no place in an `exists`-quantified spec function"
        ),
        "{e}"
    );
    assert!(
        e.contains("makes the claim false rather than narrowing it to the entries it admits"),
        "{e}"
    );
    // The remedy, without which the diagnostic only names the problem — and the
    // route it must not offer. A retained body really does call executable
    // functions, and the reachability judgment reduces the whole activation,
    // callee frames included, so an entry-derived index one call deep reaches
    // the same trap and empties the same observation set. A remedy naming that
    // route would send the author into the failure this rule exists to prevent,
    // to a site the rule is lexical enough that it cannot see.
    assert!(
        e.contains(
            "make the index constant, or move the access into a `forall`-bodied spec function, \
             whose body no judgment reduces"
        ),
        "{e}"
    );
    assert!(
        e.contains(
            "moving it into an executable function this body calls does not escape the trap, \
             because the judgment reduces the whole activation, the callee included"
        ),
        "{e}"
    );
}

/// A `unique` body names its own quantifier. Its judgment demands a *singleton*
/// observation set per entry, which a trapping entry empties exactly as it
/// empties an `exists` one.
#[test]
fn p016_rejects_an_entry_derived_index_in_a_unique_body() {
    let e = err(
        "spec S { fn f(i: i32) unique { let a: [i32; 2] = [1, 2]; let n: i32 = @; \
         assert(a[i] == n); } }",
    );
    assert!(e.contains("error[P016]"), "{e}");
    assert!(
        e.contains("has no place in a `unique`-quantified spec function"),
        "{e}"
    );
}

/// The rule reads the index, not where its value came from. A choice-derived
/// index cannot by itself falsify the obligation — a trapping choice is simply
/// not the witness — but scoping the rejection to entry-derived indices would
/// make the reach of a diagnostic a dataflow question a reader cannot settle
/// from the access it fires on.
#[test]
fn p016_rejects_a_choice_derived_index_too() {
    let e = err(
        "spec S { fn f() exists { let a: [i32; 2] = [1, 2]; let n: i32 = @; \
         assert(a[n] == 1); } }",
    );
    assert!(e.contains("error[P016]"), "{e}");
}

/// Any step of the chain, not only the one directly under the read: `m[0][i]`
/// descends through a constant index first and is rejected at the second.
#[test]
fn p016_rejects_a_non_constant_index_deeper_in_a_chain() {
    let e = err(
        "spec S { fn f(i: i32) exists { let m: [[i32; 2]; 2] = [[1, 2], [3, 4]]; \
         assert(m[0][i] == 1); } }",
    );
    assert!(e.contains("error[P016]"), "{e}");
}

/// Two non-constant indices in one chain report `P016`, not `P002`'s
/// one-case-split-per-chain limit. Here neither index is encodable whatever
/// the budget, so naming the budget would send the author to make one of them
/// constant and meet the same rejection on the other.
#[test]
fn p016_leads_a_chain_carrying_two_non_constant_indices() {
    let e = err(
        "spec S { fn f(i: i32, j: i32) exists { let m: [[i32; 2]; 2] = [[1, 2], [3, 4]]; \
         assert(m[i][j] == 1); } }",
    );
    assert!(e.contains("error[P016]"), "{e}");
    assert!(!e.contains("error[P002]"), "{e}");
}

/// A `forall`-quantified body keeps its non-constant index. Its function is
/// omitted from the emitted module's functions and never reduced, so the guard
/// code generation writes has no bearing on the claim: the index carries the
/// symbolic range bound the element's own definition states, in the universal
/// polarity (an `Himpl` antecedent over the slot guards, with the definition
/// inside the witness binder).
#[test]
fn a_non_constant_index_in_a_forall_body_is_untouched() {
    let src = "spec S { fn f(i: i32) forall { let a: [i32; 2] = @; assert(a[i] > 0); } }";
    let definition = element_def(&local(0), &lvar(0), &[local(1), local(2)]);
    assert_eq!(
        sole_obligation(&ok(src), "S"),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// A nested `exists` block inside a `forall` function keeps it too. The
/// enclosing function is still the omitted, never-reduced kind — the block
/// changes the polarity the range bound rides in (a conjunct inside the
/// binder), not whether the body is executed by a judgment.
#[test]
fn a_non_constant_index_in_a_nested_exists_block_is_untouched() {
    let src = "spec S { fn f(i: i32) forall { exists { let a: [i32; 2] = @; \
               assert(a[i] > 0); } } }";
    let definition = element_def(&local(0), &lvar(0), &[lvar(2), lvar(1)]);
    assert_eq!(
        sole_obligation(&ok(src), "S"),
        imp(
            guard(0),
            exd(
                "i32",
                exd("i32", ex(and(definition, nz(gts(lvar(0), i32c(0))))))
            )
        )
    );
}

/// A constant index in a reachability body descends to its element as it
/// always did, under either quantifier. Code generation folds it to a static
/// byte offset and emits no guard at all, so there is no trap for an
/// obligation to be wrong about.
#[test]
fn a_constant_index_in_a_reachability_body_is_untouched() {
    let exists_src = "spec S { fn f(i: i32) exists { let a: [i32; 2] = [1, 2]; let n: i32 = @; \
                      assert(a[0] == n); } }";
    assert_eq!(
        sole_obligation(&ok(exists_src), "S"),
        teq(i32c(1), local(1))
    );
    let unique_src = "spec S { fn f(i: i32) unique { let a: [i32; 2] = [1, 2]; let n: i32 = @; \
                      assert(a[1] == n); } }";
    assert_eq!(
        sole_obligation(&ok(unique_src), "S"),
        teq(i32c(2), local(1))
    );
}

/// An index named through a constant is constant here, and stays accepted even
/// though code generation — which folds only a *direct* literal — still guards
/// it. The two notions differ exactly on statically-known in-range indices,
/// where the guard it emits can never fire, the retained body cannot trap, and
/// the obligation stays true. Rejecting these would refuse sound programs to
/// no purpose; the out-of-range ones are already `P014`, decided by this very
/// fold one branch away.
#[test]
fn a_folded_constant_index_in_a_reachability_body_is_untouched() {
    let src = "spec S { fn f(i: i32) exists { let a: [i32; 2] = [1, 2]; const K: i32 = 1; \
               let n: i32 = @; assert(a[K] == n); } }";
    assert_eq!(sole_obligation(&ok(src), "S"), teq(i32c(2), local(1)));
}

// ----- 15e. module constants read in a specification -----------------------

/// A constant-index read of a module constant takes the one element it names
/// out of the computed value. Every value tree a compound constant becomes is
/// counted against the leaf budget before it is built, and this body has spent
/// the whole budget already, so each read translating at all shows that the
/// million-leaf constant behind it was not expanded.
#[test]
fn a_constant_index_into_a_large_constant_expands_nothing_else() {
    let prelude = "\
struct Holder { tag: i32; xs: [i32; 100000]; }
const TABLE: [i32; 1000000] = [7; 1000000];
const GRID: [[i32; 1000]; 1000] = [[3; 1000]; 1000];
const HOLDER: Holder = Holder { tag: 1, xs: [5; 100000] };
";
    let guards = (0..63).rev().fold(guard(63), |rest, n| and(guard(n), rest));
    for (read, value) in [
        ("TABLE[999999]", 7),
        ("GRID[999][998]", 3),
        ("HOLDER.xs[99999]", 5),
    ] {
        let body = format!("forall {{ let a: [i32; 64] = @; assert(a[63] == {read}); }}");
        assert_eq!(
            obligation_of(prelude, &body),
            imp(guards.clone(), nz(eqs(local(63), i32c(value)))),
            "{read}"
        );
    }
}

/// A constant index past the end of a module constant is the same `P014` a
/// bound array's is, found without building the array.
#[test]
fn p014_rejects_a_constant_index_past_a_module_constant() {
    let e = err("const TABLE: [i32; 1000000] = [7; 1000000];\n\
                 spec S { fn f() forall { assert(TABLE[1000000] == 7); } }");
    assert!(e.contains("error[P014]"), "{e}");
    assert!(
        e.contains(
            "array index 1000000 is out of bounds for array of length 1000000; valid indices \
             are 0..1000000"
        ),
        "{e}"
    );
}

/// A non-constant index into a module constant defines the element by one
/// case per element, so the constant costs its leaves as a literal of the same
/// value would: a small one splits as before, and one past the budget is
/// `P013`, refused before a single case is built. Unrefused, a split over a
/// million-element table nests a million cases and overflows the stack.
#[test]
fn a_non_constant_index_into_a_constant_counts_its_leaves() {
    ok("const W: [i32; 3] = [1, 2, 4];\nspec S { fn f(i: i32) forall { assert(W[i] > 0); } }");

    let src = "const TABLE: [i32; 65] = [7; 65];\n\
               spec S { fn f(i: i32) forall { assert(TABLE[i] == 7); } }";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P013]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "this `[i32; 65]` constant value has 65 scalar leaves, and this specification \
             already holds 0 of the 64 one function may hold: each leaf becomes a term \
             of its own, a comparison against the value or a non-constant index into it nests \
             one conjunct per leaf, and the assertion encoding caps how deeply one obligation \
             may nest; read the elements you need at constant indices, or state the property \
             over a smaller constant"
        ),
        "{diagnostics:?}"
    );
}

/// A module constant compared whole is the leafwise conjunction against its
/// computed values, and its leaves count toward the budget with the other
/// side's.
#[test]
fn a_constant_compared_whole_counts_its_leaves() {
    assert_eq!(
        obligation_of(
            "const W: [i32; 2] = [1, 2];",
            "forall { let a: [i32; 2] = @; assert(a == W); }"
        ),
        imp(
            and(guard(0), guard(1)),
            and(teq(local(0), i32c(1)), teq(local(1), i32c(2)))
        )
    );

    let src = "const T: [i32; 40] = [1; 40];\n\
               spec S { fn f() forall { let a: [i32; 40] = @; assert(a == T); } }";
    let ctx = type_check(src);
    let (_, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P013]"), "{diagnostics:?}");
    assert!(
        diagnostics[0].contains(
            "this `[i32; 40]` constant value has 40 scalar leaves, and this specification \
             already holds 40 of the 64 one function may hold"
        ),
        "{diagnostics:?}"
    );
}

/// Every shape of constant reads as its computed value: a `bool` as 0 or 1, an
/// enum as its tag, and a struct compared whole as one equality per field. An
/// array passed to a call as one argument per element.
#[test]
fn constants_of_every_shape_read_as_their_values() {
    assert_eq!(
        obligation_of("const ON: bool = true;", "forall { assert(ON); }"),
        nz(i32c(1))
    );
    assert_eq!(
        obligation_of(
            "enum Color { Red, Green, Blue }\nconst FAV: Color = Color::Blue;",
            "forall { assert(FAV == Color::Blue); }"
        ),
        nz(eqs(i32c(2), i32c(2)))
    );
    assert_eq!(
        obligation_of(
            "struct Limits { low: i32; high: i32; }\n\
             const B: Limits = Limits { low: -1, high: 1 };",
            "forall { let p: Limits = @; assert(p == B); }"
        ),
        imp(
            and(guard(0), guard(1)),
            and(teq(local(0), i32c(-1)), teq(local(1), i32c(1)))
        )
    );

    assert_eq!(
        obligation_of(
            "fn g(a: [i32; 2]) -> i32 { return a[0]; }\nconst W: [i32; 2] = [1, 2];",
            "forall { assert(g(W) > 0); }"
        ),
        nz(gts(app("g$result", vec![i32c(1), i32c(2)]), i32c(0)))
    );
}

/// A module constant written as an element of a literal is part of that
/// literal's introduction, whose count already includes its leaves: 32
/// quantified leaves against a 32-leaf literal fill the budget exactly, and
/// counting each constant again would push the body past it.
#[test]
fn a_constant_inside_a_literal_is_counted_once() {
    ok("const ROW: [i32; 16] = [1; 16];\n\
        spec S { fn f() forall { let a: [[i32; 16]; 2] = @; assert(a == [ROW, ROW]); } }");
}

// ----- 16. quantifier alternation (the nested universal binder) ------------

/// A `@` bound inside a `forall` block adds a `+` over the enclosing
/// existential witness — the canonical `∃k. ∀x. x + k = x`.
///
/// Three things are pinned at once. The `Hall` sits *inside* the `HA_ex`, which
/// is the whole point: a slot standing in for the inner `forall` would be
/// quantified by the downstream judgment, outside the existential, and the
/// alternation would silently swap. The universal variable states its own
/// typing as an antecedent *within* its binder, because a `T_lvar` names
/// nothing outside the quantifier that introduced it. And the two contexts
/// read `==` differently in the same obligation — a witness equation under the
/// `assume`, a refutable relop under the `assert`.
#[test]
fn a_forall_block_inside_an_exists_block_binds_a_universal_variable() {
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let x: i32 = @; assert(x + k == x); } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(imp(
                hastype(lvar(0), HNumType::I32),
                nz(eqs(
                    bin(HNumType::I32, HBinop::Add, lvar(0), lvar(1)),
                    lvar(0)
                ))
            ))
        ))
    );
}

/// An `assume` block translates existentially even under universal
/// quantification, so a `forall` nested in one alternates the same way — and
/// the resulting `Hall` lands in the antecedent the `assume` already builds.
#[test]
fn a_forall_block_inside_an_assume_block_alternates_the_same_way() {
    let body = "forall { let n: i32 = @; assume { forall { let x: i32 = @; assert(x >= x); } } \
                assert(n >= n); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                all(imp(
                    hastype(lvar(0), HNumType::I32),
                    nz(ges(lvar(0), lvar(0)))
                ))
            ),
            nz(ges(local(0), local(0)))
        )
    );
}

/// The `if`-branch twin of the block form: the branch block itself carries the
/// `forall` kind, so the alternation appears inside one arm of the existential
/// disjunction rather than beside it.
#[test]
fn a_forall_if_branch_alternates_under_an_exists_context() {
    let body = "forall { let n: i32 = @; exists { if n > 0 forall { let x: i32 = @; \
                assert(x >= x); } } }";
    let cond = || gts(local(0), i32c(0));
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            or(
                and(
                    nz(cond()),
                    all(imp(
                        hastype(lvar(0), HNumType::I32),
                        nz(ges(lvar(0), lvar(0)))
                    ))
                ),
                eqz(cond())
            )
        )
    );
}

/// An aggregate `@` under the nested quantifier binds one universal variable
/// per scalar leaf — the Phase-1 leaf machinery on the level channel — so a
/// two-element array nests two `Hall`s over one shared guard antecedent.
#[test]
fn an_aggregate_uzumaki_under_the_nested_quantifier_binds_one_variable_per_leaf() {
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let a: [i32; 2] = @; assert(a[0] == a[1]); } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(all(imp(
                and(
                    hastype(lvar(1), HNumType::I32),
                    hastype(lvar(0), HNumType::I32)
                ),
                nz(eqs(lvar(1), lvar(0)))
            )))
        ))
    );
}

/// The two binder channels share one level counter, so a block that introduces
/// both a universal variable and a short-circuit witness must nest them in
/// allocation order and index every read at its own depth. This is the only
/// place the universal and existential allocators meet, and the lowering pass's
/// scope assertion is the only thing that would notice a miscount — loudly, but
/// only if some test walks the shape.
#[test]
fn a_universal_variable_and_a_witness_interleave_in_one_block() {
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let x: i32 = @; let safe: bool = x == 0 || x != 0; \
                assert(safe); } } }";
    // Inside the `Hall`: x is index 0, the witness index 0 under its own `HA_ex`
    // and x becomes index 1 there.
    let witness_def = or_witness(
        lvar(0),
        eqs(lvar(1), i32c(0)),
        rel(HNumType::I32, HRelop::Ne, lvar(1), i32c(0)),
    );
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(imp(
                hastype(lvar(0), HNumType::I32),
                ex(and(witness_def, nz(lvar(0))))
            ))
        ))
    );
}

/// A call-argument `@` has no name to bind, so its universal binder wraps the
/// enclosing statement's atom directly — and carries its typing guard with it,
/// as an antecedent inside the binder rather than through the guard channel the
/// named form uses. The channel would drain *around* the statement, where the
/// variable is no longer bound.
#[test]
fn a_call_argument_uzumaki_under_the_nested_quantifier_carries_its_own_guard() {
    let prelude = "fn sq(n: i32) -> i32 {\n  return n * n;\n}";
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { assert(sq(@) >= k); } } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(imp(
                hastype(lvar(0), HNumType::I32),
                nz(ges(app("sq", vec![lvar(0)]), lvar(1)))
            ))
        ))
    );
}

/// The nested universal's typing guard never escapes its binder. Here the
/// enclosing block continues after the alternation, so the outer drain happens
/// at a statement the `Hall` does not enclose: what it carries is the *slot*
/// guard alone, and the logical variable's guard stays inside.
///
/// The distinction is not cosmetic. A `T_local` guard is meaningful wherever it
/// is written; a `T_lvar` guard outside its quantifier names nothing, and the
/// downstream strictification would collapse it, silently hardening the
/// obligation.
#[test]
fn a_nested_universal_guard_stays_inside_its_binder() {
    let body = "forall { let n: i32 = @; exists { forall { let x: i32 = @; assert(x >= x); } } \
                assert(n >= n); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            and(
                all(imp(
                    hastype(lvar(0), HNumType::I32),
                    nz(ges(lvar(0), lvar(0)))
                )),
                nz(ges(local(0), local(0)))
            )
        )
    );
}

/// Statement semantics inside the nested block are universal throughout: an
/// `assume` becomes the antecedent of what follows, not a conjunct, and it
/// fuses with the pending typing guard exactly as it does at the top level.
/// The `assume`'s own body still translates existentially, one level further
/// in — alternation recurses.
#[test]
fn a_nested_forall_reads_assume_as_an_antecedent() {
    let body = "forall { exists { let k: i32 = @; forall { let x: i32 = @; \
                assume { assert(x == 1); } assert(x + k == k + 1); } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            all(imp(
                and(hastype(lvar(0), HNumType::I32), teq(lvar(0), i32c(1))),
                nz(eqs(
                    bin(HNumType::I32, HBinop::Add, lvar(0), lvar(1)),
                    bin(HNumType::I32, HBinop::Add, lvar(1), i32c(1))
                ))
            ))
        )
    );
}

/// An `if` inside the nested universal block reads with universal statement
/// semantics — both arms are implications the payload must satisfy — rather
/// than the existential reading, where the arms are a disjunction of
/// conjunctions. Nothing else pins which `t_if` arm the new mode takes: both
/// arms accept it, so routing it to the existential one would compile and leave
/// every suite green while silently changing the obligation.
#[test]
fn an_if_inside_the_nested_universal_block_reads_universally() {
    let body = "forall { exists { let k: i32 = @; forall { let x: i32 = @; \
                if x > 0 { assert(k == 1); } else { assert(k == 2); } } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            all(imp(
                hastype(lvar(0), HNumType::I32),
                and(
                    imp(nz(gts(lvar(0), i32c(0))), nz(eqs(lvar(1), i32c(1)))),
                    imp(
                        HAssert::eqz(gts(lvar(0), i32c(0))),
                        nz(eqs(lvar(1), i32c(2)))
                    )
                )
            ))
        )
    );
}

/// `P007` survives where the lift cannot reach: inside an `exists`/`unique`
/// body every `@` is a hidden trailing choice parameter the downstream judgment
/// quantifies operationally, so a universal binder over one would need a
/// choice-plan and lowering redesign rather than translator work. Both the
/// block form and the `if`-branch form keep the rejection.
#[test]
fn p007_is_kept_for_a_forall_if_branch_in_a_reachability_body() {
    let src = "spec S { fn f(x: i32) exists { let n: i32 = @; if n > 0 forall { \
               assert(n > x); } } }";
    let e = err(src);
    assert!(e.contains("error[P007]"), "{e}");
}

/// The surviving `P007` names the quantifier that makes the nesting impossible,
/// since the identical nesting translates in a `forall`/plain body. Both forms
/// — the block and the `if` branch — raise the one message, and a `unique` body
/// names its own word.
#[test]
fn p007_names_the_reachability_quantifier_at_both_forms() {
    let opening = "a `forall` block has no encoding inside an `exists`-quantified spec function";
    let remedy = "move the universal claim into its own `forall`-bodied spec function";

    let block = err("spec S { fn f() exists { let n: i32 = @; forall { assert(n > 0); } } }");
    assert!(block.contains(opening) && block.contains(remedy), "{block}");

    let branch_src = "spec S { fn f(x: i32) exists { let n: i32 = @; \
                      if n > 0 forall { assert(n > x); } } }";
    let branch = err(branch_src);
    assert!(
        branch.contains(opening) && branch.contains(remedy),
        "{branch}"
    );

    let unique_opening = "a `forall` block has no encoding inside a `unique`-quantified \
                          spec function";
    let unique = err("spec S { fn f() unique { let n: i32 = @; forall { assert(n > 0); } } }");
    assert!(unique.contains(unique_opening), "{unique}");
}

/// No `i32` is both `== 0` and `!= 0`, so this `exists` claim is false. The
/// prover picks a witness from every value there is, and a comparison between
/// values of two classes is defined and false — so without a typing conjunct a
/// 64-bit witness satisfies both negated comparisons and the false claim is
/// provable. The witness must be typed inside its own binder.
#[test]
fn an_existential_draw_is_typed_inside_its_binder() {
    let body = "forall { exists { let x: i32 = @; assert(!(x == 0)); assert(!(x != 0)); } }";
    assert_eq!(
        obligation_of("", body),
        ex(and(
            hastype(lvar(0), HNumType::I32),
            and(
                eqz(eqs(lvar(0), i32c(0))),
                eqz(rel(HNumType::I32, HRelop::Ne, lvar(0), i32c(0)))
            )
        ))
    );
}

/// The same holds at 64 bits, for an anonymous call-argument draw, and for
/// every leaf of an aggregate draw: each is typed at its own class.
#[test]
fn every_kind_of_existential_draw_is_typed_at_its_class() {
    assert_eq!(
        obligation_of("", "forall { exists { let x: i64 = @; assert(x == 7); } }"),
        ex(and(hastype(lvar(0), HNumType::I64), teq(lvar(0), i64c(7))))
    );
    let prelude = "fn g(x: i64) -> i32 { return 1; }";
    assert_eq!(
        obligation_of(prelude, "forall { exists { assert(g(@) == 1); } }"),
        ex(and(
            hastype(lvar(0), HNumType::I64),
            teq(app("g", vec![lvar(0)]), i32c(1))
        ))
    );
    let prelude = "struct Mixed { wide: i64; small: i32; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { exists { let p: Mixed = @; assert(p.wide == 1 && p.small == 2); } }"
        ),
        ex(and(
            hastype(lvar(0), HNumType::I64),
            ex(and(
                hastype(lvar(0), HNumType::I32),
                and(teq(lvar(1), i64c(1)), teq(lvar(0), i32c(2)))
            ))
        ))
    );
}

/// A draw nothing reads states nothing: typing a variable no claim mentions
/// would turn a body that claims nothing into one that claims something.
#[test]
fn an_unread_existential_draw_carries_no_typing() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let n: i32 = @; exists { let unused: i32 = @; assert(n == n); } }"
        ),
        imp(guard(0), ex(teq(local(0), local(0))))
    );
}

// ----- `unique` blocks ----------------------------------------------------

/// The obligation of a `unique` block that singles out one value declared at
/// `decl_ty`, where `phi` builds the block's own claim over that value at
/// index 0: some value of the declared type completes the block, and every
/// value of that type that completes it is that one. Inside the universal
/// half the rival is index 0 and the value found index 1.
///
/// `phi` may read slots but no enclosing logical variable — those sit at a
/// different index in each half, and a test that needs one spells its tree out.
fn unique_over(decl_ty: &str, phi: impl Fn(HTerm) -> HAssert) -> HAssert {
    let typed = || hypothesis_of(decl_ty, &lvar(0));
    ex(and(
        typed(),
        and(
            phi(lvar(0)),
            all(imp(and(typed(), phi(lvar(0))), teq(lvar(0), lvar(1)))),
        ),
    ))
}

/// How many binders of each quantifier an obligation carries.
fn binder_counts(a: &HAssert) -> (usize, usize) {
    match a {
        HAssert::True
        | HAssert::False
        | HAssert::TermEq(..)
        | HAssert::HasType(..)
        | HAssert::Defined(..)
        | HAssert::AppOk(..)
        | HAssert::WideDef(..)
        | HAssert::WideDiv(..) => (0, 0),
        HAssert::Not(x) => binder_counts(x),
        HAssert::Ex(x) => {
            let (e, u) = binder_counts(x);
            (e + 1, u)
        }
        HAssert::All(x) => {
            let (e, u) = binder_counts(x);
            (e, u + 1)
        }
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            let (le, lu) = binder_counts(l);
            let (re, ru) = binder_counts(r);
            (le + re, lu + ru)
        }
    }
}

/// The defining shape: a value that completes the block, typed inside its own
/// binder, and a universal claim that every typed rival completing the block
/// equals it.
#[test]
fn a_unique_block_states_existence_and_that_every_rival_is_the_same_value() {
    let body = "forall { let n: i32 = @; unique { let x: i32 = @; assert(x == n); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            ex(and(
                hastype(lvar(0), HNumType::I32),
                and(
                    teq(lvar(0), local(0)),
                    all(imp(
                        and(hastype(lvar(0), HNumType::I32), teq(lvar(0), local(0))),
                        teq(lvar(0), lvar(1))
                    ))
                )
            ))
        )
    );
}

/// A `unique` block reads the same in a plain body, and the statements after
/// it read exactly as they would after an `exists` block: it exports nothing.
#[test]
fn a_unique_block_stands_alone_and_leaves_what_follows_untouched() {
    assert_eq!(
        obligation_of("", "{ unique { let x: i32 = @; assert(x == 5); } }"),
        unique_over("i32", |x| teq(x, i32c(5)))
    );
    let body = "forall { let n: i32 = @; unique { let x: i32 = @; assert(x == n); } \
                assert(n == n); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            and(
                unique_over("i32", |x| teq(x, local(0))),
                nz(eqs(local(0), local(0)))
            )
        )
    );
}

/// Both variables state the class and the declared domain of the value: the
/// value has to be one the type admits, and only a rival the type admits has
/// to be ruled out.
#[test]
fn a_unique_value_and_its_rival_both_state_class_and_domain() {
    assert_eq!(
        obligation_of("", "forall { unique { let x: u8 = @; assert(x == 44); } }"),
        unique_over("u8", |x| teq(x, i32c(44)))
    );
    assert_eq!(
        obligation_of("", "forall { unique { let x: i8 = @; assert(x == 4); } }"),
        unique_over("i8", |x| teq(x, i32c(4)))
    );
    assert_eq!(
        obligation_of("", "forall { unique { let x: i64 = @; assert(x == 7); } }"),
        unique_over("i64", |x| teq(x, i64c(7)))
    );
}

/// Two values are bound outermost-first, compared pairwise, and the rivals sit
/// inside both: within the universal half the rivals are indices 1 and 0 and
/// the values found 3 and 2.
#[test]
fn two_unique_values_are_compared_pairwise() {
    let body = "forall { unique { let p: i32 = @; let q: i32 = @; assert(p == 1); \
                assert(q == p); } }";
    let typed = || {
        and(
            hastype(lvar(1), HNumType::I32),
            hastype(lvar(0), HNumType::I32),
        )
    };
    let claim = || and(teq(lvar(1), i32c(1)), teq(lvar(0), lvar(1)));
    assert_eq!(
        obligation_of("", body),
        ex(ex(and(
            typed(),
            and(
                claim(),
                all(all(imp(
                    and(typed(), claim()),
                    and(teq(lvar(1), lvar(3)), teq(lvar(0), lvar(2)))
                )))
            )
        )))
    );
}

/// Under an enclosing existential the block's binders take the next levels,
/// so the enclosing variable is one index further out in each half than the
/// half's own variables.
#[test]
fn a_unique_block_inside_an_exists_block_indexes_the_enclosing_variable() {
    let body = "forall { exists { let k: i32 = @; unique { let x: i32 = @; \
                assert(x == k); } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            ex(and(
                hastype(lvar(0), HNumType::I32),
                and(
                    teq(lvar(0), lvar(1)),
                    all(imp(
                        and(hastype(lvar(0), HNumType::I32), teq(lvar(0), lvar(2))),
                        teq(lvar(0), lvar(1))
                    ))
                )
            ))
        )
    );
}

/// Inside an `assume` the whole claim is a filter: what follows is asserted
/// only where exactly one value completes the block.
#[test]
fn a_unique_block_inside_an_assume_is_an_antecedent() {
    let body = "forall { let a: i32 = @; let b: i32 = @; assume { unique { let x: i32 = @; \
                assert(x == a); assert(x == b); } } assert(a == b); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(
                    guard(1),
                    unique_over("i32", |x| and(
                        teq(x.clone(), local(0)),
                        teq(x, local(1))
                    ))
                )
            ),
            nz(eqs(local(0), local(1)))
        )
    );
}

/// A `unique` block is its hand-written expansion: an `exists` block that
/// goes on to claim, for every rival that passes the same conditions, that the
/// rival is the value found. The two spell an equality differently — a
/// claimed `==` under a universal is a non-zero comparison — and group their
/// conjuncts differently, and agree on everything else.
#[test]
fn a_unique_block_is_its_exists_forall_assume_expansion() {
    fn with_equalities_as_term_eq(a: HAssert) -> HAssert {
        match a {
            HAssert::Not(inner) => match *inner {
                HAssert::TermEq(HTerm::Relop(_, HRelop::Eq, l, r), zero) if zero == i32c(0) => {
                    HAssert::TermEq(*l, *r)
                }
                other => not(with_equalities_as_term_eq(other)),
            },
            // Conjunctions are compared flat: the block groups its own
            // conditions ahead of the universal half, the expansion lets them
            // run on into it.
            HAssert::And(l, r) => {
                fn conjuncts(a: HAssert, into: &mut Vec<HAssert>) {
                    match a {
                        HAssert::And(l, r) => {
                            conjuncts(*l, into);
                            conjuncts(*r, into);
                        }
                        other => into.push(with_equalities_as_term_eq(other)),
                    }
                }
                let mut flat = Vec::new();
                conjuncts(*l, &mut flat);
                conjuncts(*r, &mut flat);
                flat.into_iter()
                    .rev()
                    .reduce(|acc, conjunct| and(conjunct, acc))
                    .expect("a conjunction has conjuncts")
            }
            HAssert::Imp(l, r) => imp(
                with_equalities_as_term_eq(*l),
                with_equalities_as_term_eq(*r),
            ),
            HAssert::Or(l, r) => or(
                with_equalities_as_term_eq(*l),
                with_equalities_as_term_eq(*r),
            ),
            HAssert::Ex(x) => ex(with_equalities_as_term_eq(*x)),
            HAssert::All(x) => all(with_equalities_as_term_eq(*x)),
            leaf => leaf,
        }
    }
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let pairs = [
        (
            "forall { let n: i32 = @; unique { let x: i32 = @; assert(x > 3); \
             assert(x < n); } }",
            "forall { let n: i32 = @; exists { let x: i32 = @; assert(x > 3); assert(x < n); \
             forall { let y: i32 = @; assume { assert(y > 3); assert(y < n); } \
             assert(y == x); } } }",
        ),
        (
            "forall { let n: i32 = @; unique { let x: i32 = @; if x > 3 { assert(g(x) > n); } \
             else { assert(x < 2); } } }",
            "forall { let n: i32 = @; exists { let x: i32 = @; if x > 3 { assert(g(x) > n); } \
             else { assert(x < 2); } forall { let y: i32 = @; assume { if y > 3 { \
             assert(g(y) > n); } else { assert(y < 2); } } assert(y == x); } } }",
        ),
    ];
    for (unique, expansion) in pairs {
        assert_eq!(
            with_equalities_as_term_eq(obligation_of(prelude, unique)),
            with_equalities_as_term_eq(obligation_of(prelude, expansion)),
            "{unique}"
        );
    }
}

/// An `if` arm marked `unique` is the `unique` block, on either arm and under
/// either kind of enclosing quantifier.
#[test]
fn a_unique_if_arm_reads_as_the_unique_block() {
    let pairs = [
        (
            "forall { let n: i32 = @; if n > 0 unique { let x: i32 = @; assert(x == n); } }",
            "forall { let n: i32 = @; if n > 0 { unique { let x: i32 = @; assert(x == n); } } }",
        ),
        (
            "forall { let n: i32 = @; if n > 0 { assert(n > 0); } else unique { \
             let x: i32 = @; assert(x == n); } }",
            "forall { let n: i32 = @; if n > 0 { assert(n > 0); } else { unique { \
             let x: i32 = @; assert(x == n); } } }",
        ),
        (
            "forall { exists { let k: i32 = @; if k == 1 unique { let x: i32 = @; \
             assert(x == k); } } }",
            "forall { exists { let k: i32 = @; if k == 1 { unique { let x: i32 = @; \
             assert(x == k); } } } }",
        ),
    ];
    for (arm, block) in pairs {
        let translated = obligation_of("", arm);
        assert_eq!(translated, obligation_of("", block), "{arm}");
        assert_eq!(binder_counts(&translated).1, 1, "{arm}");
    }
}

/// The claim "exactly one `bool` equals itself" is false — two do. Read as a
/// plain arm, the `unique` arm below once compiled to `∀x: bool. x == x`,
/// which is provable. It must state uniqueness: a value, and a universal claim
/// that every rival is that value.
#[test]
fn a_false_uniqueness_claim_on_an_if_arm_states_uniqueness() {
    let body = "forall { let n: i32 = @; if n == n unique { let x: bool = @; \
                assert(x == x); } }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guard(0),
            imp(
                nz(eqs(local(0), local(0))),
                unique_over("bool", |x| teq(x.clone(), x))
            )
        )
    );
}

/// A draw under a quantifier of its own inside the block belongs to that
/// quantifier: it is part of what the block claims, in both halves, and is
/// not one of the values compared.
#[test]
fn a_draw_under_its_own_quantifier_inside_a_unique_block_is_not_compared() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    assert_eq!(
        obligation_of(
            "",
            "forall { unique { let x: i32 = @; exists { let z: i32 = @; assert(z == x); } } }"
        ),
        unique_over("i32", |_| exd("i32", teq(lvar(0), lvar(1))))
    );
    let anonymous = obligation_of(
        prelude,
        "forall { unique { let x: i32 = @; exists { assert(g(@) == x); } } }",
    );
    assert_eq!(binder_counts(&anonymous), (3, 1));
    let universal = obligation_of(
        "",
        "forall { unique { let x: i32 = @; assert(x == 0); forall { let y: i32 = @; \
         assert(y + x == y); } } }",
    );
    assert_eq!(binder_counts(&universal), (1, 3));
}

/// A pure `let` that captures the value is inlined in both halves, and a call
/// is applied in both.
#[test]
fn a_unique_block_reads_its_whole_body_in_both_halves() {
    assert_eq!(
        obligation_of(
            "",
            "forall { unique { let x: i32 = @; let t: i32 = x + 1; assert(t == 5); } }"
        ),
        unique_over("i32", |x| teq(
            bin(HNumType::I32, HBinop::Add, x, i32c(1)),
            i32c(5)
        ))
    );
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let called = obligation_of(
        prelude,
        "forall { unique { let x: i32 = @; assert(g(x) == 3); } }",
    );
    assert_eq!(called, unique_over("i32", |x| teq(app("g", vec![x]), i32c(3))));
}

/// A `unique` block nested in another is read in both halves of the outer one,
/// so it appears twice, each time with its own pair of binders.
#[test]
fn a_nested_unique_block_is_read_in_both_halves_of_the_outer_one() {
    let nested = obligation_of(
        "",
        "forall { unique { let x: i32 = @; assert(x == 1); unique { let y: i32 = @; \
         assert(y == x); } } }",
    );
    assert_eq!(binder_counts(&nested), (3, 3));
}

/// Nesting is capped, and the refusal is raised once however many readings
/// enclose the block that crosses the limit.
#[test]
fn unique_nesting_is_capped_before_the_blocks_are_read() {
    fn nest(depth: usize) -> String {
        let mut source = String::new();
        for level in 0..depth {
            source.push_str(&format!(
                "unique {{ let v{level}: i32 = @; assert(v{level} == {level}); "
            ));
        }
        source.push_str(&"}".repeat(depth));
        format!("spec S {{ fn f() forall {{ {source} }} }}")
    }
    assert!(!ok(&nest(3)).is_empty());
    let e = err(&nest(4));
    assert_eq!(e.matches("error[P021]").count(), 1, "{e}");
    assert!(e.contains("nested 4 deep here, and the limit is 3"), "{e}");
    // Far past the limit the refusal still comes back at once: each enclosing
    // block gives up after its first reading.
    let deep = err(&nest(40));
    assert_eq!(deep.matches("error[P021]").count(), 1, "{deep}");
}

/// A draw the block does not name takes no part in what it compares.
#[test]
fn p012_rejects_an_anonymous_choice_directly_in_a_unique_block() {
    let prelude = "fn g(x: u8) -> i32 { return 1; }";
    let e = err(&format!(
        "{prelude} spec S {{ fn f() forall {{ unique {{ let x: i32 = @; \
         assert(g(@) == x); }} }} }}"
    ));
    assert_eq!(e.matches("error[P012]").count(), 1, "{e}");
    assert!(
        e.contains("anonymous `@` in a `unique` block")
            && e.contains("bind it first (`let c: u8 = @;`) directly in the `unique` block"),
        "{e}"
    );
}

/// A draw in an `if` arm, an `assume` block or a plain block of a `unique`
/// block is refused, each with the wording for where it sits.
#[test]
fn p019_rejects_a_draw_nested_below_the_unique_block() {
    let arm = err("spec S { fn f() forall { unique { let x: i32 = @; if x > 0 { \
                   let y: i32 = @; assert(y == x); } } } }");
    assert_eq!(arm.matches("error[P019]").count(), 1, "{arm}");
    assert!(
        arm.contains("`y` is drawn inside an `if` branch of a `unique` block")
            && arm.contains("declare `let y: i32 = @;` directly in the `unique` block"),
        "{arm}"
    );
    let assume = err("spec S { fn f() forall { unique { let x: i32 = @; assume { \
                      let y: i32 = @; assert(y == x); } } } }");
    assert!(
        assume.contains("error[P019]")
            && assume.contains("`y` is drawn inside an `assume` block of a `unique` block")
            && assume.contains("before the `assume`"),
        "{assume}"
    );
    let block = err("spec S { fn f() forall { unique { let x: i32 = @; { \
                     let y: i32 = @; assert(y == x); } } } }");
    assert!(
        block.contains("error[P019]")
            && block.contains("`y` is drawn inside a nested block of a `unique` block")
            && block.contains("before the block"),
        "{block}"
    );
}

/// A `unique` block with nothing of its own to single out claims no
/// uniqueness, whatever else it holds.
#[test]
fn p020_rejects_a_unique_block_that_draws_nothing_of_its_own() {
    let sources = [
        "spec S { fn f() forall { let n: i32 = @; unique { } assert(n == n); } }",
        "spec S { fn f() forall { let n: i32 = @; unique { assert(n > 0); } } }",
        "spec S { fn f() forall { unique { exists { let z: i32 = @; assert(z == 0); } } } }",
        "spec S { fn f() forall { let n: i32 = @; unique { let t: i32 = n + 1; \
         assert(t > n); } } }",
    ];
    for src in sources {
        let e = err(src);
        assert_eq!(e.matches("error[P020]").count(), 1, "{src}\n{e}");
        assert!(e.contains("draws no value of its own"), "{e}");
    }
}

/// An aggregate cannot be the value a `unique` block singles out. That is one
/// mistake and one message: the block is not also reported as drawing
/// nothing, and reads of the refused value report nothing further.
#[test]
fn p008_rejects_an_aggregate_unique_value_once() {
    let e = err("spec S { fn f() forall { unique { let a: [i32; 2] = @; \
                 assert(a[0] == 1); assert(a[1] == a[0]); } } }");
    assert_eq!(e.matches("error[").count(), 1, "{e}");
    assert!(
        e.contains("error[P008]")
            && e.contains("cannot be a witness of a `unique` block yet")
            && e.contains("`[i32; 2]`"),
        "{e}"
    );
}

/// A mistake in the block's body is reported once, though the block is read
/// twice; and it is still reported when the block itself was refused.
#[test]
fn a_mistake_inside_a_unique_block_is_reported_once() {
    let e = err("spec S { fn f() forall { unique { let x: i32 = @; break; \
                 assert(x == 1); } } }");
    assert_eq!(e.matches("error[").count(), 1, "{e}");
    assert!(e.contains("`break` has no encoding"), "{e}");

    let both = err("spec S { fn f() forall { let n: i32 = @; unique { break; \
                    assert(n == 1); } } }");
    assert_eq!(both.matches("error[P020]").count(), 1, "{both}");
    assert_eq!(both.matches("`break` has no encoding").count(), 1, "{both}");
}

/// An uninhabited value type is refused once.
#[test]
fn an_uninhabited_unique_value_is_refused_once() {
    let e = err("enum Never {} spec S { fn f() forall { unique { let x: Never = @; \
                 assert(x == x); } } }");
    assert_eq!(e.matches("error[P015]").count(), 1, "{e}");
}

// ----- `unique` in a body judged by running it ------------------------------

/// The obligation and kind of the single spec function in `src`.
fn reach_entry(src: &str) -> (HAssert, SpecKind) {
    let map = ok(src);
    let entries = map.get("S").expect("spec `S`");
    assert_eq!(entries.len(), 1);
    (entries[0].hassert.clone(), entries[0].kind.clone())
}

/// Inside an `exists`-quantified function the run is the existential half: the
/// block's draw is a choice parameter and its conditions are read off the
/// frame. The payload adds the universal half alone — every typed rival that
/// completes the block, read logically, is the value in that slot.
#[test]
fn a_unique_block_in_a_reachability_body_adds_only_the_rival_half() {
    let (payload, _) = reach_entry(
        "spec S { fn f(n: i32) exists { unique { let x: i32 = @; assert(x == n); } } }",
    );
    assert_eq!(
        payload,
        and(
            teq(local(1), local(0)),
            all(imp(
                and(hastype(lvar(0), HNumType::I32), teq(lvar(0), local(0))),
                teq(lvar(0), local(1))
            ))
        )
    );
}

/// A draw under a nested `exists` inside the block is a choice slot in the
/// run's reading and a fresh existential in the rival reading. Read as a slot
/// there too, the claim would only say that no rival completes the block with
/// the inner choice the run happened to make.
#[test]
fn the_rival_reading_of_a_reach_unique_block_is_logical() {
    let (payload, _) = reach_entry(
        "spec S { fn f(n: i32) exists { unique { let x: i32 = @; exists { let e: i32 = @; \
         assert(e == n); assert(x == e); } } } }",
    );
    assert_eq!(
        payload,
        and(
            and(teq(local(2), local(0)), teq(local(1), local(2))),
            all(imp(
                and(
                    hastype(lvar(0), HNumType::I32),
                    exd(
                        "i32",
                        and(teq(lvar(0), local(0)), teq(lvar(1), lvar(0)))
                    )
                ),
                teq(lvar(0), local(1))
            ))
        )
    );
}

/// The arm spelling is the block in a reachability body too, and the clause
/// sits on the arm: on the path that skips it nothing is claimed about the
/// slot the run never constrained.
#[test]
fn a_unique_if_arm_in_a_reachability_body_reads_as_the_block() {
    let arm = reach_entry(
        "spec S { fn f(n: i32) exists { if n > 0 unique { let x: i32 = @; \
         assert(x == n); } } }",
    );
    let block = reach_entry(
        "spec S { fn f(n: i32) exists { if n > 0 { unique { let x: i32 = @; \
         assert(x == n); } } } }",
    );
    assert_eq!(arm, block);
    let cond = || gts(local(0), i32c(0));
    assert_eq!(
        arm.0,
        or(
            and(
                nz(cond()),
                and(
                    teq(local(1), local(0)),
                    all(imp(
                        and(hastype(lvar(0), HNumType::I32), teq(lvar(0), local(0))),
                        teq(lvar(0), local(1))
                    ))
                )
            ),
            eqz(cond())
        )
    );
}

/// A narrow value is typed and bounded on the rival side; the value itself is
/// a parameter of the run, normalized where it is drawn.
#[test]
fn a_narrow_unique_value_in_a_reachability_body_bounds_its_rival() {
    let (payload, _) = reach_entry(
        "spec S { fn f() exists { unique { let x: u8 = @; assert(x == 44); } } }",
    );
    assert_eq!(
        payload,
        and(
            teq(local(0), i32c(44)),
            all(imp(
                and(hypothesis_of("u8", &lvar(0)), teq(lvar(0), i32c(44))),
                teq(lvar(0), local(0))
            ))
        )
    );
}

/// A `unique`-quantified function compares the values drawn directly in its
/// body. The value of a nested `unique` block is compared by that block's own
/// claim, and a draw under a nested `exists` is dismissed with it — neither is
/// among the slots the function compares.
#[test]
fn a_unique_function_compares_only_the_draws_written_directly_in_its_body() {
    let (payload, kind) = reach_entry(
        "spec S { fn f(seed: i32) unique { let bit: i32 = @; assume { assert(bit == seed); } \
         unique { let x: i32 = @; assert(x == bit); } } }",
    );
    let SpecKind::Unique(meta) = kind else {
        panic!("a `unique` body is a unique obligation");
    };
    assert_eq!(meta.visible_locs, vec![0, 1]);
    assert_eq!(binder_counts(&payload), (0, 1));

    let (_, kind) = reach_entry(
        "spec S { fn f(seed: i32) unique { let bit: i32 = @; assume { assert(bit == seed); } \
         exists { let w: i32 = @; assert(w == bit); } } }",
    );
    let SpecKind::Unique(meta) = kind else {
        panic!("a `unique` body is a unique obligation");
    };
    assert_eq!(meta.visible_locs, vec![0, 1]);
}

/// An `exists`-quantified function's list is untouched: every named choice,
/// at any depth. It is inert there, and leaving it alone keeps every emitted
/// `exists` record as it was.
#[test]
fn an_exists_function_still_lists_every_named_choice() {
    let (_, kind) = reach_entry(
        "spec S { fn f(seed: i32) exists { let bit: i32 = @; assume { assert(bit == seed); } \
         exists { let w: i32 = @; assert(w == bit); } } }",
    );
    let SpecKind::Exists(meta) = kind else {
        panic!("an `exists` body is an exists obligation");
    };
    assert_eq!(meta.visible_locs, vec![0, 1, 2]);
}

/// An anonymous `@` under a nested `exists` of a `unique` function belongs to
/// that `exists`; only one written directly in the body is refused.
#[test]
fn an_anonymous_choice_under_a_nested_exists_of_a_unique_function_is_accepted() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let nested = format!(
        "{prelude} spec S {{ fn f(seed: i32) unique {{ let bit: i32 = @; \
         assume {{ assert(bit == seed); }} exists {{ assert(g(@) == bit); }} }} }}"
    );
    assert!(!ok(&nested).is_empty());
    let direct = err(&format!(
        "{prelude} spec S {{ fn f(seed: i32) unique {{ let bit: i32 = @; \
         assume {{ assert(bit == seed); }} assert(g(@) == bit); }} }}"
    ));
    assert_eq!(direct.matches("error[P012]").count(), 1, "{direct}");
    assert!(
        direct.contains("anonymous `@` in a `unique` spec function"),
        "{direct}"
    );
}

/// The refusals a `unique` block has, a `unique`-quantified function has too,
/// in its own words, each raised once.
#[test]
fn a_unique_function_refuses_what_a_unique_block_refuses() {
    let arm = err("spec S { fn f(c: bool) unique { let x: i32 = @; assume { assert(x == 1); } \
                   if c { let y: i32 = @; assert(y == x); } } }");
    assert_eq!(arm.matches("error[").count(), 1, "{arm}");
    assert!(
        arm.contains("error[P019]")
            && arm.contains("`y` is drawn inside an `if` branch of a `unique`-quantified function")
            && arm.contains("declare `let y: i32 = @;` directly in the function body"),
        "{arm}"
    );
    for src in [
        "spec S { fn only(n: i32) unique { assert(n == n); } }",
        "spec S { fn only(n: i32) unique { exists { let z: i32 = @; assert(z == n); } } }",
    ] {
        let none = err(src);
        assert_eq!(none.matches("error[").count(), 1, "{src}\n{none}");
        assert!(
            none.contains("error[P020]")
                && none.contains("`only` is `unique`-quantified but draws no value of its own"),
            "{src}\n{none}"
        );
    }
}

/// The block's own refusals hold in a reachability body, each raised once.
#[test]
fn a_unique_block_in_a_reachability_body_keeps_its_refusals() {
    let prelude = "fn g(x: i32) -> i32 { return x; }";
    let none = err("spec S { fn f(n: i32) exists { let k: i32 = @; unique { \
                    assert(k == n); } } }");
    assert_eq!(none.matches("error[").count(), 1, "{none}");
    assert!(none.contains("error[P020]"), "{none}");

    let anonymous = err(&format!(
        "{prelude} spec S {{ fn f(n: i32) exists {{ unique {{ let x: i32 = @; \
         assert(g(@) == x); }} }} }}"
    ));
    assert_eq!(anonymous.matches("error[").count(), 1, "{anonymous}");
    assert!(
        anonymous.contains("error[P012]")
            && anonymous.contains("anonymous `@` in a `unique` block"),
        "{anonymous}"
    );

    let nested = err("spec S { fn f(n: i32) exists { unique { let x: i32 = @; if x > 0 { \
                      let y: i32 = @; assert(y == x); } } } }");
    assert_eq!(nested.matches("error[").count(), 1, "{nested}");
    assert!(
        nested.contains("error[P019]") && nested.contains("of a `unique` block"),
        "{nested}"
    );

    let mut deep = String::new();
    for level in 0..4 {
        deep.push_str(&format!(
            "unique {{ let v{level}: i32 = @; assert(v{level} == {level}); "
        ));
    }
    deep.push_str(&"}".repeat(4));
    let deep = err(&format!("spec S {{ fn f() exists {{ {deep} }} }}"));
    assert_eq!(deep.matches("error[P021]").count(), 1, "{deep}");

    let forall = err("spec S { fn f(n: i32) exists { unique { let x: i32 = @; \
                      assert(x == n); forall { assert(x == n); } } } }");
    assert!(forall.contains("error[P007]"), "{forall}");
}

/// An `assume` arm is the `assume` block: a filter, not a claim. Each spelling
/// pair below must translate to the same tree, on either arm and in both
/// universal modes.
#[test]
fn an_assume_if_arm_reads_as_its_explicit_spelling() {
    let pairs = [
        (
            "{ let n: i32 = @; if n > 0 assume { assert(n > 5); } assert(n != 3); }",
            "{ let n: i32 = @; if n > 0 { assume { assert(n > 5); } } assert(n != 3); }",
        ),
        (
            "{ let n: i32 = @; if n > 0 { assert(n > 1); } else assume { assert(n < 0); } \
             assert(n != 3); }",
            "{ let n: i32 = @; if n > 0 { assert(n > 1); } else { assume { assert(n < 0); } } \
             assert(n != 3); }",
        ),
        (
            "{ exists { let k: i32 = @; assume { assert(k == 0); } forall { let y: i32 = @; \
             if y > k assume { assert(y > 5); } assert(y + k == y); } } }",
            "{ exists { let k: i32 = @; assume { assert(k == 0); } forall { let y: i32 = @; \
             if y > k { assume { assert(y > 5); } } assert(y + k == y); } } }",
        ),
    ];
    for (arm, explicit) in pairs {
        assert_eq!(
            obligation_of("", &format!("forall {arm}")),
            obligation_of("", &format!("forall {explicit}")),
            "{arm}"
        );
    }
}

/// The filter an `assume` arm states is not an obligation: the arm's own
/// condition must not appear as something to prove.
#[test]
fn an_assume_if_arm_states_no_obligation_of_its_own() {
    let filtered = obligation_of(
        "",
        "forall { let n: i32 = @; if n > 0 assume { assert(n > 5); } assert(n != 3); }",
    );
    let bare = obligation_of("", "forall { let n: i32 = @; assert(n != 3); }");
    assert_eq!(filtered, bare);
}

/// On the existential and reachability paths an `assume` is a conjunct either
/// way, so an `assume` arm and a plain arm agree there.
#[test]
fn an_assume_if_arm_is_a_conjunct_on_the_existential_path() {
    assert_eq!(
        obligation_of(
            "",
            "forall { exists { let k: i32 = @; if k > 0 assume { assert(k == 1); } } }"
        ),
        obligation_of(
            "",
            "forall { exists { let k: i32 = @; if k > 0 { assert(k == 1); } } }"
        ),
    );
    assert_eq!(
        obligation_of(
            "",
            "exists { let k: i32 = @; if k > 0 assume { assert(k == 1); } }"
        ),
        obligation_of(
            "",
            "exists { let k: i32 = @; if k > 0 { assert(k == 1); } }"
        ),
    );
}

/// A `forall` arm in a reachability body is refused once, not once by the arm
/// and again by the block it now goes through.
#[test]
fn p007_fires_once_for_a_forall_if_arm_in_a_reachability_body() {
    let e = err("spec S { fn f(x: i32) exists { let n: i32 = @; if n > 0 forall { \
                 assert(n > x); } } }");
    assert_eq!(e.matches("error[P007]").count(), 1, "{e}");
}

/// The nested universal binder is a real `Hall`, never an `HA_ex`. Reading the
/// binder off the tree rather than comparing the whole obligation keeps this
/// pinned even if the surrounding shape changes.
#[test]
fn the_nested_universal_binder_is_not_an_existential() {
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let x: i32 = @; assert(x >= k); } } }";
    let HAssert::Ex(outer) = obligation_of("", body) else {
        panic!("the enclosing `exists` binds the witness");
    };
    let HAssert::And(_, constrained) = *outer else {
        panic!("the existential types its witness ahead of what it claims");
    };
    let HAssert::And(_, inner) = *constrained else {
        panic!("the existential conjoins its filter with the nested claim");
    };
    assert!(
        matches!(*inner, HAssert::All(_)),
        "the nested `forall` must bind a universal variable, got {inner:?}"
    );
}

// ----- 17. declared value domains of narrow scalars -----------------------

fn leu(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::LeU, l, r)
}

/// The zero-extending sub-word widths are bounded *unsigned*, strictly, at the
/// exclusive top of the set their normalization mask produces. The whole
/// obligation is compared literally here rather than through `guard_of`,
/// because the signedness and the strictness are exactly what a downstream
/// narrow-idiom lemma matches on and a wrong choice reads as plausible.
#[test]
fn a_u8_draw_is_bounded_unsigned_below_its_exclusive_top() {
    let body = "forall { let a: u8 = @; assert(a <= 200); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(256)))),
            nz(leu(local(0), i32c(200)))
        )
    );
}

#[test]
fn a_u16_draw_is_bounded_unsigned_below_its_exclusive_top() {
    let body = "forall { let a: u16 = @; assert(a <= 1000); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(65536)))),
            nz(leu(local(0), i32c(1000)))
        )
    );
}

/// A sign-extending width states *both* bounds: the assertion language has no
/// range predicate, so a one-sided signed bound would characterize nothing —
/// every negative value below the lower end would still satisfy it.
#[test]
fn an_i8_draw_is_bounded_by_a_signed_pair() {
    let body = "forall { let a: i8 = @; assert(a <= 100); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(nz(les(i32c(-128), local(0))), nz(lts(local(0), i32c(128))))
            ),
            nz(rel(HNumType::I32, HRelop::LeS, local(0), i32c(100)))
        )
    );
}

#[test]
fn an_i16_draw_is_bounded_by_a_signed_pair() {
    let body = "forall { let a: i16 = @; assert(a <= 100); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(
                guard(0),
                and(
                    nz(les(i32c(-32768), local(0))),
                    nz(lts(local(0), i32c(32768)))
                )
            ),
            nz(rel(HNumType::I32, HRelop::LeS, local(0), i32c(100)))
        )
    );
}

/// `bool` has two normalization forms in compiled code — a mask for a draw, a
/// non-zero test for an entry parameter — and both land on `{0, 1}`, so one
/// bound covers the declaration.
#[test]
fn a_bool_draw_is_bounded_below_two() {
    let body = "forall { let a: bool = @; assert(a); }";
    assert_eq!(
        obligation_of("", body),
        imp(and(guard(0), nz(ltu(local(0), i32c(2)))), nz(local(0)))
    );
}

/// An enum's domain is its zero-based tags, so the bound is the variant count
/// and moves with it. Two enums of different sizes pin that it is the count
/// rather than a constant.
#[test]
fn an_enum_draw_is_bounded_by_its_variant_count() {
    let body = "forall { let b: Bit = @; assert(b == Bit::Off); }";
    assert_eq!(
        obligation_of("enum Bit { Off, On }", body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(2)))),
            nz(eqs(local(0), i32c(0)))
        )
    );
    let body = "forall { let d: Dir = @; assert(d == Dir::W); }";
    assert_eq!(
        obligation_of("enum Dir { N, E, S, W }", body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(4)))),
            nz(eqs(local(0), i32c(3)))
        )
    );
}

/// A `::`-qualified enum resolves to the same variant count an unqualified one
/// would, through the by-path lookup: a bare name and a path must classify
/// identically or a cross-module declaration would silently lose its bound.
#[test]
fn a_cross_module_enum_draw_resolves_its_variant_count() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nspec S {\n  fn f() forall {\n    let c: lib::Level = @;\n    assert(c == c);\n  }\n}\n",
        ),
        (vec!["lib"], "pub enum Level { Low, Mid, High }\n"),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(
        obligation_named(&map, "S", "S.f"),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(3)))),
            nz(eqs(local(0), local(0)))
        )
    );
}

/// A cross-module enum whose name collides with a local one resolves by the
/// *key* the type checker recorded, not by the name.
///
/// The two lookups the resolver tries in order disagree here and only here: a
/// bare-name lookup relative to the referencing file finds the local `Level`,
/// while the key names the one the callee declared. The site is an anonymous
/// `@` in call-argument position, so the domain comes from a *recorded*
/// expression type — the resolved spelling, the only carrier that has a key at
/// all — and the callee's three variants are the set the choice ranges over.
///
/// The collision is what makes this observable. Resolving by name here would
/// bound the choice at the local declaration's variant count, and a *tighter*
/// universal antecedent is the unsound direction: it makes a claim provable
/// over fewer values than the program can produce. Code generation resolves the
/// same pair in the same order when it emits the draw's normalization, so the
/// two would also stop agreeing about the value set.
#[test]
fn a_colliding_cross_module_enum_argument_resolves_by_key_not_by_name() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nenum Level { Only }\nspec S {\n  fn f() forall {\n    \
             assert(lib::g(@) == 1);\n  }\n}\n",
        ),
        (
            vec!["lib"],
            "pub enum Level { Low, Mid, High }\npub fn g(v: Level) -> i32 {\n  return 1;\n}\n",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(
        obligation_named(&map, "S", "S.f"),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(3)))),
            nz(eqs(app("lib.g", vec![local(0)]), i32c(1)))
        )
    );
}

/// The four full widths are untouched: their antecedent is exactly one
/// `HA_has_type` and nothing beside it, so a bound stated where the declaration
/// already admits every value of its class fails here rather than quietly
/// moving every existing obligation.
#[test]
fn the_full_widths_state_their_typing_and_nothing_else() {
    for decl_ty in ["i32", "u32", "i64", "u64"] {
        let body = format!("forall {{ let x: {decl_ty} = @; assert(x == x); }}");
        let obligation = obligation_of("", &body);
        let HAssert::Imp(antecedent, _) = obligation else {
            panic!("expected a guarded implication for `{decl_ty}`, got {obligation:?}");
        };
        assert_eq!(
            *antecedent,
            hastype(local(0), guard_width(decl_ty)),
            "a `{decl_ty}` slot admits every value of its class, so it states only its typing"
        );
    }
}

/// A narrow *parameter* states the same set a narrow draw does. A `spec`
/// function is compiled in proof mode but never exported, so its parameters
/// receive neither ABI normalization nor an enum tag guard: the antecedent is
/// the only place the declaration's meaning is written down.
#[test]
fn a_narrow_spec_parameter_states_its_domain() {
    let source = "spec S { fn f(p: u8) forall { assert(p <= 255); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(256)))),
            nz(leu(local(0), i32c(255)))
        )
    );
}

/// An existential bound is an `HA_and` conjunct *inside* its binder, never an
/// antecedent. In antecedent position the prover would pick a witness that
/// refutes the bound and discharge the obligation without ever meeting the
/// payload, so the connective is asserted on its own as well as through the
/// whole tree.
#[test]
fn an_existential_narrow_draw_bounds_its_witness_as_a_conjunct() {
    let body = "forall { exists { let a: u8 = @; assert(a == 44); } }";
    assert_eq!(
        obligation_of("", body),
        exd("u8", teq(lvar(0), i32c(44)))
    );
    let HAssert::Ex(inner) = obligation_of("", body) else {
        panic!("the existential `@` binds a witness");
    };
    assert!(
        matches!(*inner, HAssert::And(..)),
        "the bound must constrain the witness, not sit in an antecedent the witness can \
         refute: {inner:?}"
    );
}

/// An existential `@` nothing reads keeps its vacuity. The bound is dropped
/// with every other unread binder definition, so the obligation still folds to
/// `HA_true` and is still refused. Conjoined unconditionally it would be
/// trivially true, say nothing about the program, and no longer look vacuous.
#[test]
fn an_unread_existential_narrow_draw_stays_vacuous_and_is_refused() {
    let unread = err("spec S { fn f() forall { exists { let a: u8 = @; } } }");
    assert!(unread.contains("error[P010]"), "{unread}");
}

/// Under the nested universal quantifier the bound lands inside the `Hall`,
/// beside the typing guard and under the same implication. Both name a
/// `T_lvar`, which denotes nothing outside the binder that introduced it.
#[test]
fn a_nested_universal_narrow_draw_states_its_domain_inside_its_hall() {
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let x: u8 = @; assert(x <= 200); } } }";
    assert_eq!(
        obligation_of("", body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(imp(
                and(hastype(lvar(0), HNumType::I32), nz(ltu(lvar(0), i32c(256)))),
                nz(leu(lvar(0), i32c(200)))
            ))
        ))
    );
}

/// An anonymous `@` has no annotation, so its domain comes from the type
/// recorded for the argument — the callee's declared parameter type — exactly
/// as its guard width does.
#[test]
fn an_anonymous_narrow_argument_takes_its_domain_from_the_callee() {
    let prelude = "fn g(x: u8) -> i32 {\n  return 1;\n}";
    let body = "forall { assert(g(@) == 1); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            and(guard(0), nz(ltu(local(0), i32c(256)))),
            nz(eqs(app("g", vec![local(0)]), i32c(1)))
        )
    );
}

/// An `@` written as an operand, in parentheses, as a condition or as an
/// aggregate's leaf states what binding it to a name first would: the draw is
/// the same one, taken at the same type and read once. In the nested blocks the
/// binder differs in scope, so the two spellings are compared in the universal
/// mode, where a draw takes a slot whichever way it is written.
#[test]
fn an_unnamed_draw_states_what_the_named_one_does() {
    let prelude = "struct P { x: i64; y: u8; }\nenum E { A, B, C }\n\
                   fn g(x: i64) -> i64 {\n  return x;\n}";
    for (ty, unnamed, named) in [
        ("i64", "let n: i64 = 0 - @; assert(n > 0);", "let n: i64 = 0 - d; assert(n > 0);"),
        ("u8", "let n: u8 = @ ^ 1; assert(n > 0);", "let n: u8 = d ^ 1; assert(n > 0);"),
        ("i16", "let n: i16 = (@); assert(n > 0);", "let n: i16 = (d); assert(n > 0);"),
        ("u32", "let n: u32 = 1 + @; assert(n * n > 0);", "let n: u32 = 1 + d; assert(n * n > 0);"),
        ("bool", "let b: bool = @ && @; assert(b);", "let b: bool = d && @; assert(b);"),
        ("i64", "assert(g(-(@ + 1)) == 1);", "assert(g(-(d + 1)) == 1);"),
        ("E", "let e: E = (@); assert(e == E::A);", "let e: E = d; assert(e == E::A);"),
        ("bool", "assert(@);", "assert(d);"),
        ("bool", "if @ { assert(false); } else { assert(true == false); }",
         "if d { assert(false); } else { assert(true == false); }"),
        ("i64", "let p: P = P { x: @, y: 1 }; assert(p.x > p.x);",
         "let p: P = P { x: d, y: 1 }; assert(p.x > p.x);"),
        ("u8", "let a: [u8; 2] = [3, @ >> 1]; assert(a[1] > a[0]);",
         "let a: [u8; 2] = [3, d >> 1]; assert(a[1] > a[0]);"),
        ("u128", "let n: u128 = @ + 1; assert(n > 0);", "let n: u128 = d + 1; assert(n > 0);"),
        ("i128", "let n: i128 = 1 - (@); assert(n > 0);", "let n: i128 = 1 - (d); assert(n > 0);"),
    ] {
        assert_eq!(
            obligation_of(prelude, &format!("forall {{ {unnamed} }}")),
            obligation_of(prelude, &format!("forall {{ let d: {ty} = @; {named} }}")),
            "{unnamed}"
        );
    }
}

/// Every `@` is a draw of its own, so two of them in one expression are two
/// independent choices and never one value read twice.
#[test]
fn two_unnamed_draws_in_one_expression_are_independent() {
    let sub = bin(HNumType::I64, HBinop::Sub, local(0), local(1));
    assert_eq!(
        obligation_of("", "forall { let n: i64 = @ - @; assert(n == 0); }"),
        imp(and(hastype(local(0), HNumType::I64), hastype(local(1), HNumType::I64)), nz(rel(HNumType::I64, HRelop::Eq, sub, i64c(0))))
    );
}

/// Under `exists` an operand draw is a bounded binder of its own type.
#[test]
fn an_unnamed_operand_draw_binds_existentially() {
    let sum = bin(HNumType::I32, HBinop::Add, lvar(0), i32c(1));
    assert_eq!(
        obligation_of("", "forall { exists { let k: i32 = 1; assert(@ + k == 7); } }"),
        exd("i32", teq(sum, i32c(7)))
    );
}

/// In an `exists` function the operand draw reads the choice parameter the
/// compiled body takes for it, and is no part of what the function names.
#[test]
fn an_unnamed_operand_draw_reads_its_choice_parameter() {
    let map = ok("spec S { fn f(x: i32) exists { assert(x == wrapping(@ + 1)); } }");
    let entry = sole_entry(&map, "S");
    assert_eq!(
        entry.hassert,
        teq(local(0), bin(HNumType::I32, HBinop::Add, local(1), i32c(1)))
    );
    assert_eq!(
        entry.kind,
        SpecKind::Exists(ReachMeta { entry_arity: 1, visible_locs: vec![0] })
    );
}

/// `unique` compares the values it names, so an operand draw is refused there
/// like an argument one.
#[test]
fn p012_rejects_an_unnamed_operand_draw() {
    for source in [
        "spec S { fn f() unique { let n: i32 = @ ^ 1; assert(n == 1); } }",
        "spec S { fn f() forall { unique { let x: i32 = @; assert(x == (@ ^ 1)); } } }",
    ] {
        let e = err(source);
        assert_eq!(e.matches("error[P012]").count(), 1, "{source}: {e}");
        assert!(e.contains("bind it first (`let c: i32 = @;`)"), "{source}: {e}");
    }
}

/// A struct or array is drawn by a `let`; a `const` holding one is not that.
#[test]
fn p006_rejects_an_aggregate_draw_outside_a_let() {
    let e = err("spec S { fn f() forall { const C: [i32; 2] = @; assert(C[0] == 1); } }");
    assert_eq!(e.matches("error[P006]").count(), 1, "{e}");
    assert!(e.contains("can only be bound by a `let`"), "{e}");
}

/// The existential twin of the anonymous form: the binder is not *pinned* — a
/// `@` is the free choice itself — but it is *bounded*, as a conjunct on the
/// binder rather than through the guard channel, which drains outside the wrap
/// where the variable is no longer bound.
#[test]
fn an_anonymous_narrow_argument_bounds_its_existential_binder() {
    let prelude = "fn g(x: u8) -> i32 {\n  return 1;\n}";
    let body = "forall { exists { assert(g(@) == 1); } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd("u8", teq(app("g", vec![lvar(0)]), i32c(1)))
    );
}

/// A reachability payload is unchanged by any of this, and stays that way on
/// purpose. It denotes against the frame an actual run reaches, where the slot
/// already holds a value the compiled body drew and masked; the judgment counts
/// only runs that reduce normally, and every payload-contributing statement
/// traps when its condition fails, so the raw reading is already restricted to
/// the vectors a proof would pick. A bound here would be dead weight at best.
#[test]
fn a_reach_mode_narrow_draw_states_no_domain() {
    let source = "spec S { fn f() exists { let a: u8 = @; assert(a == 44); } }";
    assert_eq!(sole_obligation(&ok(source), "S"), teq(local(0), i32c(44)));
}

/// The nested-universal *anonymous* `@` carries its hypothesis on the binder
/// itself rather than through the guard channel, so the two spellings of the
/// same hypothesis are pinned separately. The channel drains around the
/// statement — outside the wrap, where the variable no longer denotes — which
/// is why this position cannot reuse it, and why a domain lost here would be
/// invisible to every test of the named form.
#[test]
fn a_nested_universal_anonymous_argument_states_its_domain_on_its_binder() {
    let prelude = "fn g(x: u8) -> i32 {\n  return 1;\n}";
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { assert(g(@) == 1); } } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd(
            "i32",
            and(
            teq(lvar(0), i32c(0)),
            all(imp(
                and(hastype(lvar(0), HNumType::I32), nz(ltu(lvar(0), i32c(256)))),
                nz(eqs(app("g", vec![lvar(0)]), i32c(1)))
            ))
        ))
    );
}

/// A nested-universal binder whose variable the claim never reads keeps the
/// binder and drops its hypothesis. The binder has to stay — removing it would
/// shift the level of every binder allocated inside it — while the hypothesis
/// is an assumption about a variable nothing mentions, and stating it would put
/// an antecedent in front of a claim that has nothing to do with it.
#[test]
fn an_unread_nested_universal_binder_keeps_no_hypothesis() {
    let prelude = "fn g(x: u8) -> i32 {\n  return 1;\n}";
    let body = "forall { exists { let k: i32 = @; assume { assert(k == 0); } \
                forall { let t: i32 = g(@) + 1; assert(k == 0); } } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd(
            "i32",
            and(teq(lvar(0), i32c(0)), all(nz(eqs(lvar(1), i32c(0)))))
        )
    );
}

/// The same drop taken to its vacuous end: a nested-universal `@` in a
/// statement that contributes nothing leaves `HA_true` behind, which is refused
/// rather than emitted.
#[test]
fn a_nested_universal_binder_over_a_vacuous_statement_is_refused() {
    let prelude = "fn g(x: u8) -> i32 {\n  return 1;\n}";
    let source = format!(
        "{prelude}\nspec S {{ fn f() forall {{ exists {{ forall {{ if g(@) == 1 {{ }} }} }} }} }}"
    );
    let refused = err(&source);
    assert!(refused.contains("error[P010]"), "{refused}");
}

// ----- 18. declared value domains of aggregate leaves ---------------------

fn gtu(l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I32, HRelop::GtU, l, r)
}

/// An array's leaves state what their declared *element* type admits, so a
/// narrow element reached one aggregate level deep is exactly as constrained as
/// the same declaration written as a scalar. Without this a `u8` element would
/// range over every `i32` while a `u8` variable did not — a soundness asymmetry
/// with no justification in the language.
#[test]
fn a_narrow_array_bounds_every_leaf_at_its_element_type() {
    let body = "forall { let a: [u8; 2] = @; assert(a[0] <= a[1]); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guards_of(&[("u8", 0), ("u8", 1)]),
            nz(leu(local(0), local(1)))
        )
    );
}

/// A `bool` array's leaves land on `{0, 1}` like a `bool` variable's.
#[test]
fn a_bool_array_bounds_every_leaf_below_two() {
    let body = "forall { let a: [bool; 2] = @; assert(a[0] == a[1]); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guards_of(&[("bool", 0), ("bool", 1)]),
            nz(eqs(local(0), local(1)))
        )
    );
}

/// Rank is irrelevant: the element domain travels down every array layer, so
/// all four leaves of a `[[i8; 2]; 2]` carry the signed pair.
#[test]
fn a_multi_rank_narrow_array_bounds_every_leaf() {
    let body = "forall { let m: [[i8; 2]; 2] = @; assert(m[0][0] == m[1][1]); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            guards_of(&[("i8", 0), ("i8", 1), ("i8", 2), ("i8", 3)]),
            nz(eqs(local(0), local(3)))
        )
    );
}

/// An array of enum leaves is bounded by the variant count, exactly as an enum
/// variable is.
#[test]
fn an_enum_array_bounds_every_leaf_by_the_variant_count() {
    let body = "forall { let a: [Color; 2] = @; assert(a[0] == a[1]); }";
    assert_eq!(
        obligation_of("enum Color { Red, Green, Blue }", body),
        imp(
            and(
                and(guard(0), nz(ltu(local(0), i32c(3)))),
                and(guard(1), nz(ltu(local(1), i32c(3))))
            ),
            nz(eqs(local(0), local(1)))
        )
    );
}

/// Each struct field states its own field type's domain, so a narrow field and
/// a full-width field in the same struct get different hypotheses. A per-struct
/// or per-introduction decision would show up here as one shape for both.
#[test]
fn a_struct_bounds_each_field_at_its_own_declared_type() {
    let prelude = "struct Mixed { small: u8; wide: i32; }";
    let body = "forall { let m: Mixed = @; assert(m.small == 1 && m.wide == 2); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guards_of(&[("u8", 0), ("i32", 1)]),
            and(nz(eqs(local(0), i32c(1))), nz(eqs(local(1), i32c(2))))
        )
    );
}

/// A struct's enum field resolves its variant count, and a 64-bit field beside
/// it keeps its own class — the field loop states each field's own two halves
/// rather than one shape for the struct.
#[test]
fn a_struct_bounds_an_enum_field_by_its_variant_count() {
    let prelude = "enum Color { Red, Green, Blue }\nstruct Tagged { tag: Color; payload: i64; }";
    let body = "forall { let t: Tagged = @; assert(t.tag == Color::Red); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            and(
                and(guard(0), nz(ltu(local(0), i32c(3)))),
                hastype(local(1), HNumType::I64)
            ),
            nz(eqs(local(0), i32c(0)))
        )
    );
}

/// A one-dimensional scalar-array *field* is the second shape a struct admits,
/// and its element domain travels the same way an array introduction's does.
#[test]
fn a_narrow_array_field_bounds_its_elements() {
    let prelude = "struct Row { xs: [u16; 2]; }";
    let body = "forall { let r: Row = @; assert(r.xs[0] == r.xs[1]); }";
    assert_eq!(
        obligation_of(prelude, body),
        imp(
            guards_of(&[("u16", 0), ("u16", 1)]),
            nz(eqs(local(0), local(1)))
        )
    );
}

/// A full-width aggregate is untouched: its leaves state their typing and
/// nothing else, so a bound leaking onto a class that admits every value fails
/// here rather than quietly moving every existing obligation.
#[test]
fn a_full_width_array_states_only_its_leaf_typings() {
    let body = "forall { let a: [i32; 3] = @; assert(a[0] <= a[2]); }";
    assert_eq!(
        obligation_of("", body),
        imp(
            and(guard(0), and(guard(1), guard(2))),
            nz(rel(HNumType::I32, HRelop::LeS, local(0), local(2)))
        )
    );
}

/// A narrow aggregate *parameter* states its leaf domains too — the only mode
/// an aggregate parameter binds in, since parameters bind at function entry.
#[test]
fn a_narrow_aggregate_parameter_bounds_its_leaves() {
    let source = "spec S { fn f(a: [u8; 2]) forall { assert(a[0] <= a[1]); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(
            guards_of(&[("u8", 0), ("u8", 1)]),
            nz(leu(local(0), local(1)))
        )
    );
}

/// Under the nested universal quantifier the leaf hypotheses ride the same
/// channel a nested-universal scalar's does, and stay inside the `Hall` wraps
/// their `T_lvar`s are bound by.
#[test]
fn a_nested_universal_narrow_array_bounds_its_leaves_inside_its_halls() {
    let body = "forall { exists { forall { let a: [u8; 2] = @; assert(a[0] <= a[1]); } } }";
    assert_eq!(
        obligation_of("", body),
        all(all(imp(
            and(
                and(hastype(lvar(1), HNumType::I32), nz(ltu(lvar(1), i32c(256)))),
                and(hastype(lvar(0), HNumType::I32), nz(ltu(lvar(0), i32c(256))))
            ),
            nz(leu(lvar(1), lvar(0)))
        )))
    );
}

/// An existential aggregate bounds each witness as an `HA_and` conjunct inside
/// that witness's own binder — never an antecedent, which the prover could
/// refute to discharge the obligation without meeting the payload.
#[test]
fn an_existential_narrow_array_bounds_each_witness_as_a_conjunct() {
    let body = "forall { exists { let a: [u8; 2] = @; assert(a[0] > 200); } }";
    assert_eq!(
        obligation_of("", body),
        exd("u8", ex(nz(gtu(lvar(1), i32c(200)))))
    );
}

/// The bound belongs to the leaf that was allocated it. The binders wrap
/// innermost-first, so the last leaf allocated is the innermost quantifier;
/// walking them the other way would attach each bound to a different leaf, and
/// with leaves of two declared types that shows up as a `u8` bound over the
/// `i8` field and back.
#[test]
fn an_existential_struct_bounds_each_witness_at_its_own_field_type() {
    let prelude = "struct Pair { small: u8; signed: i8; }";
    let body = "forall { exists { let p: Pair = @; assert(p.small == 1 && p.signed == 2); } }";
    assert_eq!(
        obligation_of(prelude, body),
        exd(
            "u8",
            exd("i8", and(teq(lvar(1), i32c(1)), teq(lvar(0), i32c(2))))
        )
    );
}

/// A leaf the claim never reads keeps its binder and drops its bound, like
/// every other unread binder definition. Reading only the *second* leaf pins
/// which binder the surviving bound sits on: the outer binder is the unread
/// one, so a bound there would be over the wrong variable as well as
/// trivially satisfiable.
#[test]
fn an_unread_existential_array_leaf_carries_no_bound() {
    let body = "forall { exists { let a: [u8; 2] = @; assert(a[1] == 1); } }";
    assert_eq!(
        obligation_of("", body),
        ex(exd("u8", teq(lvar(0), i32c(1))))
    );
}

/// An existential aggregate nothing reads keeps its vacuity: every bound is
/// dropped, the binders collapse, and the obligation is still refused rather
/// than becoming a trivially true range claim.
#[test]
fn an_unread_existential_narrow_array_stays_vacuous_and_is_refused() {
    let unread = err("spec S { fn f() forall { exists { let a: [u8; 2] = @; } } }");
    assert!(unread.contains("error[P010]"), "{unread}");
}

/// The asymmetry this closes, stated as the two spellings of one claim: a
/// witness outside the declared domain is refutable at scalar position and at
/// aggregate position alike. Both emit the same bound over the witness they
/// read, so neither can be discharged by a value the program cannot draw.
#[test]
fn a_witness_outside_the_declared_domain_is_bounded_at_either_nesting() {
    let scalar = "forall { exists { let a: u8 = @; assert(a > 255); } }";
    assert_eq!(
        obligation_of("", scalar),
        exd("u8", nz(gtu(lvar(0), i32c(255))))
    );
    let leaf = "forall { exists { let a: [u8; 2] = @; assert(a[0] > 255); } }";
    assert_eq!(
        obligation_of("", leaf),
        exd("u8", ex(nz(gtu(lvar(1), i32c(255)))))
    );
}

// ----- 19. uninhabited declared types -------------------------------------

/// The refusal every position shares: a variantless enum admits no value, so
/// there is nothing to quantify. `⊥` would discharge every claim over it for
/// the wrong reason and any inhabited bound would be a lie, so the introduction
/// is refused instead of encoded.
fn uninhabited_refusal(source: &str) -> String {
    let refused = err(source);
    assert!(
        refused.contains("error[P015]"),
        "expected the uninhabited-type refusal, got {refused}"
    );
    refused
}

/// A `let … = @;` at a variantless enum, in every mode the statement translator
/// has. The universal, nested-universal and existential modes all quantify the
/// declaration outright; the reachability mode quantifies it operationally,
/// through a choice parameter of a run — no reading of it has a value to offer,
/// so all four refuse.
#[test]
fn a_variantless_enum_draw_is_refused_in_every_mode() {
    let univ = uninhabited_refusal(
        "enum Void { }\nspec S { fn f() forall { let a: Void = @; assert(a == a); } }",
    );
    assert!(
        univ.contains("`@` over enum `Void`, which has no variants, quantifies nothing"),
        "{univ}"
    );
    assert!(univ.contains("give `Void` at least one variant"), "{univ}");

    uninhabited_refusal(
        "enum Void { }\nspec S { fn f() forall { exists { let a: Void = @; assert(a == a); } } }",
    );
    uninhabited_refusal(
        "enum Void { }\nspec S { fn f() forall { exists { forall { let a: Void = @; \
         assert(a == a); } } } }",
    );
    uninhabited_refusal(
        "enum Void { }\nspec S { fn f() exists { let a: Void = @; assert(a == a); } }",
    );
}

/// A *parameter* is refused in the reader's own words: it is a declaration, not
/// a `@`, and naming it as one would send the author looking for a draw that is
/// not there.
#[test]
fn a_variantless_enum_parameter_is_refused_by_name() {
    let refused =
        uninhabited_refusal("enum Void { }\nspec S { fn f(p: Void) forall { assert(p == p); } }");
    assert!(
        refused.contains("parameter `p` over enum `Void`, which has no variants"),
        "{refused}"
    );
}

/// An anonymous call-argument `@` takes its domain from the callee's declared
/// parameter type, so an uninhabited parameter there is refused at the call
/// site — where the `@` the author can remove actually is.
///
/// All three modes this position reaches, because the refusal is raised ahead of
/// the mode split rather than on the branch that happens to want the domain. The
/// third wrapper is an `exists`-quantified *function*, whose body translates in
/// the reachability mode: there a `@` is an operationally existential choice
/// parameter and the domain is never read at all, so a refusal placed after the
/// split would silently let an uninhabited choice through.
#[test]
fn a_variantless_enum_call_argument_is_refused() {
    let prelude = "enum Void { }\nfn g(v: Void) -> i32 {\n  return 1;\n}";
    uninhabited_refusal(&format!(
        "{prelude}\nspec S {{ fn f() forall {{ assert(g(@) == 1); }} }}"
    ));
    uninhabited_refusal(&format!(
        "{prelude}\nspec S {{ fn f() forall {{ exists {{ assert(g(@) == 1); }} }} }}"
    ));
    uninhabited_refusal(&format!(
        "{prelude}\nspec S {{ fn f() exists {{ assert(g(@) == 1); }} }}"
    ));
}

/// An aggregate leaf is refused too — the leaf is a quantified variable like
/// any other, and an array of an uninhabited type is itself uninhabited.
///
/// One line for the array whatever its length, but not because the enumeration
/// is de-duplicated: an array shape holds one element shape however many
/// elements it has, so a walk over the shape visits its scalar leaf exactly
/// once. What the count pins here is that the shape walk does not multiply the
/// element out — the de-duplication itself is what
/// [`two_leaves_of_one_uninhabited_enum_are_one_refusal`] covers, over the only
/// shape that can reach a second leaf of the same declaration.
#[test]
fn a_variantless_enum_aggregate_leaf_is_refused() {
    let refused = uninhabited_refusal(
        "enum Void { }\nspec S { fn f() forall { let a: [Void; 2] = @; assert(a[0] == a[1]); } }",
    );
    assert!(
        refused.contains("a leaf of the `@` over enum `Void`"),
        "{refused}"
    );
    assert_eq!(
        refused.lines().count(),
        1,
        "an array shape holds one element shape, so its leaf is visited once: {refused}"
    );

    let field = uninhabited_refusal(
        "enum Void { }\nstruct Holder { tag: Void; n: i32; }\n\
         spec S { fn f(h: Holder) forall { assert(h.n == 1); } }",
    );
    assert!(
        field.contains("a leaf of parameter `h` over enum `Void`"),
        "{field}"
    );
}

/// Two fields of the *same* variantless enum are one mistake, reported once.
///
/// A struct is the only shape whose walk reaches two distinct leaves of one
/// declaration — an array holds a single element shape — so this is the one
/// source that can produce a duplicate at all, and the only place the
/// enumeration's per-name collapse is observable. Reporting it twice would send
/// the author to one declaration twice.
#[test]
fn two_leaves_of_one_uninhabited_enum_are_one_refusal() {
    let refused = uninhabited_refusal(
        "enum Void { }\nstruct Both { a: Void; b: Void; }\n\
         spec S { fn f() forall { let x: Both = @; assert(x.a == x.b); } }",
    );
    assert_eq!(
        refused.lines().count(),
        1,
        "one declaration to change is one refusal: {refused}"
    );
}

/// Two variantless enums in one aggregate are two mistakes, and the author
/// should see both rather than recompiling to find the second.
#[test]
fn two_uninhabited_leaf_enums_are_refused_separately() {
    let refused = uninhabited_refusal(
        "enum Void { }\nenum Nil { }\nstruct Both { a: Void; b: Nil; }\n\
         spec S { fn f() forall { let x: Both = @; assert(x.a == x.a); } }",
    );
    assert!(refused.contains("enum `Void`"), "{refused}");
    assert!(refused.contains("enum `Nil`"), "{refused}");
}

/// Nothing outside a specification body is touched. Analysis rule `A009` warns
/// about the declaration itself and executable code generation compiles a
/// program that uses one, so a variantless enum reaching this pass only through
/// executable code raises nothing: the refusal is about *quantifying* an
/// uninhabited type, which is something only a specification does.
#[test]
fn a_variantless_enum_outside_a_specification_is_untouched() {
    let source = "enum Void { }\nfn use_it(v: Void) -> i32 {\n  return 0;\n}\n\
                  spec S { fn f(p: i32) forall { assert(p == p); } }";
    assert_eq!(
        sole_obligation(&ok(source), "S"),
        imp(guard(0), nz(eqs(local(0), local(0))))
    );
}

// ----- 20. arithmetic mode in a specification body (P017, P018) -----------

/// A callee this pass cannot resolve is counted as trapping.
///
/// Failing open would let a false obligation ship green through a gate that
/// admits open proofs, which is the outcome the rule exists to prevent. Driving
/// the pass without compiling the bodies is what makes the arm observable at
/// all: executable lowering refuses an unresolvable callee first, so on the
/// whole-compiler path this is a fallback nothing reaches — which is the point.
/// The rule has to hold whether or not today's front end can produce the case.
#[test]
fn p018_counts_an_unresolvable_callee_as_trapping() {
    // A parenthesized callee: none of the three shapes code generation
    // resolves a call from. The type checker refuses it now, so the pass is
    // driven over the context that refusal leaves behind, which is the only way
    // left to put the shape in front of the arm.
    let parsed = inference_parser::parse(
        "fn step(a: i32) -> i32 { return a + 1; } \
         spec S { fn f(lo: i32) exists { let n: i32 = @; assume { assert(n >= lo); } \
         (step)(n); assert(n >= lo); } }",
    );
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let outcome = inference_type_checker::check_with_diagnostics(parsed.arena);
    assert!(
        matches!(
            outcome.errors.as_slice(),
            [d] if matches!(d.error, inference_type_checker::errors::TypeCheckError::CalleeNotAFunction { .. })
        ),
        "the callee is the only thing the type checker refuses here"
    );
    let (_, diagnostics) = translate(&outcome.typed_context);
    let e = diagnostics.join("\n");
    assert!(e.contains("error[P018]"), "{e}");
    assert!(
        e.contains("reaches a call whose callee code generation cannot resolve"),
        "{e}"
    );
    assert!(
        e.contains("because the alternative is a false obligation shipping green through a Rocq \
                    gate that admits open proofs"),
        "the arm must state the rule rather than a finding about the callee: {e}"
    );
}

/// A callee whose only guard is a checked conversion that can lose a value is
/// reached all the same, and the message says a conversion can be what traps.
#[test]
fn p018_counts_a_callee_whose_only_guard_is_a_conversion() {
    let e = err(
        "fn narrow(a: i32) -> u8 { return a as u8; } \
         spec S { fn f(lo: i32) exists { let n: i32 = @; assume { assert(n >= lo); } \
         narrow(n); assert(n >= lo); } }",
    );
    assert!(e.contains("error[P018]"), "{e}");
    assert!(
        e.contains(
            "reaches arithmetic that traps on overflow, or a conversion that traps on a value \
             its target cannot hold, in `narrow`"
        ),
        "{e}"
    );
}

/// The same call in a `forall` body raises nothing: no judgment reduces that
/// body, so there is no activation for a callee's trap to empty.
#[test]
fn p018_leaves_a_universal_body_alone() {
    let map = ok(
        "fn step(a: i32) -> i32 { return checked(a + 1); } \
         spec S { fn f(x: i32) forall { let y: i32 = step(x); assert(y >= x); } }",
    );
    assert!(map.contains_key("S"), "the obligation must still be emitted");
}

/// A reachability body whose arithmetic is spelled `wrapping(...)` is accepted,
/// and the obligation it produces is the one the unmarked body produced under a
/// modular default.
///
/// The equality is the whole argument for the annotation being a remedy rather
/// than a second rejection: it changes what the compiled body computes, and it
/// changes nothing about the claim. Stating it across the two polarities is
/// what makes it checkable at all — the unmarked spelling is exactly what this
/// rule refuses once the default traps, so the body it has to be compared with
/// is the one that shipped before.
#[test]
fn p017_accepts_a_modular_reachability_body_without_changing_its_obligation() {
    let program = |arithmetic: &str| {
        format!(
            "spec S {{ fn f(lo: i32) exists {{ let n: i32 = @; \
             assume {{ assert(n >= lo); }} assert({arithmetic} >= lo); }} }}"
        )
    };
    let annotated = ok_under(&program("wrapping(n + n)"), ArithMode::Checked);
    let unmarked = ok_under(&program("n + n"), ArithMode::Wrapping);
    assert_eq!(
        sole_obligation(&annotated, "S"),
        sole_obligation(&unmarked, "S")
    );
}

/// Both `P017` wordings describe the default the module is being compiled at,
/// not a compiled-in constant.
///
/// The two sentences are opposite halves of one fact: the payload wording says
/// an obligation term is where arithmetic does *not* trap, and the reachability
/// wording says a retained body is where it does. Reading them from different
/// sources would let one compilation raise both and describe two languages, so
/// the same source is compiled at each polarity here and each message is held
/// to the clause its own polarity makes true — including where that clause is
/// nothing at all, because under a wrapping default there is no contrast for
/// the payload wording to draw.
///
/// The reachability wording's *opening* is not the default's to decide. It names
/// the operator as the author spelled it, so an explicit `checked(...)` and an
/// operator left unmarked read differently at the same polarity, and an
/// unmarked one is not refused at all under a wrapping default — it carries no
/// guard there, which is why the unmarked opening is pinned only at the checked
/// one.
#[test]
fn both_p017_wordings_read_the_default_the_module_is_compiled_at() {
    const PAYLOAD: &str = "fn main() -> i32 { return 0; } \
                           spec S { fn f(a: i32, b: i32) forall { assert(checked(a + b) == 0); } }";
    const RETAINED: &str = "fn main() -> i32 { return 0; } \
                            spec S { fn f(lo: i32) exists { let n: i32 = @; \
                            assume { assert(n >= lo); } assert(checked(n + n) >= lo); } }";
    const RETAINED_UNMARKED: &str = "fn main() -> i32 { return 0; } \
                            spec S { fn f(lo: i32) exists { let n: i32 = @; \
                            assume { assert(n >= lo); } assert(n + n >= lo); } }";

    let payload_wrapping = err_under(PAYLOAD, ArithMode::Wrapping);
    assert!(
        payload_wrapping.contains("mean here, because a bound on the true mathematical result"),
        "{payload_wrapping}"
    );
    assert!(
        !payload_wrapping.contains("the one place in the language"),
        "under a wrapping default a specification body is not the one place arithmetic wraps, \
         and the sentence says nothing about a language this module is not compiled at: \
         {payload_wrapping}"
    );
    let payload_checked = err_under(PAYLOAD, ArithMode::Checked);
    assert!(
        payload_checked
            .contains("and it is the one place in the language where they do not trap on overflow"),
        "{payload_checked}"
    );

    let retained_wrapping = err_under(RETAINED, ArithMode::Wrapping);
    assert!(
        retained_wrapping.contains("a `checked(...)` here would emit a trap"),
        "{retained_wrapping}"
    );
    let retained_checked = err_under(RETAINED, ArithMode::Checked);
    assert!(
        retained_checked.contains("arithmetic traps on overflow everywhere else in the language"),
        "{retained_checked}"
    );

    for rendered in [&retained_wrapping, &retained_checked] {
        assert!(
            rendered.contains("inside a `checked(...)` has no place in the body of"),
            "an operator the author wrote `checked(...)` around is not unmarked at either \
             polarity: {rendered}"
        );
    }
    let unmarked_checked = err_under(RETAINED_UNMARKED, ArithMode::Checked);
    assert!(
        unmarked_checked.contains("a `+` at `i32` has no place unmarked in the body of"),
        "{unmarked_checked}"
    );
    let ctx = type_check(RETAINED_UNMARKED);
    let (_, wrapping_diagnostics) = translate_under(&ctx, ArithMode::Wrapping);
    assert!(
        wrapping_diagnostics.is_empty(),
        "an unmarked operator carries no guard under a wrapping default, so the wording that \
         calls one unmarked has no polarity twin: {wrapping_diagnostics:?}"
    );
}

/// The two registries of this module's own functions hold the same keys.
///
/// Code generation numbers functions in one map and the specification pass
/// builds a second one from the same buckets to decide which calls it can
/// follow. Nothing forces them to agree: they are built by different code, and
/// the resolution both share consults the specification pass's map as the
/// predicate that *chooses* between candidate keys for a bare name. A key
/// present in one and absent from the other would therefore not fail — it would
/// silently move a call to a different callee, or drop it from the walk that
/// refuses a reachability body reaching a guard.
///
/// The fixture is multi-file and carries every bucket the two maps disagree
/// about most easily: a free function and a method in each of two files, a
/// specification free function and a specification method. External functions
/// are in neither map, and that is the one asymmetry stated rather than
/// asserted away — code generation never sees a dependency's bytes.
#[test]
fn the_two_function_registries_hold_the_same_keys() {
    let ctx = type_check_multi(&[
        (
            vec!["lib", "arith"],
            "pub struct Acc {
               total: i32;
               pub fn bump(self, n: i32) -> i32 { return self.total + n; }
             }
             pub fn add(a: i32, b: i32) -> i32 { return a + b; }",
        ),
        (
            Vec::new(),
            "use lib::arith;
             pub struct Pair {
               a: i32;
               b: i32;
               pub fn sum(self) -> i32 { return self.a + self.b; }
             }
             pub fn twice(n: i32) -> i32 { return arith::add(n, n); }
             fn main() -> i32 { return twice(2); }
             spec S {
               struct Tally {
                 seen: i32;
                 fn total(self) -> i32 { return self.seen; }
               }
               fn helper(n: i32) forall { assert(n == n); }
               fn claim(n: i32) forall { assert(twice(n) == twice(n)); }
             }",
        ),
    ]);

    let mut compiler = crate::compiler::Compiler::new("registry_agreement");
    let hspecs = crate::traverse_t_ast_with_compiler(&ctx, &mut compiler, CompilationMode::Proof)
        .expect("the fixture compiles in proof mode");
    assert!(!hspecs.is_empty(), "the fixture must produce an obligation");

    let index = super::CalleeIndex::build(ctx.arena(), &buckets_of(&ctx));
    let mut from_index: Vec<String> = index.iter().map(|(key, _)| key.to_string()).collect();
    let mut from_compiler: Vec<String> = compiler
        .registered_function_keys()
        .iter()
        .map(ToString::to_string)
        .collect();
    from_index.sort();
    from_compiler.sort();
    // Spelled out so an equality between two sets that quietly stopped holding
    // a whole bucket still fails: the comparison above is satisfied by two empty
    // maps, and every key shape below is one the resolution has to choose
    // between for a bare name.
    assert_eq!(
        from_index,
        vec![
            "Pair.sum",
            "S.Tally.total",
            "S.claim",
            "S.helper",
            "lib.arith.Acc.bump",
            "lib.arith.add",
            "main",
            "twice",
        ],
        "the fixture must reach every bucket the two maps are built from"
    );
    assert_eq!(
        from_index, from_compiler,
        "the specification pass and code generation must register one set of functions"
    );
}

// ----- 21. the whole corpus under a checked default -----------------------

/// The corpus fixtures that carry a reachability specification, as
/// `(label, source)` pairs.
///
/// The `.inf` files under `tests/test_data/inf` are the `coqc` gate's corpus;
/// the two multi-file golden entries are the only other sources in the tree
/// whose proof-mode output pins a retained body's bytes. Both sets are read
/// from disk rather than duplicated here, so a fixture edited for one reason
/// cannot drift away from what this sweep believes it says.
fn reachability_corpus_sources() -> Vec<(String, String)> {
    use std::path::Path;

    let test_data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("test_data");

    let corpus = test_data.join("inf");
    let mut entries: Vec<_> = std::fs::read_dir(&corpus)
        .unwrap_or_else(|e| panic!("the corpus directory must be readable: {e}"))
        .map(|entry| entry.expect("a corpus directory entry must be readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "inf"))
        .collect();
    entries.sort();

    let golden = test_data.join("codegen").join("wasm").join("multi_file_golden");
    for stem in ["proof_exists", "proof_unique"] {
        entries.push(golden.join(stem).join("src").join("main.inf"));
    }

    entries
        .into_iter()
        .map(|path| {
            let label = if path.file_name().is_some_and(|name| name == "main.inf") {
                path.parent()
                    .and_then(Path::parent)
                    .and_then(Path::file_name)
                    .expect("a multi-file golden entry sits two directories below its root")
                    .to_string_lossy()
                    .into_owned()
            } else {
                path.file_stem()
                    .expect("a corpus file has a stem")
                    .to_string_lossy()
                    .into_owned()
            };
            let source = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
            (label, source)
        })
        .collect()
}

/// No corpus fixture reaches an overflow guard from a reachability body.
///
/// [`PCode::P017`] and [`PCode::P018`] are stated against the *effective* mode
/// of an operator, so an unmarked `+` in a retained `exists`/`unique` body, and
/// a call from one into a function whose arithmetic is unmarked, are both
/// refused. Every corpus fixture that states such a claim therefore has to say
/// `wrapping(...)` over the arithmetic its reachable set does, and this sweep is
/// what says those marks are complete rather than merely plausible.
///
/// The mode is passed explicitly rather than taken from the constant, so the
/// sweep keeps measuring the checked polarity whatever the language's fallback
/// later becomes.
///
/// The pass is driven here without compiling any body, which is what lets the
/// sweep cover fixtures whose executable lowering wants a linked dependency it
/// does not have — the other corpus gates compile, so they reach fewer files
/// than this one does. The parse and type-check refusals are pinned by name for
/// the same reason the examined count is: a fixture that quietly stopped
/// reaching the pass would otherwise turn this test green by covering nothing.
#[test]
#[cfg_attr(miri, ignore)]
fn no_reachability_fixture_reaches_an_overflow_guard() {
    let mut findings: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut examined = 0_usize;
    let mut retained_bodies = 0_usize;

    for (label, source) in reachability_corpus_sources() {
        let parsed = inference_parser::parse(&source);
        if !parsed.errors.is_empty() {
            skipped.push(format!("{label}: does not parse"));
            continue;
        }
        let Ok(built) = TypeCheckerBuilder::build_typed_context(parsed.arena) else {
            skipped.push(format!("{label}: does not type-check"));
            continue;
        };
        let ctx = built.typed_context();

        let mut buckets = EmittableFunctions::default();
        let mut collected = true;
        for source_file in ctx.source_files() {
            if collect_emittable_functions(
                ctx.arena(),
                &source_file.defs,
                &source_file.module_path,
                CompilationMode::Proof,
                &mut buckets,
            )
            .is_err()
            {
                collected = false;
                break;
            }
        }
        if !collected {
            skipped.push(format!("{label}: has no emittable proof-mode form"));
            continue;
        }

        let choice_plans = crate::choice::plan_choice_lowering(&ctx, &buckets);
        let Ok(reach_plans) = super::reach::reachability_plans(&ctx, &buckets, &choice_plans)
        else {
            skipped.push(format!("{label}: has no reachability view"));
            continue;
        };

        examined += 1;
        let translation = super::translate_spec_fns(
            &ctx,
            &buckets,
            &reach_plans,
            ArithMode::Checked,
            super::SPEC_FN_MAX_OBLIGATION_NODES,
        );
        retained_bodies += translation
            .hspecs
            .values()
            .flatten()
            .filter(|entry| !matches!(entry.kind, SpecKind::Forall))
            .count();
        for diagnostic in translation.diagnostics {
            let rendered = diagnostic.to_string();
            if rendered.contains("error[P017]") || rendered.contains("error[P018]") {
                findings.push(format!("{label}: {rendered}"));
            }
        }
    }

    assert!(
        findings.is_empty(),
        "the checked fallback refuses {} corpus obligation(s):\n{}",
        findings.len(),
        findings.join("\n\n")
    );
    assert_eq!(
        skipped,
        vec![
            "bad_syntax: does not parse".to_string(),
            "example: does not type-check".to_string(),
            "test_parse_source_file_1: does not parse".to_string(),
            "test_parse_source_file_2: does not parse".to_string(),
            "test_parse_source_file_3: does not parse".to_string(),
        ],
        "the fixtures this sweep cannot reach are pinned, so one dropping out silently is a \
         failure rather than a narrowing"
    );
    assert_eq!(
        examined, 57,
        "the corpus this sweep examines is pinned; a fixture added to it belongs in this count"
    );
    assert_eq!(
        retained_bodies, 25,
        "the retained `exists`/`unique` bodies are what the two rules are about, so their \
         number is what says this sweep is not passing over an empty corpus"
    );
}

/// A conversion in a `forall` body translates to the conversion the compiled
/// program performs: an `i32` widened to `i64` is a sign extension, and the
/// comparison it feeds runs at the target's class.
#[test]
fn a_conversion_in_a_forall_body_translates_to_its_extension() {
    let source = "fn main() -> i32 { return 0; } \
                  spec S { fn f() forall { let n: i32 = @; assert(n as i64 >= 0); } }";
    let obligation = sole_obligation(&ok(source), "S");
    assert_eq!(
        obligation,
        imp(
            guard(0),
            nz(rel(
                HNumType::I64,
                HRelop::GeS,
                HTerm::Cvt(HCvt::ExtendS, Box::new(local(0))),
                i64c(0),
            )),
        )
    );
}

/// A diagnostic that quotes an expression back renders a conversion inside it
/// as written, `operand as type`. The conversions themselves cannot lose a
/// value, so they need no annotation in a reachability body and raise nothing.
#[test]
fn a_quoted_expression_renders_its_conversion() {
    let source = "fn main() -> i32 { return 0; } \
                  spec S { fn f(lo: i64) exists { let n: i32 = @; \
                  assume { assert(n as i64 >= lo); } assert(n as i64 + lo >= lo); } }";
    let ctx = type_check(source);
    let (_, diagnostics) = translate_under(&ctx, ArithMode::Checked);
    let second = source.find("n as i64 +").unwrap() + 1;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].starts_with(&format!(
            "1:{second}: error[P017]: a `+` at `i64` has no place unmarked in the body of an \
             `exists`-quantified spec function"
        )),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].contains("write `wrapping(n as i64 + lo)` if this body's arithmetic"),
        "{diagnostics:?}"
    );
}

/// A checked conversion that can lose a value in a reachability body is
/// `P017` alone, named as a conversion between its two types — not as an
/// operator that overflows — and offering `wrapping(...)` around the whole
/// conversion, which the translator accepts.
#[test]
fn p017_names_a_checked_lossy_conversion_and_offers_wrapping() {
    let source = "fn main() -> i32 { return 0; } \
                  spec S { fn r() exists { let n: i32 = @; assume { assert(n == 3); } \
                  let m: u8 = n as u8; assert(m == 3); } }";
    let ctx = type_check(source);
    let (_, diagnostics) = translate_under(&ctx, ArithMode::Checked);
    let column = source.find("n as u8").unwrap() + 1;
    assert_eq!(
        diagnostics,
        [format!(
            "1:{column}: error[P017]: an `as` conversion from `i32` to `u8`, `n as u8`, has no \
             place unmarked in the body of an `exists`-quantified spec function: a conversion \
             that can lose a value traps on one its target cannot hold everywhere else in the \
             language, and this is the one specification body the downstream judgment reduces, \
             so this conversion's trap is the claim's trap — the judgment fixes an arbitrary \
             typed entry vector first and only then lets the choices range, so a trap does not \
             narrow the claim to the entries whose `i32` value `u8` can hold: at every entry \
             where it cannot, no choice reaches an exit state, the observation set is empty, and \
             the theorem is false rather than restricted; in a `unique` body it is worse than \
             false, because a trapping choice shrinks the successful set and can make a \
             uniqueness claim hold for a reason the source does not state, and the Rocq \
             type-check gate sees neither outcome because it admits open proofs; write \
             `wrapping(n as u8)` if this body means a value `u8` cannot hold to wrap into its \
             range, which is the only reading the obligation language can describe anyway, or \
             move the claim to a `forall`-bodied spec function, whose body no judgment reduces \
             and where the same conversion is written unmarked"
        )]
    );
}

/// Under an explicit `checked(...)` the `P017` conversion message says so, as
/// the arithmetic one does, and its remedy quotes the conversion alone.
#[test]
fn p017_on_a_conversion_under_checked_names_the_annotation() {
    let source = "fn main() -> i32 { return 0; } \
                  spec S { fn r() unique { let n: i64 = @; assume { assert(n == 3); } \
                  let m: i8 = checked(n as i8); assert(m == 3); } }";
    let ctx = type_check(source);
    let (_, diagnostics) = translate_under(&ctx, ArithMode::Checked);
    let column = source.find("n as i8").unwrap() + 1;
    assert!(
        diagnostics.iter().any(|d| d.starts_with(&format!(
            "1:{column}: error[P017]: an `as` conversion from `i64` to `i8`, `n as i8`, inside a \
             `checked(...)` has no place in the body of a `unique`-quantified spec function: a \
             conversion that can lose a value traps on one its target cannot hold everywhere \
             else in the language"
        ))),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|d| d.contains("write `wrapping(n as i8)` if this body means")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().all(|d| !d.contains("error[P002]")),
        "{diagnostics:?}"
    );
}

// ----- 21. `as` conversions -------------------------------------------------

/// The eight one-word integer types a conversion here is written between; a
/// conversion with a 128-bit side is a `W_ext`/`W_ext32` operand or the low
/// half of a pair, and is exercised in the `wide` module.
const INTEGER_TYPES: [&str; 8] = ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64"];

/// The values `ty` holds, as an inclusive range of mathematical integers.
fn integer_range(ty: &str) -> (i128, i128) {
    match ty {
        "i8" => (-(1 << 7), (1 << 7) - 1),
        "i16" => (-(1 << 15), (1 << 15) - 1),
        "i32" => (-(1 << 31), (1 << 31) - 1),
        "i64" => (-(1 << 63), (1 << 63) - 1),
        "u8" => (0, (1 << 8) - 1),
        "u16" => (0, (1 << 16) - 1),
        "u32" => (0, (1 << 32) - 1),
        "u64" => (0, (1 << 64) - 1),
        other => panic!("`{other}` is not an integer type"),
    }
}

fn is_64_bit(ty: &str) -> bool {
    matches!(ty, "i64" | "u64")
}

fn is_signed(ty: &str) -> bool {
    ty.starts_with('i')
}

/// The machine class a value of `ty` rides in.
fn class_of(ty: &str) -> HNumType {
    if is_64_bit(ty) {
        HNumType::I64
    } else {
        HNumType::I32
    }
}

/// The term the translator produces for `x as to`, with `x: from` drawn at
/// slot 0, read out of `assert((x as to) == y)` for a second slot `y: to`.
/// The comparison's class is checked on the way: it is the target's.
fn cast_term(from: &str, to: &str) -> HTerm {
    let body =
        format!("forall {{ let x: {from} = @; let y: {to} = @; assert((x as {to}) == y); }}");
    let obligation = obligation_of("", &body);
    let HAssert::Imp(antecedent, claim) = obligation else {
        panic!("expected a guarded implication for `{from} as {to}`, got {obligation:?}");
    };
    assert_eq!(*antecedent, guards_of(&[(from, 0), (to, 1)]), "{from} as {to}");
    match *claim {
        HAssert::Not(inner) => match *inner {
            HAssert::TermEq(HTerm::Relop(ty, HRelop::Eq, lhs, rhs), zero) => {
                assert_eq!(ty, class_of(to), "the comparison runs at `{to}`'s class");
                assert_eq!(*rhs, local(1), "{from} as {to}");
                assert_eq!(zero, i32c(0), "{from} as {to}");
                *lhs
            }
            other => panic!("expected nz(relop Eq ..) for `{from} as {to}`, got {other:?}"),
        },
        other => panic!("expected nz(..) for `{from} as {to}`, got {other:?}"),
    }
}

/// The oracle for a conversion's term, derived from the two types' value
/// ranges rather than from the type checker's classification: the class
/// changes first — an extension by the *source's* signedness, or a wrap —
/// and then, where the target's range does not contain the source's, a
/// sub-word target is re-narrowed by its own mask or sign-extending shift
/// pair.
fn expected_cast_term(from: &str, to: &str, operand: HTerm) -> HTerm {
    let converted = match (is_64_bit(from), is_64_bit(to)) {
        (false, true) if is_signed(from) => HTerm::Cvt(HCvt::ExtendS, Box::new(operand)),
        (false, true) => HTerm::Cvt(HCvt::ExtendU, Box::new(operand)),
        (true, false) => HTerm::Cvt(HCvt::WrapI64, Box::new(operand)),
        _ => operand,
    };
    let (source, target) = (integer_range(from), integer_range(to));
    if target.0 <= source.0 && source.1 <= target.1 {
        return converted;
    }
    let shifted = |shift: i32| {
        bin(
            HNumType::I32,
            HBinop::ShrS,
            bin(HNumType::I32, HBinop::Shl, converted.clone(), i32c(shift)),
            i32c(shift),
        )
    };
    match to {
        "i8" => shifted(24),
        "i16" => shifted(16),
        "u8" => bin(HNumType::I32, HBinop::And, converted, i32c(0xFF)),
        "u16" => bin(HNumType::I32, HBinop::And, converted, i32c(0xFFFF)),
        _ => converted,
    }
}

/// Every ordered pair of distinct integer types translates `x as T` in a
/// `forall` body to the term the range oracle predicts.
#[test]
fn every_ordered_conversion_pair_translates_to_the_oracles_term() {
    let mut pairs = 0;
    for from in INTEGER_TYPES {
        for to in INTEGER_TYPES {
            if from == to {
                continue;
            }
            assert_eq!(
                cast_term(from, to),
                expected_cast_term(from, to, local(0)),
                "`x as {to}` for `x: {from}`"
            );
            pairs += 1;
        }
    }
    assert_eq!(pairs, 56, "every ordered pair of distinct types is visited");
}

/// The extension a widening to 64 bits takes is the source's signedness, not
/// the target's: an `i32` read as `u64` is sign-extended — a negative value
/// becomes the large unsigned one `as` produces — and a `u32` read as `i64`
/// is zero-extended.
#[test]
fn the_extension_follows_the_source_signedness() {
    assert_eq!(
        cast_term("i32", "u64"),
        HTerm::Cvt(HCvt::ExtendS, Box::new(local(0)))
    );
    assert_eq!(
        cast_term("u32", "i64"),
        HTerm::Cvt(HCvt::ExtendU, Box::new(local(0)))
    );
    assert_eq!(
        cast_term("i8", "u64"),
        HTerm::Cvt(HCvt::ExtendS, Box::new(local(0)))
    );
    assert_eq!(
        cast_term("u16", "i64"),
        HTerm::Cvt(HCvt::ExtendU, Box::new(local(0)))
    );
}

/// A change of signedness at one width is no term at all — the bits already
/// are the result's — but the comparison the converted value feeds is read
/// at the target's signedness.
#[test]
fn a_same_width_sign_change_is_the_operand_but_flips_the_comparison() {
    assert_eq!(
        obligation_of("", "forall { let x: i32 = @; assert((x as u32) > 0); }"),
        imp(
            guard(0),
            nz(rel(HNumType::I32, HRelop::GtU, local(0), i32c(0)))
        )
    );
    assert_eq!(
        obligation_of("", "forall { let x: u32 = @; assert((x as i32) < 0); }"),
        imp(guard(0), nz(lts(local(0), i32c(0))))
    );
    assert_eq!(
        obligation_of("", "forall { let x: i64 = @; let y: u64 = @; assert((x as u64) >= y); }"),
        imp(
            guards_of(&[("i64", 0), ("u64", 1)]),
            nz(rel(HNumType::I64, HRelop::GeU, local(0), local(1)))
        )
    );
}

/// A chain of conversions composes their terms innermost first: the widening
/// step's extension sits under the narrowing step's wrap, and the mask goes
/// on last.
#[test]
fn chained_conversions_compose_innermost_first() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let x: i32 = @; let y: u8 = @; assert((x as i64 as u8) == y); }"
        ),
        imp(
            guards_of(&[("i32", 0), ("u8", 1)]),
            nz(eqs(
                bin(
                    HNumType::I32,
                    HBinop::And,
                    HTerm::Cvt(
                        HCvt::WrapI64,
                        Box::new(HTerm::Cvt(HCvt::ExtendS, Box::new(local(0))))
                    ),
                    i32c(0xFF)
                ),
                local(1)
            ))
        )
    );
}

/// The round trip through a narrower type is the claim that a value fits:
/// the narrowing masks, the widening back adds nothing, and the equality with
/// the original is what is left to prove.
#[test]
fn a_round_trip_through_a_narrower_type_is_the_masked_equality() {
    assert_eq!(
        obligation_of("", "forall { let x: i32 = @; assert((x as u8) as i32 == x); }"),
        imp(
            guard(0),
            nz(eqs(
                bin(HNumType::I32, HBinop::And, local(0), i32c(0xFF)),
                local(0)
            ))
        )
    );
    assert_eq!(
        obligation_of("", "forall { let x: i64 = @; assert((x as i16) as i64 == x); }"),
        imp(
            hastype(local(0), HNumType::I64),
            nz(rel(
                HNumType::I64,
                HRelop::Eq,
                HTerm::Cvt(
                    HCvt::ExtendS,
                    Box::new(bin(
                        HNumType::I32,
                        HBinop::ShrS,
                        bin(
                            HNumType::I32,
                            HBinop::Shl,
                            HTerm::Cvt(HCvt::WrapI64, Box::new(local(0))),
                            i32c(16)
                        ),
                        i32c(16)
                    ))
                ),
                local(0)
            ))
        )
    );
}

/// A conversion of an arithmetic result converts the term the arithmetic
/// translates to, narrowing included, and the parentheses around it are
/// transparent.
#[test]
fn a_conversion_of_arithmetic_converts_the_arithmetic_term() {
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: i32 = @; let b: i32 = @; let c: u64 = @; \
             assert((a + b) as u64 == c); }"
        ),
        imp(
            guards_of(&[("i32", 0), ("i32", 1), ("u64", 2)]),
            nz(rel(
                HNumType::I64,
                HRelop::Eq,
                HTerm::Cvt(
                    HCvt::ExtendS,
                    Box::new(bin(HNumType::I32, HBinop::Add, local(0), local(1)))
                ),
                local(2)
            ))
        )
    );
    assert_eq!(
        obligation_of(
            "",
            "forall { let a: u8 = @; let b: u8 = @; let c: i64 = @; \
             assert((a + b) as i64 == c); }"
        ),
        imp(
            guards_of(&[("u8", 0), ("u8", 1), ("i64", 2)]),
            nz(rel(
                HNumType::I64,
                HRelop::Eq,
                HTerm::Cvt(
                    HCvt::ExtendU,
                    Box::new(bin(
                        HNumType::I32,
                        HBinop::And,
                        bin(HNumType::I32, HBinop::Add, local(0), local(1)),
                        i32c(0xFF)
                    ))
                ),
                local(2)
            ))
        )
    );
}

/// A conversion written as a call argument is the argument's term.
#[test]
fn a_conversion_as_a_call_argument_is_the_argument_term() {
    let prelude = "fn g(v: i64) -> i64 { return v; }";
    assert_eq!(
        obligation_of(
            prelude,
            "forall { let x: i32 = @; let y: i64 = @; assert(g(x as i64) == y); }"
        ),
        imp(
            guards_of(&[("i32", 0), ("i64", 1)]),
            nz(rel(
                HNumType::I64,
                HRelop::Eq,
                app("g", vec![HTerm::Cvt(HCvt::ExtendS, Box::new(local(0)))]),
                local(1)
            ))
        )
    );
}

/// A conversion written as an array index is the index term the element's
/// definition is pinned by.
#[test]
fn a_conversion_as_an_array_index_is_the_index_term() {
    let body = "forall { let a: [i32; 2] = @; let i: i64 = @; assert(a[i as i32] > 0); }";
    let index = HTerm::Cvt(HCvt::WrapI64, Box::new(local(2)));
    let definition = element_def(&index, &lvar(0), &[local(0), local(1)]);
    assert_eq!(
        obligation_of("", body),
        imp(
            guards_of(&[("i32", 0), ("i32", 1), ("i64", 2)]),
            ex(and(definition, nz(gts(lvar(0), i32c(0)))))
        )
    );
}

/// In a `forall` body a conversion denotes the wrapping one whatever the
/// language's default, so the obligation is the same at both polarities.
#[test]
fn a_universal_conversion_obligation_is_the_same_under_either_default() {
    let source = "fn g(v: u64) -> u64 { return v; } \
                  spec S { fn f() forall { let x: i32 = @; let y: u64 = @; let z: i64 = @; \
                  assert(g(x as u64) == y); assert((z as u8) as i8 < 0); \
                  assert((y as i64) == z); assert((x as u16) as u32 <= 65535); } }";
    let checked = ok_under(source, ArithMode::Checked);
    let wrapping = ok_under(source, ArithMode::Wrapping);
    assert_eq!(checked, wrapping);
    assert_eq!(sole_obligation(&checked, "S"), sole_obligation(&wrapping, "S"));
}

// ----- 21a. conversions against the executable meaning ---------------------

/// One machine word, tagged with its class.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Word {
    I32(i32),
    I64(i64),
}

/// A mathematical value of `ty` as the machine word that carries it: a 64-bit
/// type's two's-complement bits in an `i64`, every other type's value — its
/// bits, for `u32` — in an `i32`.
#[allow(clippy::cast_possible_truncation)]
fn canonical_word(ty: &str, value: i128) -> Word {
    if is_64_bit(ty) {
        Word::I64(value as i64)
    } else {
        Word::I32(value as i32)
    }
}

/// Evaluates a term at WebAssembly's semantics with slot 0 bound to `slot0`.
/// An operator applied to a word of the wrong class is a test failure: the
/// term would not type-check in Rocq either.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
fn eval_term(term: &HTerm, slot0: Word) -> Word {
    match term {
        HTerm::Const(HConst::I32(v)) => Word::I32(*v),
        HTerm::Const(HConst::I64(v)) => Word::I64(*v),
        HTerm::Local(0) => slot0,
        HTerm::Binop(ty, op, l, r) => match (ty, eval_term(l, slot0), eval_term(r, slot0)) {
            (HNumType::I32, Word::I32(a), Word::I32(b)) => Word::I32(match op {
                HBinop::Add => a.wrapping_add(b),
                HBinop::Sub => a.wrapping_sub(b),
                HBinop::Mul => a.wrapping_mul(b),
                HBinop::And => a & b,
                HBinop::Or => a | b,
                HBinop::Xor => a ^ b,
                HBinop::Shl => a.wrapping_shl(b as u32),
                HBinop::ShrS => a.wrapping_shr(b as u32),
                HBinop::ShrU => (a as u32).wrapping_shr(b as u32).cast_signed(),
                other => panic!("the evaluator has no {other:?}"),
            }),
            (HNumType::I64, Word::I64(a), Word::I64(b)) => Word::I64(match op {
                HBinop::Add => a.wrapping_add(b),
                HBinop::Sub => a.wrapping_sub(b),
                HBinop::Mul => a.wrapping_mul(b),
                HBinop::And => a & b,
                HBinop::Or => a | b,
                HBinop::Xor => a ^ b,
                HBinop::Shl => a.wrapping_shl(b as u32),
                HBinop::ShrS => a.wrapping_shr(b as u32),
                HBinop::ShrU => (a as u64).wrapping_shr(b as u32).cast_signed(),
                other => panic!("the evaluator has no {other:?}"),
            }),
            (ty, a, b) => panic!("ill-typed binop at {ty:?}: {a:?}, {b:?}"),
        },
        HTerm::Relop(ty, op, l, r) => {
            let ordering = match (ty, eval_term(l, slot0), eval_term(r, slot0)) {
                (HNumType::I32, Word::I32(a), Word::I32(b)) => {
                    (i128::from(a).cmp(&i128::from(b)), (a as u32).cmp(&(b as u32)))
                }
                (HNumType::I64, Word::I64(a), Word::I64(b)) => {
                    (i128::from(a).cmp(&i128::from(b)), (a as u64).cmp(&(b as u64)))
                }
                (ty, a, b) => panic!("ill-typed relop at {ty:?}: {a:?}, {b:?}"),
            };
            let (signed, unsigned) = ordering;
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
        HTerm::Cvt(op, operand) => match (op, eval_term(operand, slot0)) {
            (HCvt::WrapI64, Word::I64(v)) => Word::I32(v as i32),
            (HCvt::ExtendS, Word::I32(v)) => Word::I64(i64::from(v)),
            (HCvt::ExtendU, Word::I32(v)) => Word::I64(i64::from(v as u32)),
            (op, word) => panic!("ill-typed conversion {op:?} of {word:?}"),
        },
        HTerm::WideRel(op, a, b) => {
            let (a, b) = (eval_wide_operand(a, slot0), eval_wide_operand(b, slot0));
            let (signed, unsigned) = (a.cast_signed().cmp(&b.cast_signed()), a.cmp(&b));
            Word::I32(i32::from(match op {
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
            }))
        }
        other => panic!("the evaluator has no {other:?}"),
    }
}

/// The bits of a 128-bit operand at the verifier's `wden` reading: both halves
/// of a pair must be `i64` words, as `HA_has_type … T_i64` guards them; an
/// extension reads its operand at the class `W_ext` / `W_ext32` takes.
fn eval_wide_operand(operand: &HWideOperand, slot0: Word) -> u128 {
    let extend = |signed: bool, value: i64, unsigned: u64| {
        if signed {
            i128::from(value).cast_unsigned()
        } else {
            u128::from(unsigned)
        }
    };
    match operand {
        HWideOperand::Pair(lo, hi) => match (eval_term(lo, slot0), eval_term(hi, slot0)) {
            (Word::I64(lo), Word::I64(hi)) => {
                (u128::from(hi.cast_unsigned()) << 64) | u128::from(lo.cast_unsigned())
            }
            (lo, hi) => panic!("ill-typed 128-bit pair ({lo:?}, {hi:?})"),
        },
        HWideOperand::Const(bits) => bits.get(),
        HWideOperand::Ext { signed, of } => match eval_term(of, slot0) {
            Word::I64(v) => extend(*signed, v, v.cast_unsigned()),
            word @ Word::I32(_) => panic!("`W_ext` of a non-i64 word {word:?}"),
        },
        HWideOperand::Ext32 { signed, of } => match eval_term(of, slot0) {
            Word::I32(v) => extend(*signed, i64::from(v), u64::from(v.cast_unsigned())),
            word @ Word::I64(_) => panic!("`W_ext32` of a non-i32 word {word:?}"),
        },
    }
}

/// Rust's `as` from `$source` to the target named `to`, for a value of
/// `$source`, as the target's mathematical value.
macro_rules! rust_as_from {
    ($value:expr, $source:ty, $to:expr) => {{
        let typed = <$source>::try_from($value).expect("the value is one of the source type");
        match $to {
            "i8" => i128::from(typed as i8),
            "i16" => i128::from(typed as i16),
            "i32" => i128::from(typed as i32),
            "i64" => i128::from(typed as i64),
            "u8" => i128::from(typed as u8),
            "u16" => i128::from(typed as u16),
            "u32" => i128::from(typed as u32),
            "u64" => i128::from(typed as u64),
            other => panic!("`{other}` is not an integer type"),
        }
    }};
}

/// What Rust's `as` makes of `value`, a value of `from`, converted to `to`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::unnecessary_cast
)]
fn rust_as(value: i128, from: &str, to: &str) -> i128 {
    match from {
        "i8" => rust_as_from!(value, i8, to),
        "i16" => rust_as_from!(value, i16, to),
        "i32" => rust_as_from!(value, i32, to),
        "i64" => rust_as_from!(value, i64, to),
        "u8" => rust_as_from!(value, u8, to),
        "u16" => rust_as_from!(value, u16, to),
        "u32" => rust_as_from!(value, u32, to),
        "u64" => rust_as_from!(value, u64, to),
        other => panic!("`{other}` is not an integer type"),
    }
}

/// The edge inputs a conversion is evaluated at: every type's bounds, the
/// values either side of each sub-word boundary, and the small values.
const CONVERSION_EDGE_INPUTS: [i128; 24] = [
    0,
    1,
    -1,
    127,
    128,
    -128,
    -129,
    255,
    256,
    32767,
    32768,
    -32768,
    -32769,
    65535,
    65536,
    i32::MIN as i128,
    i32::MAX as i128,
    i32::MAX as i128 + 1,
    i32::MIN as i128 - 1,
    u32::MAX as i128,
    u32::MAX as i128 + 1,
    i64::MIN as i128,
    i64::MAX as i128,
    u64::MAX as i128,
];

/// The translated term of every conversion computes, at WebAssembly's
/// semantics, exactly what Rust's `as` computes — the agreement that makes the
/// obligation a statement about the program the compiled wrapping conversion
/// is. A wrong extension, a missing re-narrowing, or a conversion applied at
/// the wrong class each disagrees at one of the edge inputs.
#[test]
fn every_translated_conversion_evaluates_to_rusts_as() {
    let mut checked = 0;
    let mut failures = Vec::new();
    for from in INTEGER_TYPES {
        let (lo, hi) = integer_range(from);
        for to in INTEGER_TYPES {
            if from == to {
                continue;
            }
            let term = cast_term(from, to);
            for value in CONVERSION_EDGE_INPUTS
                .into_iter()
                .filter(|v| (lo..=hi).contains(v))
            {
                let actual = eval_term(&term, canonical_word(from, value));
                let expected = canonical_word(to, rust_as(value, from, to));
                if actual != expected {
                    failures.push(format!(
                        "`{value}_{from} as {to}`: the term gives {actual:?}, Rust gives \
                         {expected:?}"
                    ));
                }
                checked += 1;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked > 500, "only {checked} conversions were evaluated");
}

// ----- 21b. annotations over a conversion in a `forall` body (P017) ---------

/// The diagnostics a source raises at the given default, one string each.
fn diagnostics_under(source: &str, default: ArithMode) -> Vec<String> {
    let ctx = type_check(source);
    translate_under(&ctx, default).1
}

/// The `assume { assert(...); }` snippet a conversion-annotation message
/// offers.
fn suggested_fit_snippet(message: &str) -> &str {
    let start = message
        .find("one `assume {")
        .unwrap_or_else(|| panic!("no fit snippet in: {message}"))
        + "one `".len();
    let len = message[start..]
        .find("` over the value it comes from")
        .unwrap_or_else(|| panic!("the fit snippet is unterminated in: {message}"));
    &message[start..start + len]
}

/// The full conversion message for `wrapping(x as u8)` over an `i32`, at the
/// language's default, at the annotation.
#[test]
fn p017_pins_the_conversion_annotation_message_in_a_forall_body() {
    let source = "spec S { fn f() forall { let x: i32 = @; let y: u8 = @; \
                  assert(wrapping(x as u8) == y); } }";
    let column = source.find("wrapping(").unwrap() + 1;
    assert_eq!(
        diagnostics_under(source, ArithMode::DEFAULT),
        [format!(
            "1:{column}: error[P017]: `wrapping(...)` has no meaning inside a specification \
             body: an obligation's conversions, like its arithmetic, are the wrapping machine \
             operation and there is no other one for it to denote — `x as u8` translates to the \
             bits of `x` wrapped into `u8`, a mask, a sign extension, a `CVO_wrap` or a \
             `CVO_extend` at the operand width, or nothing at all when the two types share a \
             representation — so `checked(x as u8)` and `wrapping(x as u8)` translate to the \
             identical term and whichever you wrote would be silently dropped, leaving a claim \
             about the wrapped value; that is also what an unmarked `as` means here, and it is \
             the one place in the language where a conversion does not trap on a value its \
             target cannot hold, because no term states that a value fits on its own; to claim \
             that `x` fits `u8`, state it — one `assume {{ assert(0 <= x && x <= 255); }}` over \
             the value it comes from, or the same `assert` in this body — and leave the \
             conversion whose fit you want proved in the executable function this \
             specification claims the realization of, where the trap is emitted and where \
             `HA_app_ok` is what carries it"
        )]
    );
}

/// The suggested fit keeps only the bounds the operand's own type does not
/// already guarantee: both for a signed source cut to a narrower unsigned
/// target, the upper one alone for an unsigned source, the lower one alone for
/// a signed source whose maximum the target holds.
#[test]
fn p017_suggests_only_the_bounds_the_source_type_does_not_guarantee() {
    for (from, to, annotation, fit) in [
        ("i32", "u8", "wrapping", "0 <= x && x <= 255"),
        ("u64", "i8", "wrapping", "x <= 127"),
        ("i32", "u32", "checked", "0 <= x"),
        ("i32", "u64", "wrapping", "0 <= x"),
        ("i64", "i32", "checked", "-2147483648 <= x && x <= 2147483647"),
        ("u32", "i16", "wrapping", "x <= 32767"),
        ("i8", "u16", "checked", "0 <= x"),
    ] {
        let source = format!(
            "spec S {{ fn f() forall {{ let x: {from} = @; let y: {to} = @; \
             assert({annotation}(x as {to}) == y); }} }}"
        );
        let diagnostics = diagnostics_under(&source, ArithMode::Checked);
        assert_eq!(diagnostics.len(), 1, "{from} as {to}: {diagnostics:?}");
        assert!(
            diagnostics[0].contains(&format!("`{annotation}(...)` has no meaning")),
            "{diagnostics:?}"
        );
        assert_eq!(
            suggested_fit_snippet(&diagnostics[0]),
            format!("assume {{ assert({fit}); }}"),
            "{from} as {to}"
        );
    }
}

/// Every fit the message suggests is source that compiles: pasted into a
/// `forall` body over the same operand, for every ordered pair whose
/// conversion can lose a value, it translates with no diagnostics. A message
/// whose remedy does not compile sends the author from one error to the next.
#[test]
fn every_suggested_fit_compiles_where_the_message_says_to_put_it() {
    let mut suggested = 0;
    for from in INTEGER_TYPES {
        let (source_lo, source_hi) = integer_range(from);
        for to in INTEGER_TYPES {
            let (target_lo, target_hi) = integer_range(to);
            if from == to || (target_lo <= source_lo && source_hi <= target_hi) {
                continue;
            }
            let source = format!(
                "spec S {{ fn f() forall {{ let x: {from} = @; let y: {to} = @; \
                 assert(wrapping(x as {to}) == y); }} }}"
            );
            let diagnostics = diagnostics_under(&source, ArithMode::Checked);
            assert_eq!(diagnostics.len(), 1, "{from} as {to}: {diagnostics:?}");
            let snippet = suggested_fit_snippet(&diagnostics[0]);
            let remedied = format!(
                "spec S {{ fn f() forall {{ let x: {from} = @; let y: {to} = @; {snippet} \
                 assert((x as {to}) == y); }} }}"
            );
            let parsed = inference_parser::parse(&remedied);
            assert!(parsed.errors.is_empty(), "`{snippet}` does not parse: {parsed:?}");
            let built = TypeCheckerBuilder::build_typed_context(parsed.arena);
            assert!(built.is_ok(), "`{snippet}` for `{from} as {to}` does not type-check");
            let (_, remaining) = translate(&built.unwrap().typed_context());
            assert!(remaining.is_empty(), "`{snippet}`: {remaining:?}");
            suggested += 1;
        }
    }
    assert_eq!(suggested, 38, "the conversions that can lose a value");
}

/// An annotation reached through parentheses is still the conversion's, and
/// takes its wording, once.
#[test]
fn p017_reads_a_parenthesized_conversion_under_checked_as_a_conversion() {
    let source = "spec S { fn f() forall { let x: i32 = @; let y: u8 = @; \
                  assert(checked(((x as u8))) == y); } }";
    let diagnostics = diagnostics_under(source, ArithMode::Checked);
    let column = source.find("checked(").unwrap() + 1;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].starts_with(&format!(
            "1:{column}: error[P017]: `checked(...)` has no meaning inside a specification body: \
             an obligation's conversions"
        )),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].contains("`x as u8` translates to the bits of `x` wrapped into `u8`"),
        "{diagnostics:?}"
    );
}

/// A conversion of a parenthesized sum under an annotation is still a
/// conversion: the annotation's operand is the `as`, and the fit it suggests
/// is over the sum, parenthesized as written.
#[test]
fn p017_on_a_converted_sum_takes_the_conversion_wording() {
    let source = "spec S { fn f() forall { let a: i32 = @; let b: i32 = @; let y: u8 = @; \
                  assert(wrapping((a + b) as u8) == y); } }";
    let diagnostics = diagnostics_under(source, ArithMode::Checked);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].contains("`(a + b) as u8` translates to the bits of `(a + b)`"),
        "{diagnostics:?}"
    );
    assert_eq!(
        suggested_fit_snippet(&diagnostics[0]),
        "assume { assert(0 <= (a + b) && (a + b) <= 255); }"
    );
}

/// An annotation over arithmetic that merely contains a conversion keeps the
/// arithmetic wording, whose list of what an unmarked operator means here now
/// names `as`.
#[test]
fn p017_on_arithmetic_containing_a_conversion_takes_the_arithmetic_wording() {
    let source = "spec S { fn f() forall { let x: i32 = @; let y: u8 = @; \
                  assert(wrapping((x as u8) + y) == y); } }";
    let diagnostics = diagnostics_under(source, ArithMode::Checked);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].contains("the term for `a * b` is `T_binop ... BOI_mul`"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].contains("that is also what unmarked `+`, `-`, `*` and `as` mean here"),
        "{diagnostics:?}"
    );
    assert!(
        !diagnostics[0].contains("an obligation's conversions"),
        "{diagnostics:?}"
    );
}

/// Two annotated conversions are two diagnostics, one at each annotation, and
/// neither is followed by anything else.
#[test]
fn p017_reports_each_annotated_conversion_once() {
    let source = "spec S { fn f() forall { let x: i64 = @; let y: u16 = @; \
                  assert(wrapping(x as u16) == y); assert(checked(x as i32) == 0); } }";
    let diagnostics = diagnostics_under(source, ArithMode::Checked);
    let first = source.find("wrapping(").unwrap() + 1;
    let second = source.find("checked(").unwrap() + 1;
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(
        diagnostics[0].starts_with(&format!("1:{first}: error[P017]: `wrapping(...)`")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[1].starts_with(&format!("1:{second}: error[P017]: `checked(...)`")),
        "{diagnostics:?}"
    );
}

/// Under a wrapping default the conversion message drops the clause that
/// contrasts a specification body with the rest of the language, which then
/// has nothing to contrast.
#[test]
fn p017_conversion_wording_reads_the_default() {
    let source = "spec S { fn f() forall { let x: i32 = @; let y: u8 = @; \
                  assert(wrapping(x as u8) == y); } }";
    let checked = diagnostics_under(source, ArithMode::Checked);
    let wrapping = diagnostics_under(source, ArithMode::Wrapping);
    assert_eq!((checked.len(), wrapping.len()), (1, 1));
    assert!(
        checked[0].contains("and it is the one place in the language where a conversion does not"),
        "{checked:?}"
    );
    assert!(
        !wrapping[0].contains("the one place in the language"),
        "{wrapping:?}"
    );
    assert!(
        wrapping[0].contains("that is also what an unmarked `as` means here, because no term"),
        "{wrapping:?}"
    );
}

// ----- 21c. conversions in reachability bodies (P017) -----------------------

/// A reachability body converting a drawn `n: from` with `conversion` into
/// `m: to`.
fn reach_conversion(kind: &str, from: &str, to: &str, conversion: &str) -> String {
    format!(
        "spec S {{ fn r() {kind} {{ let n: {from} = @; assume {{ assert(n == 3); }} \
         let m: {to} = {conversion}; assert(m == 3); }} }}"
    )
}

/// A conversion that can lose a value, unmarked or under `checked(...)`, is
/// refused in both reachability kinds with exactly one `P017` at the
/// conversion, offering `wrapping(...)` around it, and nothing after it.
#[test]
fn p017_refuses_each_trapping_conversion_in_a_reachability_body() {
    for kind in ["exists", "unique"] {
        for (from, to, conversion, annotated) in [
            ("i32", "u32", "n as u32", false),
            ("i32", "u64", "n as u64", false),
            ("u64", "u8", "checked(n as u8)", true),
            ("u64", "u8", "n as u8", false),
            ("i16", "u8", "n as u8", false),
            ("u32", "i32", "checked(n as i32)", true),
        ] {
            let source = reach_conversion(kind, from, to, conversion);
            let diagnostics = diagnostics_under(&source, ArithMode::Checked);
            let column = source.find("n as").unwrap() + 1;
            let opening = if annotated {
                "inside a `checked(...)` has no place in the body of"
            } else {
                "has no place unmarked in the body of"
            };
            assert_eq!(diagnostics.len(), 1, "{kind} {conversion}: {diagnostics:?}");
            assert!(
                diagnostics[0].starts_with(&format!(
                    "1:{column}: error[P017]: an `as` conversion from `{from}` to `{to}`, \
                     `n as {to}`, {opening}"
                )),
                "{kind} {conversion}: {diagnostics:?}"
            );
            assert!(
                diagnostics[0].contains(&format!("`{kind}`-quantified spec function")),
                "{diagnostics:?}"
            );
            assert!(
                diagnostics[0].contains(&format!("write `wrapping(n as {to})` if this body")),
                "{diagnostics:?}"
            );
        }
    }
}

/// A conversion that cannot lose a value, and one spelled `wrapping(...)`,
/// translate in both reachability kinds with no diagnostics.
#[test]
fn reachability_bodies_accept_lossless_and_wrapping_conversions() {
    for kind in ["exists", "unique"] {
        for (from, to, conversion) in [
            ("u32", "i64", "n as i64"),
            ("u8", "i32", "n as i32"),
            ("i8", "i64", "n as i64"),
            ("u16", "u64", "n as u64"),
            ("i32", "u32", "wrapping(n as u32)"),
            ("u64", "u8", "wrapping(n as u8)"),
            ("i64", "i16", "wrapping(n as i16)"),
        ] {
            let source = reach_conversion(kind, from, to, conversion);
            let diagnostics = diagnostics_under(&source, ArithMode::Checked);
            assert!(diagnostics.is_empty(), "{kind} {conversion}: {diagnostics:?}");
        }
    }
}

/// `wrapping(a + b) as u64` annotates the sum, not the conversion: the
/// conversion is unmarked and refused, and the remedy wraps the whole of it.
/// The remedy is itself accepted.
#[test]
fn p017_on_a_conversion_of_an_annotated_sum_wraps_the_whole_conversion() {
    let body = |conversion: &str| {
        format!(
            "spec S {{ fn r() exists {{ let a: i32 = @; let b: i32 = @; \
             assume {{ assert(a == 3); }} let m: u64 = {conversion}; assert(m == 3); }} }}"
        )
    };
    let source = body("wrapping(a + b) as u64");
    let diagnostics = diagnostics_under(&source, ArithMode::Checked);
    let column = source.find("wrapping(a + b) as").unwrap() + 1;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].starts_with(&format!(
            "1:{column}: error[P017]: an `as` conversion from `i32` to `u64`, \
             `wrapping(a + b) as u64`, has no place unmarked"
        )),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].contains("write `wrapping(wrapping(a + b) as u64)` if this body"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics_under(&body("wrapping(wrapping(a + b) as u64)"), ArithMode::Checked)
            .is_empty(),
        "the remedy the message offers must be accepted"
    );
}

/// Under a wrapping default an unmarked conversion that can lose a value
/// carries no trap and is accepted, and an explicit `checked(...)` is refused
/// with the clause that says it would emit one.
#[test]
fn a_wrapping_default_accepts_unmarked_conversions_and_refuses_checked_ones() {
    for kind in ["exists", "unique"] {
        ok_under(&reach_conversion(kind, "u64", "u8", "n as u8"), ArithMode::Wrapping);
        ok_under(&reach_conversion(kind, "i32", "u32", "n as u32"), ArithMode::Wrapping);
        let refused = err_under(
            &reach_conversion(kind, "u64", "u8", "checked(n as u8)"),
            ArithMode::Wrapping,
        );
        assert_eq!(refused.lines().count(), 1, "{refused}");
        assert!(
            refused.contains("a `checked(...)` here would emit a trap"),
            "{refused}"
        );
        assert!(
            refused.contains("inside a `checked(...)` has no place in the body of"),
            "{refused}"
        );
    }
}

/// `wrapping(...)` around a conversion in a reachability body changes what
/// the compiled body computes and nothing about the claim: the obligation is
/// the unmarked spelling's under a wrapping default.
#[test]
fn p017_accepts_a_wrapping_conversion_without_changing_its_obligation() {
    for kind in ["exists", "unique"] {
        for (from, to) in [("u64", "u8"), ("i32", "u32"), ("i64", "i16"), ("i16", "u64")] {
            let annotated = ok_under(
                &reach_conversion(kind, from, to, &format!("wrapping(n as {to})")),
                ArithMode::Checked,
            );
            let unmarked = ok_under(
                &reach_conversion(kind, from, to, &format!("n as {to}")),
                ArithMode::Wrapping,
            );
            assert_eq!(
                sole_obligation(&annotated, "S"),
                sole_obligation(&unmarked, "S"),
                "{kind} {from} as {to}"
            );
        }
    }
}

/// The diagnostics of `source`, which must have some.
fn diagnostics_of(source: &str) -> Vec<String> {
    let ctx = type_check(source);
    let (_, diagnostics) = translate(&ctx);
    assert!(!diagnostics.is_empty(), "expected diagnostics for: {source}");
    diagnostics
}

/// The P004 refusal of a 128-bit value in an `exists`/`unique` body.
fn wide_in_reach_refusal(ty: &str, article: &str, kind: &str) -> String {
    format!(
        "error[P004]: type `{ty}` cannot appear in {article} `{kind}`-quantified spec function \
         yet: its obligation is checked against the frame a real run reaches, and a 128-bit \
         value there is two machine words that reachability translation does not represent — \
         tracked under issue #567; state the property in a `forall`-bodied spec function, where \
         a 128-bit value is two quantified 64-bit leaves, or use 64-bit values in this body"
    )
}

/// The P005 refusal of a call to `name`, whose result is the 128-bit `ty`.
fn wide_result_call_refusal(name: &str, ty: &str) -> String {
    format!(
        "error[P005]: call to `{name}` cannot be used in a specification (it returns `{ty}` \
         through a hidden result pointer, so no application can name its result — tracked under \
         issue #568); write the callee's expression inline, or split the callee into two \
         functions that return the low and high 64-bit halves and call those"
    )
}

/// The P002 refusal of the 128-bit shift `op` at `ty`.
fn wide_shift_refusal(op: &str, ty: &str) -> String {
    format!(
        "error[P002]: `{op}` on `{ty}` has no encoding in a specification term yet: a 128-bit \
         shift moves bits across two machine words under a count masked to 0..=127, and the \
         proof vocabulary has no shift for that pair — tracked under issue #568; for a constant \
         count `k`, multiply by the literal 2^k instead of `<< k`, divide an unsigned value by \
         2^k instead of `>> k`, or keep the low bits with `&` and a mask; for a variable count, \
         move the shift into an executable function that returns a 64-bit result and call it"
    )
}

/// Every position a `forall` body admits a 128-bit value in translates:
/// parameters, draws, struct fields, array elements, constants, literals,
/// conversions both ways, every non-shift operator, call arguments and the
/// nested blocks.
#[test]
fn a_forall_body_translates_128_bit_values_in_every_position() {
    for ty in ["u128", "i128"] {
        let _ = ok(&format!(
            "const K: {ty} = 5;\n\
             const L: [{ty}; 2] = [1, 2];\n\
             struct P {{ a: {ty}; b: i32; }}\n\
             fn g(a: {ty}, b: i32) -> i32 {{ return b; }}\n\
             spec S {{ fn f(x: {ty}, p: P, v: [{ty}; 2], y: i32) forall {{\n\
               let d: {ty} = @;\n\
               let w: [{ty}; 2] = @;\n\
               assert(x + d - x * d == ((x & d) | (x ^ d)));\n\
               assert(0 - x == ~x + 1);\n\
               assert(p.a < v[1] || L[0] <= K || w[1] >= 0);\n\
               assert(((x as i64) as {ty}) != (y as {ty}));\n\
               assert(g(x, y) == g(@, y) && g(5, y) > g(K, y));\n\
               if d != 0 {{ assert(x / d * d + x % d == x); }}\n\
               exists {{ let e: {ty} = @; assert(e == x + 1); }}\n\
               forall {{ let e: {ty} = @; assert(e - e == 0); }}\n\
             }} }}"
        ));
    }
}

/// A value of a 128-bit type anywhere in an `exists`/`unique` body — a
/// parameter, a draw, a conversion, a literal — is refused once, at the first
/// occurrence, parameters before the body.
#[test]
fn p004_refuses_a_128_bit_value_in_a_reachability_body_once() {
    let cases = [
        ("spec S { fn f(x: u128) exists { assert(x == x); } }", "1:15", "u128", "exists"),
        (
            "spec S { fn f(x: i64) unique { let v: i128 = @; assert(v == (x as i128)); } }",
            "1:46",
            "i128",
            "unique",
        ),
        (
            "spec S { fn f(x: u64) exists { assert((x as u128) == 5); } }",
            "1:39",
            "u128",
            "exists",
        ),
        (
            "struct P { a: i128; }\nspec S { fn f(p: P) exists { assert(1 == 1); } }",
            "2:15",
            "i128",
            "exists",
        ),
    ];
    for (source, at, ty, kind) in cases {
        let article = if kind == "exists" { "an" } else { "a" };
        assert_eq!(
            diagnostics_of(source),
            [format!("{at}: {}", wide_in_reach_refusal(ty, article, kind))],
            "{source}"
        );
    }
}

/// A 128-bit shift is refused with the rewrites that avoid it, at the shift,
/// in either direction and at either signedness; its operands are not
/// translated, so the refusal is the only diagnostic.
#[test]
fn p002_refuses_a_128_bit_shift() {
    for (op, ty) in [("<<", "u128"), (">>", "i128")] {
        let body = format!("spec S {{ fn f(x: {ty}) forall {{ assert((x {op} 3) == x); }} }}");
        let at = body.find(&format!("x {op}")).expect("the shift") + 1;
        assert_eq!(
            diagnostics_of(&body),
            [format!("1:{at}: {}", wide_shift_refusal(op, ty))],
            "{body}"
        );
    }
}

/// A call whose result is 128-bit is refused at the callee's name, in a term
/// and as a statement alike, by the term rule's own code; the statement form
/// is counted by its mark, and the same statement at `i64` translates.
#[test]
fn p005_refuses_a_call_returning_a_128_bit_integer() {
    for ty in ["u128", "i128"] {
        let body = "spec S { fn f() forall { let n: i32 = @; g(n); assert(n == n); } }";
        let source = format!("fn g(x: i32) -> {ty} {{ return 1; }}\n{body}");
        let statement = {
            cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 1);
            diagnostics_of(&source)
        };
        let column = body.find("g(n);").expect("the call") + 1;
        assert_eq!(statement, [format!("2:{column}: {}", wide_result_call_refusal("g", ty))]);

        let body = "spec S { fn f() forall { let n: i32 = @; assert(g(n) == g(1)); } }";
        let source = format!("fn g(x: i32) -> {ty} {{ return 1; }}\n{body}");
        let term = {
            cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 0);
            diagnostics_of(&source)
        };
        let first = body.find("g(n)").expect("the first call") + 1;
        let second = body.find("g(1)").expect("the second call") + 1;
        assert_eq!(
            term,
            [
                format!("2:{first}: {}", wide_result_call_refusal("g", ty)),
                format!("2:{second}: {}", wide_result_call_refusal("g", ty)),
            ]
        );
    }
    cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 0);
    let _ = ok("fn g(x: i32) -> i64 { return 1; }\n\
                spec S { fn f() forall { let n: i32 = @; g(n); assert(n == n); } }");
}


// ----- an existential `if` that claims nothing (P022) ----------------------

/// The body from the report: both branches of an `if` in an `exists` block are
/// empty. Its obligation was `Hor (nz c) (eqz c)`, which is not `HA_true` and
/// so slipped past `P010`, yet states only that `x > 0` has a value.
#[test]
fn an_exists_if_with_no_assert_in_either_branch_is_rejected() {
    let both = err("spec Vac { fn f() forall { let x: i32 = @; \
                    exists { if x > 0 { } else { } } } }");
    assert_eq!(both.matches("error[P022]").count(), 1, "{both}");
    assert!(
        both.contains("neither of its branches asserts anything"),
        "{both}"
    );
    assert!(!both.contains("error[P010]"), "{both}");

    // No `else` at all is the same claim: the missing arm is `⊤`.
    let no_else = err("spec Vac { fn f() forall { let x: i32 = @; exists { if x > 0 { } } } }");
    assert_eq!(no_else.matches("error[P022]").count(), 1, "{no_else}");

    // Branches that only bind are as empty as branches with nothing in them.
    let binds = err("spec Vac { fn f() forall { let x: i32 = @; \
                     exists { if x > 0 { let y: i32 = x + 1; } else { let z: i32 = @; } } } }");
    assert_eq!(binds.matches("error[P022]").count(), 1, "{binds}");

    // A partial condition is rejected too: the rule reads the branches, not
    // whether the condition can fail to have a value.
    let partial = err("spec Vac { fn f() forall { let x: i32 = @; \
                       exists { if 10 / x > 1 { } else { } } } }");
    assert_eq!(partial.matches("error[P022]").count(), 1, "{partial}");
}

/// The diagnostic points at the `if`, and at the innermost one that claims
/// nothing: an outer `if` whose branch holds a rejected `if` is not reported a
/// second time for the same mistake.
#[test]
fn a_claimless_exists_if_is_reported_once_at_the_innermost_if() {
    let body = "spec Vac { fn f() forall { let x: i32 = @; exists { let y: i32 = @; \
                if x > 0 { if y > 0 { } else { } } else { } } } }";
    let nested = err(body);
    assert_eq!(nested.matches("error[P022]").count(), 1, "{nested}");
    let column = body.find("if y > 0").expect("the inner if") + 1;
    assert!(nested.contains(&format!("1:{column}")), "{nested}");
}

/// The body of an `exists`- or `unique`-quantified function reads an `if` the
/// same way an `exists` block does, so the rule holds there too. A `unique`
/// scope is stated twice, and still reports the `if` once.
#[test]
fn a_claimless_if_in_a_reachability_body_is_rejected() {
    let exists = err("spec R { fn f() exists { let x: i32 = @; if x > 0 { } else { } } }");
    assert_eq!(exists.matches("error[P022]").count(), 1, "{exists}");

    let unique = err("spec R { fn f() unique { let x: i32 = @; assert(x == 1); \
                      if x > 0 { } else { } } }");
    assert_eq!(unique.matches("error[P022]").count(), 1, "{unique}");

    let block = err("spec R { fn f() forall { let a: i32 = @; \
                     unique { let x: i32 = @; assert(x == a); if x > 0 { } else { } } } }");
    assert_eq!(block.matches("error[P022]").count(), 1, "{block}");
}

/// A branch whose `assert` reads a value an earlier diagnostic already refused
/// folds to `⊤` without raising anything inside the arm. That earlier
/// diagnostic is the one to report: the branch does assert, so `P022` on top
/// would tell the author to remove an `if` that is not the mistake. Sibling
/// claimless `if`s are still each reported.
#[test]
fn an_asserting_branch_over_a_refused_draw_is_not_p022() {
    let refused = err(
        "spec R { fn f() exists { let x: i32 = @; let a: [i32; 2] = @; \
                       let b: [i32; 2] = [1, 2]; if x > 0 { assert(a == b); } } }",
    );
    assert!(refused.contains("error[P008]"), "{refused}");
    assert!(!refused.contains("error[P022]"), "{refused}");

    let siblings = err("spec R { fn f() exists { let x: i32 = @; \
                        if x > 0 { } else { } if x > 1 { } } }");
    assert_eq!(siblings.matches("error[P022]").count(), 2, "{siblings}");
}

/// A block a claimless `if` got refused in is dropped and reads `⊤`, so the
/// branch holding it looks empty although it asserts. The inner `if` is the
/// one to report; the outer one is not claimless.
#[test]
fn an_asserting_branch_holding_a_refused_if_is_not_p022() {
    let body = "spec R { fn f() exists { let x: i32 = @; if x > 0 { unique { let y: i32 = @; \
                if y > 0 { } assert(y == x); } } } }";
    let nested = err(body);
    assert_eq!(nested.matches("error[P022]").count(), 1, "{nested}");
    let column = body.find("if y > 0").expect("the inner if") + 1;
    assert!(
        nested.contains(&format!("1:{column}: error[P022]")),
        "{nested}"
    );
}

/// The rule is about the `if`, not about the body around it: an empty `if`
/// states nothing whether or not a real `assert` follows it, so it is refused
/// there too and the author removes the `if`, not the claim.
#[test]
fn a_claimless_if_is_refused_even_when_an_assert_follows_it() {
    let followed = err("spec R { fn f() exists { let x: i32 = @; if x > 0 { } assert(x == 1); } }");
    assert_eq!(followed.matches("error[P022]").count(), 1, "{followed}");
}

/// What counts as asserting is structural, as it is for `P010`: any `assert`
/// contributes a conjunct, a constant-true one included, so `assert(true)` in
/// a branch keeps the `if`. Neither rule recognizes tautologies; telling a
/// trivial claim from a real one is the proof's business, and a recognizer
/// here would have to decide where triviality ends.
#[test]
fn a_constant_true_assert_counts_as_an_assert_as_it_does_for_p010() {
    let _ = ok("spec S { fn f() forall { let x: i32 = @; \
                exists { if x > 0 { assert(true); } else { } } } }");
    let _ = ok("spec S { fn f() forall { assert(true); } }");
}

/// One asserting branch is enough: the disjunction then carries a claim the
/// author wrote, and the other arm stays the bare guard it always was.
#[test]
fn an_exists_if_with_an_assert_in_one_branch_still_translates() {
    let then_only = obligation_of(
        "",
        "forall { let x: i32 = @; exists { if x > 0 { assert(x >= 1); } else { } } }",
    );
    let c = || gts(local(0), i32c(0));
    let claim = nz(rel(HNumType::I32, HRelop::GeS, local(0), i32c(1)));
    assert_eq!(
        then_only,
        imp(guard(0), or(and(nz(c()), claim.clone()), eqz(c())))
    );

    let no_else = obligation_of(
        "",
        "forall { let x: i32 = @; exists { if x > 0 { assert(x >= 1); } } }",
    );
    assert_eq!(no_else, imp(guard(0), or(and(nz(c()), claim), eqz(c()))));

    let _ = ok("spec S { fn f() forall { let x: i32 = @; \
                exists { if x > 0 { } else { assert(x <= 0); } } } }");
    let _ = ok("spec S { fn f() exists { let x: i32 = @; if x > 0 { assert(x == 1); } } }");
}

/// A universal `if` and an `if` inside a universal `assume` filter are not
/// existential claims and are untouched: the first is a pair of implications
/// that fold to `⊤` (and `P010` if nothing else is claimed), the second is a
/// hypothesis.
#[test]
fn a_claimless_if_outside_an_existential_claim_is_not_p022() {
    let universal = err("spec S { fn f() forall { let x: i32 = @; if x > 0 { } else { } } }");
    assert!(universal.contains("error[P010]"), "{universal}");
    assert!(!universal.contains("error[P022]"), "{universal}");

    let _ = ok("spec S { fn f() forall { let x: i32 = @; \
                assume { if x > 0 { } else { } } assert(x == x); } }");
}

mod aggregate_arguments;
mod aggregate_results;
// Safe code run at the size of the budget: Miri would spend minutes on it and
// has nothing to find there.
#[cfg(not(miri))]
mod size_budget;
mod wide;
