//! Which bodies count as handling the stack pointer the way `infc` does.
//!
//! A refused row that a condition other than the intended one also refuses says
//! nothing, so each body departs from the canonical one in a single respect,
//! except where noted.

use super::*;
use crate::provenance::collect_operators;
use inf_wasmparser::{BlockType, FunctionBody, Parser, Payload};

/// The form of a function with two `i32` parameters and two `i32` locals, in
/// a module whose global 0 is the stack pointer.
fn form(body: &str) -> FrameForm {
    form_rewritten(body, |_| {})
}

/// [`form`], with `rewrite` applied to every operator first, for the Inference
/// operators the `wat` crate cannot assemble.
fn form_rewritten(body: &str, rewrite: impl Fn(&mut Operator)) -> FrameForm {
    let wat = format!(
        "(module (memory 1) (global (mut i32) (i32.const 1024))
           (global (mut i32) (i32.const 0))
           (func (param i32 i32) (local i32 i32) {body}))"
    );
    let bytes = wat::parse_str(wat).expect("valid WAT");
    let body: FunctionBody = Parser::new(0)
        .parse_all(&bytes)
        .find_map(|payload| match payload.expect("payload") {
            Payload::CodeSectionEntry(body) => Some(body),
            _ => None,
        })
        .expect("one function");
    let mut ops = collect_operators(&body).expect("operators");
    ops.iter_mut().for_each(rewrite);
    frame_form(&ops, 2, 0)
}

const PROLOGUE: &str = "global.get 0 i32.const 32 i32.sub local.tee 2 global.set 0 ";
const EPILOGUE: &str = " local.get 2 i32.const 32 i32.add global.set 0 ";

/// The form of every body built from [`PROLOGUE`] and [`EPILOGUE`].
const CANONICAL: FrameForm = FrameForm::Canonical(Frame {
    pointer: 2,
    size: 32,
});

fn assert_canonical(bodies: &[(&str, String)]) {
    for (name, body) in bodies {
        assert_eq!(form(body), CANONICAL, "{name}: {body}");
    }
}

fn assert_refused(bodies: &[(&str, String)]) {
    for (name, body) in bodies {
        assert_eq!(form(body), FrameForm::NotCanonical, "{name}: {body}");
    }
}

/// Rows that put `before` ahead of an otherwise canonical body.
fn ahead_of_the_prologue<'n>(rows: &[(&'n str, &str)]) -> Vec<(&'n str, String)> {
    rows.iter()
        .map(|&(name, before)| (name, format!("{before} {PROLOGUE}{EPILOGUE}")))
        .collect()
}

/// Rows that put `between` inside the frame of an otherwise canonical body.
fn inside_the_frame<'n>(rows: &[(&'n str, &str)]) -> Vec<(&'n str, String)> {
    rows.iter()
        .map(|&(name, between)| (name, format!("{PROLOGUE}{between}{EPILOGUE}")))
        .collect()
}

#[test]
fn a_function_that_never_names_the_stack_pointer_has_no_frame() {
    for body in [
        "",
        "global.get 1 i32.const 1 i32.add global.set 1",
        "global.get 1 i32.const 32 i32.sub local.tee 2 global.set 1",
        "local.get 0 br_if 0 local.get 0 i32.const 0 i32.store",
    ] {
        assert_eq!(form(body), FrameForm::Absent, "{body}");
    }
}

#[test]
fn the_frame_carries_its_pointer_and_its_size() {
    for (size, pointer) in [(1, 2), (16, 3), (i32::MAX, 2)] {
        let body = format!(
            "global.get 0 i32.const {size} i32.sub local.tee {pointer} global.set 0
             local.get {pointer} i32.const {size} i32.add global.set 0"
        );
        let frame = Frame {
            pointer,
            size: size.cast_unsigned(),
        };
        assert_eq!(form(&body), FrameForm::Canonical(frame), "{body}");
    }
}

#[test]
fn what_infc_emits_ahead_of_the_prologue_is_accepted() {
    assert_canonical(&ahead_of_the_prologue(&[
        ("nothing", ""),
        (
            "a `bool` mask",
            "local.get 0 i32.const 0 i32.ne local.set 0",
        ),
        (
            "a narrow unsigned mask",
            "local.get 0 i32.const 255 i32.and local.set 0",
        ),
        (
            "a narrow signed extension",
            "local.get 1 i32.extend8_s local.set 1",
        ),
        (
            "an enum guard",
            "local.get 0 i32.const 3 i32.ge_u if unreachable end",
        ),
        (
            "a closed `if` and `else`",
            "local.get 0 if (result i32) i32.const 1 else i32.const 2 end local.set 0",
        ),
        (
            "another global and another local",
            "global.get 1 local.tee 3 global.set 1",
        ),
    ]));
}

#[test]
fn bodies_that_release_the_frame_on_every_exit_are_canonical() {
    assert_canonical(&[
        ("an empty frame", format!("{PROLOGUE}{EPILOGUE}")),
        (
            "a trailing `unreachable`",
            format!("{PROLOGUE}{EPILOGUE} return unreachable"),
        ),
        (
            "branches to enclosing blocks only",
            format!(
                "{PROLOGUE} block loop local.get 1 br_if 1 local.get 0 br_if 0 end end {EPILOGUE}"
            ),
        ),
        (
            "a `br_table` whose targets are all blocks",
            format!(
                "{PROLOGUE} block block block local.get 0 br_table 0 1 2 end end end {EPILOGUE}"
            ),
        ),
        (
            "an early return inside a loop",
            format!(
                "{PROLOGUE} block loop local.get 0 if {EPILOGUE} return end
                 local.get 1 br_if 0 end end {EPILOGUE}"
            ),
        ),
        (
            "both arms of an `if` return",
            format!(
                "{PROLOGUE} local.get 0 if {EPILOGUE} return else {EPILOGUE} return end
                 unreachable"
            ),
        ),
        (
            "dead code after a return",
            format!("{PROLOGUE} local.get 0 if {EPILOGUE} return local.get 0 drop end {EPILOGUE}"),
        ),
        (
            "a trap in the middle",
            format!("{PROLOGUE} local.get 0 if unreachable end {EPILOGUE}"),
        ),
    ]);
    assert_canonical(&inside_the_frame(&[
        (
            "another global",
            "global.get 1 i32.const 1 i32.sub global.set 1",
        ),
        ("another local", "i32.const 0 local.set 3"),
        (
            "calls and memory",
            "local.get 0 local.get 2 call 0 local.get 2 local.get 2 i32.load i32.store
             i32.const 1 memory.grow drop",
        ),
    ]));
}

#[test]
fn a_prologue_of_any_other_shape_is_refused() {
    let sized = |size: &str| {
        let resize = |sequence: &str| sequence.replace("const 32", &format!("const {size}"));
        resize(PROLOGUE) + &resize(EPILOGUE)
    };
    assert_refused(&[
        ("a frame of zero bytes", sized("0")),
        ("a frame of negative size", sized("-32")),
        (
            "the frame pointer is a parameter",
            format!("{PROLOGUE}{EPILOGUE}")
                .replace("local.tee 2", "local.tee 1")
                .replace("local.get 2", "local.get 1"),
        ),
        (
            "the lowered pointer goes to another global",
            PROLOGUE.replace("global.set 0", "global.set 1") + EPILOGUE,
        ),
        (
            "the stack pointer is lowered from another global",
            PROLOGUE.replace("global.get 0", "global.get 1") + EPILOGUE,
        ),
        (
            "the stack pointer is raised",
            PROLOGUE.replace("i32.sub", "i32.add") + EPILOGUE,
        ),
        (
            "a prologue at the top of a loop",
            format!("loop {PROLOGUE} end {EPILOGUE}"),
        ),
        (
            "a prologue inside a block",
            format!("block {PROLOGUE} end {EPILOGUE}"),
        ),
        (
            "a prologue in one arm of an `if`",
            format!("local.get 0 if {PROLOGUE} end {EPILOGUE}"),
        ),
        (
            "a second prologue",
            format!("{PROLOGUE}{PROLOGUE}{EPILOGUE}"),
        ),
        (
            "a frame per exit",
            format!("{PROLOGUE} local.get 0 if {EPILOGUE} return end {PROLOGUE}{EPILOGUE}"),
        ),
    ]);
}

/// The two halves of the check that no whole body can tell from the walk of the
/// operators after the prologue: that walk also refuses the `end` a prologue
/// inside a block leaves over, and a negative size, which no epilogue matches.
#[test]
fn a_nested_prologue_and_a_negative_size_are_refused_on_their_own() {
    let blockty = BlockType::Empty;
    for (before, runs_once) in [
        (vec![], true),
        (vec![Operator::Block { blockty }, Operator::End], true),
        (vec![Operator::Block { blockty }], false),
        (vec![Operator::Loop { blockty }], false),
    ] {
        assert_eq!(runs_once_into_prologue(&before, 2), runs_once, "{before:?}");
    }

    for (value, size) in [(32, Some(32)), (0, None), (-32, None)] {
        let prologue = [
            Operator::GlobalGet { global_index: 0 },
            Operator::I32Const { value },
            Operator::I32Sub,
            Operator::LocalTee { local_index: 2 },
            Operator::GlobalSet { global_index: 0 },
        ];
        let allocated = strip_prologue(&prologue, 0).map(|(frame, _)| frame.size);
        assert_eq!(allocated, size, "a frame of {value} bytes");
    }
}

#[test]
fn effects_and_exits_ahead_of_the_prologue_are_refused() {
    assert_refused(&ahead_of_the_prologue(&[
        ("a call", "local.get 0 local.get 1 call 0"),
        ("a load", "local.get 0 i32.load drop"),
        ("a store", "local.get 0 local.get 1 i32.store"),
        ("a narrow store", "local.get 0 local.get 1 i32.store8"),
        ("memory.size", "memory.size drop"),
        ("memory.grow", "i32.const 1 memory.grow drop"),
        ("memory.fill", "local.get 0 local.get 1 i32.const 1 memory.fill"),
        ("a return", "return"),
        ("a guarded return", "local.get 0 if return end"),
        ("a branch", "block br 0 end"),
        ("a conditional branch", "block local.get 0 br_if 0 end"),
        ("a branch to the function label", "local.get 0 br_if 0"),
        ("a table branch", "block local.get 0 br_table 0 end"),
        ("a read of the frame pointer", "local.get 2 drop"),
        ("a write of the frame pointer", "i32.const 0 local.set 2"),
        ("a tee of the frame pointer", "i32.const 0 local.tee 2 drop"),
        ("a read of the stack pointer", "global.get 0 drop"),
    ]));
}

#[test]
fn an_exit_without_its_epilogue_is_refused() {
    let epilogue_from = |from: &str, to: &str| EPILOGUE.replace(from, to);
    assert_refused(&[
        ("no epilogue", PROLOGUE.to_string()),
        (
            "an early return without one",
            format!("{PROLOGUE} local.get 0 if return end {EPILOGUE}"),
        ),
        (
            "the second of two returns without one",
            format!(
                "{PROLOGUE} local.get 0 if {EPILOGUE} return else return end unreachable"
            ),
        ),
        (
            "the final `end` without one",
            format!("{PROLOGUE} local.get 0 if {EPILOGUE} return end"),
        ),
        (
            "releasing less than was taken",
            format!("{PROLOGUE}{}", epilogue_from("const 32", "const 16")),
        ),
        (
            "releasing more than was taken",
            format!("{PROLOGUE}{}", epilogue_from("const 32", "const 48")),
        ),
        (
            "one of two epilogues releasing too much",
            format!(
                "{PROLOGUE} local.get 0 if {} return end {EPILOGUE}",
                epilogue_from("const 32", "const 48")
            ),
        ),
        (
            "releasing from another local",
            format!("{PROLOGUE}{}", epilogue_from("local.get 2", "local.get 3")),
        ),
        (
            "releasing into another global",
            format!("{PROLOGUE}{}", epilogue_from("global.set 0", "global.set 1")),
        ),
        (
            "work after the epilogue",
            format!("{PROLOGUE}{EPILOGUE} nop"),
        ),
        (
            "work between the epilogue and its return",
            format!("{PROLOGUE} local.get 0 if {EPILOGUE} nop return end {EPILOGUE}"),
        ),
        (
            "an epilogue that ends a block",
            format!("{PROLOGUE} block {EPILOGUE} end"),
        ),
        (
            "an epilogue that ends each arm of an `if`",
            format!("{PROLOGUE} local.get 0 if {EPILOGUE} else {EPILOGUE} end"),
        ),
        (
            "two epilogues in a row",
            format!("{PROLOGUE}{EPILOGUE}{EPILOGUE}"),
        ),
        (
            "a last return with nothing after it",
            format!("{PROLOGUE}{EPILOGUE} return"),
        ),
        (
            "a tail call",
            format!("{PROLOGUE} local.get 0 local.get 1 return_call 0 unreachable"),
        ),
        (
            "a tail call after the epilogue",
            format!("{PROLOGUE}{EPILOGUE} local.get 0 local.get 1 return_call 0 unreachable"),
        ),
    ]);
}

#[test]
fn a_branch_to_the_function_label_is_refused() {
    assert_refused(&inside_the_frame(&[
        ("`br` outside every block", "br 0"),
        ("`br_if` outside every block", "local.get 0 br_if 0"),
        ("`br_table` outside every block", "local.get 0 br_table 0"),
        ("`br` out of a block", "block br 1 end"),
        ("`br_if` out of two blocks", "block loop local.get 0 br_if 2 end end"),
        ("`br` out of an `if`", "local.get 0 if br 1 end"),
        ("`br_if` out of an `else`", "local.get 0 if else local.get 1 br_if 1 end"),
        (
            "the default target of a `br_table`",
            "block block local.get 0 br_table 0 1 2 end end",
        ),
        (
            "a listed target of a `br_table`",
            "block block local.get 0 br_table 0 2 1 end end",
        ),
        (
            "`br` after a block has closed",
            "block nop end block nop end br 0",
        ),
    ]));
}

#[test]
fn a_frame_pointer_that_changes_after_the_prologue_is_refused() {
    assert_refused(&inside_the_frame(&[
        ("a set", "i32.const 0 local.set 2"),
        ("a tee", "i32.const 0 local.tee 2 drop"),
        ("a set to its own value", "local.get 2 local.set 2"),
        ("a set in a block", "local.get 0 if i32.const 0 local.set 2 end"),
    ]));
}

#[test]
fn any_other_use_of_the_stack_pointer_is_refused() {
    assert_refused(&inside_the_frame(&[
        ("a read in the frame", "global.get 0 drop"),
        ("a write in the frame", "local.get 2 global.set 0"),
        ("a second lowering", "local.get 2 i32.const 16 i32.sub global.set 0"),
    ]));
    assert_refused(&[
        ("a read alone", "global.get 0 drop".to_string()),
        ("a write alone", "i32.const 0 global.set 0".to_string()),
        ("a write of itself", "global.get 0 global.set 0".to_string()),
        ("an epilogue alone", EPILOGUE.to_string()),
        (
            "an atomic write alone",
            "i32.const 0 global.atomic.set seq_cst 0".to_string(),
        ),
        (
            "an atomic update alone",
            "i32.const 16 global.atomic.rmw.sub seq_cst 0 drop".to_string(),
        ),
    ]);
}

#[test]
fn non_deterministic_blocks_nest_like_any_other() {
    type Rewrite = fn(&mut Operator);
    let kinds: [(&str, Rewrite); 4] = [
        ("forall", |op| {
            if let Operator::Block { blockty } = *op {
                *op = Operator::Forall { blockty };
            }
        }),
        ("exists", |op| {
            if let Operator::Block { blockty } = *op {
                *op = Operator::Exists { blockty };
            }
        }),
        ("assume", |op| {
            if let Operator::Block { blockty } = *op {
                *op = Operator::Assume { blockty };
            }
        }),
        ("unique", |op| {
            if let Operator::Block { blockty } = *op {
                *op = Operator::Unique { blockty };
            }
        }),
    ];
    for (kind, rewrite) in kinds {
        let around_a_branch =
            |depth| format!("{PROLOGUE} block local.get 0 br_if {depth} end {EPILOGUE}");
        assert_eq!(
            form_rewritten(&around_a_branch(0), rewrite),
            CANONICAL,
            "a branch to `{kind}`"
        );
        assert_eq!(
            form_rewritten(&around_a_branch(1), rewrite),
            FrameForm::NotCanonical,
            "a branch out of `{kind}` to the function label"
        );
        assert_eq!(
            form_rewritten(&format!("block {PROLOGUE} end {EPILOGUE}"), rewrite),
            FrameForm::NotCanonical,
            "a prologue inside `{kind}`"
        );
    }
}
