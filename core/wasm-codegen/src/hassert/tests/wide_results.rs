//! Calls that return a 128-bit integer, on its own or inside a struct or an array
//! (#560): the value is a pair of applications, each of the callee's adapter that
//! returns that half.
//!
//! What the adapters compute is judged by running them, in the workspace test
//! crate. Here are the terms: which symbol is which half, in every position a
//! 128-bit value can take, how the two halves are counted, and what is refused with
//! which words.

use inference_fn_key::FnKey;
use inference_hassert::HWideOp;

use super::super::adapter::{AdapterRequest, AdapterWord};
use super::aggregate_arguments::{refusals_in, requests};
use super::aggregate_results::partial_element;
use super::*;

/// The functions and types the obligations below are about.
const PRELUDE: &str = "\
struct Head { whole: u64; rem: u64; }
struct Entry { seq: u16; amount: i128; }
fn widen(n: u64) -> u128 { return n as u128; }
fn mirror(n: i128) -> i128 { return ~n; }
fn join(high: u64, low: u64) -> u128 { return low as u128; }
fn decode(h: Head) -> u128 { return h.rem as u128; }
fn encode(n: u128) -> Head { return START; }
fn entry(k: u16) -> Entry { return Entry { seq: k, amount: 1 }; }
fn pair(n: u128) -> [u128; 2] { return [n, n]; }
fn low(n: u128, k: i32) -> i32 { return k; }
fn log(n: u128) { }
const START: Head = Head { whole: 7, rem: 1 };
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

/// The terms of the two halves of `result`, the low one first.
fn halves(result: &str, args: &[HTerm]) -> [HTerm; 2] {
    ["lo", "hi"].map(|half| app(&format!("{result}.{half}"), args.to_vec()))
}

/// The 128-bit value of `result`.
fn wide(result: &str, args: &[HTerm]) -> HWideOperand {
    let [low, high] = halves(result, args);
    HWideOperand::pair(low, high)
}

fn slots(n: u32) -> HWideOperand {
    HWideOperand::pair(local(n), local(n + 1))
}

/// The hypothesis of a 128-bit variable in slots `n` and `n + 1`.
fn wide_guard(n: u32) -> HAssert {
    and(hastype(local(n), HNumType::I64), hastype(local(n + 1), HNumType::I64))
}

/// `body` over a pair of witnesses, the low half `lvar(1)` and the high `lvar(0)`.
fn witnessed(body: HAssert) -> HAssert {
    let typed = |body| ex(and(hastype(lvar(0), HNumType::I64), body));
    typed(typed(body))
}

fn eq64(l: HTerm, r: HTerm) -> HAssert {
    nz(rel(HNumType::I64, HRelop::Eq, l, r))
}

// ----- the value of a call -------------------------------------------------

#[test]
fn a_result_is_the_pair_of_its_halves() {
    let expected = imp(
        guards_of(&[("u64", 0)]),
        HAssert::wide_holds(
            HWideRel::Eq,
            wide("widen$result", &[local(0)]),
            HWideOperand::constant(5),
        ),
    );
    for body in [
        "forall { let n: u64 = @; assert(widen(n) == 5); }",
        "forall { let n: u64 = @; assert((widen(n)) == 5); }",
        "forall { let n: u64 = @; let w: u128 = widen(n); assert(w == 5); }",
        "forall { let n: u64 = @; const w: u128 = widen(n); assert(w == 5); }",
        "forall { let n: u64 = @; let v: u128 = widen(n); let w: u128 = v; assert(w == 5); }",
    ] {
        assert_eq!(obligation(body), expected, "{body}");
    }
}

/// Every comparison, by the signedness of the type and not of the callee's
/// argument.
#[test]
fn a_result_compares_at_its_own_signedness() {
    for (op, unsigned, signed) in [
        ("==", HWideRel::Eq, HWideRel::Eq),
        ("!=", HWideRel::Ne, HWideRel::Ne),
        ("<", HWideRel::LtU, HWideRel::LtS),
        ("<=", HWideRel::LeU, HWideRel::LeS),
        (">", HWideRel::GtU, HWideRel::GtS),
        (">=", HWideRel::GeU, HWideRel::GeS),
    ] {
        assert_eq!(
            obligation(&format!("forall {{ let n: u64 = @; assert(widen(n) {op} widen(1)); }}")),
            imp(
                guards_of(&[("u64", 0)]),
                HAssert::wide_holds(
                    unsigned,
                    wide("widen$result", &[local(0)]),
                    wide("widen$result", &[i64c(1)])
                )
            ),
            "{op}"
        );
        assert_eq!(
            obligation(&format!("forall {{ let n: i128 = @; assert(n {op} mirror(n)); }}")),
            imp(
                wide_guard(0),
                HAssert::wide_holds(
                    signed,
                    slots(0),
                    wide("mirror$result", &[local(0), local(1)])
                )
            ),
            "{op}"
        );
    }
}

/// An operator over a result names what it computes by a definition whose operands
/// are the two applications.
#[test]
fn arithmetic_over_a_result_is_defined_over_both_halves() {
    let mirrored = || wide("mirror$result", &[local(0), local(1)]);
    let all_ones = || HWideOperand::constant(u128::MAX);
    let out = (lvar(1), lvar(0));
    for (expression, op, left, right) in [
        ("mirror(n) + n", HWideOp::Add, mirrored(), slots(0)),
        ("n - mirror(n)", HWideOp::Sub, slots(0), mirrored()),
        ("mirror(n) * 3", HWideOp::Mul, mirrored(), HWideOperand::constant(3)),
        ("mirror(n) & n", HWideOp::And, mirrored(), slots(0)),
        ("mirror(n) | n", HWideOp::Or, mirrored(), slots(0)),
        ("mirror(n) ^ mirror(n)", HWideOp::Xor, mirrored(), mirrored()),
        ("-mirror(n)", HWideOp::Sub, HWideOperand::constant(0), mirrored()),
        ("~mirror(n)", HWideOp::Xor, mirrored(), all_ones()),
    ] {
        assert_eq!(
            obligation(&format!("forall {{ let n: i128 = @; assert(({expression}) == -1); }}")),
            imp(
                wide_guard(0),
                witnessed(and(
                    HAssert::wide_def(op, left, right, out.clone()),
                    HAssert::wide_holds(
                        HWideRel::Eq,
                        HWideOperand::pair(lvar(1), lvar(0)),
                        all_ones()
                    )
                ))
            ),
            "{expression}"
        );
    }
}

/// A division over a result reads both halves of it, on either side of the
/// operator.
#[test]
fn a_result_is_divided_and_divides() {
    let widened = |n: HTerm| wide("widen$result", &[n]);
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(widen(n) / widen(2) == 0); }"),
        imp(
            guards_of(&[("u64", 0)]),
            witnessed(and(
                HAssert::wide_div(inference_hassert::HWideDiv::DivU {
                    n: widened(local(0)),
                    d: widened(i64c(2)),
                    q: (lvar(1), lvar(0)),
                }),
                HAssert::wide_holds(
                    HWideRel::Eq,
                    HWideOperand::pair(lvar(1), lvar(0)),
                    HWideOperand::constant(0)
                )
            ))
        )
    );
}

/// A conversion to 64 bits or fewer is of the low half; between the two 128-bit
/// types both halves stay.
#[test]
fn a_conversion_of_a_result_reads_its_low_half() {
    let [low, _] = halves("widen$result", &[local(0)]);
    let guards = || guards_of(&[("u64", 0)]);
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(widen(n) as u64 == n); }"),
        imp(guards(), eq64(low.clone(), local(0)))
    );
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(widen(n) as i64 == 1); }"),
        imp(guards(), eq64(low.clone(), i64c(1)))
    );
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(widen(n) as u32 == 1); }"),
        imp(guards(), nz(eqs(HTerm::Cvt(HCvt::WrapI64, Box::new(low)), i32c(1))))
    );
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(widen(n) as i128 < 0); }"),
        imp(
            guards(),
            HAssert::wide_holds(
                HWideRel::LtS,
                wide("widen$result", &[local(0)]),
                HWideOperand::constant(0)
            )
        )
    );
}

// ----- arguments -----------------------------------------------------------

#[test]
fn every_argument_is_repeated_in_both_halves_as_it_is_written() {
    // Two scalars, of which one is computed, and constants.
    let sum = bin(HNumType::I64, HBinop::Add, local(0), i64c(1));
    assert_eq!(
        obligation(
            "forall { let n: u64 = @; \
             assert(join(n + 1, 9) != join(0, 18446744073709551615)); }"
        ),
        imp(
            guards_of(&[("u64", 0)]),
            HAssert::wide_holds(
                HWideRel::Ne,
                wide("join$result", &[sum, i64c(9)]),
                wide("join$result", &[i64c(0), i64c(-1)])
            )
        )
    );
    // A struct, by its leaves.
    assert_eq!(
        obligation("forall { let h: Head = @; assert(decode(h) >= decode(START)); }"),
        imp(
            guards_of(&[("u64", 0), ("u64", 1)]),
            HAssert::wide_holds(
                HWideRel::GeU,
                wide("decode$result", &[local(0), local(1)]),
                wide("decode$result", &[i64c(7), i64c(1)])
            )
        )
    );
    // A 128-bit constant is two words of each application.
    assert_eq!(
        obligation("forall { assert(mirror(-2) == 1); }"),
        HAssert::wide_holds(
            HWideRel::Eq,
            wide("mirror$result", &[i64c(-2), i64c(-1)]),
            HWideOperand::constant(1)
        )
    );
}

/// A drawn argument is one variable, which both halves read.
#[test]
fn a_drawn_argument_is_shared_by_both_halves() {
    assert_eq!(
        obligation("forall { assert(widen(@) == 1); }"),
        imp(
            guards_of(&[("u64", 0)]),
            HAssert::wide_holds(
                HWideRel::Eq,
                wide("widen$result", &[local(0)]),
                HWideOperand::constant(1)
            )
        )
    );
    assert_eq!(
        obligation("forall { exists { assert(mirror(@) < 0); } }"),
        witnessed(HAssert::wide_holds(
            HWideRel::LtS,
            wide("mirror$result", &[lvar(1), lvar(0)]),
            HWideOperand::constant(0)
        ))
    );
}

/// A result as the argument of another call is its two applications, whatever that
/// call returns: a scalar, nothing, a 128-bit integer, a struct.
#[test]
fn a_result_is_passed_on_as_two_words() {
    let widened = || halves("widen$result", &[local(0)]);
    let guards = || guards_of(&[("u64", 0)]);
    let [first, second] = widened();
    assert_eq!(
        obligation("forall { let n: u64 = @; assert(low(widen(n), 3) == 3); }"),
        imp(guards(), nz(eqs(app("low", vec![first, second, i32c(3)]), i32c(3))))
    );
    assert_eq!(
        obligation("forall { let n: u64 = @; log(widen(n)); }"),
        imp(guards(), HAssert::AppOk(HFnRef("log".to_string()), widened().to_vec()))
    );
    let mirrored = halves("mirror$result", &[local(0), local(1)]);
    assert_eq!(
        obligation("forall { let n: i128 = @; assert(mirror(mirror(n)) == n); }"),
        imp(
            wide_guard(0),
            HAssert::wide_holds(HWideRel::Eq, wide("mirror$result", &mirrored), slots(0))
        )
    );
}

/// The issue's round trip: a struct to 128 bits and back, compared leaf by leaf.
#[test]
fn a_struct_survives_a_128_bit_encoding() {
    let decoded = halves("decode$result", &[local(0), local(1)]);
    let field = |path: &str| app(&format!("encode$result.{path}"), decoded.to_vec());
    let expected = imp(
        guards_of(&[("u64", 0), ("u64", 1)]),
        and(teq(field("whole"), local(0)), teq(field("rem"), local(1))),
    );
    for body in [
        "forall { let h: Head = @; let back: Head = encode(decode(h)); assert(back == h); }",
        "forall { let h: Head = @; let n: u128 = decode(h); let back: Head = encode(n); \
         assert(back == h); }",
    ] {
        assert_eq!(obligation(body), expected, "{body}");
    }
}

// ----- inside a struct or an array ------------------------------------------

#[test]
fn a_128_bit_component_of_a_result_is_a_pair_of_its_own() {
    let amount = |k: i32| wide("entry$result.amount", &[i32c(k)]);
    let half = |half: &str, k: i32| app(&format!("entry$result.amount.{half}"), vec![i32c(k)]);
    assert_eq!(
        obligation("forall { let e: Entry = entry(4); assert(e.amount < 0); assert(e.seq == 4); }"),
        and(
            HAssert::wide_holds(HWideRel::LtS, amount(4), HWideOperand::constant(0)),
            nz(eqs(app("entry$result.seq", vec![i32c(4)]), i32c(4)))
        )
    );
    // Two results compare leaf by leaf, which a half of a 128-bit integer is.
    assert_eq!(
        obligation("forall { let e: Entry = entry(1); let g: Entry = entry(2); assert(e == g); }"),
        and(
            teq(
                app("entry$result.seq", vec![i32c(1)]),
                app("entry$result.seq", vec![i32c(2)])
            ),
            and(
                teq(half("lo", 1), half("lo", 2)),
                teq(half("hi", 1), half("hi", 2))
            )
        )
    );
    // An array of them, by a constant index, passed on.
    let element = |at: u32| halves(&format!("pair$result.{at}"), &[local(0), local(1)]);
    assert_eq!(
        obligation(
            "forall { let n: u128 = @; let p: [u128; 2] = pair(n); \
             assert(low(p[1], 0) == 0); assert(p[0] == n); }"
        ),
        imp(
            wide_guard(0),
            and(
                nz(eqs(
                    app("low", vec![element(1)[0].clone(), element(1)[1].clone(), i32c(0)]),
                    i32c(0)
                )),
                HAssert::wide_holds(
                    HWideRel::Eq,
                    wide("pair$result.0", &[local(0), local(1)]),
                    slots(0)
                )
            )
        )
    );
}

/// An index the translation cannot fold names a 128-bit element by cases, each half
/// tied to the application that returns it.
#[test]
fn a_128_bit_element_at_a_drawn_index_ties_both_halves() {
    let case = |at: i32| {
        let [low, high] = halves(&format!("pair$result.{at}"), &[i64c(1), i64c(0)]);
        imp(teq(local(0), i32c(at)), and(teq(lvar(1), low), teq(lvar(0), high)))
    };
    assert_eq!(
        obligation(
            "forall { let i: u32 = @; let p: [u128; 2] = pair(1); assert(p[i] == 1); }"
        ),
        imp(
            guards_of(&[("u32", 0)]),
            witnessed(and(
                and(nz(ltu(local(0), i32c(2))), and(case(0), case(1))),
                HAssert::wide_holds(
                    HWideRel::Eq,
                    HWideOperand::pair(lvar(1), lvar(0)),
                    HWideOperand::constant(1)
                )
            ))
        )
    );
}

// ----- modes ---------------------------------------------------------------

#[test]
fn a_result_is_read_in_every_nested_quantifier() {
    let zero = || HWideOperand::constant(0);
    let widened = |n: HTerm| wide("widen$result", &[n]);
    // An `exists` block: an `==` that could pin a witness stays one atom over a
    // term that may have no value.
    assert_eq!(
        obligation("forall { exists { let n: u64 = @; assert(widen(n) == 0); } }"),
        exd("u64", HAssert::wide_holds(HWideRel::Eq, widened(lvar(0)), zero()))
    );
    // A `forall` block inside one.
    assert_eq!(
        obligation(
            "forall { exists { let k: u128 = @; forall { let n: u64 = @; \
             assert(widen(n) >= k); } } }"
        ),
        witnessed(all(imp(
            hastype(lvar(0), HNumType::I64),
            HAssert::wide_holds(
                HWideRel::GeU,
                widened(lvar(0)),
                HWideOperand::pair(lvar(2), lvar(1))
            )
        )))
    );
    // An assumption, and both arms of an `if`.
    let holds = |rel, bound| {
        HAssert::wide_holds(rel, widened(local(0)), HWideOperand::constant(bound))
    };
    assert_eq!(
        obligation(
            "forall { let n: u64 = @; assume { assert(widen(n) == 9); } \
             if widen(n) > 3 { assert(n == 1); } else { assert(n == 2); } }"
        ),
        imp(
            and(guards_of(&[("u64", 0)]), holds(HWideRel::Eq, 9)),
            and(
                imp(holds(HWideRel::GtU, 3), eq64(local(0), i64c(1))),
                imp(
                    HAssert::wide_fails(
                        HWideRel::GtU,
                        widened(local(0)),
                        HWideOperand::constant(3)
                    ),
                    eq64(local(0), i64c(2))
                )
            )
        )
    );
}

/// A plain body states a claim the way a `forall` one does.
#[test]
fn a_plain_body_reads_a_result_like_a_quantified_one() {
    let source = |quantifier: &str| {
        format!(
            "{PRELUDE}spec S {{ fn f(n: i128) {quantifier} {{ mirror(n); \
             assert(mirror(n) + n == -1); }} }}"
        )
    };
    assert_eq!(
        sole_obligation(&ok(&source("")), "S"),
        sole_obligation(&ok(&source("forall")), "S")
    );
}

// ----- statements ----------------------------------------------------------

/// A call whose result is not used claims that it finishes, over the adapter of the
/// low half: one of the two a read applies, and not the function itself, which takes
/// a result address the call does not write.
#[test]
fn a_statement_call_applies_the_adapter_of_the_low_half() {
    let finishes =
        |symbol: &str, args: Vec<HTerm>| HAssert::AppOk(HFnRef(symbol.to_string()), args);
    assert_eq!(
        obligation("forall { widen(4); }"),
        finishes("widen$result.lo", vec![i64c(4)])
    );
    assert_eq!(
        obligation("forall { let n: i128 = @; mirror(n); }"),
        imp(wide_guard(0), finishes("mirror$result.lo", vec![local(0), local(1)]))
    );
    assert_eq!(
        obligation("forall { decode(START); }"),
        finishes("decode$result.lo", vec![i64c(7), i64c(1)])
    );
    assert_eq!(
        obligation("forall { exists { widen(@); } }"),
        exd("u64", finishes("widen$result.lo", vec![lvar(0)]))
    );
    // The first word of an array of them is the low half of the first element.
    assert_eq!(
        obligation("forall { pair(1); }"),
        finishes("pair$result.0.lo", vec![i64c(1), i64c(0)])
    );
}

// ----- callees -------------------------------------------------------------

#[test]
fn an_associated_function_returns_a_128_bit_integer_like_any_other() {
    let extra = "struct Vault { a: i32; fn scaled(n: u64) -> u128 { return n as u128; } }";
    assert_eq!(
        obligation_of(extra, "forall { assert(Vault::scaled(3) == 3); }"),
        HAssert::wide_holds(
            HWideRel::Eq,
            wide("Vault.scaled$result", &[i64c(3)]),
            HWideOperand::constant(3)
        )
    );
}

/// The callee of another file, by an imported name and by its path, beside a
/// function of the specification's own file with the same name as a third.
#[test]
fn a_callee_in_another_file_is_applied_under_its_own_key() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nuse lib::{total};\n\
             fn scale(n: u64) -> i128 { return n as i128; }\n\
             spec S { fn f() forall { assert(total(1) == lib::total(2)); \
             assert(scale(3) == lib::scale(4)); \
             let e: lib::Entry = lib::entry(5); assert(e.amount == 6); } }",
        ),
        (
            vec!["lib"],
            "pub struct Entry { amount: u128; }\n\
             pub fn total(k: u64) -> u128 { return k as u128; }\n\
             pub fn scale(n: u64) -> i128 { return n as i128; }\n\
             pub fn entry(k: u64) -> Entry { return Entry { amount: k as u128 }; }",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert_eq!(diagnostics, [""; 0]);
    let equal = |l, r| HAssert::wide_holds(HWideRel::Eq, l, r);
    assert_eq!(
        sole_obligation(&map, "S"),
        and(
            equal(wide("lib.total$result", &[i64c(1)]), wide("lib.total$result", &[i64c(2)])),
            and(
                equal(wide("scale$result", &[i64c(3)]), wide("lib.scale$result", &[i64c(4)])),
                equal(wide("lib.entry$result.amount", &[i64c(5)]), HWideOperand::constant(6))
            )
        )
    );
}

// ----- what is asked of code generation ------------------------------------

/// One adapter per half an obligation applies: a conversion to one word needs the
/// low one alone, and two specifications share what both read.
#[test]
fn only_the_halves_that_are_read_ask_for_an_adapter() {
    let source = format!(
        "{PRELUDE}\
         spec A {{ fn f() forall {{ assert(widen(1) as u8 == 1); assert(mirror(1) < 0); }} }}\n\
         spec B {{ fn f() forall {{ mirror(3); let e: Entry = entry(1); \
         assert(e.amount == 1); }} fn g() forall {{ log(join(1, 2)); }} }}",
    );
    let translation = translation_of(&type_check(&source), ArithMode::DEFAULT);
    let (i32, i64) = (HNumType::I32, HNumType::I64);
    let request = |name: &str, word, path: &str, params: &[HNumType]| {
        let key = FnKey::free_in(vec![], name);
        (key, word, format!("{name}$result.{path}"), params.to_vec(), Some(i64))
    };
    let found: Vec<_> = requests(&translation)
        .into_iter()
        .map(|(key, word, AdapterRequest { symbol, params, result, .. })| {
            (key, word, symbol, params, result)
        })
        .collect();
    assert_eq!(
        found,
        [
            request("entry", AdapterWord::ResultWord(2), "amount.hi", &[i32]),
            request("entry", AdapterWord::ResultWord(1), "amount.lo", &[i32]),
            request("join", AdapterWord::ResultWord(1), "hi", &[i64, i64]),
            request("join", AdapterWord::ResultWord(0), "lo", &[i64, i64]),
            request("mirror", AdapterWord::ResultWord(1), "hi", &[i64, i64]),
            request("mirror", AdapterWord::ResultWord(0), "lo", &[i64, i64]),
            request("widen", AdapterWord::ResultWord(0), "lo", &[i64]),
        ]
    );
}

// ----- the leaf budget -----------------------------------------------------

fn p013(name: &str, ty: &str, count: u32, held: u32) -> String {
    format!(
        "P013 the result of `{name}` has type `{ty}`, which has {count} scalar leaves (a 128-bit \
         integer counts as two, one per 64-bit half), and this specification already holds {held} \
         of the 64 one function may hold: each leaf becomes a term of its own, a comparison \
         against the value nests one conjunct per leaf, and the assertion encoding caps how \
         deeply one obligation may nest; split the property across several spec functions, or \
         call a function that returns only the components the property reads"
    )
}

#[test]
fn a_128_bit_result_counts_as_two_leaves() {
    let holding = |leaves: u32, rest: &str| {
        refusals(&format!("forall {{ let a: [i32; {leaves}] = @; {rest} assert(a[0] == 1); }}"))
    };
    assert_eq!(holding(62, "let n: u128 = widen(1);"), [""; 0]);
    assert_eq!(holding(63, "let n: u128 = widen(1);"), [p013("widen", "u128", 2, 63)]);
    assert_eq!(
        holding(62, "assert(mirror(1) == mirror(2));"),
        [p013("mirror", "i128", 2, 64)]
    );
    // Read again by name, it is the one result.
    assert_eq!(holding(62, "let n: u128 = widen(1); assert(n == n + n);"), [""; 0]);
    // An argument that is a result is counted by the call that returns it.
    assert_eq!(holding(60, "assert(mirror(mirror(1)) == 1);"), [""; 0]);
    assert_eq!(
        holding(61, "assert(mirror(mirror(1)) == 1);"),
        [p013("mirror", "i128", 2, 63)]
    );
    // Inside a struct or an array, per component.
    assert_eq!(holding(61, "let e: Entry = entry(1);"), [""; 0]);
    assert_eq!(holding(62, "let e: Entry = entry(1);"), [p013("entry", "Entry", 3, 62)]);
    assert_eq!(holding(61, "let p: [u128; 2] = pair(1);"), [p013("pair", "[u128; 2]", 4, 61)]);
}

/// A result nobody can read is not held, and one written inside a literal is part of
/// the literal.
#[test]
fn a_128_bit_result_is_counted_once() {
    assert_eq!(
        refusals("forall { let a: [i32; 64] = @; widen(1); assert(a[0] == 1); }"),
        [""; 0]
    );
    let full = "struct Full { a: [i32; 62]; n: u128; }";
    for result in ["widen(1)", "(widen(1))"] {
        assert_eq!(
            refusals_with(
                full,
                &format!(
                    "forall {{ let f: Full = Full {{ a: [0; 62], n: {result} }}; \
                     assert(f.n == 1); }}"
                )
            ),
            [""; 0],
            "{result}"
        );
    }
    assert_eq!(
        refusals(
            "forall { let p: [u128; 31] = [widen(1); 31]; let q: [i32; 2] = [1, 2]; \
             assert(p[30] == p[0] && q[0] == 1); }"
        ),
        [""; 0]
    );
    // An argument of a call inside a literal is not part of the literal.
    assert_eq!(
        refusals_with(
            full,
            "forall { let f: Full = Full { a: [0; 62], n: join(widen(1) as u64, 2) }; \
             assert(f.n == 1); }"
        ),
        [p013("widen", "u128", 2, 64)]
    );
}

// ----- refusals ------------------------------------------------------------

/// A function that is checked against a real run cannot hold a 128-bit value, and
/// says so once, whatever the call is for.
#[test]
fn a_call_in_a_reachability_body_is_refused() {
    let strip = |rendered: String| {
        rendered.strip_prefix("error[").expect("a code").replacen("]: ", " ", 1)
    };
    for (body, ty, article, kind) in [
        ("{ let n: u64 = @; assert(widen(n) == 0); }", "u128", "an", "exists"),
        ("{ let n: u64 = @; assert(low(widen(n), 1) == 0); }", "u128", "a", "unique"),
        ("{ let n: u64 = @; widen(n); assert(n == 1); }", "u128", "an", "exists"),
        ("{ let n: u64 = @; assert(mirror(1) == mirror(2)); }", "i128", "a", "unique"),
    ] {
        assert_eq!(
            refusals(&format!("{kind} {body}")),
            [strip(wide_in_reach_refusal(ty, article, kind))],
            "{kind} {body}"
        );
    }
}

/// A `unique` block states its body twice, once where a 128-bit value cannot stand.
#[test]
fn a_call_in_a_unique_block_is_refused() {
    for body in [
        "forall { unique { let n: u64 = @; assert(widen(n) == 0); } }",
        "forall { unique { let n: u64 = @; assert(widen(n) as u8 == 0 && widen(1) == 0); } }",
    ] {
        let refused = refusals(body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(refused[0].starts_with("P004 "), "{body}: {refused:?}");
        assert!(refused[0].contains("tracked under issue #567"), "{body}: {refused:?}");
    }
}

/// Code generation refuses the declaration itself, so a build never shows this one;
/// the translation has to refuse the call for a function whose body it cannot adapt.
#[test]
fn an_external_callee_is_refused() {
    let extra = "external fn weigh(k: i32) -> i128;\n\
                 external fn weights(k: i32) -> [u128; 2];\n\
                 use { weigh, weights } from scales;";
    let refused = "P005 call to `weigh` cannot be used in a specification: it is an external \
         function that returns a `i128`, and a linked library passes such a value through memory \
         by its own convention, which an obligation cannot state; split it into two external \
         functions that return the low and high 64-bit halves and call those";
    for body in ["forall { assert(weigh(1) == 0); }", "forall { weigh(1); }"] {
        assert_eq!(refusals_with(extra, body), [refused], "{body}");
    }
    assert_eq!(
        refusals_with(extra, "forall { let w: [u128; 2] = weights(1); assert(w[0] == 0); }"),
        ["P005 call to `weights` cannot be used in a specification: it is an external function \
          that returns a `[u128; 2]`, and a linked library passes such a value through memory by \
          its own convention, which an obligation cannot state; declare a file-scope function \
          that calls `weights` with the same parameters and result, and use that function here"]
    );
}

/// An instance method stays refused for being one, and an argument for what is wrong
/// with it: the result adds no message of its own.
#[test]
fn one_mistake_gives_one_message() {
    let extra = "struct Vault { a: i32; fn worth(self) -> u128 { return 1; } }";
    for body in [
        "forall { let v: Vault = @; assert(v.worth() == 1); }",
        "forall { let v: Vault = @; v.worth(); }",
    ] {
        let refused = refusals_with(extra, body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(
            refused[0].starts_with("P005 call to `worth`")
                && refused[0].contains("instance methods operate on memory"),
            "{body}: {refused:?}"
        );
    }
    for (body, code) in [
        ("forall { let n: u128 = decode(@); assert(n == n); }", "P006 "),
        ("forall { let n: i128 = mirror(1 << 3); assert(mirror(n) == n); }", "P002 "),
        ("forall { let a: [i32; 2] = @; assert(a[widen(1)] == 0); }", "P004 "),
    ] {
        let refused = refusals(body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(refused[0].starts_with(code), "{body}: {refused:?}");
    }
}

/// Inside an assumption a call that returns 128 bits can be compared and converted,
/// which keep a trap inside the one claim that reads it. An operator over it cannot
/// stand there, and the rewrite its refusal offers does.
#[test]
fn an_assumption_reads_a_result_but_does_not_compute_with_it() {
    for body in [
        "forall { let n: u64 = @; assume { assert(widen(n) > 3); } assert(n > 3); }",
        "forall { let n: u64 = @; assume { assert(widen(n) as u64 == 3); } assert(n == 3); }",
        "forall { let n: u64 = @; assume { widen(n); } assert(n == n); }",
        "forall { let x: u64 = @; assume { assert(x != 0); } let s: u128 = widen(x) + 1; \
         assume { assert(s > 3); } assert(x > 2); }",
    ] {
        assert_eq!(refusals(body), [""; 0], "{body}");
    }
    let refused =
        refusals("forall { let x: u64 = @; assume { assert(widen(x) + 1 > 3); } assert(x > 2); }");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with("P002 `+` on `u128` has no encoding inside an assumption yet")
            && refused[0].contains("a value that can trap, as a call can"),
        "{refused:?}"
    );
}

/// An element of a 128-bit array a call returns is no different from a one-word
/// one: at a drawn index inside an assumption it would be named by a definition
/// of its own, which an input the call traps on fails. It is refused there
/// whether it is compared, converted or computed with, and once only; so is an
/// element of any array at an index converted from such a result.
#[test]
fn an_element_of_a_128_bit_result_at_a_drawn_index_is_refused_in_an_assumption() {
    let extra = "fn both(n: i128) -> [i128; 2] { return [n, n]; }";
    for (ty, body) in [
        (
            "u128",
            "forall { let n: u128 = @; let m: u128 = @; let i: u32 = @; \
             let p: [u128; 2] = pair(n); assume { assert(p[i] > m); } assert(n > m); }",
        ),
        (
            "u128",
            "forall { let n: u128 = @; let m: u128 = @; let i: u32 = @; \
             let p: [u128; 2] = pair(n); assume { assert(p[i] + 1 > m); } assert(n > m); }",
        ),
        (
            "u128",
            "forall { let n: u128 = @; let i: u32 = @; let p: [u128; 2] = pair(n); \
             assume { assert(p[i] as u64 == 3); } assert(n == 3); }",
        ),
        (
            "u128",
            "forall { let n: u128 = @; let i: u32 = @; let p: [u128; 2] = pair(n); \
             let q: [u128; 2] = p; assume { assert(!(q[i] == 3)); } assert(n != 3); }",
        ),
        (
            "i128",
            "forall { let n: i128 = @; let i: u32 = @; let p: [i128; 2] = both(n); \
             assume { assert(p[i] < 0); } assert(n < 0); }",
        ),
        // The result is the index, and every element exists.
        (
            "u128",
            "forall { let n: u128 = @; let a: [u128; 2] = @; let p: [u128; 2] = pair(n); \
             assume { assert(a[p[0] as u32] > 3); } assert(n > 3); }",
        ),
        (
            "i32",
            "forall { let n: u128 = @; let a: [i32; 2] = @; let p: [u128; 2] = pair(n); \
             assume { assert(a[p[1] as u32] > 3); } assert(n > 3); }",
        ),
    ] {
        assert_eq!(refusals_with(extra, body), [partial_element(ty)], "{body}");
    }
}

/// The same element is read outside an assumption, at a constant index inside
/// one, and by a name it was given before one; and a drawn 128-bit array, every
/// element of which exists, is indexed inside an assumption as before.
#[test]
fn a_128_bit_element_that_always_has_a_value_is_read_in_an_assumption() {
    for body in [
        "forall { let n: u128 = @; let m: u128 = @; let i: u32 = @; \
         let p: [u128; 2] = pair(n); assert(p[i] > m); }",
        "forall { let n: u128 = @; let m: u128 = @; let p: [u128; 2] = pair(n); \
         assume { assert(p[0] > m); assert(p[1] > m); } assert(n > m); }",
        "forall { let n: u128 = @; let m: u128 = @; let i: u32 = @; \
         let p: [u128; 2] = pair(n); let v: u128 = p[i]; \
         assume { assert(v > m); } assert(n > m); }",
        "forall { let a: [u128; 2] = @; let m: u128 = @; let i: u32 = @; \
         assume { assert(a[i] > m); } assert(i < 2); }",
    ] {
        assert_eq!(refusals(body), [""; 0], "{body}");
    }
}
