//! The size budget of one specification function's obligation (#611).
//!
//! A `let` in a specification names a term, so a name read twice repeats the
//! term and a chain of such `let`s doubles it at every step. These tests pin
//! where each of the budget's three bounds falls — on one copy, on the finished
//! obligation, and on all the copies together — that the refusal comes before
//! the copies it refuses are made, that every construct able to repeat a term
//! is charged for it, and that no specification in the tree is near a limit.

use std::path::{Path, PathBuf};

use super::*;
use crate::hassert::overflow_reach::GuardReach;
use crate::hassert::translate::{SPEC_FN_COPY_FACTOR, SpecFnTranslator};
use crate::hassert::{CalleeIndex, SPEC_FN_MAX_OBLIGATION_NODES, reach};

/// Steps no translation can finish by building the terms: the last value of a
/// doubling chain this long has more than 2^60 nodes, so a test over one ends
/// only because the refusal comes before the copies.
const ENDLESS: usize = 60;

/// The steps the issue's chain may take before the budget cuts it.
const LONGEST_CHAIN: usize = 14;

/// The nodes the copies of one function may add up to in a build.
const COPY_LIMIT: usize = SPEC_FN_COPY_FACTOR * SPEC_FN_MAX_OBLIGATION_NODES;

/// A corpus program: its root file, and each of its files with its module path.
type Program = (PathBuf, Vec<(Vec<String>, PathBuf)>);

/// `let v1 = <step of v0>; … let vN = <step of vN-1>;`, one statement a line.
fn chain(ty: &str, steps: usize, step: impl Fn(&str) -> String) -> String {
    (1..=steps)
        .map(|n| format!("let v{n}: {ty} = {};\n", step(&format!("v{}", n - 1))))
        .collect::<Vec<_>>()
        .concat()
}

/// A sum of `reads` as a balanced tree, so that neither the source nor the term
/// nests deeper than their number's logarithm: `2 * reads - 1` nodes when each
/// read is one node.
fn balanced_sum(reads: &[&str]) -> String {
    if let [read] = reads {
        return (*read).to_string();
    }
    let (left, right) = reads.split_at(reads.len() / 2);
    format!("({} + {})", balanced_sum(left), balanced_sum(right))
}

/// The issue's chain: each `let` reads the one before it twice.
fn doubling(steps: usize) -> String {
    chain("u64", steps, |v| format!("{v} ^ {v}"))
}

/// The issue's program over `steps` `let`s, named and laid out as it is there.
fn doubling_program(steps: usize) -> String {
    format!(
        "spec Chain {{\n  fn doubling() forall {{\n    let v0: u64 = @;\n{}    \
         assert(v{steps} == 0);\n  }}\n}}\n",
        doubling(steps)
    )
}

/// Translates under the budget a build uses, or under `budget` nodes.
fn translate_at(source: &str, budget: usize) -> (HSpecMap, Vec<String>) {
    translate_within(&type_check(source), ArithMode::DEFAULT, budget)
}

fn translate_as_built(source: &str) -> (HSpecMap, Vec<String>) {
    translate_at(source, SPEC_FN_MAX_OBLIGATION_NODES)
}

/// The smallest budget `source` translates under: the largest of its
/// obligation, the largest term it copies, and a sixteenth of all it copies.
fn smallest_budget(source: &str) -> usize {
    let mut refused = 0;
    let mut accepted = SPEC_FN_MAX_OBLIGATION_NODES;
    assert_eq!(translate_at(source, accepted).1, Vec::<String>::new());
    while accepted - refused > 1 {
        let middle = refused + (accepted - refused) / 2;
        if translate_at(source, middle).1.is_empty() {
            accepted = middle;
        } else {
            refused = middle;
        }
    }
    accepted
}

/// The nodes the translation of the one specification function of `source`
/// copies, whether or not its obligation keeps them. Read off the translator
/// itself, under a budget nothing reaches, so that the count does not depend
/// on where a bound falls.
fn copies_made(source: &str) -> usize {
    let ctx = type_check(source);
    let buckets = buckets_of(&ctx);
    let choice_plans = crate::choice::plan_choice_lowering(&ctx, &buckets);
    let reach_plans = reach::reachability_plans(&ctx, &buckets, &choice_plans)
        .expect("the reachability view should accept every translation-test body");
    let callee = CalleeIndex::build(ctx.arena(), &buckets);
    let externs = ctx.extern_index();
    let guard_reach =
        GuardReach::build(&ctx, &callee, externs, ArithMode::DEFAULT, &reach_plans);
    let [entry] = &buckets.spec_funcs[..] else {
        panic!("expected one specification function, got {}", buckets.spec_funcs.len());
    };
    let mut translator = SpecFnTranslator::new(
        &ctx,
        &entry.module_path,
        &entry.spec_name,
        &callee,
        externs,
        &guard_reach,
        ArithMode::DEFAULT,
    )
    .with_node_budget(usize::MAX);
    translator.translate_fn(entry.def_id, reach_plans.get(entry.def_id));
    let diagnostics = translator.take_diagnostics();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    translator.nodes_copied()
}

/// The whole diagnostic for the function `name` at `line:column` whose
/// obligation, or one term copied into it, is over the budget a build uses.
fn p023(line: usize, column: usize, name: &str) -> String {
    format!(
        "{line}:{column}: error[P023]: the obligation of `{name}` is too large: a specification \
         `let` names a term rather than storing a value, so every read of the name repeats the \
         whole term, a call that returns a struct, an array or a 128-bit integer is one term \
         per scalar leaf or 64-bit half and repeats its arguments in each, and a `let` or a call \
         that reads an earlier one repeats that too; variables, constants, operators, comparisons, conversions, calls and their \
         arguments all count toward the limit of 65536; bind the repeated value once with a \
         quantified variable, as in `let v: T = @; assume {{ assert(v == (<expr>)); }}`, where \
         the struct or array a call returns needs a `let` of its own first and is compared by \
         that name, or state the property in several spec functions"
    )
}

/// The whole diagnostic for the function `name` at `line:column` whose
/// translation copies more than `limit` nodes in all.
fn p023_copies(line: usize, column: usize, name: &str, limit: usize) -> String {
    format!(
        "{line}:{column}: error[P023]: the translation of `{name}` copies too much: a \
         specification `let` names a term rather than storing a value, so every read of the name \
         copies the whole term, and the copies made for this function add up to more than the \
         limit of {limit} variables, constants, operators, comparisons, conversions, calls and \
         arguments, however small the obligation they leave; bind the repeated value once with a \
         quantified variable, as in `let v: T = @; assume {{ assert(v == (<expr>)); }}`, or state \
         the property in several spec functions"
    )
}

/// Which of its two wordings a `P023` is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// The obligation, or one term copied into it, is over the budget.
    TooLarge,
    /// The copies together are over their own limit.
    CopiesTooMuch,
}

/// How `source` is refused under `budget`: by one `P023` and nothing else, in
/// exactly one of its wordings, and with no obligation left behind.
fn refusal_at(case: &str, source: &str, budget: usize) -> Refusal {
    let (map, diagnostics) = translate_at(source, budget);
    assert_eq!(diagnostics.len(), 1, "{case}: {diagnostics:?}");
    assert!(
        diagnostics[0].contains("error[P023]"),
        "{case}: {diagnostics:?}"
    );
    assert!(
        map.is_empty(),
        "{case}: a refused function contributes no obligation"
    );
    let too_large = diagnostics[0].contains("is too large:");
    let copies = diagnostics[0].contains("copies too much:");
    match (too_large, copies) {
        (true, false) => Refusal::TooLarge,
        (false, true) => Refusal::CopiesTooMuch,
        _ => panic!("{case}: a `P023` in both wordings or in neither: {diagnostics:?}"),
    }
}

/// `source` is refused in a build as an obligation that is too large. Every
/// chain these tests refuse this way doubles, and what stops a doubling chain
/// is the size of one copy, long before its copies add up to their limit.
fn assert_refused_once(case: &str, source: &str) {
    assert_eq!(
        refusal_at(case, source, SPEC_FN_MAX_OBLIGATION_NODES),
        Refusal::TooLarge,
        "{case}"
    );
}

// ----- where the budget falls ---------------------------------------------

/// The longest chain that fits translates to the whole term. One more step
/// still fits as a copy and puts the finished obligation over the budget, and
/// is refused, once, at the function's name.
#[test]
fn the_doubling_chain_is_cut_one_step_past_the_budget() {
    let (map, diagnostics) = translate_as_built(&doubling_program(LONGEST_CHAIN));
    assert_eq!(diagnostics, Vec::<String>::new());
    let obligation = sole_obligation(&map, "Chain");
    assert_eq!(obligation.node_count(), 2 + 1 + 5 + ((1 << (LONGEST_CHAIN + 1)) - 1));
    assert!(obligation.node_count() <= SPEC_FN_MAX_OBLIGATION_NODES);

    let (map, diagnostics) = translate_as_built(&doubling_program(LONGEST_CHAIN + 1));
    assert_eq!(diagnostics, vec![p023(2, 6, "doubling")]);
    assert!(map.is_empty());
}

/// The lengths the issue measured, and lengths no memory could hold: the
/// refusal is the same diagnostic at each.
#[test]
fn a_chain_past_the_budget_is_refused_the_same_way_at_any_length() {
    for steps in [16, 18, 22, ENDLESS, 200] {
        let (map, diagnostics) = translate_as_built(&doubling_program(steps));
        assert_eq!(diagnostics, vec![p023(2, 6, "doubling")], "{steps} steps");
        assert!(map.is_empty(), "{steps} steps");
    }
}

/// The obligation and the copies are two counts, and the budget a specification
/// needs is its obligation's, however the copies compare with it.
///
/// `v0` is a slot, so reading it copies nothing. `v1` is 3 nodes, read twice by
/// `v2`; `v2` is 7 and the claim reads it once. The obligation itself is the
/// typing guard (2), the implication (1), and `¬(v2 == 0 = 0)`: the negation,
/// the equation and its zero, the comparison, `v2` and the source's zero.
#[test]
fn the_obligation_and_the_copies_are_counted_apart() {
    let source = doubling_program(2);
    let obligation = sole_obligation(&translate_as_built(&source).0, "Chain");
    assert_eq!(obligation.node_count(), 2 + 1 + 5 + 7);
    assert_eq!(copies_made(&source), 3 + 3 + 7);
    assert_eq!(smallest_budget(&source), 15);

    // One step on, the copies are the larger number: 3 + 3, 7 + 7 and 15.
    let source = doubling_program(3);
    let obligation = sole_obligation(&translate_as_built(&source).0, "Chain");
    assert_eq!(obligation.node_count(), 2 + 1 + 5 + 15);
    assert_eq!(copies_made(&source), 3 + 3 + 7 + 7 + 15);
    assert_eq!(smallest_budget(&source), 23);
}

/// An obligation that copies nothing is still held to the budget: what the
/// source spells out counts like any other node.
#[test]
fn an_obligation_written_out_in_full_counts_too() {
    let source = "spec S { fn f() forall { let x: u64 = @; assert(x + 1 + 2 + 3 > 0); } }";
    assert_eq!(copies_made(source), 0);
    let nodes = sole_obligation(&translate_as_built(source).0, "S").node_count();
    assert_eq!(translate_at(source, nodes).1, Vec::<String>::new());
    let refused = translate_at(source, nodes - 1).1;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with("1:13: error[P023]: the obligation of `f` is too large:"),
        "{refused:?}"
    );
    assert_eq!(refusal_at("written out", source, nodes - 1), Refusal::TooLarge);
}

/// One copy may be as large as the budget and no larger.
///
/// `big` is 99 nodes, fifty reads of a slot and the forty-nine sums over them,
/// and it is read once, into a value the claim does not read. The obligation
/// is then a handful of nodes and the copies are those 99, a sixteenth of what
/// they may add up to under a budget of 98: the size of the one copy is the
/// only bound in reach.
#[test]
fn one_copy_may_be_as_large_as_the_budget_and_no_larger() {
    let source = format!(
        "spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; let t: u64 = big; \
         assert(x > 0); }} }}",
        vec!["x"; 50].join(" + ")
    );
    assert_eq!(copies_made(&source), 99);
    let (map, diagnostics) = translate_at(&source, 99);
    assert_eq!(diagnostics, Vec::<String>::new());
    assert!(sole_obligation(&map, "S").node_count() < 16);
    assert_eq!(refusal_at("one copy", &source, 98), Refusal::TooLarge);
    assert_eq!(smallest_budget(&source), 99);
}

/// What stops a doubling chain is the size of one copy, at the first read of
/// the first value over the budget. That value is built, from copies that fit,
/// and nothing larger ever is.
///
/// The claim reads `v0` alone, so the obligation stays a handful of nodes
/// whatever the chain builds. Under a budget of 15 nodes the values are 3, 7,
/// 15 and 31 nodes: four steps copy the first three twice each, 50 nodes of
/// the 240 the copies may add up to, and the fifth reads the 31-node `v4`.
#[test]
fn a_doubling_chain_is_stopped_by_the_size_of_one_copy() {
    let unread = |steps: usize| {
        format!(
            "spec S {{ fn f() forall {{ let v0: u64 = @;\n{}assert(v0 == 0); }} }}",
            doubling(steps)
        )
    };
    let (map, diagnostics) = translate_at(&unread(4), 15);
    assert_eq!(diagnostics, Vec::<String>::new());
    assert!(sole_obligation(&map, "S").node_count() < 15);
    assert_eq!(copies_made(&unread(4)), 2 * (3 + 7 + 15));

    assert_eq!(refusal_at("five steps", &unread(5), 15), Refusal::TooLarge);
    assert!(copies_made(&unread(5)) < SPEC_FN_COPY_FACTOR * 15);
    assert_eq!(translate_at(&unread(5), 31).1, Vec::<String>::new());
    assert_eq!(refusal_at("any length", &unread(ENDLESS), 15), Refusal::TooLarge);

    // In a build: `v16` is the first value over the budget, at 131071 nodes.
    assert_eq!(translate_as_built(&unread(16)).1, Vec::<String>::new());
    assert_eq!(translate_as_built(&unread(17)).1, vec![p023(1, 13, "f")]);
}

/// A `let` that reads the one before it once builds a term as long as its
/// source, and stays far from the budget at a length a hand-written
/// specification reaches.
#[test]
fn a_chain_that_reads_each_name_once_is_not_what_the_budget_is_about() {
    let body = chain("u64", 100, |v| format!("({v} ^ 7) + 1"));
    let source = format!("spec S {{ fn f() forall {{ let v0: u64 = @; {body} assert(v100 > 0); }} }}");
    let (map, diagnostics) = translate_as_built(&source);
    assert_eq!(diagnostics, Vec::<String>::new());
    assert!(sole_obligation(&map, "S").node_count() < 500);
}

/// Sixty-four `let`s that each read the one before once and add a sum of
/// sixteen reads translate in a build, to an obligation of some two thousand
/// nodes: a thirtieth of the budget.
///
/// Every `let` copies the value before it and is itself read only by the next,
/// so the copies add up to more than the budget while the obligation, which
/// holds the last value alone, grows by thirty-two nodes a step. They are held
/// to a limit of their own for that reason, and are far under it here.
#[test]
fn a_long_chain_of_wide_steps_translates_at_the_budget_a_build_uses() {
    let sum = balanced_sum(&["x", "y"].repeat(8));
    let body = chain("u64", 64, |v| format!("{v} + {sum}"));
    let source = format!(
        "spec S {{ fn f() forall {{ let x: u64 = @; let y: u64 = @; let v0: u64 = @;\n{body}\
         assert(v64 == 1); }} }}"
    );
    let (map, diagnostics) = translate_as_built(&source);
    assert_eq!(diagnostics, Vec::<String>::new());
    // Three typing guards and the implications under them, the claim's five
    // nodes, and `v64`: the slot `v0` and thirty-two nodes for each step.
    assert_eq!(sole_obligation(&map, "S").node_count(), 9 + 5 + (1 + 64 * 32));

    // `v0` is a slot and free to read. Each of `v1` to `v64` is copied once:
    // by the `let` after it, or by the claim.
    let copies: usize = (1..=64).map(|n| 1 + n * 32).sum();
    assert_eq!(copies_made(&source), copies);
    assert!(copies_made(&source) > SPEC_FN_MAX_OBLIGATION_NODES);
    assert!(copies_made(&source) < COPY_LIMIT / 15);
}

/// The copies of one function may add up to sixteen times the budget, to the
/// node, and one node more is refused in words of its own: the obligation is
/// not what is too large.
///
/// `big` is 2047 nodes, 1024 reads and the sums over them, and `rest` is 2559;
/// 511 reads of the one and a read of the other are 1048576 nodes. The claim
/// reads none of them, so the obligation is a handful of nodes and no copy is
/// a twentieth of the budget: the sum is the only bound in reach.
#[test]
fn the_copies_may_add_up_to_sixteen_times_the_budget_and_no_more() {
    let source = |last: &str| {
        let reads = (0..511)
            .map(|n| format!("let t{n}: u64 = big;\n"))
            .collect::<Vec<_>>()
            .concat();
        format!(
            "spec S {{ fn f() forall {{ let x: u64 = @; let one: u64 = 1;\n\
             let big: u64 = {};\nlet rest: u64 = {};\n{reads}let r: u64 = rest; {last}\n\
             assert(x > 0); }} }}",
            balanced_sum(&vec!["x"; 1024]),
            balanced_sum(&vec!["x"; 1280])
        )
    };
    assert_eq!(COPY_LIMIT, 1_048_576);

    let at_the_limit = source("");
    assert_eq!(copies_made(&at_the_limit), COPY_LIMIT);
    let (map, diagnostics) = translate_as_built(&at_the_limit);
    assert_eq!(diagnostics, Vec::<String>::new());
    assert!(sole_obligation(&map, "S").node_count() < 16);

    let one_node_over = source("let u: u64 = one;");
    assert_eq!(copies_made(&one_node_over), COPY_LIMIT + 1);
    let (map, diagnostics) = translate_as_built(&one_node_over);
    assert_eq!(diagnostics, vec![p023_copies(1, 13, "f", COPY_LIMIT)]);
    assert!(map.is_empty());
    assert_eq!(
        refusal_at("one node over", &one_node_over, SPEC_FN_MAX_OBLIGATION_NODES),
        Refusal::CopiesTooMuch
    );
}

/// The limit on the copies follows the budget: under 99 nodes it is 1584,
/// which sixteen reads of the 99-node `big` fill exactly.
#[test]
fn the_limit_on_the_copies_is_sixteen_times_whatever_the_budget_is() {
    let source = |last: &str| {
        let reads = (0..16)
            .map(|n| format!("let t{n}: u64 = big; "))
            .collect::<Vec<_>>()
            .concat();
        format!(
            "spec S {{ fn f() forall {{ let x: u64 = @; let one: u64 = 1; let big: u64 = {}; \
             {reads}{last} assert(x > 0); }} }}",
            vec!["x"; 50].join(" + ")
        )
    };
    let at_the_limit = source("");
    assert_eq!(copies_made(&at_the_limit), 16 * 99);
    assert_eq!(translate_at(&at_the_limit, 99).1, Vec::<String>::new());

    let one_node_over = source("let u: u64 = one;");
    assert_eq!(copies_made(&one_node_over), 16 * 99 + 1);
    assert_eq!(
        translate_at(&one_node_over, 99).1,
        vec![p023_copies(1, 13, "f", 1584)]
    );
    assert_eq!(refusal_at("one node over", &one_node_over, 99), Refusal::CopiesTooMuch);
    // One node of budget is sixteen of copies.
    assert_eq!(translate_at(&one_node_over, 100).1, Vec::<String>::new());
}

// ----- every way a term is repeated ----------------------------------------

/// Each construct that can carry two copies of a `let`-bound value into the
/// next one, over a chain too long to build.
#[test]
fn every_construct_that_repeats_a_name_is_charged_for_it() {
    let prelude = "fn mix(a: u64, b: u64) -> u64 { return a ^ b; }\n\
                   fn low(x: i128) -> i64 { return x as i64; }\n";
    let cases: [(&str, &str, &str, &str); 9] = [
        ("a binary operator", "u64", "V + V", "vN > 0"),
        ("a sub-word operator", "u8", "V ^ V", "vN > 0"),
        ("a comparison", "bool", "V == V", "vN"),
        ("a negated comparison", "bool", "!(V != V)", "vN"),
        ("a call given the name twice", "u64", "mix(V, V)", "vN > 0"),
        ("a call inside a call", "u64", "mix(V, mix(1, V))", "vN > 0"),
        ("a conversion", "i64", "(V as i32) as i64 + V", "vN > 0"),
        // One read each: the high half of the argument is the sign of `V`.
        ("a signed 128-bit argument", "i64", "low(V as i128)", "vN > 0"),
        (
            "a 128-bit value read back",
            "i64",
            "((V as i128) as i64) ^ ((V as i128) as i64)",
            "vN > 0",
        ),
    ];
    for (case, ty, step, claim) in cases {
        let body = chain(ty, ENDLESS, |v| step.replace('V', v));
        let claim = claim.replace("vN", &format!("v{ENDLESS}"));
        assert_refused_once(
            case,
            &format!(
                "{prelude}spec S {{ fn f() forall {{ let v0: {ty} = @;\n{body}assert({claim}); }} }}"
            ),
        );
    }
}

/// What each construct is charged, to the node, read off the translator's own
/// count of the copies — which is what has to be right for the refusal to come
/// before a copy is made.
///
/// `big` is 99 nodes: fifty reads of a slot and the forty-nine sums over them.
#[test]
fn each_construct_is_charged_exactly_the_copies_it_makes() {
    let big = 99;
    let cases = [
        ("a read", "let t: i64 = big;", big),
        ("two reads", "let t: i64 = big + big;", 2 * big),
        (
            // The low half, and the high half spelling it again as its sign.
            "a signed 128-bit argument",
            "let t: i64 = low(big as i128);",
            2 * big,
        ),
        (
            "an unsigned 128-bit argument",
            "let t: i64 = low((big as u64) as i128);",
            big,
        ),
        (
            // The conversion to `i32` and the extension back are a node each.
            "a narrow signed 128-bit argument",
            "let t: i64 = low((big as i32) as i128);",
            big + (big + 1) + 1,
        ),
        (
            "a named 128-bit extension",
            "let w: i128 = big as i128; let t: i128 = w;",
            2 * big,
        ),
        (
            // The condition `big > 0` is the read and two nodes more.
            "an `if` with both arms",
            "if big > 0 { } else { }",
            big + (big + 2),
        ),
        ("an `if` with one arm", "if big > 0 { }", big),
        (
            "a named `&&`",
            "let t: bool = big > 0 && x > 1;",
            big + (big + 2),
        ),
        (
            "a named `||`",
            "let t: bool = big > 0 || x > 1;",
            big + (big + 2),
        ),
        (
            "a repeated literal",
            "let t: [i64; 4] = [big; 4];",
            big + 3 * big,
        ),
        (
            "a copied array",
            "let a: [i64; 2] = [big, big]; let t: [i64; 2] = a;",
            4 * big,
        ),
        (
            "one element of an array",
            "let a: [i64; 2] = [big, x]; let t: i64 = a[0];",
            2 * big,
        ),
        (
            // The index once per element, and the element each case names.
            "a symbolic index",
            "let a: [i64; 4] = [x, x, x, x]; let t: i64 = a[big as i32];",
            big + 4 * (big + 1) + 4,
        ),
        (
            "a symbolic index into 128-bit elements",
            "let a: [i128; 2] = [big as i128, big as i128]; let i: i32 = @; let t: i128 = a[i];",
            // Two reads of `big`, both elements again as the cases name them,
            // and each one's sign word. The index is a slot, one node a case.
            2 * big + 2 * (2 * big) + 2,
        ),
    ];
    for (case, statements, copies) in cases {
        let source = format!(
            "fn low(x: i128) -> i64 {{ return x as i64; }}\n\
             spec S {{ fn f() forall {{ let x: i64 = @; let big: i64 = {}; {statements} \
             assert(x > 0); }} }}",
            vec!["x"; 50].join(" + ")
        );
        assert_eq!(copies_made(&source), copies, "{case}");
    }
}

/// No `let` is needed for the sign word to double a term: here every value is
/// written once, inside the next call's argument. Driven through
/// [`proof_codegen`] because source nested this deeply needs its stack.
#[test]
fn nested_signed_128_bit_arguments_are_refused_before_they_double() {
    let mut nested = "x".to_string();
    for _ in 0..ENDLESS {
        nested = format!("low({nested} as i128)");
    }
    let source = format!(
        "fn low(x: i128) -> i64 {{ return x as i64; }}\n\
         spec S {{ fn f() forall {{ let x: i64 = @; assert({nested} > 0); }} }}"
    );
    match proof_codegen(source) {
        Err(CodegenError::UntranslatableSpec(details)) => assert_eq!(details, p023(2, 13, "f")),
        other => panic!("expected UntranslatableSpec carrying P023, got: {other:?}"),
    }
}

/// A `let` of a 128-bit type holds the one-word term it was extended from, and
/// a read of it repeats that term.
#[test]
fn a_named_128_bit_extension_is_charged_like_the_term_it_extends() {
    let body = (1..=ENDLESS)
        .map(|n| {
            format!(
                "let w{p}: u128 = v{p} as u128; let v{n}: u64 = (w{p} as u64) ^ (w{p} as u64);\n",
                p = n - 1
            )
        })
        .collect::<Vec<_>>()
        .concat();
    assert_refused_once(
        "a named extension",
        &format!(
            "spec S {{ fn f() forall {{ let v0: u64 = @;\n{body}assert(v{ENDLESS} > 0); }} }}"
        ),
    );
}

/// 128-bit arithmetic pins each result to a variable, which is one node to read
/// however it was computed, so a chain of it does not double.
#[test]
fn a_128_bit_chain_reads_variables_and_does_not_double() {
    let body = chain("u128", ENDLESS, |v| format!("{v} ^ {v}"));
    let source = format!(
        "spec S {{ fn f() forall {{ let v0: u128 = @;\n{body}assert(v{ENDLESS} == 0); }} }}"
    );
    let (map, diagnostics) = translate_as_built(&source);
    assert_eq!(diagnostics, Vec::<String>::new());
    assert!(sole_obligation(&map, "S").node_count() < 100 * ENDLESS);
}

/// An aggregate is its components' terms: reading one component repeats that
/// component, and reading the value whole repeats them all. The chains are
/// shorter than [`ENDLESS`] because a literal's leaves have a budget of their
/// own; at 28 steps the last value would still be some 2^29 nodes.
#[test]
fn an_aggregate_is_charged_for_the_components_a_read_repeats() {
    let steps = 28;
    let cases = [
        (
            "a struct read by field",
            "struct P { a: u64; b: u64; }",
            "P",
            "P { a: V.a ^ V.b, b: V.b ^ V.a }",
            "vN.a > 0",
        ),
        (
            "an array read by element",
            "",
            "[u64; 2]",
            "[V[0] ^ V[1], V[1] ^ V[0]]",
            "vN[1] > 0",
        ),
        (
            "an array nested in a struct",
            "struct Q { xs: [u64; 2]; }",
            "Q",
            "Q { xs: [V.xs[0] + V.xs[1], V.xs[1] + V.xs[0]] }",
            "vN.xs[0] > 0",
        ),
        (
            "a repeated array literal",
            "",
            "[u64; 2]",
            "[V[0] ^ V[1]; 2]",
            "vN[0] > 0",
        ),
    ];
    for (case, prelude, ty, step, claim) in cases {
        let body = chain(ty, steps, |v| step.replace('V', v));
        let claim = claim.replace("vN", &format!("v{steps}"));
        assert_refused_once(
            case,
            &format!(
                "{prelude}\nspec S {{ fn f() forall {{ let v0: {ty} = @;\n{body}assert({claim}); }} }}"
            ),
        );
    }
}

/// Reading a constant element of a large aggregate costs that element, not the
/// aggregate: the sixty-odd components a read does not name are not copied.
/// Each of the sixty-three reads here is charged the one node of its element.
#[test]
fn a_component_read_is_not_charged_for_its_siblings() {
    let sum: Vec<String> = (0..63).map(|n| format!("a[{n}]")).collect();
    let source = format!(
        "spec S {{ fn f() forall {{ let a: [u64; 63] = @; assert({} > 0); }} }}",
        sum.join(" + ")
    );
    assert_eq!(copies_made(&source), 63);
}

/// A copy of a whole aggregate, and a comparison of two, repeat every leaf.
#[test]
fn a_whole_aggregate_read_is_charged_for_every_component() {
    let source = |tail: &str| {
        format!(
            "spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             let a: [u64; 4] = [big, big, big, big]; {tail} }} }}",
            vec!["x"; 50].join(" + ")
        )
    };
    let big = 99;
    let once = copies_made(&source("assert(a[0] > 0);"));
    assert_eq!(once, 5 * big, "four elements and the claim's own read");
    let copied = copies_made(&source("let b: [u64; 4] = a; assert(b[0] > 0);"));
    assert_eq!(copied, 9 * big);
    let compared = copies_made(&source("assert(a == a);"));
    assert_eq!(compared, 12 * big);
}

/// The functions the aggregate-argument tests call, none of which the obligation
/// applies itself: each takes a struct or an array, so it goes through a scalar
/// adapter whose arguments are the leaves.
const AGGREGATE_CALLEES: &str = "\
struct P { a: u64; b: u64; }
struct W { v: i128; }
fn sum(p: P) -> u64 { return p.a ^ p.b; }
fn both(p: P, q: P) -> u64 { return p.a ^ q.b; }
fn first(xs: [u64; 2]) -> u64 { return xs[0]; }
fn low(w: W) -> i64 { return w.v as i64; }
fn log(p: P) { }
";

/// A struct or an array passed to a call is written out as its leaves, so a chain
/// of such calls doubles like any other read of a name (#560, #611). The chains
/// have the length of the other aggregate chains, for the same reason.
#[test]
fn an_aggregate_argument_is_charged_for_the_leaves_it_passes() {
    let steps = 28;
    let cases = [
        ("a struct passed twice", "P", "P { a: both(V, V), b: 1 }", "vN.a > 0"),
        ("a struct passed to two calls", "P", "P { a: sum(V), b: sum(V) }", "vN.a > 0"),
        ("a chain a call ends", "P", "P { a: V.a ^ V.b, b: V.a }", "sum(vN) > 0"),
        ("an array passed to two calls", "[u64; 2]", "[first(V), first(V)]", "first(vN) > 0"),
        // One read each: the high half of the leaf is the sign of the low one.
        ("a signed 128-bit leaf", "W", "W { v: low(V) as i128 }", "low(vN) > 0"),
    ];
    for (case, ty, step, claim) in cases {
        let body = chain(ty, steps, |v| step.replace('V', v));
        let claim = claim.replace("vN", &format!("v{steps}"));
        assert_refused_once(
            case,
            &format!(
                "{AGGREGATE_CALLEES}spec S {{ fn f() forall {{ let v0: {ty} = @;\n{body}\
                 assert({claim}); }} }}"
            ),
        );
    }
}

/// What passing an aggregate is charged, to the node: every leaf once per
/// argument, and a signed 128-bit leaf once more for its sign word.
#[test]
fn an_aggregate_argument_is_charged_exactly_the_leaves_it_copies() {
    let big = 99;
    let cases = [
        (
            "a struct passed once",
            "let p: P = P { a: big, b: x }; let t: u64 = sum(p);",
            big + (big + 1),
        ),
        (
            "a struct passed twice",
            "let p: P = P { a: big, b: x }; let t: u64 = both(p, p);",
            big + 2 * (big + 1),
        ),
        (
            "a struct passed by a statement",
            "let p: P = P { a: big, b: x }; log(p);",
            big + (big + 1),
        ),
        (
            // Only the row that is passed is copied.
            "a row of an array",
            "let m: [[u64; 2]; 2] = [[big, x], [big, big]]; let t: u64 = first(m[0]);",
            3 * big + (big + 1),
        ),
        (
            // The conversion to `i64` is no node: both are one word.
            "a signed 128-bit leaf",
            "let w: W = W { v: (big as i64) as i128 }; let t: i64 = low(w);",
            big + big + big,
        ),
    ];
    for (case, statements, copies) in cases {
        let source = format!(
            "{AGGREGATE_CALLEES}spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             {statements} assert(x > 0); }} }}",
            vec!["x"; 50].join(" + ")
        );
        assert_eq!(copies_made(&source), copies, "{case}");
    }
}

/// Passing a value that was drawn costs a node per leaf, so an ordinary call of
/// this kind is as far from the budget as a call over scalars.
#[test]
fn an_ordinary_aggregate_call_stays_far_from_the_budget() {
    let source = format!(
        "{AGGREGATE_CALLEES}spec S {{ fn f() forall {{ let p: P = @; log(p); \
         assert(both(p, p) == (p.a ^ p.b)); }} }}"
    );
    let nodes = sole_obligation(&translate_as_built(&source).0, "S").node_count();
    assert_eq!(smallest_budget(&source), nodes, "no copy is larger than what is kept");
    assert!(nodes < SPEC_FN_MAX_OBLIGATION_NODES / 1000, "{nodes}");
}

/// A function the budget refuses asks for no adapter, and a build of it ends with
/// the budget's own diagnostic.
#[test]
fn a_refused_chain_of_aggregate_calls_asks_for_no_adapter() {
    let program = |steps: usize| {
        let body = chain("P", steps, |v| format!("P {{ a: both({v}, {v}), b: 1 }}"));
        format!(
            "{AGGREGATE_CALLEES}spec S {{\nfn f() forall {{ let v0: P = @;\n{body}\
             assert(v{steps}.a > 0); }} }}"
        )
    };
    let adapters = |steps: usize| {
        let ctx = type_check(&program(steps));
        let translation =
            translation_within(&ctx, ArithMode::DEFAULT, SPEC_FN_MAX_OBLIGATION_NODES);
        let symbols = std::iter::once("both$result".to_string()).collect();
        translation.adapters.applied(&symbols).count()
    };
    assert_eq!(adapters(1), 1);
    assert_eq!(adapters(28), 0);

    let line = AGGREGATE_CALLEES.lines().count() + 2;
    match proof_codegen(program(28)) {
        Err(CodegenError::UntranslatableSpec(details)) => assert_eq!(details, p023(line, 4, "f")),
        other => panic!("expected UntranslatableSpec carrying P023, got: {other:?}"),
    }
}

/// The functions the aggregate-result tests call.
const COMPOUND_CALLEES: &str = "\
struct P { a: u64; b: u64; }
fn next(p: P) -> P { return p; }
fn meet(p: P, q: P) -> P { return p; }
fn split(n: u64) -> P { return P { a: n, b: n }; }
fn turn(xs: [u64; 3]) -> [u64; 3] { return xs; }
fn sum(p: P) -> u64 { return p.a ^ p.b; }
";

/// Every leaf of a call's result spells out all the arguments, so a chain in which
/// each call takes the result of the one before multiplies by the number of leaves
/// at every step, though the source reads each name once (#560). The chains are as
/// long as the leaf budget lets them be; the last value of the shortest would be
/// some 2^30 nodes.
#[test]
fn a_chain_of_calls_that_return_an_aggregate_is_refused() {
    let cases = [
        ("a struct passed on", "P", 28, "next(V)", "vN.a > 0"),
        ("a struct passed on twice", "P", 28, "meet(V, V)", "vN.a > 0"),
        ("a scalar taken from the last", "P", 28, "split(V.a ^ V.b)", "vN.a > 0"),
        ("an array passed on", "[u64; 3]", 19, "turn(V)", "vN[2] > 0"),
        ("compared whole", "P", 28, "next(V)", "vN == v0"),
        ("passed to one more call", "P", 28, "next(V)", "sum(vN) > 0"),
    ];
    for (case, ty, steps, step, claim) in cases {
        let body = chain(ty, steps, |v| step.replace('V', v));
        let claim = claim.replace("vN", &format!("v{steps}"));
        assert_refused_once(
            case,
            &format!(
                "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let v0: {ty} = @;\n{body}\
                 assert({claim}); }} }}"
            ),
        );
    }
    // Written as one expression. Analysis asks for the `let`s; the budget does not
    // depend on them.
    let nested = (0..28).fold("p".to_string(), |inner, _| format!("next({inner})"));
    assert_refused_once(
        "a nested call",
        &format!(
            "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let p: P = @; \
             assert({nested} == p); }} }}"
        ),
    );
}

/// The refusal is the budget's own message, at the function's name, and the end of
/// the function: a mistake that comes later, one of the leaf budget included, is
/// not judged.
#[test]
fn a_refused_chain_of_compound_calls_says_so_and_nothing_else() {
    let line = COMPOUND_CALLEES.lines().count() + 1;
    let body = chain("P", 28, |v| format!("next({v})"));
    for rest in ["assert(v28.a > 0);", "let xs: [u64; 64] = @; assert(xs[64] > 0);"] {
        let source = format!(
            "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let v0: P = @;\n{body}{rest} }} }}"
        );
        let (map, diagnostics) = translate_as_built(&source);
        assert_eq!(diagnostics, [p023(line, 13, "f")], "{rest}");
        assert!(map.is_empty());
    }
    match proof_codegen(format!(
        "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let v0: P = @;\n{body}\
         assert(v28.a > 0); }} }}"
    )) {
        Err(CodegenError::UntranslatableSpec(details)) => assert_eq!(details, p023(line, 13, "f")),
        other => panic!("expected UntranslatableSpec carrying P023, got: {other:?}"),
    }
}

/// What a result costs, to the node: per leaf, the application and one copy of
/// every argument.
#[test]
fn a_result_is_charged_its_arguments_once_per_leaf() {
    let big = 99;
    let drawn = "let p: P = P { a: big, b: x };";
    let cases = [
        ("over a scalar", "let q: P = split(big);".to_string(), big + 2 * (1 + big)),
        ("over a slot", "let q: P = split(x); let t: u64 = big;".to_string(), 2 * 2 + big),
        (
            "over a struct",
            format!("{drawn} let q: P = next(p);"),
            big + (big + 1) + 2 * (1 + big + 1),
        ),
        (
            "over one struct twice",
            format!("{drawn} let q: P = meet(p, p);"),
            big + 2 * (big + 1) + 2 * (1 + 2 * (big + 1)),
        ),
        (
            "an array",
            "let xs: [u64; 3] = [big, x, x]; let ys: [u64; 3] = turn(xs);".to_string(),
            big + (big + 2) + 3 * (1 + big + 2),
        ),
        (
            // The value of the first call is moved into the second's arguments.
            "a call in a call",
            "let q: P = next(split(big));".to_string(),
            big + 2 * (1 + big) + 2 * (1 + 2 * (1 + big)),
        ),
        (
            // The same through a name, which is one more copy.
            "a call over a named result",
            "let q: P = split(big); let r: P = next(q);".to_string(),
            big + 2 * (1 + big) + 2 * (1 + big) + 2 * (1 + 2 * (1 + big)),
        ),
        (
            "one component read",
            "let q: P = split(big); let t: u64 = q.a;".to_string(),
            big + 2 * (1 + big) + (1 + big),
        ),
        (
            // One application, whatever the callee returns.
            "a statement",
            format!("{drawn} next(p);"),
            big + (big + 1),
        ),
    ];
    for (case, statements, copies) in cases {
        let source = format!(
            "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             {statements} assert(x > 0); }} }}",
            vec!["x"; 50].join(" + ")
        );
        assert_eq!(copies_made(&source), copies, "{case}");
    }
}

/// The functions the 128-bit-result tests call.
const WIDE_CALLEES: &str = "\
struct E { k: u64; n: u128; }
fn widen(n: u64) -> u128 { return n as u128; }
fn next(n: u128) -> u128 { return n; }
fn meet(a: i128, b: i128) -> i128 { return a; }
fn entry(e: E) -> E { return e; }
fn low(n: u128) -> u64 { return n as u64; }
";

/// Each half of a 128-bit result spells out all the arguments, and a 128-bit argument
/// is both halves of the value passed, so a chain of such calls doubles at every step
/// with each name read once.
#[test]
fn a_chain_of_calls_that_return_a_128_bit_integer_is_refused() {
    let cases = [
        ("passed on", "u128", 28, "next(V)", "vN > 0"),
        ("passed on twice", "i128", 28, "meet(V, V)", "vN > 0"),
        ("through one word", "u64", 28, "widen(V) as u64 ^ widen(V) as u64", "vN > 0"),
        ("widened and narrowed", "u64", 28, "low(widen(V) & 255)", "vN > 0"),
        ("in a struct", "E", 20, "entry(V)", "vN.n > 0"),
    ];
    for (case, ty, steps, step, claim) in cases {
        let body = chain(ty, steps, |v| step.replace('V', v));
        let claim = claim.replace("vN", &format!("v{steps}"));
        let source = format!(
            "{WIDE_CALLEES}spec S {{ fn f() forall {{ let v0: {ty} = @;\n{body}\
             assert({claim}); }} }}"
        );
        if case == "widened and narrowed" {
            // An operator pins its result to variables, which cost a node to read.
            assert_eq!(translate_as_built(&source).1, Vec::<String>::new(), "{case}");
        } else {
            assert_refused_once(case, &source);
        }
    }
    let nested = (0..28).fold("n".to_string(), |inner, _| format!("next({inner})"));
    assert_refused_once(
        "a nested call",
        &format!(
            "{WIDE_CALLEES}spec S {{ fn f() forall {{ let n: u128 = @; assert({nested} == n); \
             }} }}"
        ),
    );
}

/// What a 128-bit result costs, to the node: per half, the application and one copy
/// of every argument.
#[test]
fn a_128_bit_result_is_charged_its_arguments_once_per_half() {
    let big = 99;
    let cases = [
        ("over a scalar", "let w: u128 = widen(big);", big + 2 * (1 + big)),
        ("over a slot", "let w: u128 = widen(x); let t: u64 = big;", 2 * 2 + big),
        (
            // The high half of an unsigned extension is a constant.
            "over a 128-bit extension",
            "let w: u128 = next(big as u128);",
            big + 2 * (1 + big + 1),
        ),
        (
            // The value of the first call is moved into the second's arguments.
            "a call in a call",
            "let w: u128 = next(widen(big));",
            big + 2 * (1 + big) + 2 * (1 + 2 * (1 + big)),
        ),
        (
            // The same through a name, which is one more copy of both halves.
            "a call over a named result",
            "let v: u128 = widen(big); let w: u128 = next(v);",
            big + 2 * (1 + big) + 2 * (1 + big) + 2 * (1 + 2 * (1 + big)),
        ),
        (
            "both halves read again",
            "let w: u128 = widen(big); let t: bool = w == 1;",
            big + 2 * (1 + big) + 2 * (1 + big),
        ),
        (
            // The constant has no term to copy until it is an argument.
            "a struct that holds one",
            "let e: E = E { k: big, n: 1 }; let g: E = entry(e);",
            big + big + 3 * (1 + big + 2),
        ),
        (
            // One application, over one more copy of the named value.
            "a statement",
            "let v: u128 = widen(big); next(v);",
            big + 2 * (1 + big) + 2 * (1 + big),
        ),
    ];
    for (case, statements, copies) in cases {
        let source = format!(
            "{WIDE_CALLEES}spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             {statements} assert(x > 0); }} }}",
            vec!["x"; 50].join(" + ")
        );
        assert_eq!(copies_made(&source), copies, "{case}");
    }
}

/// The rewrite the message offers, for a 128-bit result: the chain that was refused
/// translates, and grows by the same nodes at every step.
#[test]
fn the_remedy_in_the_message_keeps_a_chain_of_128_bit_calls_linear() {
    let program = |body: &str, steps: usize| {
        format!(
            "{WIDE_CALLEES}spec S {{ fn f() forall {{ let v0: u128 = @;\n{body}\
             assert(v{steps} > 0); }} }}"
        )
    };
    let remedied = |steps: usize| {
        let body = (1..=steps)
            .map(|n| {
                format!(
                    "let v{n}: u128 = @; assume {{ assert(v{n} == (next(v{p}))); }}\n",
                    p = n - 1
                )
            })
            .collect::<Vec<_>>()
            .concat();
        program(&body, steps)
    };
    let nodes = |steps: usize| {
        let (map, diagnostics) = translate_as_built(&remedied(steps));
        assert_eq!(diagnostics, Vec::<String>::new());
        sole_obligation(&map, "S").node_count()
    };
    let per_step = nodes(2) - nodes(1);
    assert_eq!(nodes(20), nodes(1) + 19 * per_step);
    proof_codegen(remedied(20)).expect("the remedied chain must compile");
    let chained = chain("u128", 20, |v| format!("next({v})"));
    assert_refused_once("the chain without the remedy", &program(&chained, 20));
}

/// A specification that calls such a function, passes its result on and compares
/// two of them is nowhere near the budget.
#[test]
fn an_ordinary_use_of_a_result_stays_far_from_the_budget() {
    let source = format!(
        "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let p: P = @; let q: P = next(p); \
         let r: P = meet(p, q); let s: P = next(r); assert(s == p); assert(sum(s) == s.a); }} }}"
    );
    let nodes = copies_made(&source);
    assert!(nodes < SPEC_FN_MAX_OBLIGATION_NODES / 256, "{nodes}");
}

/// The rewrite the message offers for a struct or an array a call returns: the
/// chain that was refused translates, and grows by the same nodes at every step.
#[test]
fn the_remedy_in_the_message_keeps_a_chain_of_calls_linear() {
    let remedied = |steps: usize| {
        let body = (1..=steps)
            .map(|n| {
                format!(
                    "let e{n}: P = next(v{p}); let v{n}: P = @; assume {{ assert(v{n} == (e{n})); }}\n",
                    p = n - 1
                )
            })
            .collect::<Vec<_>>()
            .concat();
        format!(
            "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let v0: P = @;\n{body}\
             assert(v{steps}.a > 0); }} }}"
        )
    };
    let nodes = |steps: usize| {
        let (map, diagnostics) = translate_as_built(&remedied(steps));
        assert_eq!(diagnostics, Vec::<String>::new());
        sole_obligation(&map, "S").node_count()
    };
    let per_step = nodes(2) - nodes(1);
    assert_eq!(nodes(15), nodes(1) + 14 * per_step);
    proof_codegen(remedied(15)).expect("the remedied chain must compile");

    let refused = chain("P", 15, |v| format!("next({v})"));
    assert_refused_once(
        "the chain without the remedy",
        &format!(
            "{COMPOUND_CALLEES}spec S {{ fn f() forall {{ let v0: P = @;\n{refused}\
             assert(v15.a > 0); }} }}"
        ),
    );
}

/// A non-constant index is spelled once in the element's range bound and once
/// per element, so what it costs is its own size times the array's length.
#[test]
fn a_symbolic_index_is_charged_once_per_case() {
    let source = |len: usize| {
        format!(
            "spec S {{ fn f() forall {{ let a: [i32; {len}] = @; let i: i32 = @; \
             assert(a[{}] > 0); }} }}",
            vec!["i"; 50].join(" + ")
        )
    };
    // 99 nodes of index per case, and one for the element the case names.
    assert_eq!(copies_made(&source(20)), 20 * 100);
    assert_eq!(copies_made(&source(40)), 40 * 100);

    // The cases are charged in one sum, and over the budget none is built.
    let chain = chain("i32", 10, |v| format!("{v} ^ {v}"));
    assert_refused_once(
        "a symbolic index",
        &format!(
            "spec S {{ fn f() forall {{ let a: [i32; 60] = @; let v0: i32 = @; {chain} \
             assert(a[v10] > 0); }} }}"
        ),
    );
}

/// An aggregate that has no name is built to be read: each of its components
/// is charged once for the literal, and the one the chain reads once more.
#[test]
fn a_component_of_an_unnamed_aggregate_is_charged_with_the_literal() {
    let source = |claim: &str| {
        format!(
            "struct P {{ a: u64; w: u128; }}\n\
             spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             assert({claim} > 0); }} }}",
            vec!["x"; 50].join(" + ")
        )
    };
    let big = 99;
    let cases = [
        ("an element of an array literal", "[big, big][0]"),
        ("a field of a struct literal", "P { a: big, w: big as u128 }.a"),
    ];
    for (case, claim) in cases {
        let source = source(claim);
        assert_eq!(copies_made(&source), 3 * big, "{case}");
        let nodes = sole_obligation(&translate_as_built(&source).0, "S").node_count();
        assert!(nodes < 3 * big, "{case}: the claim holds the one component it reads");
    }

    // A non-constant index into a literal reads every element once more.
    let symbolic = source("[big, big][i]").replace("assert(", "let i: i32 = @; assert(");
    assert_eq!(copies_made(&symbolic), 2 * big + 2 * (big + 1), "a symbolic index");
}

/// A 128-bit component extended from a one-word term repeats that term like any
/// other component: in a comparison of two aggregates, in a copy, and in every
/// case of a non-constant index.
#[test]
fn a_128_bit_component_is_charged_for_the_term_it_extends() {
    let source = |tail: &str| {
        format!(
            "struct P {{ a: u64; w: u128; }}\n\
             spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
             let a: [u128; 4] = [big as u128, big as u128, big as u128, big as u128]; \
             {tail} }} }}",
            vec!["x"; 50].join(" + ")
        )
    };
    let big = 99;
    let compared = copies_made(&source("assert(a == a);"));
    assert_eq!(compared, 12 * big, "four elements, and four on each side");
    let in_a_struct = copies_made(&source(
        "let p: P = P { a: big, w: big as u128 }; let q: P = p; assert(p == q);",
    ));
    assert_eq!(in_a_struct, 4 * big + 8 * big, "the array, then two fields four times over");

    let indexed = source("let i: i32 = @; assert(a[i] > 0);");
    assert_eq!(
        copies_made(&indexed),
        4 * big + 4 * (big + 1),
        "four elements, then one case for each"
    );
}

/// The cases of a non-constant index are charged one at a time when the
/// elements are 128 bits wide, and a limit passed part of the way through them
/// refuses the function there, before the remaining cases are built.
///
/// Twelve elements of the 99-node `big` are 1188 nodes copied into the array,
/// and their cases 1200 more. A budget from 99 to 149 nodes covers every single
/// copy and the array, and its limit on the copies, sixteen times as many,
/// falls among the cases. From 150 the copies all fit, and it is the finished
/// obligation, 1347 nodes, that is over the budget.
#[test]
fn a_limit_passed_among_the_cases_of_an_index_refuses_the_rest() {
    let big = 99;
    let indexed = format!(
        "spec S {{ fn f() forall {{ let x: u64 = @; let big: u64 = {}; \
         let a: [u128; 12] = [{}]; let i: i32 = @; assert(a[i] > 0); }} }}",
        vec!["x"; 50].join(" + "),
        ["big as u128"; 12].join(", ")
    );
    assert_eq!(copies_made(&indexed), 12 * big + 12 * (big + 1));
    let nodes = sole_obligation(&translate_as_built(&indexed).0, "S").node_count();
    assert_eq!(nodes, 1347);

    for budget in [big, 120, 149] {
        assert_eq!(
            refusal_at("among the cases", &indexed, budget),
            Refusal::CopiesTooMuch,
            "budget {budget}"
        );
    }
    for budget in [150, 1000, nodes - 1] {
        assert_eq!(
            refusal_at("the obligation", &indexed, budget),
            Refusal::TooLarge,
            "budget {budget}"
        );
    }
    assert_eq!(translate_at(&indexed, nodes).1, Vec::<String>::new());
}

/// The two arms of an `if`, and the two of a term-position `&&`, each restate
/// the condition, which is 101 nodes here: one copy of it is charged. A named
/// `&&` or `||` is charged one node more, for the claim's read of the name.
#[test]
fn a_condition_is_charged_for_each_arm_that_restates_it() {
    let condition = vec!["x"; 50].join(" + ");
    let source = |body: &str| {
        format!("spec S {{ fn f() forall {{ let x: u64 = @; {body} }} }}")
    };
    let long = format!("{condition} > 0");
    for (body, copies) in [
        (format!("if {long} {{ assert(x > 1); }} else {{ assert(x < 1); }}"), 101),
        (format!("exists {{ if {long} {{ assert(x > 1); }} }}"), 101),
        (format!("let b: bool = {long} && x > 3; assert(b);"), 101 + 1),
        (format!("let b: bool = {long} || x > 3; assert(b);"), 101 + 1),
    ] {
        let source = source(&body);
        let nodes = sole_obligation(&translate_as_built(&source).0, "S").node_count();
        assert!(nodes > 2 * 101, "{body}: {nodes}");
        assert_eq!(copies_made(&source), copies, "{body}");
        // The second copy is refused before it is made, not after.
        assert_eq!(refusal_at(&body, &source, 100), Refusal::TooLarge);
    }
}

/// Every block and body a chain can sit in, in each translation mode.
#[test]
fn a_chain_is_refused_in_every_kind_of_body_and_block() {
    let steps = doubling(ENDLESS);
    let claim = format!("{steps} assert(v{ENDLESS} == 0);");
    let cases = [
        ("a plain body", format!("{{ let v0: u64 = @; {claim} }}")),
        ("an `exists` body", format!("exists {{ let v0: u64 = @; {claim} }}")),
        ("a `unique` body", format!("unique {{ let v0: u64 = @; {claim} }}")),
        (
            "an `assume` block",
            format!("forall {{ let v0: u64 = @; assume {{ {claim} }} assert(v0 == 0); }}"),
        ),
        (
            "a nested block",
            format!("forall {{ let v0: u64 = @; {{ {{ {claim} }} }} }}"),
        ),
        (
            "an `exists` block",
            format!("forall {{ exists {{ let v0: u64 = @; {claim} }} }}"),
        ),
        (
            "a `unique` block",
            format!("forall {{ unique {{ let v0: u64 = @; {claim} }} }}"),
        ),
        (
            "a `forall` block under an `exists`",
            format!("forall {{ exists {{ forall {{ let v0: u64 = @; {claim} }} }} }}"),
        ),
        (
            "an `if` arm",
            format!("forall {{ let v0: u64 = @; if v0 > 1 {{ {claim} }} else {{ assert(true); }} }}"),
        ),
        (
            "an `if` condition",
            format!("forall {{ let v0: u64 = @; {steps} if v{ENDLESS} > 1 {{ assert(v0 > 1); }} }}"),
        ),
    ];
    for (case, body) in cases {
        assert_refused_once(case, &format!("spec S {{ fn f() {body} }}"));
    }
}

/// A value bound outside a block and read in many of them is copied by the
/// reads, not by entering the blocks.
#[test]
fn entering_a_block_copies_nothing() {
    let source = |blocks: usize| {
        format!(
            "spec S {{ fn f() forall {{ let v0: u64 = @; {} {} assert(v10 == 0); }} }}",
            doubling(10),
            "{ assert(v0 >= 0); }".repeat(blocks)
        )
    };
    assert_eq!(copies_made(&source(1)), copies_made(&source(50)));
}

// ----- one function at a time ----------------------------------------------

/// Only the function that passes the budget is refused; its neighbours'
/// obligations are the ones they have without it.
#[test]
fn a_refused_function_leaves_its_neighbours_alone() {
    let before = "fn before() forall { let x: u64 = @; assert(x * 2 >= x); }";
    let after = "fn after() forall { let y: u64 = @; let z: u64 = y + y; assert(z == 2 * y); }";
    let chain = format!(
        "fn grows() forall {{ let v0: u64 = @; {} assert(v{ENDLESS} == 0); }}",
        doubling(ENDLESS)
    );
    let (alone, diagnostics) = translate_as_built(&format!("spec S {{\n{before}\n{after}\n}}"));
    assert_eq!(diagnostics, Vec::<String>::new());
    let (map, diagnostics) =
        translate_as_built(&format!("spec S {{\n{before}\n{chain}\n{after}\n}}"));
    assert_eq!(diagnostics, vec![p023(3, 4, "grows")]);
    assert_eq!(map, alone);
}

/// The budget is each function's own, and so is the limit on the copies: a
/// specification whose functions pass both together, and none alone,
/// translates.
#[test]
fn the_budget_is_not_shared_between_functions() {
    let functions = (0..12)
        .map(|n| {
            format!(
                "fn f{n}() forall {{ let v0: u64 = @; {} assert(v{LONGEST_CHAIN} == {n}); }}\n",
                doubling(LONGEST_CHAIN)
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let (map, diagnostics) = translate_as_built(&format!("spec S {{\n{functions}}}"));
    assert_eq!(diagnostics, Vec::<String>::new());
    let total: usize = map["S"].iter().map(|entry| entry.hassert.node_count()).sum();
    assert_eq!(map["S"].len(), 12);
    assert!(total > SPEC_FN_MAX_OBLIGATION_NODES);
    assert!(12 * copies_made(&doubling_program(LONGEST_CHAIN)) > COPY_LIMIT);
}

/// What was wrong ahead of the refusal is reported beside it, and nothing after
/// it is judged: a name read there stands for no value the author wrote, so a
/// rule about it — here an index that would read as the constant `0 - 1` — has
/// nothing true to say.
#[test]
fn the_refusal_ends_the_function_and_invents_no_other_mistake() {
    let steps = chain("i32", ENDLESS, |v| format!("{v} ^ {v}"));
    let source = format!(
        "spec S {{ fn f() forall {{ let a: [i32; 3] = @; let v0: i32 = @;\n\
         break;\n{steps}\
         let i: i32 = v{ENDLESS}; assert(a[i - 1] > 0); }} }}"
    );
    let diagnostics = translate_as_built(&source).1;
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics[0].contains("error[P002]"), "{diagnostics:?}");
    assert_eq!(diagnostics[1], p023(1, 13, "f"));
}

// ----- the remedy -----------------------------------------------------------

/// The rewrite both wordings of the message offer does what it says: with
/// every repeated value bound to a quantified variable, the chain the budget
/// refuses translates, its obligation grows by the same few nodes per step, and
/// nothing is copied at all.
#[test]
fn the_remedy_in_the_message_keeps_the_chain_linear() {
    let remedied = |quantifier: &str, steps: usize| {
        let body = (1..=steps)
            .map(|n| {
                format!(
                    "let v{n}: u64 = @; assume {{ assert(v{n} == (v{p} ^ v{p})); }}\n",
                    p = n - 1
                )
            })
            .collect::<Vec<_>>()
            .concat();
        format!(
            "spec S {{ fn f() {quantifier} {{ let v0: u64 = @;\n{body}assert(v{steps} == 0); }} }}"
        )
    };
    for quantifier in ["forall", "exists", "unique"] {
        let nodes = |steps: usize| {
            let (map, diagnostics) = translate_as_built(&remedied(quantifier, steps));
            assert_eq!(diagnostics, Vec::<String>::new(), "{quantifier}");
            sole_obligation(&map, "S").node_count()
        };
        let (short, long) = (nodes(10), nodes(ENDLESS));
        let per_step = (long - short) / (ENDLESS - 10);
        assert_eq!(long, short + per_step * (ENDLESS - 10), "{quantifier}");
        assert!(per_step <= 10, "{quantifier}: {per_step} nodes per step");
    }
    assert_eq!(copies_made(&remedied("forall", ENDLESS)), 0);
    // The obligation also fits the section it is written to.
    proof_codegen(remedied("forall", ENDLESS)).expect("the remedied chain must compile");
}

// ----- through the code generator, and over the corpus ----------------------

/// A build reports the budget by its own name, before the encoder is asked to
/// write anything.
#[test]
fn code_generation_fails_with_the_budget_diagnostic() {
    match proof_codegen(doubling_program(ENDLESS)) {
        Err(CodegenError::UntranslatableSpec(details)) => {
            assert_eq!(details, p023(2, 6, "doubling"));
        }
        other => panic!("expected UntranslatableSpec carrying P023, got: {other:?}"),
    }
}

/// A build reports copies past their limit in the words for that, and a chain
/// just short of it compiles.
///
/// Each `let` reads the one before once and adds thirty-two nodes. The encoder
/// takes such a chain to some 250 steps, a level of depth each; the copies of
/// 250 steps are under their limit, and those of 256 are over it.
#[test]
fn code_generation_reports_copies_past_their_limit_in_their_own_words() {
    let sum = balanced_sum(&["x", "y"].repeat(8));
    let program = |steps: usize| {
        format!(
            "spec Chain {{\n  fn linear() forall {{\n    let x: u64 = @; let y: u64 = @; \
             let v0: u64 = @;\n{}    assert(v{steps} == 1);\n  }}\n}}\n",
            chain("u64", steps, |v| format!("{v} + {sum}"))
        )
    };
    assert!(copies_made(&program(250)) > COPY_LIMIT - COPY_LIMIT / 20);
    proof_codegen(program(250)).expect("a chain under the limit on the copies must compile");

    match proof_codegen(program(256)) {
        Err(CodegenError::UntranslatableSpec(details)) => {
            assert_eq!(details, p023_copies(2, 6, "linear", COPY_LIMIT));
        }
        other => panic!("expected UntranslatableSpec carrying P023, got: {other:?}"),
    }
}

/// Every program under `tests/test_data` that parses and type-checks: a `src`
/// tree with a `main.inf` is one program of several files, and any other `.inf`
/// is a program of its own.
fn corpus_programs() -> Vec<(String, TypedContext)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("a readable directory entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "inf") {
                out.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/test_data");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();

    let mut programs: Vec<Program> = Vec::new();
    for file in files {
        let tree = file
            .ancestors()
            .skip(1)
            .find(|dir| dir.ends_with("src") && dir.join("main.inf").is_file());
        let Some(tree) = tree else {
            programs.push((file.clone(), vec![(Vec::new(), file)]));
            continue;
        };
        let module_path: Vec<String> = if file == tree.join("main.inf") {
            Vec::new()
        } else {
            file.strip_prefix(tree)
                .expect("the file is under its tree")
                .with_extension("")
                .iter()
                .map(|segment| segment.to_string_lossy().into_owned())
                .collect()
        };
        match programs.iter_mut().find(|(name, _)| name == tree) {
            Some((_, sources)) => sources.push((module_path, file)),
            None => programs.push((tree.to_path_buf(), vec![(module_path, file)])),
        }
    }

    programs
        .into_iter()
        .filter_map(|(name, mut sources)| {
            // The entry file is the one with no module path, and comes first.
            sources.sort();
            let mut arena = AstArena::default();
            for (module_path, path) in sources {
                let source = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
                let parsed = inference_parser::parse_into(arena, &source, module_path);
                if !parsed.errors.is_empty() {
                    return None;
                }
                arena = parsed.arena;
            }
            let ctx = TypeCheckerBuilder::build_typed_context(arena).ok()?;
            Some((name.display().to_string(), ctx.typed_context()))
        })
        .collect()
}

/// No specification in the corpus takes a sixteenth of the budget, so the limit
/// cannot be what changes a verdict on a specification anyone wrote by hand.
///
/// Translating under that sixteenth asks the question of all three counts the
/// budget holds: the obligation built, the largest term copied, and, against
/// sixteen times as much, the copies together. The inline sources of this suite
/// are asked the same thing by [`translate_under`] as they are translated.
#[test]
fn the_corpus_stays_a_sixteenth_of_the_budget() {
    let mut largest = (0, String::new());
    let mut obligations = 0;
    let mut over = Vec::new();
    for (name, ctx) in corpus_programs() {
        let (map, diagnostics) = translate_within(
            &ctx,
            ArithMode::DEFAULT,
            SPEC_FN_MAX_OBLIGATION_NODES / NODE_BUDGET_MARGIN,
        );
        over.extend(
            diagnostics
                .iter()
                .filter(|d| d.contains("error[P023]"))
                .map(|d| format!("{name}:{d}")),
        );
        for entry in map.values().flatten() {
            obligations += 1;
            let nodes = entry.hassert.node_count();
            if nodes > largest.0 {
                largest = (nodes, format!("{name}: {}", entry.fn_symbol.0));
            }
        }
    }
    assert!(over.is_empty(), "{NODE_BUDGET_MARGIN_ADVICE}:\n{}", over.join("\n"));
    assert!(
        obligations >= 150 && largest.0 >= 300,
        "the walk found {obligations} obligations, the largest {largest:?}: too few or too small \
         to be the corpus this test is about"
    );
}
