//! Calls that return a struct or an array (#560): the result is one application
//! per scalar leaf, each of the callee's adapter that returns that leaf.
//!
//! What the adapters compute is judged by running them, in the workspace test
//! crate. Here are the terms: which symbols, over which arguments, how the leaves
//! are counted, and what is refused with which words.

use inference_fn_key::FnKey;

use super::super::adapter::{AdapterRequest, AdapterWord};
use super::aggregate_arguments::{refusals_in, requests};
use super::*;

/// The functions and types the obligations below are about.
const PRELUDE: &str = "\
enum Side { Left, Right }
struct Head { whole: u64; rem: u32; }
struct Row { tag: u8; cells: [i16; 2]; ok: bool; side: Side; }
struct Wrap { pair: [i32; 2]; }
fn encode(n: u64) -> Head { return START; }
fn advance(h: Head, x: u64) -> Head { return h; }
fn swap(a: [i32; 2]) -> [i32; 2] { return a; }
fn row(k: u8) -> Row {
  let r: Row = Row { tag: k, cells: [1, 2], ok: true, side: Side::Left }; return r; }
fn grid(k: i32) -> [[i32; 2]; 2] { return TABLE; }
fn first(a: [i32; 2]) -> i32 { return a[0]; }
fn log(h: Head) { }
fn wide(w: u128, k: i32) -> [i32; 2] { return [k, k]; }
const START: Head = Head { whole: 7, rem: 1 };
const TABLE: [[i32; 2]; 2] = [[1, 2], [3, 4]];
";

fn obligation(body: &str) -> HAssert {
    obligation_of(PRELUDE, body)
}

fn refusals_with(extra: &str, body: &str) -> Vec<String> {
    refusals_in(&format!("{PRELUDE}{extra}"), body)
}

fn refusals(body: &str) -> Vec<String> {
    refusals_with("", body)
}

fn eq64(l: HTerm, r: HTerm) -> HAssert {
    nz(rel(HNumType::I64, HRelop::Eq, l, r))
}

fn eq32(l: HTerm, r: HTerm) -> HAssert {
    nz(eqs(l, r))
}

/// The leaves of a `Head` result of `callee` over `args`.
fn head(callee: &str, args: &[HTerm]) -> [HTerm; 2] {
    ["whole", "rem"].map(|leaf| app(&format!("{callee}$result.{leaf}"), args.to_vec()))
}

/// The elements of an array of two that `callee` returns over `args`.
fn pair(callee: &str, args: &[HTerm]) -> [HTerm; 2] {
    ["0", "1"].map(|leaf| app(&format!("{callee}$result.{leaf}"), args.to_vec()))
}

// ----- the value of a call -------------------------------------------------

#[test]
fn each_component_of_a_struct_result_is_an_application_of_its_own() {
    let [whole, rem] = head("encode", &[local(0)]);
    assert_eq!(
        obligation(
            "forall { let n: u64 = @; let h: Head = encode(n); \
             assert(h.whole == n); assert(h.rem == 3); }"
        ),
        imp(
            guards_of(&[("u64", 0)]),
            and(eq64(whole, local(0)), eq32(rem, i32c(3)))
        )
    );
}

/// A `const`, a copy, and parentheses around the call are the value itself.
#[test]
fn every_way_to_name_a_result_reads_the_same() {
    let direct = "forall { let n: u64 = @; let h: Head = encode(n); assert(h.rem == 3); }";
    for body in [
        "forall { let n: u64 = @; const h: Head = encode(n); assert(h.rem == 3); }",
        "forall { let n: u64 = @; let g: Head = encode(n); let h: Head = g; assert(h.rem == 3); }",
        "forall { let n: u64 = @; let h: Head = (encode(n)); assert(h.rem == 3); }",
        // Analysis refuses a component read off the call itself; it reads the same.
        "forall { let n: u64 = @; assert(encode(n).rem == 3); }",
    ] {
        assert_eq!(obligation(body), obligation(direct), "{body}");
    }
}

/// Every kind of leaf, named by its path: a narrow one and an enum's tag are one
/// `i32` term, and an array inside a struct adds its index to the path.
#[test]
fn a_result_of_mixed_leaves_is_taken_apart_in_declaration_order() {
    let leaf = |path: &str| app(&format!("row$result.{path}"), vec![i32c(5)]);
    assert_eq!(
        obligation(
            "forall { let r: Row = row(5); let s: Row = Row { tag: 1, cells: [-2, 3], ok: true, \
             side: Side::Right }; assert(r == s); }"
        ),
        and(
            teq(leaf("tag"), i32c(1)),
            and(
                teq(leaf("cells.0"), i32c(-2)),
                and(
                    teq(leaf("cells.1"), i32c(3)),
                    and(teq(leaf("ok"), i32c(1)), teq(leaf("side"), i32c(1)))
                )
            )
        )
    );
}

#[test]
fn an_array_result_is_read_by_index_at_any_rank() {
    assert_eq!(
        obligation(
            "forall { let a: [i32; 2] = @; let b: [i32; 2] = swap(a); assert(b[1] == \
             a[0]); }"
        ),
        imp(
            guards_of(&[("i32", 0), ("i32", 1)]),
            eq32(pair("swap", &[local(0), local(1)])[1].clone(), local(0))
        )
    );
    assert_eq!(
        obligation("forall { let g: [[i32; 2]; 2] = grid(9); assert(g[1][0] == 0); }"),
        eq32(app("grid$result.1.0", vec![i32c(9)]), i32c(0))
    );
}

/// An index the translation cannot fold names its element by cases, one per
/// application.
#[test]
fn an_element_at_a_drawn_index_is_defined_by_cases() {
    let [zeroth, first] = pair("swap", &[i32c(1), i32c(2)]);
    let index = || local(0);
    let case = |at: i32, leaf: HTerm| imp(teq(index(), i32c(at)), teq(lvar(0), leaf));
    assert_eq!(
        obligation(
            "forall { let i: u32 = @; let b: [i32; 2] = swap(TABLE[0]); assert(b[i] == 0); }"
        ),
        imp(
            guards_of(&[("u32", 0)]),
            ex(and(
                and(nz(ltu(index(), i32c(2))), and(case(0, zeroth), case(1, first))),
                eq32(lvar(0), i32c(0))
            ))
        )
    );
}

// ----- arguments -----------------------------------------------------------

/// The words P002 refuses an element with, when it is read at a non-constant
/// index inside an assumption and the index, or a value the element could be,
/// may not exist.
fn partial_element(ty: &str) -> String {
    format!(
        "P002 an element read at a non-constant index has no encoding inside an assumption \
         when the index or one of the elements can fail to have a value: the read names the \
         element by a separate definition over the index and every element it could be, and \
         where one of them has no value — a call that traps, a division by zero — that \
         definition would rule the input out instead of leaving the assumption undefined; read \
         the element before the assumption, as in `let v: {ty} = a[i];`, and state the \
         assumption over `v`"
    )
}

/// A call can trap, and then its result has no elements. Inside an assumption
/// an element read at a drawn index would be named by a definition of its own,
/// which such an input fails: the assumption would exclude the input, and the
/// claim would hold there instead of being undefined. So the read is refused,
/// wherever in the assumption it stands and however the result got its name.
#[test]
fn an_element_of_a_result_at_a_drawn_index_is_refused_in_an_assumption() {
    let i32_refusal = [partial_element("i32")];
    for body in [
        "forall { let n: i32 = @; let m: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(p[i] > m); } assert(n > m); }",
        // Read straight off the call, and through a copy.
        "forall { let n: i32 = @; let i: u32 = @; assume { assert(wide(1, n)[i] > 0); } \
         assert(n > 0); }",
        "forall { let n: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         let q: [i32; 2] = p; assume { assert(q[i] > 0); } assert(n > 0); }",
        // Under a negation, in an operand, and as an argument.
        "forall { let n: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(!(p[i] > 0)); } assert(n > 0); }",
        "forall { let n: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(p[i] + 1 > 0); } assert(n > 0); }",
        // An inner row at a constant index, then a drawn one.
        "forall { let n: i32 = @; let i: u32 = @; let g: [[i32; 2]; 2] = grid(n); \
         assume { assert(g[1][i] > 0); } assert(n > 0); }",
        "forall { let n: i32 = @; let i: u32 = @; let g: [[i32; 2]; 2] = grid(n); \
         assume { assert(g[i][0] > 0); } assert(n > 0); }",
        // A struct's array field.
        "forall { let k: u8 = @; let i: u32 = @; let r: Row = row(k); \
         assume { assert(r.tag > 0); assert(r.cells[i] > 0); } assert(k > 0); }",
    ] {
        let refused = refusals(body);
        let expected = if body.contains("cells") { vec![partial_element("i16")] } else { i32_refusal.to_vec() };
        assert_eq!(refused, expected, "{body}");
    }
}

/// The definition spells the index too, so an index that is part of a call's
/// result is refused the same way, though every element of the array it reads
/// exists. So is one computed from such a value, and one that is the result of
/// a call returning a scalar.
#[test]
fn an_index_that_reads_a_result_is_refused_in_an_assumption() {
    for body in [
        "forall { let n: i32 = @; let m: i32 = @; let a: [i32; 2] = @; \
         let p: [i32; 2] = wide(1, n); assume { assert(a[p[0]] > m); } assert(n > m); }",
        "forall { let n: i32 = @; let a: [i32; 2] = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(!(a[p[0] + 1] > 0)); } assert(n > 0); }",
        "forall { let n: i32 = @; let a: [i32; 2] = @; let p: [i32; 2] = wide(1, n); \
         let k: i32 = p[1]; assume { assert(a[k] > 0); } assert(n > 0); }",
        "forall { let n: u64 = @; let a: [i32; 2] = @; let h: Head = encode(n); \
         assume { assert(a[h.rem] > 0); } assert(n > 0); }",
        "forall { let t: [i32; 2] = @; let a: [i32; 2] = @; \
         assume { assert(a[first(t)] > 0); } assert(t[0] > 0); }",
    ] {
        assert_eq!(refusals(body), [partial_element("i32")], "{body}");
    }
    for body in [
        // Outside an assumption, and read before one.
        "forall { let n: i32 = @; let a: [i32; 2] = @; let p: [i32; 2] = wide(1, n); \
         assert(a[p[0]] > 0); }",
        "forall { let n: i32 = @; let m: i32 = @; let a: [i32; 2] = @; \
         let p: [i32; 2] = wide(1, n); let v: i32 = a[p[0]]; \
         assume { assert(v > m); } assert(n > m); }",
    ] {
        assert_eq!(refusals(body), [""; 0], "{body}");
    }
}

/// The words P002 refuses the same element with inside a `unique` block.
const PARTIAL_ELEMENT_IN_UNIQUE: &str =
    "P002 an element read at a non-constant index has no encoding inside a `unique` block when \
     the index or one of the elements can fail to have a value: the read names the element by a \
     separate definition over the index and every element it could be, and where one of them has \
     no value — a call that traps, a division by zero — that definition could rule a rival out \
     instead of leaving its premise undefined; read the element before the block if nothing the \
     block draws decides it, or branch on the index and read each element at a constant one, as \
     in `if i == 0 { assert(a[0] > 0); }`";

/// A `unique` block is read again as the premise of every rival, a negative
/// position too: a rival on which an element or the index traps would be ruled
/// out rather than left standing. So the read is refused there, once although
/// the block is read twice, whether the value that can trap depends on what the
/// block draws or not.
#[test]
fn an_element_that_can_trap_is_refused_at_a_drawn_index_in_a_unique_block() {
    for block in [
        // An element that is a call's result.
        "let x: i32 = @; let g: [[i32; 2]; 2] = grid(x); assert(g[1][i] == 3);",
        "let j: u32 = @; assert(r[j] == 3);",
        "let x: i32 = @; assert(!(r[i] == x));",
        // An index that is one.
        "let x: i32 = @; let g: [[i32; 2]; 2] = grid(x); assert(a[g[0][1]] == 3);",
        "let x: i32 = @; assert(a[r[0]] == x);",
        // An element, and an index, that divides.
        "let x: i32 = @; let q: [i32; 2] = [10 / x, 1]; assert(q[i] == 10);",
        "let x: u32 = @; assert(a[10 / x] == 3);",
        // In an assumption of the block, and in a block nested in it.
        "let x: i32 = @; assume { assert(r[i] == x); } assert(x > 0);",
        "let x: i32 = @; exists { let y: i32 = @; assert(r[i] == y); } assert(x == 1);",
    ] {
        let body = format!(
            "forall {{ let n: i32 = @; let i: u32 = @; let a: [i32; 2] = @; \
             let r: [i32; 2] = wide(1, n); unique {{ {block} }} }}"
        );
        assert_eq!(refusals(&body), [PARTIAL_ELEMENT_IN_UNIQUE], "{body}");
    }
}

/// What a `unique` block still reads: elements that always have a value at an
/// index that always has one, any element at a constant index, and an element
/// named before the block. The last two are what the message suggests, and a
/// drawn array assumed equal to the result stands for it at any index.
#[test]
fn a_unique_block_reads_an_element_that_always_has_a_value() {
    for rest in [
        "unique { let j: u32 = @; assert(a[j] == 3); }",
        "unique { let j: u32 = @; assert(a[j % 2] == 3); }",
        "unique { let x: i32 = @; assert(r[0] == x); }",
        "unique { let x: i32 = @; let g: [[i32; 2]; 2] = grid(x); \
         if i == 0 { assert(g[0][0] == 3); } else { assert(g[0][1] == 3); } }",
        "let v: i32 = r[i]; unique { let x: i32 = @; assert(v == x); }",
        "assume { assert(a == r); } unique { let j: u32 = @; assert(a[j] == 3); }",
        // The block is over where the element is read.
        "unique { let x: i32 = @; assert(x == 3); } assert(r[i] > 0);",
    ] {
        let body = format!(
            "forall {{ let n: i32 = @; let i: u32 = @; let a: [i32; 2] = @; \
             let r: [i32; 2] = wide(1, n); {rest} }}"
        );
        assert_eq!(refusals(&body), [""; 0], "{body}");
    }
}

/// What stays accepted: the same read outside an assumption, a result bound
/// before the assumption and read there by the bound element, a constant index,
/// and an array that was drawn, every element of which exists.
#[test]
fn an_element_that_always_has_a_value_is_read_in_an_assumption() {
    for body in [
        "forall { let n: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         assert(p[i] > 0); }",
        "forall { let n: i32 = @; let m: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         let v: i32 = p[i]; assume { assert(v > m); } assert(n > m); }",
        "forall { let n: i32 = @; let m: i32 = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(p[0] > m); assert(p[1] > m); } assert(n > m); }",
        "forall { let a: [i32; 2] = @; let i: u32 = @; let p: [i32; 2] = swap(a); \
         assume { assert(a[i] > 0); } assert(p[0] > 0); }",
        // The conclusion of an implication is no assumption.
        "forall { let n: i32 = @; let i: u32 = @; let p: [i32; 2] = wide(1, n); \
         assume { assert(i < 2); } assert(p[i] > 0); }",
    ] {
        assert_eq!(refusals(body), [""; 0], "{body}");
    }
}

/// A callee of scalars alone goes through adapters too when it returns a struct
/// or an array, its 128-bit argument being two words of theirs.
#[test]
fn scalar_arguments_are_passed_as_they_are() {
    let args = [local(0), local(1), i32c(-4)];
    assert_eq!(
        obligation(
            "forall { let w: u128 = @; let a: [i32; 2] = wide(w, -4); assert(a[0] == \
             a[1]); }"
        ),
        imp(
            and(hastype(local(0), HNumType::I64), hastype(local(1), HNumType::I64)),
            eq32(pair("wide", &args)[0].clone(), pair("wide", &args)[1].clone())
        )
    );
}

#[test]
fn a_call_of_constants_has_no_variable_in_it() {
    let args = [i64c(7), i32c(1), i64c(9)];
    assert_eq!(
        obligation("forall { let h: Head = advance(START, 9); assert(h.whole == 16); }"),
        eq64(head("advance", &args)[0].clone(), i64c(16))
    );
}

/// A drawn argument is one variable, however many leaves of the result are read.
#[test]
fn a_drawn_argument_is_shared_by_every_leaf() {
    let leaves = |argument: HTerm| {
        let [whole, rem] = head("encode", &[argument]);
        (whole, rem)
    };
    let (whole, rem) = leaves(local(0));
    assert_eq!(
        obligation("forall { let h: Head = encode(@); assert(h.whole == 1); assert(h.rem == 2); }"),
        imp(
            guards_of(&[("u64", 0)]),
            and(eq64(whole, i64c(1)), eq32(rem, i32c(2)))
        )
    );
    let (whole, rem) = leaves(lvar(0));
    assert_eq!(
        obligation(
            "forall { exists { let h: Head = encode(@); assert(h.whole == 1); \
             assert(h.rem == 2); } }"
        ),
        exd("u64", and(teq(whole, i64c(1)), teq(rem, i32c(2))))
    );
}

/// The result of one call as the argument of the next: every leaf of the second
/// spells out both leaves of the first.
#[test]
fn a_result_is_passed_on_leaf_by_leaf() {
    let [whole, rem] = head("encode", &[local(0)]);
    let nested = [whole, rem, i64c(3)];
    let guards = || guards_of(&[("u64", 0)]);
    let expected = imp(guards(), eq64(head("advance", &nested)[0].clone(), i64c(0)));
    for body in [
        "forall { let n: u64 = @; let h: Head = encode(n); let g: Head = advance(h, 3); \
         assert(g.whole == 0); }",
        // Analysis asks for the `let`; without it the claim is the same.
        "forall { let n: u64 = @; let g: Head = advance(encode(n), 3); assert(g.whole == 0); }",
    ] {
        assert_eq!(obligation(body), expected, "{body}");
    }

    // Into a call that returns a scalar, and into one that returns nothing.
    assert_eq!(
        obligation("forall { let b: [i32; 2] = swap(TABLE[1]); assert(first(b) == 4); }"),
        eq32(app("first$result", pair("swap", &[i32c(3), i32c(4)]).to_vec()), i32c(4))
    );
    let [whole, rem] = head("encode", &[local(0)]);
    assert_eq!(
        obligation("forall { let n: u64 = @; let h: Head = encode(n); log(h); }"),
        imp(guards(), HAssert::AppOk(HFnRef("log$call".to_string()), vec![whole, rem]))
    );
}

// ----- comparisons ---------------------------------------------------------

#[test]
fn two_results_compare_leaf_by_leaf() {
    let [left_whole, left_rem] = head("encode", &[local(0)]);
    let [right_whole, right_rem] = head("encode", &[local(1)]);
    let guards = || guards_of(&[("u64", 0), ("u64", 1)]);
    let body = |claim: &str| {
        obligation(&format!(
            "forall {{ let n: u64 = @; let m: u64 = @; let a: Head = encode(n); \
             let b: Head = encode(m); assert({claim}); }}"
        ))
    };
    let equal = [
        teq(left_whole.clone(), right_whole.clone()),
        teq(left_rem.clone(), right_rem.clone()),
    ];
    let [whole, rem] = equal.clone();
    assert_eq!(body("a == b"), imp(guards(), and(whole, rem)));
    let [whole, rem] = equal.clone();
    assert_eq!(body("a != b"), imp(guards(), or(not(whole), not(rem))));
    let [whole, rem] = equal;
    assert_eq!(body("!(a == b)"), imp(guards(), or(not(whole), not(rem))));
}

#[test]
fn a_result_compares_with_any_other_value_of_its_type() {
    let [whole, rem] = head("encode", &[i64c(2)]);
    assert_eq!(
        obligation("forall { let h: Head = encode(2); assert(h == START); }"),
        and(teq(whole.clone(), i64c(7)), teq(rem.clone(), i32c(1)))
    );
    assert_eq!(
        obligation("forall { let g: Head = @; let h: Head = encode(2); assert(g == h); }"),
        imp(
            guards_of(&[("u64", 0), ("u32", 1)]),
            and(teq(local(0), whole), teq(local(1), rem))
        )
    );
}

// ----- modes ---------------------------------------------------------------

#[test]
fn a_result_is_read_in_every_nested_quantifier() {
    let rem = |argument: HTerm| head("encode", &[argument])[1].clone();
    // An `exists` block.
    assert_eq!(
        obligation(
            "forall { exists { let n: u64 = @; let h: Head = encode(n); assert(h.rem == \
             0); } }"
        ),
        exd("u64", teq(rem(lvar(0)), i32c(0)))
    );
    // A `forall` block inside one.
    assert_eq!(
        obligation(
            "forall { exists { let k: u32 = @; forall { let n: u64 = @; \
             let h: Head = encode(n); assert(h.rem == k); } } }"
        ),
        exd(
            "u32",
            all(imp(
                hastype(lvar(0), HNumType::I64),
                eq32(rem(lvar(0)), lvar(1))
            ))
        )
    );
    // A `unique` block reads its body twice, over the witness and over any rival.
    let holds = || teq(rem(lvar(0)), i32c(0));
    assert_eq!(
        obligation(
            "forall { unique { let n: u64 = @; let h: Head = encode(n); assert(h.rem == \
             0); } }"
        ),
        exd(
            "u64",
            and(
                holds(),
                all(imp(
                    and(hastype(lvar(0), HNumType::I64), holds()),
                    teq(lvar(0), lvar(1))
                ))
            )
        )
    );
    // An assumption, and an arm of an `if`.
    assert_eq!(
        obligation(
            "forall { let n: u64 = @; let h: Head = encode(n); assume { assert(h == START); } \
             if h.rem > 0 { assert(n == 1); } }"
        ),
        imp(
            and(
                guards_of(&[("u64", 0)]),
                and(
                    teq(head("encode", &[local(0)])[0].clone(), i64c(7)),
                    teq(rem(local(0)), i32c(1))
                )
            ),
            imp(
                nz(rel(HNumType::I32, HRelop::GtU, rem(local(0)), i32c(0))),
                eq64(local(0), i64c(1))
            )
        )
    );
}

/// A plain body states a claim the way a `forall` one does.
#[test]
fn a_plain_body_reads_a_result_like_a_quantified_one() {
    let source = |quantifier: &str| {
        format!(
            "{PRELUDE}spec S {{ fn f(n: u64) {quantifier} {{ let h: Head = encode(n); \
             assert(h.rem == 0); }} }}"
        )
    };
    assert_eq!(
        sole_obligation(&ok(&source("")), "S"),
        sole_obligation(&ok(&source("forall")), "S")
    );
}

// ----- statements ----------------------------------------------------------

/// A call whose result is not used claims that it finishes, over the first
/// adapter: the same one a read of the first component applies, and not the
/// function itself, which takes a result address the call does not write.
#[test]
fn a_statement_call_applies_the_adapter_of_the_first_word() {
    let finishes =
        |symbol: &str, args: Vec<HTerm>| HAssert::AppOk(HFnRef(symbol.to_string()), args);
    assert_eq!(
        obligation("forall { encode(4); }"),
        finishes("encode$result.whole", vec![i64c(4)])
    );
    assert_eq!(
        obligation("forall { let a: [i32; 2] = @; swap(a); }"),
        imp(
            guards_of(&[("i32", 0), ("i32", 1)]),
            finishes("swap$result.0", vec![local(0), local(1)])
        )
    );
    assert_eq!(
        obligation("forall { grid(1); }"),
        finishes("grid$result.0.0", vec![i32c(1)])
    );
    assert_eq!(
        obligation("forall { exists { advance(START, @); } }"),
        exd("u64", finishes("advance$result.whole", vec![i64c(7), i32c(1), lvar(0)]))
    );
    // Parentheses make it a value nobody reads, which is no claim and no term.
    assert_eq!(
        refusals("forall { (encode(4)); }"),
        ["P004 type `Head` is an aggregate, and a term is one scalar value: a specification names \
          an aggregate by its scalar leaves rather than as a value of its own, so there is \
          nothing here for the whole of it to denote; name the component you mean, such as \
          `a[0]` or `p.x`"]
    );
}

// ----- callees -------------------------------------------------------------

#[test]
fn an_associated_function_returns_a_struct_like_any_other() {
    let extra = "struct Pool { a: i32; b: i32; fn make(k: i32) -> Pool { \
                 let p: Pool = Pool { a: k, b: k }; return p; } }";
    assert_eq!(
        obligation_of(extra, "forall { let p: Pool = Pool::make(3); assert(p.b == 3); }"),
        eq32(app("Pool.make$result.b", vec![i32c(3)]), i32c(3))
    );
}

/// The result's type is the one the callee's file means by the name, whatever the
/// specification's own file calls by it.
#[test]
fn a_callee_in_another_file_returns_its_own_type() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nuse lib::{make, side};\nstruct Box { only: u8; }\n\
             fn own(k: u8) -> Box { let b: Box = Box { only: k }; return b; }\n\
             spec S { fn f() forall { let b: lib::Box = make(1); let c: lib::Box = lib::make(2); \
             let mine: Box = own(3); assert(b == c); assert(mine.only == 3); \
             assert(side(1) == lib::Side::B); let r: [lib::Side; 2] = lib::sides(4); \
             assert(r[1] == lib::Side::B); } }",
        ),
        (
            vec!["lib"],
            "pub enum Side { A, B }\n\
             pub struct Box { w: i64; side: Side; }\n\
             pub fn make(k: i64) -> Box { let b: Box = Box { w: k, side: Side::A }; return b; }\n\
             pub fn side(k: i32) -> Side { return Side::A; }\n\
             pub fn sides(k: i32) -> [Side; 2] { return [Side::A, Side::B]; }",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics, [""; 0]);
    let boxed = |leaf: &str, k: i64| app(&format!("lib.make$result.{leaf}"), vec![i64c(k)]);
    assert_eq!(
        sole_obligation(&map, "S"),
        and(
            and(teq(boxed("w", 1), boxed("w", 2)), teq(boxed("side", 1), boxed("side", 2))),
            and(
                eq32(app("own$result.only", vec![i32c(3)]), i32c(3)),
                and(
                    eq32(app("lib.side", vec![i32c(1)]), i32c(1)),
                    eq32(app("lib.sides$result.1", vec![i32c(4)]), i32c(1))
                )
            )
        )
    );
}

// ----- what is asked of code generation ------------------------------------

/// One adapter per leaf an obligation applies: a component nobody reads needs
/// none, and two specifications that read one component share its adapter.
#[test]
fn only_the_leaves_that_are_read_ask_for_an_adapter() {
    let source = format!(
        "{PRELUDE}\
         spec A {{ fn f() forall {{ let r: Row = row(1); assert(r.cells[1] == 2); }} }}\n\
         spec B {{ fn f() forall {{ let r: Row = row(2); let h: Head = advance(START, 1); \
         assert(r.cells[1] == 2); assert(h.rem == 1); }} \
         fn g() forall {{ row(3); }} }}",
    );
    let translation = translation_of(&type_check(&source), ArithMode::DEFAULT);
    let request = |name: &str, word, path: &str, params: &[HNumType], result| {
        let key = FnKey::free_in(vec![], name);
        (key, word, format!("{name}$result.{path}"), params.to_vec(), Some(result))
    };
    let found: Vec<_> = requests(&translation)
        .into_iter()
        .map(|(key, word, AdapterRequest { symbol, params, result, .. })| {
            (key, word, symbol, params, result)
        })
        .collect();
    let (i32, i64) = (HNumType::I32, HNumType::I64);
    assert_eq!(
        found,
        [
            request("advance", AdapterWord::ResultWord(1), "rem", &[i64, i32, i64], i32),
            request("row", AdapterWord::ResultWord(2), "cells.1", &[i32], i32),
            request("row", AdapterWord::ResultWord(0), "tag", &[i32], i32),
        ]
    );
}

#[test]
fn a_result_nobody_reads_claims_nothing_and_asks_for_nothing() {
    let source = format!(
        "{PRELUDE}spec S {{ fn f() forall {{ let n: u64 = @; let h: Head = encode(n); \
         assert(n == n); }} }}"
    );
    let translation = translation_of(&type_check(&source), ArithMode::DEFAULT);
    assert_eq!(requests(&translation), []);
    assert_eq!(
        sole_obligation(&translation.hspecs, "S"),
        imp(guards_of(&[("u64", 0)]), eq64(local(0), local(0)))
    );
}

// ----- the leaf budget -----------------------------------------------------

fn p013(name: &str, ty: &str, count: u32, held: u32) -> String {
    format!(
        "P013 the result of `{name}` has type `{ty}`, which has {count} scalar leaves, and this \
         specification already holds {held} of the 64 one function may hold: each leaf becomes a \
         term of its own, a comparison against the value nests one conjunct per leaf, and the \
         assertion encoding caps how deeply one obligation may nest; split the property across \
         several spec functions, or call a function that returns only the components the property \
         reads"
    )
}

#[test]
fn the_leaves_of_a_result_count_against_the_leaf_budget() {
    let extra = "fn many(k: i32) -> [i32; 62] { return [k; 62]; }\n\
                 fn over(k: i32) -> [i32; 65] { return [k; 65]; }\n\
                 fn keep(a: [i32; 62]) -> [i32; 2] { return [a[0], a[1]]; }";
    // 62 and 2 are the 64 there are; the 62 leaves passed on are not counted again.
    let full = "let a: [i32; 62] = many(1); let b: [i32; 2] = keep(a);";
    assert_eq!(refusals_with(extra, &format!("forall {{ {full} assert(b[0] == 1); }}")), [""; 0]);
    assert_eq!(
        refusals_with(
            extra,
            &format!("forall {{ {full} let c: [i32; 2] = swap(b); assert(c[0] == 1); }}")
        ),
        [p013("swap", "[i32; 2]", 2, 64)]
    );
    assert_eq!(
        refusals_with(extra, "forall { let a: [i32; 65] = over(1); assert(a[0] == 1); }"),
        [p013("over", "[i32; 65]", 65, 0)]
    );
    // Drawn, written and returned leaves share the one total, in either order.
    let drawn = "forall { let a: [i32; 62] = @; let b: [i32; 2] = [1, 2]; \
                 let h: Head = encode(1); assert(a[0] == 1 && h.rem == 1); }";
    assert_eq!(refusals_with(extra, drawn), [p013("encode", "Head", 2, 64)]);
    let refused = refusals_with(
        extra,
        "forall { let a: [i32; 62] = many(1); let b: [i32; 3] = [1, 2, 3]; assert(a[0] == b[0]); }",
    );
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with(
            "P013 this `[i32; 3]` literal has 3 scalar leaves, and this specification already \
             holds 62 of the 64 one function may hold"
        ),
        "{refused:?}"
    );
}

/// A result no claim can read is not an introduction, and a result written inside
/// a literal is part of the literal.
#[test]
fn a_leaf_is_counted_once() {
    let extra = "fn many(k: i32) -> [i32; 63] { return [k; 63]; }\n\
                 struct Full { a: [i32; 63]; b: i32; }";
    assert_eq!(
        refusals_with(extra, "forall { let a: [i32; 64] = @; many(1); assert(a[0] == 1); }"),
        [""; 0]
    );
    // Analysis asks for a `let` here.
    for result in ["many(1)", "(many(1))"] {
        assert_eq!(
            refusals_with(
                extra,
                &format!(
                    "forall {{ let f: Full = Full {{ a: {result}, b: 2 }}; \
                     assert(f.a[62] == f.b); }}"
                )
            ),
            [""; 0],
            "{result}"
        );
    }
    assert_eq!(
        obligation(
            "forall { let w: Wrap = Wrap { pair: swap(TABLE[0]) }; assert(w.pair[0] == 0); \
             }"
        ),
        eq32(pair("swap", &[i32c(1), i32c(2)])[0].clone(), i32c(0))
    );
}

// ----- refusals ------------------------------------------------------------

#[test]
fn a_call_in_a_reachability_body_is_refused() {
    let reach = |article: &str, kind: &str, ty: &str, name: &str, crosses: &str| {
        format!(
            "P004 `{name}` {crosses} a `{ty}`, and such a call cannot appear in {article} \
             `{kind}`-quantified spec function: its obligation is checked against the frame an \
             actual run reaches, where a `{ty}` value lives in linear memory rather than in one \
             scalar; state the property in a `forall`-bodied spec function, or call a file-scope \
             function that takes and returns single scalars"
        )
    };
    assert_eq!(
        refusals("exists { let n: u64 = @; let h: Head = encode(n); assert(h.rem == 0); }"),
        [reach("an", "exists", "Head", "encode", "returns")]
    );
    assert_eq!(
        refusals(
            "unique { let n: i32 = @; let g: [[i32; 2]; 2] = grid(n); assert(g[0][0] == 0); }"
        ),
        [reach("a", "unique", "[[i32; 2]; 2]", "grid", "returns")]
    );
    assert_eq!(
        refusals("exists { let n: u64 = @; encode(n); assert(n == 1); }"),
        [reach("an", "exists", "Head", "encode", "returns")]
    );
    // One message for a call that does both.
    assert_eq!(
        refusals("exists { let n: u64 = @; let h: Head = advance(START, n); assert(h.rem == 0); }"),
        [reach("an", "exists", "Head", "advance", "takes")]
    );
}

#[test]
fn an_external_callee_is_refused() {
    let extra = "external fn weigh(k: i32) -> Head;\nuse { weigh } from scales;";
    let refused = "P005 call to `weigh` cannot be used in a specification: it is an external \
         function that returns a `Head`, and a linked library passes such a value through memory \
         by its own convention, which an obligation cannot state; declare a file-scope function \
         that calls `weigh` with the same parameters and result, and use that function here";
    for body in [
        "forall { let h: Head = weigh(1); assert(h.rem == 0); }",
        "forall { weigh(1); }",
    ] {
        assert_eq!(refusals_with(extra, body), [refused], "{body}");
    }
}

#[test]
fn a_result_too_deep_to_take_apart_is_refused() {
    let extra = "struct Deep { rows: [Head; 2]; }\n\
                 fn deep(k: i32) -> Deep {\n\
                   let d: Deep = Deep { rows: [START, START] }; return d; }\n\
                 fn heads(k: i32) -> [Head; 2] { return [START, START]; }";
    let too_deep = |name: &str, ty: &str| {
        format!(
            "P004 `{name}` returns `{ty}`, a shape a specification cannot take apart: an \
             aggregate becomes one term per scalar leaf, which reaches through arrays of scalars \
             at any rank and structs whose fields are scalars or one-dimensional arrays of \
             those, and no deeper; call a file-scope function that returns the components the \
             property reads"
        )
    };
    for (name, ty, body) in [
        ("deep", "Deep", "forall { let d: Deep = deep(1); assert(d.rows[0].rem == 1); }"),
        ("heads", "[Head; 2]", "forall { const d: [Head; 2] = heads(1); assert(d[0].rem == 1); }"),
        ("deep", "Deep", "forall { deep(1); }"),
        ("heads", "[Head; 2]", "forall { assert(heads(1)[0].rem == 1); }"),
    ] {
        assert_eq!(refusals_with(extra, body), [too_deep(name, ty)], "{body}");
    }
}

/// A 128-bit integer is refused as a component of a result as it is as the whole
/// of one, wherever the call stands.
#[test]
fn a_128_bit_component_of_a_result_is_refused() {
    let extra = "struct Mix { on: bool; w: i128; }\n\
                 fn mix(k: i32) -> Mix { let m: Mix = Mix { on: true, w: 1 }; return m; }\n\
                 fn wides(k: i32) -> [u128; 2] { return [1, 2]; }\n\
                 fn total(k: i32) -> u128 { return 1; }";
    let holds = |name: &str, ty: &str, number: &str| {
        format!(
            "P005 call to `{name}` cannot be used in a specification term (its result `{ty}` \
             holds a `{number}`, which no application can name yet — tracked under issue #568; \
             return the 128-bit value as its low and high 64-bit halves)"
        )
    };
    for body in ["let m: Mix = mix(1); assert(m.on);", "mix(1);"] {
        let refused = refusals_with(extra, &format!("forall {{ {body} }}"));
        assert_eq!(refused, [holds("mix", "Mix", "i128")], "{body}");
    }
    assert_eq!(
        refusals_with(extra, "forall { let w: [u128; 2] = wides(1); assert(w[0] == w[1]); }"),
        [holds("wides", "[u128; 2]", "u128")]
    );
    for body in ["let t: u128 = total(1); assert(t == 1);", "total(1);"] {
        assert_eq!(
            refusals_with(extra, &format!("forall {{ {body} }}")),
            ["P005 call to `total` cannot be used in a specification (it returns `u128` through a \
              hidden result pointer, so no application can name its result — tracked under issue \
              #568); write the callee's expression inline, or split the callee into two functions \
              that return the low and high 64-bit halves and call those"],
            "{body}"
        );
    }
}

/// An instance method stays refused for being one, and an argument for what is
/// wrong with it: the result adds no message of its own.
#[test]
fn one_mistake_gives_one_message() {
    let extra = "struct Pool { a: i32; fn next(self) -> Pool { return self; } }\n\
                 struct Deep { rows: [Head; 2]; }\n\
                 fn turn(d: Deep) -> Head { return START; }";
    assert_eq!(
        refusals_with(
            extra,
            "forall { let p: Pool = @; let q: Pool = p.next(); assert(q.a == 1); }"
        ),
        ["P005 call to `next` cannot be used in a specification term (instance methods operate on \
          memory)"]
    );
    let only = |body: &str, code: &str| {
        let refused = refusals_with(extra, body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(refused[0].starts_with(code), "{body}: {refused:?}");
    };
    only("forall { let h: Head = advance(@, 1); assert(h.rem == 1); }", "P006 ");
    only("forall { let d: Deep = @; let h: Head = turn(d); assert(h.rem == 1); }", "P008 ");
    only(
        "forall { let d: Deep = @; let h: Head = turn(d); let g: Head = advance(h, 1); \
         assert(g == h); assert(first([1, 2]) == 1); }",
        "P008 ",
    );
}

/// The parameter limit is the adapter's, whatever the call returns.
#[test]
fn more_arguments_than_a_function_can_take_are_refused() {
    let params: Vec<String> = (0..21).map(|n| format!("p{n}: [i32; 48]")).collect();
    let extra = format!("fn big({}) -> Head {{ return START; }}", params.join(", "));
    let args = vec!["a"; 21].join(", ");
    assert_eq!(
        refusals_with(
            &extra,
            &format!(
                "forall {{ let a: [i32; 48] = @; let h: Head = big({args}); assert(h.rem == 1); }}"
            )
        ),
        ["P005 call to `big` cannot be used in a specification: an obligation passes a struct or \
          array one scalar at a time and a 128-bit integer as two, which makes 1008 arguments \
          here, and a function takes at most 1000; pass fewer or smaller aggregates"]
    );
}
