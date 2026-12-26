//! Linking libraries whose functions have stack frames: the merged module runs
//! on one stack, and anything the linker cannot show to be safe is refused with
//! a text that says what to change.
//!
//! The programs that run keep known values in their own frame across the call
//! and return them afterwards, so a library frame placed on top of theirs shows
//! up as a wrong result and not only as a wrong index in the bytes.

use std::collections::BTreeMap;

use inf_wasmparser::{GlobalType, Parser, Payload, ValType};
use inference_wasm_linker::{
    FrameRefusal, ImportWriteSet, LinkError, LinkOptions, LinkOutput, LinkWarning,
    ProgramStackProblem, StackCharge, link_with_options,
};
use wasmtime::{Engine, Instance, Module, Store};

/// The stack a fixture declares unless it says otherwise.
const STACK: u32 = 65536;

fn wasm(wat: &str) -> Vec<u8> {
    wat::parse_str(wat).unwrap_or_else(|e| panic!("invalid WAT fixture: {e}\n{wat}"))
}

/// A module laid out as `infc` lays one out, with `stack` bytes of stack and the
/// given items.
fn infc_module(stack: u32, imports: &str, items: &str) -> Vec<u8> {
    wasm(&format!(
        "(module {imports}
           (memory (export \"memory\") 1 1)
           (global $sp (export \"__stack_pointer\") (mut i32) (i32.const {stack}))
           {items})"
    ))
}

fn library(items: &str) -> Vec<u8> {
    infc_module(STACK, "", items)
}

/// A library exporting `f(i32) -> i32` with the given function items; `$f` is
/// the export.
fn library_f(items: &str) -> Vec<u8> {
    library(&format!("(export \"f\" (func $f)) {items}"))
}

/// The prologue of a frame of `size` bytes, into local `$fp`.
fn enter(size: u32) -> String {
    format!("global.get $sp i32.const {size} i32.sub local.tee $fp global.set $sp")
}

/// The epilogue of a frame of `size` bytes.
fn leave(size: u32) -> String {
    format!("local.get $fp i32.const {size} i32.add global.set $sp")
}

/// A program that keeps `0x11111111` and `0x22222222` in its frame, calls
/// `lib::f` with `arg`, and returns `f`'s result, or `-1` when either value
/// changed.
fn guarded_program(stack: u32) -> Vec<u8> {
    infc_module(
        stack,
        "(import \"lib\" \"f\" (func $f (param i32) (result i32)))",
        &format!(
            "(func $run (export \"run\") (param i32) (result i32) (local $fp i32) (local $r i32)
               {} local.get $fp i32.const 0x11111111 i32.store
               local.get $fp i32.const 0x22222222 i32.store offset=12
               local.get 0 call $f local.set $r
               local.get $fp i32.load i32.const 0x11111111 i32.eq
               local.get $fp i32.load offset=12 i32.const 0x22222222 i32.eq
               i32.and i32.eqz if i32.const -1 local.set $r end
               local.get $r {})",
            enter(16),
            leave(16),
        ),
    )
}

/// A library function that overwrites its whole 16-byte frame and returns its
/// argument plus one, read back from the frame.
fn scribbling_library() -> Vec<u8> {
    library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32) (local $r i32)
           {} local.get $fp i64.const -1 i64.store
           local.get $fp i64.const -1 i64.store offset=8
           local.get $fp local.get 0 i32.const 1 i32.add i32.store offset=4
           local.get $fp i32.load offset=4 local.set $r
           local.get $r {})",
        enter(16),
        leave(16),
    ))
}

fn link_with(
    main: &[u8],
    externals: &[(&str, &[u8])],
    options: &LinkOptions,
) -> Result<LinkOutput, LinkError> {
    link_with_options(main, externals, None, options)
}

fn link(main: &[u8], externals: &[(&str, &[u8])]) -> Result<LinkOutput, LinkError> {
    link_with(main, externals, &LinkOptions::default())
}

/// Links [`guarded_program`] with `lib`, which must be refused.
fn refusal(lib: &[u8]) -> LinkError {
    link(&guarded_program(STACK), &[("lib", lib)]).expect_err("the link must be refused")
}

fn run(module: &[u8], arg: i32) -> wasmtime::Result<i32> {
    let engine = Engine::default();
    let module = Module::new(&engine, module)?;
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[])?;
    instance
        .get_typed_func::<i32, i32>(&mut store, "run")?
        .call(&mut store, arg)
}

/// The types of the module's globals, in index order.
fn globals(module: &[u8]) -> Vec<GlobalType> {
    Parser::new(0)
        .parse_all(module)
        .filter_map(|payload| match payload.expect("a valid module") {
            Payload::GlobalSection(section) => Some(
                section
                    .into_iter()
                    .map(|global| global.expect("a valid global").ty)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

fn export_names(module: &[u8]) -> Vec<String> {
    Parser::new(0)
        .parse_all(module)
        .filter_map(|payload| match payload.expect("a valid module") {
            Payload::ExportSection(section) => Some(
                section
                    .into_iter()
                    .map(|export| export.expect("a valid export").name.to_string())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

// ---------------------------------------------------------------------------
// Links that run.
// ---------------------------------------------------------------------------

#[test]
fn a_library_frame_does_not_overlap_the_programs() {
    let linked = link(&guarded_program(STACK), &[("lib", &scribbling_library())]).expect("links");
    assert_eq!(linked.warnings, [], "its accesses stay in its own frame");
    assert_eq!(globals(&linked.wasm).len(), 1, "one stack pointer");
    for arg in [0, 41, -2] {
        assert_eq!(run(&linked.wasm, arg).expect("no trap"), arg.wrapping_add(1));
    }
}

#[test]
fn two_libraries_share_the_programs_pointer_in_either_order() {
    let main = infc_module(
        STACK,
        "(import \"a\" \"f\" (func $f (param i32) (result i32)))
         (import \"b\" \"f\" (func $g (param i32) (result i32)))",
        &format!(
            "(func (export \"run\") (param i32) (result i32) (local $fp i32) (local $r i32)
               {} local.get $fp i32.const 100 i32.store offset=8
               local.get 0 call $f call $g local.get $fp i32.load offset=8 i32.add local.set $r
               local.get $r {})",
            enter(16),
            leave(16),
        ),
    );
    let lib = scribbling_library();
    let first = link(&main, &[("a", &lib), ("b", &lib)]).expect("links").wasm;
    let second = link(&main, &[("b", &lib), ("a", &lib)]).expect("links").wasm;
    for module in [&first, &second] {
        assert_eq!(globals(module).len(), 1);
        assert_eq!(run(module, 5).expect("no trap"), 107);
    }
}

#[test]
fn a_frame_is_passed_down_a_chain_of_library_functions() {
    // `$f` fills an array in its frame through two helpers, the second of which
    // gets a pointer moved by a constant and has a frame of its own.
    let lib = library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32) (local $r i32)
           {enter} local.get $fp local.get 0 call $fill
           local.get $fp i32.load local.get $fp i32.load offset=12 i32.add local.set $r
           local.get $r {leave})
         (func $fill (param i32 i32) (local $fp i32)
           {enter} local.get $fp i64.const -1 i64.store
           local.get 0 local.get 1 i32.store
           local.get 0 i32.const 8 i32.add local.get 1 call $last
           {leave})
         (func $last (param i32 i32) local.get 0 local.get 1 i32.store offset=4)",
        enter = enter(16),
        leave = leave(16),
    ));
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links");
    assert_eq!(linked.warnings, []);
    assert_eq!(run(&linked.wasm, 21).expect("no trap"), 42);
}

#[test]
fn every_way_out_of_a_library_function_gives_the_stack_back() {
    // A return inside a loop, one from each arm of an `if`, and the final end.
    let lib = library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32) (local $i i32)
           {enter} local.get $fp local.get 0 i32.store
           block loop
             local.get $i i32.const 10 i32.ge_u br_if 1
             local.get $i local.get 0 i32.eq if local.get $fp i32.load {leave} return end
             local.get $i i32.const 1 i32.add local.set $i br 0
           end end
           local.get 0 i32.const 20 i32.lt_u
           if i32.const 100 {leave} return
           else local.get 0 i32.const 30 i32.lt_u if i32.const 200 {leave} return end end
           i32.const 300 {leave})",
        enter = enter(16),
        leave = leave(16),
    ));
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links");
    for (arg, want) in [(0, 0), (9, 9), (10, 100), (20, 200), (30, 300)] {
        assert_eq!(run(&linked.wasm, arg).expect("no trap"), want);
    }
}

#[test]
fn a_program_without_memory_gets_the_librarys_stack() {
    let main = wasm(
        "(module (import \"lib\" \"f\" (func $f (param i32) (result i32)))
           (global $calls (mut i32) (i32.const 7))
           (func (export \"run\") (param i32) (result i32)
             global.get $calls local.get 0 call $f i32.add))",
    );
    let linked = link(&main, &[("lib", &scribbling_library())]).expect("links");
    let pointer = GlobalType {
        content_type: ValType::I32,
        mutable: true,
        shared: false,
    };
    assert_eq!(globals(&linked.wasm), [pointer, pointer]);
    assert_eq!(export_names(&linked.wasm), ["run", "__stack_pointer"]);
    assert_eq!(run(&linked.wasm, 5).expect("no trap"), 13);
}

/// The output of a link is a library like any other, also when the linker is the
/// one that gave it a stack.
#[test]
fn a_linked_library_that_got_its_stack_from_another_links_again() {
    let middle = wasm(
        "(module (import \"inner\" \"f\" (func $g (param i32) (result i32)))
           (func (export \"f\") (param i32) (result i32)
             local.get 0 call $g i32.const 10 i32.add))",
    );
    let lib = link(&middle, &[("inner", &scribbling_library())]).expect("links").wasm;
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links again");
    assert_eq!(globals(&linked.wasm).len(), 1, "one stack, the program's");
    assert_eq!(run(&linked.wasm, 5).expect("no trap"), 16);
}

/// An export name is unique, so the program's own use of this one stays and the
/// pointer the linker adds goes without.
#[test]
fn an_added_pointer_does_not_take_a_name_the_program_exports() {
    for taken in [
        "(func (export \"__stack_pointer\"))",
        "(global (export \"__stack_pointer\") i32 (i32.const 1))",
    ] {
        let main = wasm(&format!(
            "(module (import \"lib\" \"f\" (func $f (param i32) (result i32))) {taken}
               (func (export \"run\") (param i32) (result i32) local.get 0 call $f))"
        ));
        let linked = link(&main, &[("lib", &scribbling_library())]).expect("links");
        assert_eq!(export_names(&linked.wasm), ["__stack_pointer", "run"]);
        assert_eq!(run(&linked.wasm, 5).expect("no trap"), 6);
    }
}

#[test]
fn a_program_without_memory_gets_the_largest_of_the_libraries_stacks() {
    let main = wasm(
        "(module (import \"small\" \"f\" (func $f (param i32) (result i32)))
           (import \"large\" \"f\" (func $g (param i32) (result i32)))
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f call $g))",
    );
    // `large` needs more than `small`'s whole stack.
    let small = infc_module(
        16,
        "",
        &format!(
            "(func (export \"f\") (param i32) (result i32) (local $fp i32)
               {} local.get $fp local.get 0 i32.store local.get 0 {})",
            enter(16),
            leave(16)
        ),
    );
    let large = infc_module(
        1024,
        "",
        &format!(
            "(func (export \"f\") (param i32) (result i32) (local $fp i32)
               {} local.get $fp local.get 0 i32.store local.get 0 {})",
            enter(1024),
            leave(1024)
        ),
    );
    let first = link(&main, &[("small", &small), ("large", &large)]).expect("links");
    let second = link(&main, &[("large", &large), ("small", &small)]).expect("links");
    for linked in [first, second] {
        assert_eq!(run(&linked.wasm, 9).expect("no trap"), 9);
    }
}

#[test]
fn a_stack_outside_the_librarys_memory_is_not_shared() {
    // Taking `b`'s pointer over would put `a`'s frame out of bounds. As `b` stores
    // nothing in its frame, its pointer is a counter it leaves as it was.
    let main = wasm(
        "(module (import \"a\" \"f\" (func $f (param i32) (result i32)))
           (import \"b\" \"f\" (func $g (param i32) (result i32)))
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f call $g))",
    );
    for memory in ["", "(memory 1 1)"] {
        let b = wasm(&format!(
            "(module {memory}
               (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 1048576))
               (func (export \"f\") (param i32) (result i32) (local $fp i32)
                 {} local.get 0 {}))",
            enter(16),
            leave(16)
        ));
        let linked = link(&main, &[("a", &scribbling_library()), ("b", &b)]).expect("links");
        assert_eq!(run(&linked.wasm, 7).expect("no trap"), 8, "{memory}");
    }
}

#[test]
fn a_frame_nothing_touches_still_needs_its_librarys_memory() {
    // The shared pointer starts at the end of `b`'s 16 pages, so the memory must
    // have them, although no instruction of `b` touches memory. `a` allows one.
    let main = wasm(
        "(module (import \"a\" \"f\" (func $f (param i32) (result i32)))
           (import \"b\" \"f\" (func $g (param i32) (result i32)))
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f call $g))",
    );
    let b = |memory: &str| {
        wasm(&format!(
            "(module (memory {memory})
               (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 1048576))
               (func (export \"f\") (param i32) (result i32) (local $fp i32)
                 {} local.get 0 {}))",
            enter(16),
            leave(16)
        ))
    };
    let error = link(&main, &[("a", &scribbling_library()), ("b", &b("16 16"))])
        .expect_err("no memory fits both");
    assert!(matches!(error, LinkError::IncompatibleMemory { .. }), "{error:?}");

    let unbounded = wasm(&format!(
        "(module (memory 1) (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 65536))
           (export \"f\" (func $f)) {})",
        framed_f("local.get $fp i32.const 1 i32.store")
    ));
    let linked = link(&main, &[("a", &unbounded), ("b", &b("16"))]).expect("links");
    assert_eq!(run(&linked.wasm, 7).expect("no trap"), 0);
}

#[test]
fn a_frame_at_address_zero_does_not_trap() {
    // The program's 16 bytes and the library's 16 are the whole stack, so the
    // library's frame starts at address 0, and an address 4 below it wraps.
    let store = |address: &str| {
        library_f(&framed_f(&format!("local.get $fp {address}")))
    };
    let linked = link(
        &guarded_program(32),
        &[("lib", &store("i32.const 1 i32.store"))],
    )
    .expect("exactly fits");
    run(&linked.wasm, 1).expect("no trap");

    let below = store("i32.const 4 i32.sub i64.const 1 i64.store offset=8");
    assert_frame_refused(
        &below,
        "f",
        FrameRefusal::OutsideFrame,
        &outside_frame("f"),
    );
}

#[test]
fn a_librarys_other_globals_stay_its_own() {
    // The counter sits below the pointer, so the two move by different amounts.
    let lib = wasm(&format!(
        "(module (memory 1 1)
           (global $count (mut i32) (i32.const 10))
           (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 65536))
           (func (export \"f\") (param i32) (result i32) (local $fp i32)
             {} local.get $fp i32.const -1 i32.store
             global.get $count local.get 0 i32.add global.set $count
             global.get $count {}))",
        enter(16),
        leave(16)
    ));
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links");
    assert_eq!(globals(&linked.wasm).len(), 2);
    assert_eq!(run(&linked.wasm, 5).expect("no trap"), 15);
}

#[test]
fn a_library_may_use_its_frame_and_the_programs_memory() {
    // Tier B: it stores through the pointer it is given as well.
    let main = infc_module(
        STACK,
        "(import \"lib\" \"f\" (func $f (param i32) (result i32)))",
        &format!(
            "(func (export \"run\") (param i32) (result i32) (local $fp i32) (local $r i32)
               {} local.get $fp call $f local.get $fp i32.load offset=4 i32.add local.set $r
               local.get $r {})",
            enter(16),
            leave(16),
        ),
    );
    let lib = library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32)
           {} local.get $fp i64.const -1 i64.store
           local.get 0 i32.const 30 i32.store offset=4
           i32.const 12 {})",
        enter(16),
        leave(16),
    ));
    let linked = link(&main, &[("lib", &lib)]).expect("links");
    assert_eq!(run(&linked.wasm, 0).expect("no trap"), 42);
}

#[test]
fn only_a_library_that_reaches_the_programs_memory_is_warned_about() {
    let main = wasm(
        "(module (import \"lib\" \"f\" (func $f (param i32) (result i32)))
           (memory 2 2) (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 65536))
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f))",
    );
    let own = link(&main, &[("lib", &scribbling_library())]).expect("links");
    assert_eq!(own.warnings, []);
    let sized = library_f(&framed_f("memory.size drop"));
    let through_parameter = library_f(&framed_f("local.get 0 i32.const 1 i32.store"));
    for lib in [sized, through_parameter] {
        let linked = link(&main, &[("lib", &lib)]).expect("links");
        assert_eq!(
            linked.warnings,
            [LinkWarning::TierBInMultiPageMemory { fields: vec!["f".to_string()], pages: 2 }]
        );
    }
}

#[test]
fn a_store_into_the_librarys_own_frame_needs_no_mut() {
    let declare = |mut_params| {
        [ImportWriteSet {
            module: "lib".to_string(),
            field: "f".to_string(),
            mut_params,
            param_names: vec![Some("p".to_string())],
            // `p` stands for a four-byte array, which the store through it fits.
            param_regions: vec![Some(4)],
        }]
    };
    let options = LinkOptions::default();
    let main = guarded_program(STACK);
    let own = scribbling_library();
    link_with_options(&main, &[("lib", &own)], Some(&declare(vec![])), &options)
        .expect("its only stores are into its own frame");

    let through_p = library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32)
           {} local.get $fp i32.const 1 i32.store local.get 0 i32.const 1 i32.store
           i32.const 0 {})",
        enter(16),
        leave(16)
    ));
    let error = link_with_options(
        &main,
        &[("lib", &through_p)],
        Some(&declare(vec![])),
        &options,
    )
    .expect_err("a store through the parameter needs `mut`");
    assert!(
        matches!(&error, LinkError::UndeclaredExternWrite { param_index: 0, .. }),
        "{error:?}"
    );
    link_with_options(&main, &[("lib", &through_p)], Some(&declare(vec![0])), &options)
        .expect("declared");
}

// ---------------------------------------------------------------------------
// Frames the linker cannot check.
// ---------------------------------------------------------------------------

#[track_caller]
fn assert_frame_refused(lib: &[u8], function: &str, reason: FrameRefusal, text: &str) {
    let error = refusal(lib);
    assert_eq!(
        error,
        LinkError::LibraryFrameRefused {
            module: "lib".to_string(),
            field: "f".to_string(),
            function: function.to_string(),
            reason,
        }
    );
    assert_eq!(
        error.to_string(),
        format!("linked function `lib::f` cannot be merged: {text}")
    );
}

const NOT_CANONICAL: &str = "does not handle `__stack_pointer` the way `infc` does, so the linker \
     cannot show the program's own frames survive the call. Rebuild the library from source with \
     `infc`, without `[build.wasm-opt]`";

/// The text for an address computed at run time in `function`.
fn run_time_address(function: &str) -> String {
    format!(
        "`{function}` accesses its stack frame at an address computed at run time, and the linker \
         can only prove a constant position stays inside the frame. In the library, index local \
         arrays with literals, or have the caller pass the array as a parameter; or compile the \
         library's source as part of this program"
    )
}

fn outside_frame(function: &str) -> String {
    format!(
        "`{function}` accesses memory outside the stack frame its pointer points into, which \
         `infc` never emits. Rebuild the library from source with `infc`, without \
         `[build.wasm-opt]`"
    )
}

/// `$f(i32) -> i32` with a 16-byte frame around `body`.
fn framed_f(body: &str) -> String {
    format!(
        "(func $f (param i32) (result i32) (local $fp i32) {} {body} i32.const 0 {})",
        enter(16),
        leave(16)
    )
}

#[test]
fn an_index_known_only_at_run_time_is_refused() {
    let indexed = "local.get $fp local.get 0 i32.const 2 i32.shl i32.add i32.const 1 i32.store";
    assert_frame_refused(
        &library_f(&framed_f(indexed)),
        "f",
        FrameRefusal::RunTimeAddress,
        &run_time_address("f"),
    );

    // The caller computes the address; the callee only uses it.
    let passed_on = format!(
        "{} (func $store (param i32) local.get 0 i32.const 1 i32.store)",
        framed_f("local.get $fp local.get 0 i32.add call $store")
    );
    assert_frame_refused(
        &library_f(&passed_on),
        "f",
        FrameRefusal::RunTimeAddress,
        &run_time_address("f"),
    );

    // The callee computes it, from a pointer into its caller's frame.
    let computed_below = format!(
        "{} (func $store (param i32 i32) local.get 0 local.get 1 i32.add i32.const 1 i32.store)",
        framed_f("local.get $fp local.get 0 call $store")
    );
    assert_frame_refused(
        &library_f(&computed_below),
        "store",
        FrameRefusal::RunTimeAddress,
        &run_time_address("store"),
    );
}

#[test]
fn a_frame_zeroed_by_a_loop_is_refused() {
    let zeroed = |size: u32| {
        library_f(&format!(
            "(func $f (param i32) (result i32) (local $fp i32) (local $i i32)
               {} loop local.get $fp local.get $i i32.add i64.const 0 i64.store
               local.get $i i32.const 8 i32.add local.tee $i i32.const {size} i32.lt_u br_if 0 end
               i32.const 0 {})",
            enter(size),
            leave(size)
        ))
    };
    assert_frame_refused(
        &zeroed(144),
        "f",
        FrameRefusal::LargeFrame { bytes: 144 },
        "`f` has a 144-byte stack frame. Without bulk memory, a frame above 128 bytes is zeroed \
         by a loop, which the linker cannot prove stays inside the frame. Make its local arrays \
         and structs smaller, or compile the library's source as part of this program",
    );
    // The same loop in a frame `infc` zeroes store by store is the source's own.
    assert_frame_refused(
        &zeroed(128),
        "f",
        FrameRefusal::RunTimeAddress,
        &run_time_address("f"),
    );
}

#[test]
fn a_large_frame_zeroed_by_memory_fill_links() {
    let body = |after: &str| {
        library_f(&format!(
            "(func $f (param i32) (result i32) (local $fp i32) (local $r i32)
               {} local.get $fp i32.const 0 i32.const 256 memory.fill {after}
               local.get $fp local.get 0 i32.store offset=252
               local.get $fp i32.load offset=252 local.set $r
               local.get $r {})",
            enter(256),
            leave(256)
        ))
    };
    let linked = link(&guarded_program(STACK), &[("lib", &body(""))]).expect("links");
    assert_eq!(run(&linked.wasm, 17).expect("no trap"), 17);
    // With the fill proved, a refused address is the source's own indexing.
    assert_frame_refused(
        &body("local.get $fp local.get 0 i32.add i32.const 1 i32.store"),
        "f",
        FrameRefusal::RunTimeAddress,
        &run_time_address("f"),
    );
}

#[test]
fn a_function_that_handles_the_stack_pointer_its_own_way_is_refused() {
    let enter16 = enter(16);
    let leave16 = leave(16);
    for (what, body) in [
        ("sets the pointer, and touches no memory", "local.get 0 global.set $sp i32.const 0".to_string()),
        ("returns the pointer, and touches no memory", "global.get $sp".to_string()),
        ("leaves without the epilogue", format!("{enter16} local.get 0")),
        (
            "leaves one of two exits without the epilogue",
            format!("{enter16} local.get 0 if local.get 0 return end local.get 0 {leave16}"),
        ),
        ("gives back fewer bytes than it took", format!("{enter16} local.get 0 {}", leave(8))),
        (
            "loads before the prologue",
            format!("local.get 0 i32.load drop {enter16} local.get 0 {leave16}"),
        ),
        (
            "calls before the prologue",
            format!("i32.const 0 call $g drop {enter16} local.get 0 {leave16}"),
        ),
        (
            "enters inside a block",
            format!("block {enter16} end local.get 0 {leave16}"),
        ),
        (
            "enters twice",
            format!("{enter16} {enter16} local.get 0 {leave16}"),
        ),
        (
            "writes the frame pointer again",
            format!("{enter16} local.get 0 local.set $fp local.get 0 {leave16}"),
        ),
        (
            "branches past the epilogue",
            format!("{enter16} local.get 0 local.get 0 br_if 0 drop local.get 0 {leave16}"),
        ),
        (
            "branches past the epilogue through a table",
            format!("{enter16} local.get 0 local.get 0 br_table 0 0"),
        ),
    ] {
        let lib = library_f(&format!(
            "(func $f (param i32) (result i32) (local $fp i32) {body})
             (func $g (param i32) (result i32) local.get 0)"
        ));
        let error = refusal(&lib);
        assert_eq!(
            error.to_string(),
            format!("linked function `lib::f` cannot be merged: `f` {NOT_CANONICAL}"),
            "{what}"
        );
    }
}

#[test]
fn an_unbalanced_helper_is_named() {
    let lib = library_f(&format!(
        "(func $f (param i32) (result i32) call $helper local.get 0)
         (func $helper (local $fp i32) {})",
        enter(16)
    ));
    assert_frame_refused(
        &lib,
        "helper",
        FrameRefusal::NotCanonical,
        &format!("`helper` {NOT_CANONICAL}"),
    );
}

#[test]
fn a_parameter_with_two_kinds_of_pointer_is_refused() {
    let lib = library_f(&format!(
        "{} (func $store (param i32) local.get 0 i32.const 1 i32.store)",
        framed_f("local.get $fp call $store local.get 0 call $store")
    ));
    assert_frame_refused(
        &lib,
        "store",
        FrameRefusal::MixedPointer,
        "`store` receives a pointer to the library's own frame from one caller and a pointer from \
         this program from another, and the linker proves only one kind per parameter. Give the \
         two callers separate functions",
    );
}

#[test]
fn an_access_outside_its_frame_is_refused() {
    let helper = "(func $store (param i32) local.get 0 i64.const 1 i64.store offset=16)";
    for (what, items, function) in [
        ("below", framed_f("local.get $fp i32.const 4 i32.sub i32.const 1 i32.store"), "f"),
        ("past the end", framed_f("local.get $fp i32.const 1 i32.store offset=16"), "f"),
        ("across the end", framed_f("local.get $fp i64.const 1 i64.store offset=12"), "f"),
        (
            "past the window a callee gets",
            format!("{} {helper}", framed_f("local.get $fp call $store")),
            "store",
        ),
        (
            "through a pointer moved below the frame",
            format!(
                "{} (func $store (param i32) local.get 0 i32.const 1 i32.store offset=4)",
                framed_f("local.get $fp i32.const 4 i32.sub call $store")
            ),
            "store",
        ),
        (
            "through a pointer moved towards the end",
            format!(
                "{} (func $store (param i32) local.get 0 i64.const 1 i64.store offset=4)",
                framed_f("local.get $fp i32.const 8 i32.add call $store")
            ),
            "store",
        ),
        (
            "through a pointer moved on every recursive call",
            format!(
                "{} (func $store (param i32) local.get 0 i32.const 1 i32.store
                     local.get 0 i32.const 4 i32.add call $store)",
                framed_f("local.get $fp call $store")
            ),
            "store",
        ),
    ] {
        let error = refusal(&library_f(&items));
        assert_eq!(
            error.to_string(),
            format!(
                "linked function `lib::f` cannot be merged: {}",
                outside_frame(function)
            ),
            "{what}"
        );
    }
}

#[test]
fn a_bulk_copy_between_a_frame_and_the_program_is_refused() {
    let copy = |size: u32, bytes: u32, into_frame: bool| {
        let ends = if into_frame {
            "local.get $fp local.get 0"
        } else {
            "local.get 0 local.get $fp"
        };
        library_f(&format!(
            "(func $f (param i32) (result i32) (local $fp i32)
               {} {ends} i32.const {bytes} memory.copy i32.const 0 {})",
            enter(size),
            leave(size)
        ))
    };
    for into_frame in [true, false] {
        assert_frame_refused(
            &copy(128, 128, into_frame),
            "f",
            FrameRefusal::BulkCopy { exceeds_unrolled_copy: false },
            "`f` copies a struct or array between its stack frame and a pointer from this program \
             with `memory.copy`, which the linker cannot check. Rebuild the library without \
             `bulk-memory`, or compile its source as part of this program",
        );
        assert_frame_refused(
            &copy(144, 136, into_frame),
            "f",
            FrameRefusal::BulkCopy { exceeds_unrolled_copy: true },
            "`f` copies a struct or array between its stack frame and a pointer from this program \
             with `memory.copy`, which the linker cannot check. Compile the library's source as \
             part of this program",
        );
    }
}

#[test]
fn a_bulk_copy_inside_the_frame_links() {
    let lib = library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32) (local $r i32)
           {} local.get $fp local.get 0 i32.store
           local.get $fp i32.const 8 i32.add local.get $fp i32.const 8 memory.copy
           local.get $fp i32.load offset=8 local.set $r
           local.get $r {})",
        enter(16),
        leave(16)
    ));
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links");
    assert_eq!(run(&linked.wasm, 77).expect("no trap"), 77);
}

#[test]
fn a_library_without_an_exported_pointer_gets_the_general_refusal() {
    let lib = wasm(&format!(
        "(module (memory 1 1) (global $sp (mut i32) (i32.const 65536))
           (export \"f\" (func $f)) {})",
        framed_f("local.get $fp i32.const 1 i32.store")
    ));
    assert!(matches!(
        refusal(&lib),
        LinkError::RequiresRelocatableBuild { .. }
    ));
}

#[test]
fn an_address_no_frame_is_behind_keeps_the_general_refusal() {
    for body in [
        "i32.const 1024 i32.const 1 i32.store",
        "local.get 0 i32.const 4 i32.mul i32.const 1 i32.store",
    ] {
        let error = refusal(&library_f(&framed_f(body)));
        assert!(
            matches!(&error, LinkError::RequiresRelocatableBuild { field, .. } if field == "f"),
            "{error:?}"
        );
    }
}

#[test]
fn an_unused_library_pointer_changes_nothing() {
    let sum = "(export \"f\" (func $f)) (func $f (param i32) (result i32) local.get 0)";
    let linked = link(&guarded_program(STACK), &[("lib", &library(sum))]).expect("links");
    assert_eq!(globals(&linked.wasm).len(), 1);
    // A program that could not take a frame links too, since it gets none.
    let main = wasm(
        "(module (import \"lib\" \"f\" (func $f (param i32) (result i32))) (memory 1 1)
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f))",
    );
    let linked = link(&main, &[("lib", &library(sum))]).expect("links");
    assert_eq!(globals(&linked.wasm), []);
}

#[test]
fn a_library_global_beside_an_unused_pointer_keeps_its_own_cell() {
    let lib = library(
        "(global $count (mut i32) (i32.const 5)) (export \"f\" (func $f))
         (func $f (param i32) (result i32)
           global.get $count i32.const 1 i32.add global.set $count
           local.get 0 global.get $count i32.add)",
    );
    // The program has its own pointer at the index the library's had.
    let linked = link(&guarded_program(STACK), &[("lib", &lib)]).expect("links");
    assert_eq!(globals(&linked.wasm).len(), 2);
    assert_eq!(run(&linked.wasm, 77).expect("no trap"), 83);
    // Without one, the library's counter moves down to index 0.
    let main = wasm(
        "(module (import \"lib\" \"f\" (func $f (param i32) (result i32)))
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f))",
    );
    let linked = link(&main, &[("lib", &lib)]).expect("links");
    assert_eq!(globals(&linked.wasm).len(), 1);
    assert_eq!(run(&linked.wasm, 77).expect("no trap"), 83);
}

// ---------------------------------------------------------------------------
// Programs whose stack cannot take a library's frames.
// ---------------------------------------------------------------------------

#[test]
fn a_program_with_a_memory_and_no_pointer_is_refused() {
    let main = wasm(
        "(module (import \"b\" \"f\" (func $f (param i32) (result i32)))
           (import \"a\" \"f\" (func $g (param i32) (result i32)))
           (memory 1 1)
           (func (export \"run\") (param i32) (result i32) local.get 0 call $f call $g))",
    );
    let lib = scribbling_library();
    let first = link(&main, &[("a", &lib), ("b", &lib)]).expect_err("refused");
    let second = link(&main, &[("b", &lib), ("a", &lib)]).expect_err("refused");
    assert_eq!(first, second, "the library named does not depend on the order");
    assert_eq!(
        first,
        LinkError::ProgramStackUnsupported(ProgramStackProblem::NoStackPointer {
            module: "a".to_string(),
            field: "f".to_string(),
        })
    );
    assert_eq!(
        first.to_string(),
        "cannot place the stack frames of `a::f`: the program declares a memory but exports no \
         `__stack_pointer` inside it, so the linker cannot tell which addresses are free. Build \
         the program with `infc`"
    );
}

#[test]
fn a_program_with_an_unmeasurable_frame_is_refused() {
    let main = infc_module(
        STACK,
        "(import \"lib\" \"f\" (func $f (param i32) (result i32)))",
        "(func $odd (export \"run\") (param i32) (result i32)
           local.get 0 global.set $sp local.get 0 call $f)",
    );
    let error = link(&main, &[("lib", &scribbling_library())]).expect_err("refused");
    assert_eq!(
        error,
        LinkError::ProgramStackUnsupported(ProgramStackProblem::NotCanonical {
            function: "odd".to_string(),
        })
    );
    assert_eq!(
        error.to_string(),
        "cannot measure the program's stack: `odd` changes `__stack_pointer` in a form `infc` does \
         not emit. If `infc` built this module, please report it as a compiler bug"
    );
}

// ---------------------------------------------------------------------------
// The stack budget.
// ---------------------------------------------------------------------------

#[test]
fn a_chain_that_exactly_fills_the_stack_links_and_one_frame_more_does_not() {
    // The program's frame and the library's are 16 bytes each.
    let lib = scribbling_library();
    let linked = link(&guarded_program(32), &[("lib", &lib)]).expect("32 bytes are enough");
    assert_eq!(run(&linked.wasm, 1).expect("no trap"), 2);

    let error = link(&guarded_program(16), &[("lib", &lib)]).expect_err("refused");
    let frame = |name: &str| StackCharge::Function {
        name: name.to_string(),
        bytes: 16,
    };
    assert_eq!(
        error,
        LinkError::StackBudgetExceeded {
            chain: vec![frame("run"), frame("lib::f")],
            needed: 32,
            available: 16,
        }
    );
    assert_eq!(
        error.to_string(),
        "the linked program's deepest call chain, `run` (16 bytes) -> `lib::f` (16 bytes), needs \
         32 bytes of stack, 16 more than the 16 it has; frames inside linked libraries count, \
         which analysis rule A036 cannot see"
    );
}

#[test]
fn what_an_exports_caller_has_taken_is_charged() {
    let lib = scribbling_library();
    let reserving = |name: &str, bytes| LinkOptions {
        entry_stack_reserves: BTreeMap::from([(name.to_string(), bytes)]),
        ..LinkOptions::default()
    };
    let externals: &[(&str, &[u8])] = &[("lib", &lib)];
    link_with(&guarded_program(48), externals, &reserving("run", 16)).expect("exactly fits");
    link_with(&guarded_program(32), externals, &reserving("absent", 16)).expect("no such export");
    let error = link_with(&guarded_program(32), externals, &reserving("run", 16))
        .expect_err("refused");
    assert_eq!(
        error.to_string(),
        "the linked program's deepest call chain, the caller of `run` (16 bytes) -> `run` (16 \
         bytes) -> `lib::f` (16 bytes), needs 48 bytes of stack, 16 more than the 32 it has; \
         frames inside linked libraries count, which analysis rule A036 cannot see"
    );
}

#[test]
fn recursion_that_uses_stack_is_refused() {
    let recursive = |calls: &str, rest: &str| {
        library_f(&format!(
            "(func $f (param i32) (result i32) (local $fp i32) (local $r i32)
               {} local.get $fp i32.const 1 i32.store
               local.get 0 if local.get 0 call {calls} local.set $r end
               local.get $r {}) {rest}",
            enter(16),
            leave(16)
        ))
    };
    let error = refusal(&recursive("$f", ""));
    assert_eq!(
        error,
        LinkError::StackUnbounded {
            cycle: vec!["lib::f".to_string()],
        }
    );
    assert_eq!(
        error.to_string(),
        "cannot bound the linked program's stack: `lib::f` is recursive and uses stack; rewrite it \
         as a loop"
    );

    let error = refusal(&recursive(
        "$g",
        "(func $g (param i32) (result i32) local.get 0 i32.const 1 i32.sub call $f)",
    ));
    assert_eq!(
        error.to_string(),
        "cannot bound the linked program's stack: `lib::f` -> `lib::#g` -> `lib::f` is recursive and \
         uses stack; rewrite it as a loop"
    );
}

#[test]
fn nothing_is_measured_when_no_library_uses_the_stack() {
    // The program's own frame does not fit, and saying so is not the linker's
    // business.
    let lib = library("(func (export \"f\") (param i32) (result i32) local.get 0)");
    link(&guarded_program(0), &[("lib", &lib)]).expect("links");
}

// ---------------------------------------------------------------------------
// Frames beside a declared region
// ---------------------------------------------------------------------------

/// A declaration of `lib::f(p)` whose parameter grants `bytes` bytes, or none.
fn declared_over(bytes: Option<u32>) -> [ImportWriteSet; 1] {
    [ImportWriteSet {
        module: "lib".to_string(),
        field: "f".to_string(),
        mut_params: vec![0],
        param_names: vec![Some("p".to_string())],
        param_regions: vec![bytes],
    }]
}

/// `f(p)`: spills to its own frame, then stores four bytes at `p + at`.
fn frame_then_store_at(at: u32) -> Vec<u8> {
    library_f(&format!(
        "(func $f (param i32) (result i32) (local $fp i32)
           {} local.get $fp i64.const -1 i64.store offset=8
           local.get 0 i32.const 7 i32.store offset={at}
           i32.const 0 {})",
        enter(16),
        leave(16)
    ))
}

#[test]
fn a_frame_does_not_excuse_a_store_past_the_declared_bytes() {
    let main = guarded_program(STACK);
    let options = LinkOptions::default();
    let link = |lib: &[u8], bytes| {
        link_with_options(
            &main,
            &[("lib", lib)],
            Some(&declared_over(bytes)),
            &options,
        )
    };

    // The frame store is the library's own business and the store through `p`
    // fits its eight bytes.
    link(&frame_then_store_at(4), Some(8)).expect("both stores are accounted for");

    // The same body one element further is outside the declaration, frame or
    // no frame.
    let error = link(&frame_then_store_at(8), Some(8)).expect_err("bytes 8..12 of 8");
    assert!(
        matches!(&error, LinkError::ExternEscapesDeclaredRegion { field, .. } if field == "f"),
        "{error:?}"
    );

    // And a scalar grants nothing, however the body treats its own stack.
    link(&frame_then_store_at(0), None).expect_err("a scalar parameter grants no memory");
}

#[test]
fn a_frame_address_handed_to_a_helper_is_not_held_to_a_declaration() {
    // `$f` passes its frame to `$fill`, which stores through its parameter.
    // Seen from `$fill` alone that is a store through an address of unknown
    // size; it is the frame proof that vouches for it, at every call site.
    let lib = library_f(&format!(
        "(func $fill (param i32) local.get 0 i64.const 1 i64.store offset=8)
         (func $f (param i32) (result i32) (local $fp i32)
           {} local.get $fp call $fill
           local.get 0 i32.const 7 i32.store
           i32.const 0 {})",
        enter(16),
        leave(16)
    ));
    let main = guarded_program(STACK);
    link_with_options(
        &main,
        &[("lib", &lib)],
        Some(&declared_over(Some(4))),
        &LinkOptions::default(),
    )
    .expect("the helper's store lies in the caller's frame");

    // Handed the caller's pointer as well, the helper's parameter is a frame
    // at one call site and the program's memory at the other, which the frame
    // proof refuses before any declaration is consulted.
    let lib = library_f(&format!(
        "(func $fill (param i32) local.get 0 i64.const 1 i64.store offset=8)
         (func $f (param i32) (result i32) (local $fp i32)
           {} local.get $fp call $fill
           local.get 0 call $fill
           i32.const 0 {})",
        enter(16),
        leave(16)
    ));
    let error = link_with_options(
        &main,
        &[("lib", &lib)],
        Some(&declared_over(Some(4))),
        &LinkOptions::default(),
    )
    .expect_err("one helper cannot serve a frame and a caller's pointer");
    assert!(
        matches!(&error, LinkError::LibraryFrameRefused { .. }),
        "{error:?}"
    );
}
