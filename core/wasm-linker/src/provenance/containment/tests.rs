//! Which accesses are proven to stay inside a stack frame.
//!
//! Every module here has the stack pointer as global 0 and function 0 as the
//! closure root. [`containment`] reports one verdict per recorded memory operand,
//! in body order: one for a load or a store, an extent and an address for each
//! address of a bulk-memory operation, and one more per further pass over a loop
//! body whose provenance took several to settle.

use super::*;
use crate::parse::ParsedModule;
use crate::provenance::summarize_function;

/// The summary of each function in `functions`, by function index.
fn summaries(functions: &str) -> BTreeMap<u32, FunctionSummary> {
    let wat = format!("(module (memory 1) (global (mut i32) (i32.const 1024)) {functions})");
    let bytes = wat::parse_str(wat).expect("valid WAT");
    let module = ParsedModule::parse(&bytes).expect("parse");
    summarize_all(&module, 0)
}

/// The summary of each function of `module`, whose global `stack_pointer` is the
/// stack pointer.
fn summarize_all(module: &ParsedModule, stack_pointer: u32) -> BTreeMap<u32, FunctionSummary> {
    (0u32..)
        .zip(&module.local_funcs)
        .map(|(func_idx, local)| {
            let params = module.func_sig(func_idx).expect("a type").params.len();
            let summary = summarize_function(module, Some(stack_pointer), &local.body, params);
            (func_idx, summary.expect("analysis runs"))
        })
        .collect()
}

/// Whether each access of each function in `functions` is contained.
fn containment(functions: &str) -> Vec<Vec<bool>> {
    verdicts(&summaries(functions))
}

fn verdicts(summaries: &BTreeMap<u32, FunctionSummary>) -> Vec<Vec<bool>> {
    let windows = ParamWindows::compute(summaries, 0);
    summaries
        .iter()
        .map(|(&func_idx, summary)| {
            summary
                .accesses
                .iter()
                .map(|access| windows.contains(func_idx, summary.frame, access.region))
                .collect()
        })
        .collect()
}

/// The same verdicts for a whole module, whose stack pointer is the one it
/// exports.
pub(in crate::provenance) fn module_containment(module: &ParsedModule) -> Vec<Vec<bool>> {
    let stack_pointer = module.stack_pointer().expect("an exported stack pointer");
    verdicts(&summarize_all(module, stack_pointer.index))
}

/// A root with a 32-byte frame in local 1, whose parameter is local 0.
fn root(body: &str) -> String {
    sized_root(32, body)
}

/// [`root`] with a frame of `size` bytes, and three spare `i32` locals from
/// index 2.
fn sized_root(size: i32, body: &str) -> String {
    format!(
        "(func (param i32) (local i32 i32 i32 i32)
           global.get 0 i32.const {size} i32.sub local.tee 1 global.set 0
           {body}
           local.get 1 i32.const {size} i32.add global.set 0)"
    )
}

/// Asserts the verdict of each named body run inside [`root`].
fn assert_in_root(cases: &[(&str, &str, &[bool])]) {
    for (name, body, expected) in cases {
        assert_eq!(containment(&root(body)), [*expected], "{name}: {body}");
    }
}

/// The window of each parameter of each function in `functions`.
fn windows(functions: &str) -> Vec<Vec<Option<u32>>> {
    let summaries = summaries(functions);
    let windows = ParamWindows::compute(&summaries, 0);
    summaries
        .iter()
        .map(|(&func_idx, summary)| {
            (0..summary.param_count)
                .map(|index| windows.window(func_idx, index))
                .collect()
        })
        .collect()
}

#[test]
fn a_frame_access_is_contained_up_to_the_last_byte() {
    let widths = [
        (
            1,
            "i32.load8_s i32.load8_u i64.load8_s i64.load8_u i32.store8 i64.store8",
        ),
        (
            2,
            "i32.load16_s i32.load16_u i64.load16_s i64.load16_u i32.store16 i64.store16",
        ),
        (
            4,
            "i32.load i64.load32_s i64.load32_u i32.store i64.store32",
        ),
        (8, "i64.load i64.store"),
    ];
    for (width, mnemonics) in widths {
        for mnemonic in mnemonics.split_whitespace() {
            let at = |offset: i32| {
                if mnemonic.contains("store") {
                    let value_type = &mnemonic[..3];
                    format!("local.get 1 {value_type}.const 0 {mnemonic} offset={offset} ")
                } else {
                    format!("local.get 1 {mnemonic} offset={offset} drop ")
                }
            };
            let body = at(0) + &at(32 - width) + &at(33 - width) + &at(32);
            assert_eq!(
                containment(&root(&body)),
                [[true, true, false, false]],
                "{mnemonic}"
            );
        }
    }
}

#[test]
fn an_address_is_followed_through_constant_arithmetic() {
    assert_in_root(&[
        (
            "one byte below the frame",
            "local.get 1 i32.const 1 i32.sub i32.load8_u drop
             local.get 1 i32.const -1 i32.add i32.load8_u drop",
            &[false, false],
        ),
        (
            "below the frame, and back in by the static offset",
            "local.get 1 i32.const 4 i32.sub i32.load offset=4 drop
             local.get 1 i32.const 4 i32.sub i32.load offset=3 drop",
            &[false, false],
        ),
        (
            "a constant on either side of `i32.add`",
            "local.get 1 i32.const 28 i32.add i32.load drop
             i32.const 28 local.get 1 i32.add i32.load drop
             local.get 1 i32.const 29 i32.add i32.load drop
             i32.const 29 local.get 1 i32.add i32.load drop",
            &[true, true, false, false],
        ),
        (
            "subtracting a negative constant",
            "local.get 1 i32.const -28 i32.sub i32.load drop
             local.get 1 i32.const -29 i32.sub i32.load drop",
            &[true, false],
        ),
        (
            "out of the frame and back",
            "local.get 1 i32.const 1000 i32.add i32.const 1000 i32.sub i32.load drop
             local.get 1 i32.const 1000 i32.sub i32.const 1000 i32.add i32.load drop",
            &[true, true],
        ),
        (
            "both the address and the static offset move",
            "local.get 1 i32.const 16 i32.add i32.load offset=12 drop
             local.get 1 i32.const 16 i32.add i32.load offset=13 drop",
            &[true, false],
        ),
        (
            "a static offset near 2^32, which must not wrap",
            "local.get 1 i32.load offset=4294967295 drop
             local.get 1 i32.const 1 i32.add i32.load offset=4294967295 drop",
            &[false, false],
        ),
        (
            "a constant computed from constants, modulo 2^32",
            "local.get 1 i32.const 2147483647 i32.const 2147483647 i32.add
             i32.const 2 i32.add i32.add i32.load drop
             local.get 1 i32.const 2147483647 i32.const 2147483647 i32.add
             i32.const 1 i32.add i32.add i32.load drop",
            &[true, false],
        ),
        (
            "kept in another local",
            "local.get 1 i32.const 24 i32.add local.tee 2 i64.load drop
             local.get 2 i32.const 1 i32.add local.set 3
             local.get 3 i32.load drop local.get 3 i64.load drop",
            &[true, true, false],
        ),
    ]);
}

#[test]
fn a_value_with_no_known_distance_from_the_frame_is_not_contained() {
    assert_in_root(&[
        ("the root's own pointer", "local.get 0 i32.load drop", &[false]),
        ("a constant address", "i32.const 0 i32.load drop", &[false]),
        (
            "the frame pointer scaled by one",
            "local.get 1 i32.const 1 i32.mul i32.load drop",
            &[false],
        ),
        (
            "a run-time index",
            "local.get 1 local.get 0 i32.add i32.load drop
             local.get 0 local.get 1 i32.add i32.load drop
             local.get 1 local.get 0 i32.sub i32.load drop",
            &[false, false, false],
        ),
        (
            "a constant minus the frame pointer",
            "i32.const 8 local.get 1 i32.sub i32.load drop",
            &[false],
        ),
        (
            "the frame pointer minus itself, and twice itself",
            "local.get 1 local.get 1 i32.sub i32.load drop
             local.get 1 local.get 1 i32.add i32.load drop",
            &[false, false],
        ),
        (
            "a mask",
            "local.get 1 i32.const -4 i32.and i32.load drop",
            &[false],
        ),
        (
            "`select` between two frame addresses, or one and another pointer",
            "local.get 1 local.get 1 i32.const 8 i32.add local.get 0 select i32.load drop
             local.get 1 local.get 0 local.get 0 select i32.load drop",
            &[false, false],
        ),
        (
            "a round trip through `i64`",
            "local.get 1 i64.extend_i32_u i64.const 4 i64.add i32.wrap_i64 i32.load drop",
            &[false],
        ),
        (
            "a round trip through the frame's own memory",
            "local.get 1 local.get 1 i32.store local.get 1 i32.load i32.load drop",
            &[true, true, false],
        ),
        (
            "arms that disagree",
            "local.get 0 if (result i32) local.get 1
               else local.get 1 i32.const 8 i32.add end i32.load drop",
            &[false],
        ),
        (
            "a local only one arm moves",
            "local.get 1 local.set 2
             local.get 0 if local.get 1 i32.const 8 i32.add local.set 2 end
             local.get 2 i32.load drop",
            &[false],
        ),
        (
            "a branch that skips the move",
            "local.get 1 local.set 2
             block local.get 0 br_if 0 local.get 1 i32.const 8 i32.add local.set 2 end
             local.get 2 i32.load drop",
            &[false],
        ),
    ]);
}

#[test]
fn a_base_every_path_agrees_on_is_kept() {
    assert_in_root(&[
        (
            "arms with one result",
            "local.get 0 if (result i32) local.get 1 i32.const 8 i32.add
               else local.get 1 i32.const 16 i32.add i32.const 8 i32.sub end
             local.tee 2 i32.load offset=20 drop
             local.get 2 i32.load offset=21 drop",
            &[true, false],
        ),
        (
            "`select` between one address and itself",
            "local.get 1 local.get 1 local.get 0 select i32.load drop",
            &[true],
        ),
        (
            "arms that set one local alike",
            "local.get 0 if local.get 1 local.set 2 else local.get 1 local.set 2 end
             local.get 2 i32.load drop",
            &[true],
        ),
        (
            "an arm that never falls through",
            "local.get 1 local.set 2
             local.get 0 if i32.const 0 local.set 2 unreachable end
             local.get 2 i32.load drop",
            &[true],
        ),
    ]);
}

#[test]
fn an_i64_parameter_keeps_no_base_through_arithmetic() {
    let functions = "(func (param i64 i32)
           local.get 0 local.get 1 call 1
           local.get 0 i64.const 4 i64.add local.get 1 i32.const 4 i32.add call 1
           local.get 0 i64.const 4 i64.sub local.get 1 i32.const 4 i32.sub call 1)
         (func (param i64 i32))";
    let passed: Vec<Vec<Exact>> = summaries(functions)[&0]
        .calls
        .iter()
        .map(|call| call.args.iter().map(|arg| arg.exact).collect::<Vec<_>>())
        .collect();
    let param = |index, offset| Exact::Param { index, offset };
    assert_eq!(
        passed,
        [
            [param(0, 0), param(1, 0)],
            [Exact::Unknown, param(1, 4)],
            [Exact::Unknown, param(1, -4)],
        ]
    );
}

#[test]
fn the_frame_pointer_and_unwritten_parameters_outlast_lost_control_flow() {
    for (name, control) in [
        ("a loop", "loop local.get 0 br_if 0 end"),
        (
            "a loop that writes other locals",
            "loop i32.const 0 local.set 2 local.get 0 br_if 0 end",
        ),
    ] {
        let access = "local.get 1 i32.load offset=12 drop
             local.get 1 i32.load offset=13 drop";
        let framed_helper = format!(
            "(func (param i32) (local i32 i32)
               global.get 0 i32.const 16 i32.sub local.tee 1 global.set 0
               {control} {access}
               local.get 0 i32.load offset=28 drop
               local.get 0 i32.load offset=29 drop
               local.get 1 i32.const 16 i32.add global.set 0)"
        );
        let functions = root("local.get 1 call 1") + &framed_helper;
        assert_eq!(
            containment(&functions)[1],
            [true, false, true, false],
            "{name}"
        );
    }
}

#[test]
fn code_that_nothing_reaches_holds_no_access() {
    let past_the_end = "local.get 1 i32.load offset=64 drop local.get 1 call 1";
    for (name, control) in [
        ("a block left by a trap", "block unreachable end"),
        ("an endless loop", "loop br 0 end"),
        (
            "arms that both return",
            "local.get 0 if
               local.get 1 i32.const 32 i32.add global.set 0 return
             else
               local.get 1 i32.const 32 i32.add global.set 0 return
             end",
        ),
    ] {
        let functions = root(&format!("{control} {past_the_end}")) + "(func (param i32))";
        assert_eq!(containment(&functions)[0], [false; 0], "{name}");
        assert_eq!(windows(&functions)[1], [None], "{name}: the call never happens");
    }
}

#[test]
fn a_copy_of_the_frame_pointer_outlasts_a_loop_left_by_a_branch() {
    // `infc` keeps an array's address in a local of its own, and ends every loop
    // body with a branch back to the header.
    for (name, body, expected) in [
        ("unwritten", "local.get 0 br_if 1 br 0", &[true, false][..]),
        (
            "left from two places",
            "local.get 0 br_if 1 local.get 0 if br 2 end br 0",
            &[true, false],
        ),
        (
            "moved by the body",
            "local.get 0 br_if 1 local.get 2 i32.const 4 i32.add local.set 2 br 0",
            &[false, false],
        ),
        (
            "moved before one of two ways out",
            "local.get 0 br_if 1 local.get 0 if local.get 1 i32.const 4 i32.add local.set 2 br 2 end br 0",
            &[false, false],
        ),
    ] {
        let functions = root(&format!(
            "local.get 1 local.set 2 block loop {body} end end
             local.get 2 i32.load offset=28 drop local.get 2 i32.load offset=29 drop"
        ));
        assert_eq!(containment(&functions)[0], expected, "{name}");
    }
}

#[test]
fn a_written_parameter_is_followed_by_flow() {
    let in_a_16_byte_window = |body: &str| {
        let functions = root("local.get 1 i32.const 16 i32.add call 1")
            + &format!("(func (param i32) (local i32) {body})");
        containment(&functions).swap_remove(1)
    };
    for (name, body, expected) in [
        (
            "before and after the write",
            "local.get 0 i32.load offset=12 drop
             local.get 0 i32.const 8 i32.add local.set 0
             local.get 0 i32.load offset=4 drop
             local.get 0 i32.load offset=5 drop",
            &[true, true, false][..],
        ),
        (
            "moved past the end by a tee",
            "local.get 0 i32.const 16 i32.add local.tee 0 drop local.get 0 i32.load8_u drop",
            &[false],
        ),
        (
            "replaced",
            "i32.const 0 local.set 0 local.get 0 i32.load drop",
            &[false],
        ),
        (
            "moved on one path only",
            "local.get 1 if local.get 0 i32.const 4 i32.add local.set 0 end
             local.get 0 i32.load drop",
            &[false],
        ),
    ] {
        assert_eq!(in_a_16_byte_window(body), expected, "{name}");
    }
}

#[test]
fn a_loop_keeps_a_base_only_for_what_it_never_writes() {
    for (name, body, expected) in [
        (
            "a pointer the loop advances",
            "local.get 1 local.set 2
             loop local.get 2 i32.load8_u drop
               local.get 2 i32.const 1 i32.add local.set 2 local.get 0 br_if 0 end",
            false,
        ),
        (
            "a pointer the loop advances by a tee, in a nested block",
            "local.get 1 local.set 2
             loop local.get 2 i32.load8_u drop
               block local.get 2 i32.const 1 i32.add local.tee 2 drop end
               local.get 0 br_if 0 end",
            false,
        ),
        (
            "a pointer an inner loop advances",
            "local.get 1 local.set 2
             loop loop local.get 2 i32.load8_u drop
               local.get 2 i32.const 1 i32.add local.set 2 local.get 0 br_if 0 end
               local.get 0 br_if 0 end",
            false,
        ),
        (
            "a pointer the loop set on this iteration",
            "loop local.get 1 i32.const 28 i32.add local.set 2 local.get 2 i32.load drop
               local.get 0 br_if 0 end",
            true,
        ),
        (
            "a pointer the loop leaves alone",
            "local.get 1 i32.const 28 i32.add local.set 2
             loop local.get 2 i32.load drop i32.const 0 local.set 3 local.get 0 br_if 0 end
             local.get 2 i32.load drop",
            true,
        ),
        (
            "a pointer the loop leaves alone, past a block nothing falls out of",
            "local.get 1 local.set 2
             loop local.get 2 i32.load drop block unreachable end local.get 0 br_if 0 end",
            true,
        ),
    ] {
        let verdicts = containment(&root(body)).swap_remove(0);
        assert!(!verdicts.is_empty(), "{name}");
        // A loop body may be walked more than once; every walk must agree.
        assert!(verdicts.iter().all(|&v| v == expected), "{name}: {verdicts:?}");
    }
}

#[test]
fn a_loop_parameter_keeps_no_base() {
    // The operand a loop is entered with is replaced by whatever its back-edge
    // carries, here an address one byte further on.
    let functions = "(type $t (func (param i32)))".to_string()
        + &root(
            "local.get 1
             loop (type $t) local.tee 2 i32.load8_u drop
               local.get 2 i32.const 1 i32.add local.get 0 br_if 0 drop end",
        );
    let verdicts = containment(&functions).swap_remove(0);
    assert!(!verdicts.is_empty() && !verdicts.contains(&true), "{verdicts:?}");
}

#[test]
fn a_bulk_operation_of_constant_size_is_one_access_of_that_width() {
    assert_in_root(&[
        (
            "a fill of the whole frame, and of one byte more",
            "local.get 1 i32.const 0 i32.const 32 memory.fill
             local.get 1 i32.const 0 i32.const 33 memory.fill",
            &[true, true, false, false],
        ),
        (
            "a fill of the last byte, and of the one past it",
            "local.get 1 i32.const 31 i32.add i32.const 0 i32.const 1 memory.fill
             local.get 1 i32.const 32 i32.add i32.const 0 i32.const 1 memory.fill",
            &[true, true, false, false],
        ),
        (
            "a fill of size zero at the end of the frame, and past it",
            "local.get 1 i32.const 32 i32.add i32.const 0 i32.const 0 memory.fill
             local.get 1 i32.const 33 i32.add i32.const 0 i32.const 0 memory.fill",
            &[true, true, false, false],
        ),
        (
            "a fill that starts below the frame",
            "local.get 1 i32.const 1 i32.sub i32.const 0 i32.const 8 memory.fill",
            &[false, false],
        ),
        (
            "a size with the high bit set, which is unsigned",
            "local.get 1 i32.const 0 i32.const -1 memory.fill
             local.get 1 i32.const 0 i32.const -2147483648 memory.fill",
            &[false, false, false, false],
        ),
        (
            "a size known only at run time",
            "local.get 1 i32.const 0 local.get 0 memory.fill
             local.get 1 local.get 1 local.get 0 memory.copy",
            &[false, false, false, false, false, false],
        ),
        (
            "a copy inside the frame, up to its end",
            "local.get 1 i32.const 16 i32.add local.get 1 i32.const 16 memory.copy
             local.get 1 local.get 1 i32.const 16 i32.add i32.const 17 memory.copy",
            &[true, true, true, true, true, false, true, false],
        ),
        (
            "a copy out of the frame: extent and address of the source hold",
            "local.get 0 local.get 1 i32.const 8 memory.copy",
            &[false, true, false, true],
        ),
        (
            "a copy into the frame: extent and address of the destination hold",
            "local.get 1 local.get 0 i32.const 8 memory.copy",
            &[true, false, true, false],
        ),
    ]);
}

#[test]
fn a_memory_init_has_no_known_width() {
    let functions = r#"(data "abcd")"#.to_string()
        + &root("local.get 1 i32.const 0 i32.const 4 memory.init 0");
    assert_eq!(containment(&functions), [[false, false]]);
}

#[test]
fn a_function_out_of_canonical_form_contains_nothing() {
    let functions = "(func (param i32) (local i32)
           global.get 0 i32.const 32 i32.sub local.tee 1 global.set 0
           local.get 1 i32.load drop local.get 1 call 1)
         (func (param i32) local.get 0 i32.load drop)";
    assert_eq!(containment(functions), [[false], [false]]);
}

/// The walk gives no address a frame base in a function without a canonical
/// frame. Were one to arrive here all the same, there is no size to hold it to.
#[test]
fn a_frame_address_without_a_canonical_frame_is_refused() {
    let base = Exact::Frame { offset: 0 };
    let region = Region {
        base,
        offset: 0,
        width: Some(1),
    };
    let windows = ParamWindows(BTreeMap::new());
    for form in [FrameForm::Absent, FrameForm::NotCanonical] {
        assert!(!windows.contains(0, form, region), "{form:?}");
        assert_eq!(passed_window(base, form, &[]), Window::Absent, "{form:?}");
    }
}

#[test]
fn a_window_ends_where_the_frame_does() {
    let reader = "(func (param i32)
           local.get 0 i64.load drop local.get 0 i64.load offset=8 drop
           local.get 0 i64.load offset=16 drop)";
    let writer = "(func (param i32)
           local.get 0 i64.const 0 i64.store local.get 0 i64.const 0 i64.store offset=8
           local.get 0 i64.const 0 i64.store offset=16)";
    for helper in [reader, writer] {
        let functions = root("local.get 1 i32.const 16 i32.add call 1") + helper;
        assert_eq!(windows(&functions)[1], [Some(16)]);
        assert_eq!(containment(&functions)[1], [true, true, false], "{helper}");
    }
}

#[test]
fn an_argument_grants_what_is_left_of_the_frame() {
    for (name, argument, expected) in [
        ("the frame pointer", "local.get 1", Some(32)),
        ("inside", "local.get 1 i32.const 24 i32.add", Some(8)),
        ("the end", "local.get 1 i32.const 32 i32.add", Some(0)),
        ("past the end", "local.get 1 i32.const 33 i32.add", None),
        ("below", "local.get 1 i32.const 1 i32.sub", None),
        ("the root's own pointer", "local.get 0", None),
        ("a constant", "i32.const 16", None),
        ("a run-time index", "local.get 1 local.get 0 i32.add", None),
    ] {
        let functions = root(&format!("{argument} call 1")) + "(func (param i32))";
        assert_eq!(windows(&functions)[1], [expected], "{name}");
    }
}

#[test]
fn a_forwarded_parameter_carries_its_window_on() {
    for (name, argument, expected) in [
        ("as it is", "local.get 0", Some(16)),
        ("further on", "local.get 0 i32.const 8 i32.add", Some(8)),
        ("at its end", "local.get 0 i32.const 16 i32.add", Some(0)),
        ("past its end", "local.get 0 i32.const 17 i32.add", None),
        ("moved back", "local.get 0 i32.const 4 i32.sub", None),
        (
            "moved out and back",
            "local.get 0 i32.const 4 i32.sub i32.const 4 i32.add",
            Some(16),
        ),
    ] {
        // Through one helper, then through a second that forwards it unchanged.
        let functions = root("local.get 1 i32.const 16 i32.add call 1")
            + &format!("(func (param i32) {argument} call 2)")
            + "(func (param i32) local.get 0 call 3) (func (param i32))";
        assert_eq!(
            windows(&functions)[1..],
            [[Some(16)], [expected], [expected]],
            "{name}"
        );
    }
}

#[test]
fn a_window_is_the_least_any_caller_grants() {
    let helper = "(func (param i32) local.get 0 i32.load drop)";
    let grants = |calls: &str| windows(&(root(calls) + helper))[1][0];
    let whole = "local.get 1 call 1 ";
    let half = "local.get 1 i32.const 16 i32.add call 1 ";
    let foreign = "local.get 0 call 1 ";
    assert_eq!(grants(&[whole, half].concat()), Some(16));
    assert_eq!(grants(&[half, whole].concat()), Some(16));
    assert_eq!(grants(&[whole, foreign].concat()), None);
    assert_eq!(grants(&[foreign, whole].concat()), None);

    // The same when the callers are different functions.
    let functions = root("local.get 1 call 1 local.get 1 call 2")
        + "(func (param i32) local.get 0 i32.const 8 i32.add call 3)
           (func (param i32) local.get 0 i32.const 20 i32.add call 3)
           (func (param i32))";
    assert_eq!(windows(&functions)[3], [Some(12)]);
}

#[test]
fn each_parameter_has_a_window_of_its_own() {
    let functions = root(
        "local.get 1 i32.const 8 i32.add i64.const 0 local.get 0 local.get 1 call 1",
    ) + "(func (param i32 i64 i32 i32) local.get 3 local.get 0 call 2) (func (param i32 i32))";
    assert_eq!(
        windows(&functions)[1..],
        [
            vec![Some(24), None, None, Some(32)],
            vec![Some(32), Some(24)],
        ]
    );
}

#[test]
fn a_parameter_past_the_64th_still_has_a_window() {
    let mut arguments = "i32.const 0 ".repeat(64);
    arguments.push_str("local.get 1 i32.const 24 i32.add");
    let helper = format!(
        "(func (param {}) local.get 64 i64.load drop local.get 64 i64.load offset=1 drop
           local.get 63 i32.load drop)",
        "i32 ".repeat(65)
    );
    let functions = root(&format!("{arguments} call 1")) + &helper;
    assert_eq!(windows(&functions)[1][64], Some(8));
    assert_eq!(containment(&functions)[1], [true, false, false]);
}

#[test]
fn the_root_and_uncalled_functions_have_no_windows() {
    let load = "local.get 0 i32.load drop";
    // The root is entered from outside as well, whatever its own calls pass.
    let recursive_root = root(&format!("{load} local.get 1 call 0"));
    assert_eq!(containment(&recursive_root), [[false]]);
    let through_a_helper =
        root(&format!("{load} local.get 1 call 1")) + "(func (param i32) local.get 0 call 0)";
    assert_eq!(windows(&through_a_helper), [[None], [Some(32)]]);

    // Function 1 is called by nobody, function 2 only by function 1, and
    // function 3 only by itself.
    let uncalled = root("")
        + &format!(
            "(func (param i32) {load} local.get 0 call 2)
             (func (param i32) {load})
             (func (param i32) {load} local.get 0 call 3)"
        );
    assert_eq!(windows(&uncalled), [[None], [None], [None], [None]]);
    assert_eq!(containment(&uncalled)[1..], [[false], [false], [false]]);

    // What an uncalled function forwards is unknown too, so it takes the window
    // from a helper the root does call.
    let shared = root("local.get 1 call 1")
        + "(func (param i32)) (func (param i32) local.get 0 call 1)";
    assert_eq!(windows(&shared), [[None], [None], [None]]);
}

#[test]
fn recursion_that_passes_its_pointer_on_keeps_the_window() {
    let functions = root("local.get 1 i32.const 8 i32.add call 1")
        + "(func (param i32) local.get 0 i64.load offset=16 drop
             local.get 0 i64.load offset=17 drop local.get 0 call 1)";
    assert_eq!(windows(&functions)[1], [Some(24)]);
    assert_eq!(containment(&functions)[1], [true, false]);
}

/// With a frame this large, lowering the window a byte per round would take
/// hours, so these return only because the rounds are capped.
#[test]
fn recursion_that_advances_its_pointer_loses_the_window_at_once() {
    let huge_frame = |calls: &str| sized_root(i32::MAX, calls);
    let load = "local.get 0 i32.load8_u drop";

    let itself = huge_frame("local.get 1 call 1")
        + &format!("(func (param i32) {load} local.get 0 i32.const 1 i32.add call 1)");
    assert_eq!(containment(&itself)[1], [false]);

    let mutual = huge_frame("local.get 1 call 1")
        + &format!(
            "(func (param i32) {load} local.get 0 i32.const 1 i32.add call 2)
             (func (param i32) {load} local.get 0 call 1)"
        );
    assert_eq!(containment(&mutual)[1..], [[false], [false]]);

    // Only what the recursion moves is given up: not the helper beside it, nor
    // the second parameter it passes on unchanged.
    let beside = huge_frame(
        "local.get 1 local.get 1 i32.const 7 i32.add call 1 local.get 1 i32.const 3 i32.add call 2",
    ) + "(func (param i32 i32) local.get 0 i32.const 1 i32.add local.get 1 call 1)
         (func (param i32))";
    let size = i32::MAX.cast_unsigned();
    assert_eq!(
        windows(&beside)[1..],
        [vec![None, Some(size - 7)], vec![Some(size - 3)]]
    );
}

#[test]
fn a_long_chain_of_helpers_settles_precisely() {
    // Each of 100 helpers takes one more byte off, so the last window is known
    // only once every one before it is. They are declared last to first and first
    // to last, since a round may visit either end first.
    const HELPERS: u32 = 100;
    let helper = |next: Option<u32>| match next {
        Some(next) => format!("(func (param i32) local.get 0 i32.const 1 i32.add call {next})"),
        None => "(func (param i32))".to_string(),
    };
    let forwards: String = (1..=HELPERS)
        .map(|at| helper((at < HELPERS).then_some(at + 1)))
        .collect();
    let backwards: String = (1..=HELPERS)
        .map(|at| helper((at > 1).then_some(at - 1)))
        .collect();
    let deepest = |first: u32, last: u32, helpers: &str| {
        windows(&(sized_root(128, &format!("local.get 1 call {first}")) + helpers))[last as usize]
            [0]
    };
    assert_eq!(deepest(1, HELPERS, &forwards), Some(29));
    assert_eq!(deepest(HELPERS, 1, &backwards), Some(29));
}
