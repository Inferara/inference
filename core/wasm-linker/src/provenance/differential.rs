//! Differential tests: what the analysis *says* against what a module *does*.
//!
//! Every test in `provenance/tests.rs` asserts a verdict. None of them observes
//! a single byte of memory, so none of them can catch the failure that matters
//! most here — a closure the analysis admits which nevertheless reaches a fixed
//! absolute address. That is not a wrong verdict the unit tests can see; it is a
//! wrong verdict about *behaviour*, and only running the module reveals it.
//!
//! Each [`Fixture`] is executed under wasmtime twice, with two argument
//! vectors that share no pointer value, and the set of bytes it modified is
//! recorded each time. The two runs are then compared:
//!
//! - **If the analysis accepted**, the two written sets must be **disjoint**.
//!   Every admitted address is claimed to be a bijection in a caller argument,
//!   so moving the arguments must move every byte the module touches. A byte
//!   written at the same address on both runs is an address the module pinned,
//!   and pinning one is precisely what Tier B forbids.
//! - **If the fixture is declared a fabricator**, the two written sets must
//!   **intersect** — the fixture has to actually reach a fixed address, or its
//!   rejection test would be passing for no reason at all.
//!
//! The analysis is allowed to over-reject, so nothing here requires a rejected
//! fixture to be dangerous unless it says it is.
//!
//! The containment proof makes a different claim, so its fixtures are compared
//! with a different fact: when every access is proven to stay inside a stack
//! frame, a run changes no byte outside the frames below the stack pointer, and
//! it leaves the stack pointer where it found it. A [`FrameFixture`] runs with one
//! argument, over memory filled first with `0x00` and then with `0xff`, so that a
//! store of either value shows.

use wasmtime::{Engine, Instance, Module, Store, Val};

use super::containment::tests::module_containment;
use super::tests::{NegateWith, correlated_recursive_root_wat, doubling_to_zero_wat};
use super::verify_param_addressing;
use crate::parse::ParsedModule;

/// One executable fixture: a module, the arguments to run it with, and whether
/// it provably reaches an address no caller chose.
struct Fixture {
    name: &'static str,
    wat: String,
    /// The closure's function indices and its root, as the linker would compute
    /// them for the exported `f`.
    func_indices: Vec<u32>,
    root: u32,
    /// Two argument vectors sharing no pointer value.
    args: [Vec<i32>; 2],
    /// The verdict this fixture must draw. Pinned so the table cannot drift into
    /// all-rejections, where the "admitted implies disjoint" check would hold
    /// vacuously for every row.
    expect_accept: bool,
    /// Whether the module reaches the same address on both runs by construction.
    /// A fixture claiming this must demonstrate it, so a rejection test cannot
    /// quietly become vacuous.
    fabricates: bool,
}

/// The set of memory offsets a run of `f` modified, as a sorted vector.
fn written_offsets(wasm: &[u8], args: &[i32]) -> Vec<usize> {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).expect("fixture module compiles");
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).expect("fixture instantiates");

    let func = instance
        .get_func(&mut store, "f")
        .expect("fixture exports f");
    let result_count = func.ty(&store).results().len();
    let params: Vec<Val> = args.iter().map(|&a| Val::I32(a)).collect();
    let mut results = vec![Val::I32(0); result_count];
    func.call(&mut store, &params, &mut results)
        .expect("fixture runs without trapping");

    let memory = instance
        .get_memory(&mut store, "mem")
        .expect("fixture exports mem");
    memory
        .data(&store)
        .iter()
        .enumerate()
        .filter(|&(_, &byte)| byte != 0)
        .map(|(offset, _)| offset)
        .collect()
}

/// Whether the analysis admits the fixture's closure.
fn analysis_accepts(fixture: &Fixture, wasm: &[u8]) -> bool {
    let module = ParsedModule::parse(wasm).expect("fixture parses");
    verify_param_addressing(&module, &fixture.func_indices, fixture.root, "f").is_ok()
}

#[test]
fn analysis_verdicts_match_what_the_modules_actually_do() {
    for fixture in fixtures() {
        let wasm = wat::parse_str(&fixture.wat).expect("fixture is valid WAT");
        let accepted = analysis_accepts(&fixture, &wasm);

        let first = written_offsets(&wasm, &fixture.args[0]);
        let second = written_offsets(&wasm, &fixture.args[1]);
        let shared: Vec<usize> = first
            .iter()
            .copied()
            .filter(|offset| second.contains(offset))
            .collect();

        assert!(
            !first.is_empty() && !second.is_empty(),
            "{}: fixture wrote nothing, so it observes no address at all",
            fixture.name
        );
        assert_eq!(
            accepted, fixture.expect_accept,
            "{}: the analysis verdict moved",
            fixture.name
        );

        if accepted {
            assert!(
                shared.is_empty(),
                "{}: ADMITTED by the analysis, yet it wrote {:?} on both runs — \
                 an address the caller's arguments do not move",
                fixture.name,
                shared
            );
        }

        if fixture.fabricates {
            assert!(
                !shared.is_empty(),
                "{}: declared a fabricator, but no address survived changing every \
                 argument — the rejection test it backs would be vacuous",
                fixture.name
            );
            assert!(
                !accepted,
                "{}: reaches a fixed address and must not be admitted",
                fixture.name
            );
        }
    }
}

fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            name: "store_through_the_parameter",
            wat: r#"(module (memory (export "mem") 1)
                     (func (export "f") (param i32)
                       local.get 0 i32.const 170 i32.store8))"#
                .to_string(),
            func_indices: vec![0],
            root: 0,
            args: [vec![100], vec![5000]],
            expect_accept: true,
            fabricates: false,
        },
        Fixture {
            // A counter bump between the address and the value: the global is
            // written, and the store still lands at the caller's pointer.
            name: "global_write_between_address_and_store",
            wat: r#"(module (memory (export "mem") 1)
                     (global (mut i32) (i32.const 0))
                     (func (export "f") (param i32)
                       local.get 0
                       global.get 0 i32.const 1 i32.add global.set 0
                       i32.const 170 i32.store8))"#
                .to_string(),
            func_indices: vec![0],
            root: 0,
            args: [vec![100], vec![5000]],
            expect_accept: true,
            fabricates: false,
        },
        Fixture {
            name: "base_plus_shifted_index",
            wat: r#"(module (memory (export "mem") 1)
                     (func (export "f") (param i32 i32)
                       local.get 0 local.get 1 i32.const 2 i32.shl i32.add
                       i32.const 170 i32.store8))"#
                .to_string(),
            func_indices: vec![0],
            root: 0,
            args: [vec![100, 3], vec![5000, 7]],
            expect_accept: true,
            fabricates: false,
        },
        Fixture {
            name: "scaled_index_inside_a_helper",
            wat: r#"(module (memory (export "mem") 1)
                     (type (;0;) (func (param i32 i32)))
                     (func (export "f") (type 0) (param i32 i32)
                       local.get 0 local.get 1 call 1)
                     (func (;1;) (type 0) (param i32 i32)
                       local.get 0 local.get 1 i32.const 2 i32.shl i32.add
                       i32.const 170 i32.store8))"#
                .to_string(),
            func_indices: vec![0, 1],
            root: 0,
            args: [vec![100, 3], vec![5000, 7]],
            expect_accept: true,
            fabricates: false,
        },
        Fixture {
            name: "two_parameter_extent_fill",
            wat: r#"(module (memory (export "mem") 1)
                     (type (;0;) (func (param i32 i32 i32)))
                     (func (export "f") (type 0) (param i32 i32 i32)
                       local.get 0 local.get 1 local.get 2 call 1)
                     (func (;1;) (type 0) (param i32 i32 i32)
                       local.get 0
                       i32.const 170
                       local.get 1 local.get 2 i32.add
                       memory.fill))"#
                .to_string(),
            func_indices: vec![0, 1],
            root: 0,
            args: [vec![100, 3, 4], vec![5000, 5, 6]],
            expect_accept: true,
            fabricates: false,
        },
        Fixture {
            name: "multiply_by_zero_reaches_4096",
            wat: r#"(module (memory (export "mem") 1)
                     (func (export "f") (param i32)
                       local.get 0 i32.const 0 i32.mul i32.const 4096 i32.add
                       i32.const 170 i32.store8))"#
                .to_string(),
            func_indices: vec![0],
            root: 0,
            args: [vec![100], vec![5000]],
            expect_accept: false,
            fabricates: true,
        },
        Fixture {
            name: "thirty_two_doublings_reach_4096",
            wat: doubling_to_zero_wat(),
            func_indices: vec![0],
            root: 0,
            args: [vec![100], vec![5000]],
            expect_accept: false,
            fabricates: true,
        },
        Fixture {
            name: "correlated_recursive_root_reaches_4096",
            wat: correlated_recursive_root_wat(NegateWith::Multiply),
            func_indices: vec![0],
            root: 0,
            args: [vec![100, 7, 1], vec![5000, 9, 1]],
            expect_accept: false,
            fabricates: true,
        },
        Fixture {
            name: "correlated_recursive_root_by_doubling_reaches_4096",
            wat: correlated_recursive_root_wat(NegateWith::Doubling),
            func_indices: vec![0],
            root: 0,
            args: [vec![100, 7, 1], vec![5000, 9, 1]],
            expect_accept: false,
            fabricates: true,
        },
    ]
}

/// One module with a shared stack, to run with its accesses' containment known.
struct FrameFixture {
    name: &'static str,
    /// The module's functions. Function 0 takes one `i32` and is exported as `f`.
    functions: String,
    argument: i32,
    /// The frames of the deepest call chain a run makes, in bytes.
    frames: u32,
}

impl FrameFixture {
    fn wasm(&self) -> Vec<u8> {
        let wat = format!(
            r#"(module
                 (memory (export "mem") 1)
                 (global $sp (export "__stack_pointer") (mut i32) (i32.const 65536))
                 {}
                 (export "f" (func 0)))"#,
            self.functions
        );
        wat::parse_str(wat).expect("fixture is valid WAT")
    }

    fn verdicts(&self) -> Vec<bool> {
        let module = ParsedModule::parse(&self.wasm()).expect("fixture parses");
        module_containment(&module).concat()
    }
}

/// What one run left behind.
struct FrameRun {
    /// Whether `f` returned, rather than trapping.
    returned: bool,
    stack_pointer: u32,
    /// The addresses whose byte changed, ascending.
    changed: Vec<u32>,
}

/// Runs `f` with the stack pointer at `stack_pointer`, once over memory full of
/// `0x00` and once over memory full of `0xff`, so that every store changes
/// something in one of the two runs.
fn run_on_stack(fixture: &FrameFixture, stack_pointer: u32) -> FrameRun {
    let engine = Engine::default();
    let module = Module::new(&engine, fixture.wasm()).expect("fixture module compiles");
    let mut run = FrameRun {
        returned: true,
        stack_pointer,
        changed: Vec::new(),
    };
    for background in [0x00, 0xff] {
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).expect("fixture instantiates");
        let pointer = instance
            .get_global(&mut store, "__stack_pointer")
            .expect("fixture exports its stack pointer");
        pointer
            .set(&mut store, Val::I32(stack_pointer.cast_signed()))
            .expect("a mutable i32");
        let memory = instance
            .get_memory(&mut store, "mem")
            .expect("fixture exports mem");
        memory.data_mut(&mut store).fill(background);

        let f = instance
            .get_typed_func::<i32, ()>(&mut store, "f")
            .expect("fixture exports f");
        run.returned &= f.call(&mut store, fixture.argument).is_ok();
        let left = pointer.get(&mut store).unwrap_i32().cast_unsigned();
        if left != stack_pointer {
            run.stack_pointer = left;
        }
        run.changed.extend(
            (0u32..)
                .zip(memory.data(&store))
                .filter(|&(_, &byte)| byte != background)
                .map(|(address, _)| address),
        );
    }
    run.changed.sort_unstable();
    run.changed.dedup();
    run
}

/// A function in `infc`'s form with a frame of `size` bytes, whose parameter is
/// local 0, its frame pointer local 1, and local 2 is spare.
fn framed_function(size: u32, body: &str) -> String {
    format!(
        "(func (param i32) (local i32 i32)
           global.get $sp i32.const {size} i32.sub local.tee 1 global.set $sp
           {body}
           local.get 1 i32.const {size} i32.add global.set $sp)"
    )
}

/// Modules whose every access is contained. Each writes the first and the last
/// byte of its frames, so a bound that is one byte too generous shows.
fn contained_fixtures() -> Vec<FrameFixture> {
    let edges = |size: u32| {
        format!(
            "local.get 1 i32.const 170 i32.store8
             local.get 1 i32.const 170 i32.store8 offset={} ",
            size - 1
        )
    };
    vec![
        FrameFixture {
            name: "a_helper_with_its_own_frame_writes_into_its_callers",
            functions: framed_function(
                32,
                "local.get 1 i64.const 170 i64.store offset=24
                 local.get 1 i32.const 16 i32.add call 1",
            ) + &framed_function(
                16,
                &(edges(16)
                    + "local.get 0 i64.const 170 i64.store
                       local.get 0 i32.const 4 i32.add i64.const 170 i64.store offset=4"),
            ),
            argument: 0,
            frames: 48,
        },
        FrameFixture {
            name: "a_pointer_forwarded_twice_and_shrunk_each_time",
            functions: framed_function(
                32,
                &(edges(32) + "local.get 1 i32.const 8 i32.add call 1"),
            ) + "(func (param i32)
                   local.get 0 i32.const 170 i32.store
                   local.get 0 i32.const 16 i32.add call 2)
                 (func (param i32) local.get 0 i64.const 170 i64.store)",
            argument: 0,
            frames: 32,
        },
        FrameFixture {
            name: "a_loop_with_an_early_return_and_bulk_operations",
            functions: framed_function(
                64,
                "local.get 1 i32.const 170 i32.const 32 memory.fill
                 loop
                   local.get 1 i32.const 32 i32.add local.tee 2
                   local.get 1 i32.const 32 memory.copy
                   local.get 2 i32.const 7 i32.store offset=28
                   local.get 0 i32.const 1 i32.sub local.tee 0 i32.eqz if
                     local.get 1 i32.const 64 i32.add global.set $sp return
                   end
                   br 0
                 end",
            ),
            argument: 3,
            frames: 64,
        },
        FrameFixture {
            name: "recursion_that_passes_one_pointer_on",
            functions: framed_function(16, "local.get 1 local.get 0 call 1")
                + "(func (param i32 i32)
                     local.get 0 local.get 1 i64.extend_i32_u i64.store
                     local.get 0 i32.const 170 i32.store8 offset=15
                     local.get 1 if
                       local.get 0 local.get 1 i32.const 1 i32.sub call 1
                     end)",
            argument: 5,
            frames: 16,
        },
    ]
}

#[test]
fn contained_accesses_change_only_the_frames_below_the_stack_pointer() {
    for fixture in contained_fixtures() {
        let verdicts = fixture.verdicts();
        assert!(
            !verdicts.is_empty() && !verdicts.contains(&false),
            "{}: {verdicts:?}",
            fixture.name
        );
        for stack_pointer in [65536, 4096, fixture.frames] {
            let run = run_on_stack(&fixture, stack_pointer);
            assert!(run.returned, "{}: trapped", fixture.name);
            assert_eq!(
                run.stack_pointer, stack_pointer,
                "{}: the stack pointer was not restored",
                fixture.name
            );
            let ends = (run.changed.first().copied(), run.changed.last().copied());
            assert_eq!(
                ends,
                (
                    Some(stack_pointer - fixture.frames),
                    Some(stack_pointer - 1)
                ),
                "{}: the first and last byte changed",
                fixture.name
            );
        }
    }
}

#[test]
fn accesses_judged_not_contained_can_leave_the_frame() {
    let fixtures = [
        FrameFixture {
            name: "a_run_time_index",
            functions: framed_function(
                16,
                "local.get 1 local.get 0 i32.add i32.const 170 i32.store8",
            ),
            argument: 40,
            frames: 16,
        },
        FrameFixture {
            name: "one_byte_past_the_end",
            functions: framed_function(16, "local.get 1 i64.const 170 i64.store offset=9"),
            argument: 0,
            frames: 16,
        },
        FrameFixture {
            name: "recursion_that_advances_its_pointer",
            functions: framed_function(16, "local.get 1 local.get 0 call 1")
                + "(func (param i32 i32)
                     local.get 0 i32.const 170 i32.store8
                     local.get 1 if
                       local.get 0 i32.const 1 i32.add local.get 1 i32.const 1 i32.sub call 1
                     end)",
            argument: 20,
            frames: 16,
        },
    ];
    for fixture in fixtures {
        assert_eq!(fixture.verdicts(), [false], "{}", fixture.name);
        let run = run_on_stack(&fixture, 4096);
        assert!(run.returned, "{}: trapped", fixture.name);
        assert!(
            run.changed.iter().any(|&address| address >= 4096),
            "{}: changed only {:?}",
            fixture.name,
            run.changed
        );
    }
}

#[test]
fn an_address_only_its_static_offset_brings_back_into_the_frame_is_refused() {
    // The operand is 2^31 below the frame pointer, which wraps to far above it,
    // and the static offset adds the 2^31 back without wrapping. The refusal is
    // for the trap: no other memory changes.
    let fixture = FrameFixture {
        name: "out_by_half_the_address_space_and_back",
        functions: framed_function(
            16,
            "local.get 1 i32.const -2147483648 i32.add i32.const 170 i32.store8 offset=2147483648",
        ),
        argument: 0,
        frames: 16,
    };
    assert_eq!(fixture.verdicts(), [false]);
    let run = run_on_stack(&fixture, 4096);
    assert!(!run.returned);
    assert!(run.changed.is_empty(), "changed {:?}", run.changed);
}
