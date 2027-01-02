//! Calls that take a struct or an array (#560): the obligation applies the
//! callee's scalar adapter to the leaves, and asks code generation for it.
//!
//! What the adapters compute is judged by running them, in the workspace test
//! crate. Here are the terms: which symbol, which leaves in which order, and what
//! is refused with which words.

use inference_fn_key::FnKey;

use super::super::adapter::{AdapterDemand, AdapterRequest, AdapterWord};
use super::*;

/// The functions and types the obligations below are about.
const PRELUDE: &str = "\
struct Head { whole: u64; rem: u32; }
struct Row { tag: u8; cells: [i16; 3]; ok: bool; }
fn age(h: Head, now: u64) -> u64 { return h.whole; }
fn log(h: Head) { }
fn first(a: [i32; 2]) -> i32 { return a[0]; }
fn cells(c: [i16; 3]) -> i16 { return c[0]; }
fn total(r: Row) -> i32 { return 0; }
fn mixed(k: u8, a: [i32; 2], w: u128, h: Head) -> bool { return true; }
fn plain(x: i32) -> i32 { return x; }
const START: Head = Head { whole: 7, rem: 1 };
const TABLE: [[i32; 2]; 2] = [[1, 2], [3, 4]];
";

fn obligation(body: &str) -> HAssert {
    obligation_of(PRELUDE, body)
}

/// The diagnostics of one spec function with the body `body` over the declarations
/// `prelude`, without their positions.
pub(super) fn refusals_in(prelude: &str, body: &str) -> Vec<String> {
    let source = format!("{prelude}\nspec S {{\n  fn f() {body}\n}}\n");
    let (_, diagnostics) = translate(&type_check(&source));
    diagnostics
        .iter()
        .map(|rendered| {
            let (_, message) = rendered.split_once("error[").expect("a coded diagnostic");
            message.replacen("]: ", " ", 1)
        })
        .collect()
}

fn refusals_with(extra: &str, body: &str) -> Vec<String> {
    refusals_in(&format!("{PRELUDE}{extra}"), body)
}

fn refusals(body: &str) -> Vec<String> {
    refusals_with("", body)
}

fn rel64(op: HRelop, l: HTerm, r: HTerm) -> HTerm {
    rel(HNumType::I64, op, l, r)
}

// ----- where an argument can come from -------------------------------------

#[test]
fn a_drawn_aggregate_is_passed_leaf_by_leaf() {
    assert_eq!(
        obligation("forall { let h: Head = @; let n: u64 = @; assert(age(h, n) == n); }"),
        imp(
            guards_of(&[("u64", 0), ("u32", 1), ("u64", 2)]),
            nz(rel64(
                HRelop::Eq,
                app("age$result", vec![local(0), local(1), local(2)]),
                local(2)
            ))
        )
    );
}

#[test]
fn a_parameter_of_the_spec_function_is_passed_leaf_by_leaf() {
    let source = format!(
        "{}spec S {{ fn f(n: u64, h: Head) forall {{ assert(age(h, n) == n); }} }}",
        PRELUDE
    );
    assert_eq!(
        sole_obligation(&ok(&source), "S"),
        imp(
            guards_of(&[("u64", 0), ("u64", 1), ("u32", 2)]),
            nz(rel64(
                HRelop::Eq,
                app("age$result", vec![local(1), local(2), local(0)]),
                local(0)
            ))
        )
    );
}

/// The leaves follow the declaration of the struct, not the order the literal
/// writes its fields in. Analysis refuses a literal written in the call itself,
/// so the second body never gets this far in a build; it would read the same.
#[test]
fn a_literal_is_passed_in_declaration_order() {
    let expected = nz(rel64(
        HRelop::Eq,
        app("age$result", vec![i64c(5), i32c(6), i64c(9)]),
        i64c(4),
    ));
    for body in [
        "forall { let h: Head = Head { rem: 6, whole: 5 }; assert(age(h, 9) == 4); }",
        "forall { assert(age(Head { rem: 6, whole: 5 }, 9) == 4); }",
    ] {
        assert_eq!(obligation(body), expected, "{body}");
    }
}

#[test]
fn a_copy_passes_the_leaves_of_what_it_copies() {
    let copied = "forall { let a: [i32; 2] = @; let b: [i32; 2] = a; assert(first(b) == 0); }";
    let direct = "forall { let a: [i32; 2] = @; assert(first(a) == 0); }";
    assert_eq!(obligation(copied), obligation(direct));
}

#[test]
fn an_array_field_is_passed_as_its_elements() {
    assert_eq!(
        obligation("forall { let r: Row = @; assert(cells(r.cells) == 0); }"),
        imp(
            guards_of(&[("u8", 0), ("i16", 1), ("i16", 2), ("i16", 3), ("bool", 4)]),
            nz(eqs(
                app("cells$result", vec![local(1), local(2), local(3)]),
                i32c(0)
            ))
        )
    );
}

#[test]
fn a_row_of_an_array_is_passed_as_its_elements() {
    assert_eq!(
        obligation("forall { let m: [[i32; 2]; 2] = @; assert(first(m[1]) == 0); }"),
        imp(
            guards_of(&[("i32", 0), ("i32", 1), ("i32", 2), ("i32", 3)]),
            nz(eqs(app("first$result", vec![local(2), local(3)]), i32c(0)))
        )
    );
}

#[test]
fn a_module_constant_is_passed_as_its_values() {
    assert_eq!(
        obligation("forall { assert(age(START, 9) == 2); assert(first(TABLE[1]) == 3); }"),
        and(
            nz(rel64(
                HRelop::Eq,
                app("age$result", vec![i64c(7), i32c(1), i64c(9)]),
                i64c(2)
            )),
            nz(eqs(app("first$result", vec![i32c(3), i32c(4)]), i32c(3)))
        )
    );
}

/// Constants and functions wide enough to meet the leaf budget of 64.
const WIDE: &str = "\
struct Wrap { id: u8; xs: [i32; 70]; }
const T40: [i32; 40] = [1; 40];
const T64: [i32; 64] = [1; 64];
const T65: [i32; 65] = [1; 65];
const T70: [i32; 70] = [1; 70];
const W70: Wrap = Wrap { id: 3, xs: [1; 70] };
const GRID: [[i32; 40]; 3] = [[1; 40]; 3];
const U40: [u128; 40] = [2; 40];
fn first40(a: [i32; 40]) -> i32 { return a[0]; }
fn last40(a: [i32; 40]) -> i32 { return a[39]; }
fn of64(a: [i32; 64]) -> i32 { return a[0]; }
fn of65(a: [i32; 65]) -> i32 { return a[0]; }
fn of70(a: [i32; 70]) -> i32 { return a[0]; }
fn wrap(w: Wrap) -> i32 { return w.xs[0]; }
fn wide40(a: [u128; 40]) -> bool { return true; }
";

/// A module constant has no introduction to count it at, so passing one costs
/// none of the 64 leaves, however often it is passed and however many it has.
#[test]
fn a_module_constant_passed_to_a_call_costs_no_leaf_budget() {
    let ones = |n: usize| vec![i32c(1); n];
    let full = format!("{PRELUDE}{WIDE}");
    assert_eq!(
        obligation_of(
            &full,
            "forall { assert(first40(T40) == 1); assert(last40(T40) == 1); \
             assert(first40((T40)) == 1); }"
        ),
        and(
            nz(eqs(app("first40$result", ones(40)), i32c(1))),
            and(
                nz(eqs(app("last40$result", ones(40)), i32c(1))),
                nz(eqs(app("first40$result", ones(40)), i32c(1)))
            )
        )
    );
    assert_eq!(
        obligation_of(&full, "forall { assert(of70(T70) == 1); }"),
        nz(eqs(app("of70$result", ones(70)), i32c(1)))
    );
    for body in [
        "forall { assert(of64(T64) == 1); }",
        "forall { assert(of65(T65) == 1); }",
        "forall { assert(of65(T65) == 1); assert(of70(T70) == of64(T64)); }",
        // Beside a value that did take leaves: 60 drawn, and 70 passed.
        "forall { let a: [i32; 60] = @; assert(of70(T70) == a[0]); }",
        // A struct, and 128-bit leaves, which are two arguments each.
        "forall { assert(wrap(W70) == 1); assert(wrap(W70) == 1); }",
        "forall { assert(wide40(U40)); assert(wide40(U40)); }",
        // In an assumption and under a witness.
        "forall { let n: i32 = @; assume { assert(of70(T70) == n); } assert(n == 1); }",
        "forall { exists { let n: i32 = @; assert(of70(T70) == n); } }",
    ] {
        assert_eq!(refusals_with(WIDE, body), [""; 0], "{body}");
    }
}

/// A part of a constant that constant steps reach is read off the computed
/// value in the same way: only that part becomes arguments, and it costs nothing.
#[test]
fn a_part_of_a_module_constant_passed_to_a_call_costs_no_leaf_budget() {
    let full = format!("{PRELUDE}{WIDE}");
    assert_eq!(
        obligation_of(&full, "forall { assert(of70(W70.xs) == 1); }"),
        nz(eqs(app("of70$result", vec![i32c(1); 70]), i32c(1)))
    );
    for body in [
        "forall { assert(first40(GRID[0]) == 1); assert(first40(GRID[1]) == 1); \
         assert(last40(GRID[2]) == 1); }",
        "forall { assert(of70(W70.xs) == 1); assert(of70((W70).xs) == of70(W70.xs)); }",
    ] {
        assert_eq!(refusals_with(WIDE, body), [""; 0], "{body}");
    }
}

/// What a constant costs anywhere else is unchanged: bound to a name it is an
/// introduction, a comparison nests one conjunct per leaf, and a row read at a
/// non-constant index is a case split over the rows.
#[test]
fn a_module_constant_still_costs_leaves_where_it_is_not_an_argument() {
    for body in [
        "forall { let t: [i32; 70] = T70; assert(of70(t) == 1); }",
        "forall { let a: [i32; 40] = @; assert(a == T40); assert(first40(T40) == 1); }",
        "forall { let i: u32 = @; assume { assert(i < 3); } assert(first40(GRID[i]) == 1); }",
    ] {
        let refused = refusals_with(WIDE, body);
        assert_eq!(refused.len(), 1, "{body}: {refused:?}");
        assert!(refused[0].starts_with("P013 "), "{body}: {refused:?}");
    }
    // Bound once, it is counted once and can be passed any number of times.
    assert_eq!(
        refusals_with(
            WIDE,
            "forall { let t: [i32; 40] = T40; assert(first40(t) == 1); assert(last40(t) == 1); }"
        ),
        [""; 0]
    );
}

/// A step outside the constant is reported once, at the step.
#[test]
fn a_constant_argument_read_outside_its_bounds_is_refused_once() {
    let refused = refusals("forall { assert(first(TABLE[2]) == 3); }");
    assert_eq!(
        refused,
        ["P014 array index 2 is out of bounds for array of length 2; valid indices are 0..2"]
    );
}

/// A constant counts toward the limit on arguments without being expanded, so
/// one far past the limit is refused as cheaply as one just past it.
#[test]
fn a_constant_of_more_leaves_than_a_function_takes_is_refused() {
    let refused = |count: usize| {
        format!(
            "P005 call to `big` cannot be used in a specification: an obligation passes a \
             struct or array one scalar at a time and a 128-bit integer as two, which makes \
             {count} arguments here, and a function takes at most 1000; pass fewer or smaller \
             aggregates"
        )
    };
    let program = |len: usize, extra: &str, extra_arg: &str| {
        (
            format!(
                "const C: [i32; {len}] = [1; {len}];\n\
                 fn big(a: [i32; {len}]{extra}) -> i32 {{ return 1; }}"
            ),
            format!("forall {{ assert(big(C{extra_arg}) == 1); }}"),
        )
    };
    for (len, extra, extra_arg) in [(1000, "", ""), (999, ", q: i32", ", 1"), (998, ", w: u128", ", 5")] {
        let (items, body) = program(len, extra, extra_arg);
        assert_eq!(refusals_with(&items, &body), [""; 0], "{len} {extra}");
    }
    for (len, extra, extra_arg, count) in [
        (1001, "", "", 1001),
        (1000, ", q: i32", ", 1", 1001),
        (999, ", w: u128", ", 5", 1001),
        (60000, "", "", 60000),
    ] {
        let (items, body) = program(len, extra, extra_arg);
        assert_eq!(refusals_with(&items, &body), [refused(count)], "{len} {extra}");
    }
    // The constant first and second: either way the count is of the whole call.
    let items = "const C: [i32; 600] = [1; 600];\n\
                 fn two(a: [i32; 600], b: [i32; 600]) -> i32 { return 1; }";
    assert_eq!(
        refusals_with(items, "forall { assert(two(C, C) == 1); }"),
        [refused(1200).replace("`big`", "`two`")]
    );
}

/// Every width and a 128-bit scalar beside the aggregates: a narrow leaf is one
/// `i32` term, a 128-bit one two `i64` terms, and a scalar `@` still takes a slot
/// where it is written.
#[test]
fn scalars_and_aggregates_mix_in_parameter_order() {
    assert_eq!(
        obligation(
            "forall { let a: [i32; 2] = @; let h: Head = @; assert(mixed(@, a, @, h)); }"
        ),
        imp(
            guards_of(&[
                ("i32", 0),
                ("i32", 1),
                ("u64", 2),
                ("u32", 3),
                ("u8", 4),
                ("u64", 5),
                ("u64", 6)
            ]),
            nz(app(
                "mixed$result",
                (0..7).map(|slot| local([4, 0, 1, 5, 6, 2, 3][slot])).collect()
            ))
        )
    );
}

#[test]
fn one_aggregate_may_be_passed_twice() {
    let extra = "fn same(a: [i32; 2], b: [i32; 2]) -> bool { return a[0] == b[0]; }";
    assert_eq!(
        obligation_of(extra, "forall { let a: [i32; 2] = @; assert(same(a, a)); }"),
        imp(
            guards_of(&[("i32", 0), ("i32", 1)]),
            nz(app("same$result", vec![local(0), local(1), local(0), local(1)]))
        )
    );
}

// ----- which function is applied -------------------------------------------

/// A callee of scalars is applied itself, a 128-bit parameter included.
#[test]
fn a_callee_without_aggregates_is_applied_directly() {
    let extra = "fn wide(w: u128) -> bool { return true; }";
    let source = format!(
        "{}{extra}\nspec S {{ fn f() forall {{ let w: u128 = @; assert(wide(w)); \
         assert(plain(3) == 3); }} }}",
        PRELUDE
    );
    let ctx = type_check(&source);
    let translation = translation_of(&ctx, ArithMode::DEFAULT);
    assert_eq!(
        applied_symbols(&sole_obligation(&translation.hspecs, "S")),
        ["wide", "plain"]
    );
    assert_eq!(requests(&translation), []);
}

#[test]
fn a_statement_call_claims_that_the_adapter_returns() {
    assert_eq!(
        obligation("forall { let h: Head = @; log(h); }"),
        imp(
            guards_of(&[("u64", 0), ("u32", 1)]),
            HAssert::AppOk(HFnRef("log$call".to_string()), vec![local(0), local(1)])
        )
    );
    // A discarded result is the same adapter a term applies.
    assert_eq!(
        obligation("forall { let h: Head = @; age(h, 3); }"),
        imp(
            guards_of(&[("u64", 0), ("u32", 1)]),
            HAssert::AppOk(
                HFnRef("age$result".to_string()),
                vec![local(0), local(1), i64c(3)]
            )
        )
    );
}

#[test]
fn an_associated_function_is_applied_through_its_adapter() {
    let extra = "\
struct Pool {
  a: i32; b: i32;
  fn sum(p: Pool, k: i32) -> i32 { return p.a; }
}";
    assert_eq!(
        obligation_of(extra, "forall { let p: Pool = @; assert(Pool::sum(p, 1) == 0); }"),
        imp(
            guards_of(&[("i32", 0), ("i32", 1)]),
            nz(eqs(
                app("Pool.sum$result", vec![local(0), local(1), i32c(1)]),
                i32c(0)
            ))
        )
    );
}

/// The callee's file is part of the adapter's name, and is where its parameter
/// types are read: both files declare a `Kind`, a struct in one and an enum in the
/// other, and only the function that takes the struct needs an adapter.
#[test]
fn a_callee_in_another_file_reads_its_own_types() {
    let ctx = type_check_multi(&[
        (
            vec![],
            "use lib;\nuse lib::{size};\nstruct Kind { a: i32; }\n\
             fn own(k: Kind) -> i32 { return k.a; }\n\
             spec S { fn f() forall { let k: Kind = @; let b: lib::Box = @; \
             assert(own(k) == size(b)); assert(lib::tag(lib::Kind::B) == 1); } }",
        ),
        (
            vec!["lib"],
            "pub enum Kind { A, B }\npub struct Box { w: i32; h: i32; }\n\
             pub fn size(b: Box) -> i32 { return b.w; }\n\
             pub fn tag(k: Kind) -> i32 { return 1; }",
        ),
    ]);
    let (map, diagnostics) = translate(&ctx);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(
        sole_obligation(&map, "S"),
        imp(
            guards_of(&[("i32", 0), ("i32", 1), ("i32", 2)]),
            and(
                nz(eqs(
                    app("own$result", vec![local(0)]),
                    app("lib.size$result", vec![local(1), local(2)])
                )),
                nz(eqs(app("lib.tag", vec![i32c(1)]), i32c(1)))
            )
        )
    );
}

// ----- quantifiers inside the obligation -----------------------------------

#[test]
fn a_witness_aggregate_is_passed_as_its_binders() {
    assert_eq!(
        obligation("forall { exists { let a: [i32; 2] = @; assert(first(a) == 0); } }"),
        exd(
            "i32",
            exd(
                "i32",
                teq(app("first$result", vec![lvar(1), lvar(0)]), i32c(0))
            )
        )
    );
}

#[test]
fn a_nested_universal_aggregate_is_passed_as_its_binders() {
    assert_eq!(
        obligation(
            "forall { exists { let k: i32 = @; \
             forall { let a: [i32; 2] = @; assert(first(a) == k); } } }"
        ),
        exd(
            "i32",
            all(all(imp(
                and(
                    hastype(lvar(1), HNumType::I32),
                    hastype(lvar(0), HNumType::I32)
                ),
                nz(eqs(app("first$result", vec![lvar(1), lvar(0)]), lvar(2)))
            )))
        )
    );
}

/// A uniqueness block claims a witness and that any other equals it, so its body is
/// stated over two variables; each copy applies the adapter to its own.
#[test]
fn a_unique_block_applies_the_adapter_to_each_witness() {
    let body = obligation("forall { unique { let x: i32 = @; assert(first([x, 1]) == 0); } }");
    // Each copy sits directly under its own binder, so both read index 0.
    let holds = || teq(app("first$result", vec![lvar(0), i32c(1)]), i32c(0));
    assert_eq!(
        body,
        exd(
            "i32",
            and(
                holds(),
                all(imp(
                    and(hastype(lvar(0), HNumType::I32), holds()),
                    teq(lvar(0), lvar(1))
                ))
            )
        )
    );
}

#[test]
fn an_assumption_may_apply_an_adapter() {
    assert_eq!(
        obligation(
            "forall { let a: [i32; 2] = @; assume { assert(first(a) == 1); } assert(a[0] == 1); }"
        ),
        imp(
            and(
                guard(0),
                and(
                    guard(1),
                    teq(app("first$result", vec![local(0), local(1)]), i32c(1))
                )
            ),
            nz(eqs(local(0), i32c(1)))
        )
    );
}

// ----- what is asked of code generation ------------------------------------

/// Every adapter the finished obligations apply, by symbol.
pub(super) fn requests(translation: &SpecTranslation) -> Vec<(FnKey, AdapterWord, AdapterRequest)> {
    let applied = crate::applied_obligation_symbols(&translation.hspecs);
    let mut found: Vec<_> = translation
        .adapters
        .applied(&applied)
        .map(|(key, word, request)| (key.clone(), word, request.clone()))
        .collect();
    found.sort_by(|a, b| a.2.symbol.cmp(&b.2.symbol));
    found
}

#[test]
fn specifications_share_an_adapter() {
    let source = format!(
        "{}spec A {{ fn f() forall {{ let h: Head = @; log(h); assert(age(h, 9) == 9); }} }}\n\
         spec B {{ fn f() forall {{ assert(age(START, 9) == 2); }} }}",
        PRELUDE
    );
    let ctx = type_check(&source);
    let translation = translation_of(&ctx, ArithMode::DEFAULT);
    let found = requests(&translation);
    let [(age, age_word, age_request), (log, log_word, log_request)] = found.as_slice() else {
        panic!("two adapters: {found:?}");
    };
    assert_eq!((age, *age_word), (&FnKey::free_in(vec![], "age"), AdapterWord::Result));
    assert_eq!(
        age_request.params,
        [HNumType::I64, HNumType::I32, HNumType::I64]
    );
    assert_eq!(age_request.result, Some(HNumType::I64));
    assert_eq!((log, *log_word), (&FnKey::free_in(vec![], "log"), AdapterWord::Call));
    assert_eq!(log_request.params, [HNumType::I64, HNumType::I32]);
    assert_eq!(log_request.result, None);
}

/// A `let` nobody reads leaves no application behind, and so no adapter: what is
/// emitted is decided by the finished obligations.
#[test]
fn an_unread_call_applies_no_adapter() {
    let source = format!(
        "{}spec S {{ fn f() forall {{ let a: [i32; 2] = @; let x: i32 = first(a); \
         assert(plain(a[0]) == a[0]); }} }}",
        PRELUDE
    );
    let ctx = type_check(&source);
    let translation = translation_of(&ctx, ArithMode::DEFAULT);
    assert_eq!(requests(&translation), []);
}

/// The translator and the adapter builder read the callee's types separately. When
/// they disagree about the signature, nothing is emitted: an obligation applied at
/// the wrong classes would be one nobody can prove.
#[test]
fn an_adapter_of_another_signature_than_the_obligations_is_refused() {
    let source = format!(
        "{PRELUDE}spec S {{ fn f() forall {{ let h: Head = @; assert(age(h, 9) == 9); }} }}"
    );
    let ctx = type_check(&source);
    let translation = translation_of(&ctx, ArithMode::DEFAULT);
    let applied = crate::applied_obligation_symbols(&translation.hspecs);
    let found = requests(&translation);
    let [(callee, _, right)] = found.as_slice() else { panic!("one adapter: {found:?}") };

    let append = |word: AdapterWord, request: AdapterRequest| {
        let mut compiler = crate::compiler::Compiler::new("output");
        crate::traverse_t_ast_with_compiler(&ctx, &mut compiler, CompilationMode::Proof)
            .expect("the program compiles");
        let mut demand = AdapterDemand::default();
        demand.request(callee.clone(), word, request);
        compiler.append_spec_adapters(&ctx, &demand, &applied)
    };
    append(AdapterWord::Result, right.clone()).expect("the request the translator made");

    let with = |change: fn(&mut AdapterRequest)| {
        let mut request = right.clone();
        change(&mut request);
        request
    };
    for (word, request) in [
        // An argument short, two classes swapped, another result, no result.
        (AdapterWord::Result, with(|r| r.params.truncate(1))),
        (AdapterWord::Result, with(|r| r.params.swap(0, 1))),
        (AdapterWord::Result, with(|r| r.result = Some(HNumType::I32))),
        (AdapterWord::Result, with(|r| r.result = None)),
        // A word the callee does not return.
        (AdapterWord::Call, right.clone()),
        (AdapterWord::ResultWord(0), right.clone()),
    ] {
        let refused = append(word, request.clone());
        let Err(CodegenError::SpecAdapterMismatch { symbol }) = &refused else {
            panic!("{word:?} {request:?}: {refused:?}");
        };
        assert_eq!(symbol, "age$result");
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the function `age$result`, generated for a specification, does not have the \
             signature the specification's obligation applies it at. This is a compiler bug: \
             please report it together with the program"
        );
    }
}

// ----- refusals --------------------------------------------------------------

#[test]
fn a_call_in_a_reachability_body_is_refused() {
    let reach = |article: &str, kind: &str, ty: &str, name: &str| {
        format!(
            "P004 `{name}` takes a `{ty}`, and such a call cannot appear in {article} \
             `{kind}`-quantified spec function: its obligation is checked against the frame an \
             actual run reaches, where a `{ty}` value lives in linear memory rather than in one \
             scalar; state the property in a `forall`-bodied spec function, or call a file-scope \
             function that takes and returns single scalars"
        )
    };
    assert_eq!(
        refusals("exists { let x: i32 = @; assert(first([x, 1]) == 0); }"),
        [reach("an", "exists", "[i32; 2]", "first")]
    );
    assert_eq!(
        refusals("unique { let n: u64 = @; assert(age(START, n) == 0); }"),
        [reach("a", "unique", "Head", "age")]
    );
    assert_eq!(
        refusals("exists { let n: u64 = @; log(START); assert(n == 1); }"),
        [reach("an", "exists", "Head", "log")]
    );
}

#[test]
fn an_external_callee_is_refused() {
    assert_eq!(
        refusals_with(
            "external fn weigh(k: i32, h: Head) -> i32;\nuse { weigh } from scales;",
            "forall { let h: Head = @; assert(weigh(1, h) == 0); }"
        ),
        ["P005 call to `weigh` cannot be used in a specification: it is an external function that \
          takes a `Head`, and a linked library passes such a value through memory by its own \
          convention, which an obligation cannot state; declare a file-scope function that calls \
          `weigh` with the same parameters and result, and use that function here"]
    );
}

#[test]
fn an_aggregate_drawn_in_the_call_is_refused() {
    let unbound = |ty: &str| {
        format!(
            "P006 a struct or array uzumaki (@) cannot be passed directly to a call: the \
             obligation reads its leaves by name, so it needs one; bind it first, as in \
             `let v: {ty} = @;`, and pass `v`"
        )
    };
    assert_eq!(refusals("forall { assert(first(@) == 0); }"), [unbound("[i32; 2]")]);
    assert_eq!(refusals("forall { log(@); }"), [unbound("Head")]);
    assert_eq!(
        refusals("forall { exists { assert(mixed(@, @, @, @)); } }"),
        [unbound("[i32; 2]"), unbound("Head")]
    );
}

#[test]
fn an_aggregate_too_deep_to_take_apart_is_refused() {
    let extra = "struct Deep { rows: [Head; 2]; }\nfn deep(d: Deep) -> i32 { return 1; }";
    let too_deep = "P004 `deep` takes `Deep`, a shape a specification cannot take apart: an \
         aggregate becomes one term per scalar leaf, which reaches through arrays of scalars at \
         any rank and structs whose fields are scalars or one-dimensional arrays of those, and \
         no deeper; call a file-scope function that takes the components the property reads";
    // Binding the `@` first would not help, so the shape is what is reported.
    assert_eq!(refusals_with(extra, "forall { assert(deep(@) == 1); }"), [too_deep]);
    // A value of the shape is refused where it is bound, and the call adds
    // nothing to that.
    let bound = refusals_with(extra, "forall { let d: Deep = @; assert(deep(d) == 1); }");
    assert_eq!(bound.len(), 1, "{bound:?}");
    assert!(bound[0].starts_with("P008 "), "{bound:?}");
}

/// A function takes at most 1000 parameters, and an adapter has one per leaf. 1000
/// are accepted; one more is refused, whether it comes from an aggregate or from
/// the second half of a 128-bit scalar.
#[test]
fn more_arguments_than_a_function_can_take_are_refused() {
    let params: Vec<String> = (0..20).map(|n| format!("p{n}: [i32; 49]")).collect();
    let params = params.join(", ");
    let args = vec!["a"; 20].join(", ");
    // 20 * 49 = 980 leaves, and the rest one by one.
    let program = |extra: usize, wide: &str, wide_arg: &str| {
        let rest: String = (0..extra).map(|n| format!(", q{n}: i32")).collect();
        let ones = ", 1".repeat(extra);
        (
            format!("fn big({params}{rest}{wide}) -> i32 {{ return 1; }}"),
            format!("forall {{ let a: [i32; 49] = @; assert(big({args}{ones}{wide_arg}) == 1); }}"),
        )
    };
    let refused = "P005 call to `big` cannot be used in a specification: an obligation passes a \
         struct or array one scalar at a time and a 128-bit integer as two, which makes 1001 \
         arguments here, and a function takes at most 1000; pass fewer or smaller aggregates";

    for (extra, wide, wide_arg) in [(20, "", ""), (18, ", w: u128", ", 5")] {
        let (function, body) = program(extra, wide, wide_arg);
        assert_eq!(refusals_with(&function, &body), [""; 0], "{extra} {wide}");
    }
    for (extra, wide, wide_arg) in [(21, "", ""), (19, ", w: u128", ", 5")] {
        let (function, body) = program(extra, wide, wide_arg);
        assert_eq!(refusals_with(&function, &body), [refused], "{extra} {wide}");
    }
}

/// An instance method stays refused for being one, whatever else it takes.
#[test]
fn an_instance_method_that_takes_an_aggregate_keeps_its_refusal() {
    let extra = "struct Pool { a: i32; fn add(self, h: Head) -> i32 { return self.a; } }";
    let refused = refusals_with(
        extra,
        "forall { let p: Pool = @; let h: Head = @; assert(p.add(h) == 1); }",
    );
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with("P005 ") && refused[0].contains("instance methods"),
        "{refused:?}"
    );
}

/// A 128-bit leaf of an argument is two of the callee's words, the low half first
/// and in its own place among the others, however the aggregate comes about.
#[test]
fn a_128_bit_leaf_of_an_argument_is_two_words() {
    let extra = "struct Entry { seq: u16; amount: i128; ok: bool; }\n\
                 fn seen(e: Entry, k: i32) -> i32 { return k; }\n\
                 fn sum(a: [u128; 2]) -> i32 { return 0; }";
    let obligation = |body: &str| obligation_of(&format!("{PRELUDE}{extra}"), body);
    let guards = |n: u32| {
        and(hastype(local(n), HNumType::I64), hastype(local(n + 1), HNumType::I64))
    };
    assert_eq!(
        obligation("forall { let e: Entry = @; assert(seen(e, 9) == 0); }"),
        imp(
            and(guard_of("u16", 0), and(guards(1), guard_of("bool", 3))),
            nz(eqs(
                app(
                    "seen$result",
                    vec![local(0), local(1), local(2), local(3), i32c(9)]
                ),
                i32c(0)
            ))
        )
    );
    assert_eq!(
        obligation(
            "forall { let w: i128 = @; \
             let e: Entry = Entry { seq: 5, amount: w, ok: true }; seen(e, 1); }"
        ),
        imp(
            guards(0),
            HAssert::AppOk(
                HFnRef("seen$result".to_string()),
                vec![i32c(5), local(0), local(1), i32c(1), i32c(1)]
            )
        )
    );
    // A constant's halves, and an element whose high half is not its sign.
    assert_eq!(
        obligation("forall { let a: [u128; 2] = [18446744073709551617, 3]; assert(sum(a) == 0); }"),
        nz(eqs(
            app("sum$result", vec![i64c(1), i64c(1), i64c(3), i64c(0)]),
            i32c(0)
        ))
    );
}

/// A call that returns nothing is a statement and no term. Analysis refuses the
/// `let` as well, with its own message.
#[test]
fn a_result_of_no_value_is_no_term() {
    assert_eq!(
        refusals("forall { let h: Head = @; let u: () = log(h); assert(h.rem == 1); }"),
        ["P005 call to `log` cannot be used in a specification term (it returns no value)"]
    );
}

/// An index known only to the obligation selects a scalar, never a row.
#[test]
fn a_row_at_a_symbolic_index_is_refused() {
    let refused = refusals(
        "forall { let m: [[i32; 2]; 2] = @; let i: u32 = @; assume { assert(i < 2); } \
         assert(first(m[i]) == 0); }",
    );
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].starts_with("P002 "), "{refused:?}");
}
