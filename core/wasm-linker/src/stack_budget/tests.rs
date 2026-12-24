use std::path::{Path, PathBuf};

use super::*;

/// A framed function whose body is `callee`, in the shape `infc` emits.
fn framed(name: &str, size: u32, callee: &str) -> String {
    format!(
        "(func ${name} (local i32)
           global.get $sp i32.const {size} i32.sub local.tee 0 global.set $sp
           {callee}
           local.get 0 i32.const {size} i32.add global.set $sp)"
    )
}

/// A module whose stack starts at `stack`. `functions` holds its other fields,
/// imports excepted.
fn module(stack: u32, functions: &str) -> ParsedModule {
    module_with_imports("", stack, functions)
}

fn module_with_imports(imports: &str, stack: u32, functions: &str) -> ParsedModule {
    let wat = format!(
        r#"(module
             (type $void (func))
             (type $unary (func (param i32)))
             {imports}
             (table 1 funcref)
             (memory 65536)
             (global $sp (mut i32) (i32.const {stack}))
             {functions}
             (export "__stack_pointer" (global $sp)))"#
    );
    let bytes = wat::parse_str(wat).expect("valid WAT");
    ParsedModule::parse(&bytes).expect("parse")
}

fn try_check(
    module: &ParsedModule,
    reserves: &[(&str, u32)],
) -> Result<Option<StackRefusal>, LinkError> {
    let pointer = module
        .stack_pointer()
        .expect("exported as `__stack_pointer`");
    let reserves = reserves
        .iter()
        .map(|&(name, bytes)| (name.to_string(), bytes))
        .collect();
    check(module, pointer, &reserves)
}

fn check_wat(stack: u32, functions: &str, reserves: &[(&str, u32)]) -> Option<StackRefusal> {
    try_check(&module(stack, functions), reserves).expect("the module is measurable")
}

/// Asserts that the deepest chain of `functions` is `chain`: a stack of exactly
/// its size is accepted, and one byte less is refused with that chain.
fn assert_deepest(functions: &str, reserves: &[(&str, u32)], chain: &[StackCharge]) {
    let needed: u32 = chain
        .iter()
        .map(|link| match link {
            StackCharge::Reserve { bytes, .. } | StackCharge::Function { bytes, .. } => bytes,
        })
        .sum();
    assert_eq!(check_wat(needed, functions, reserves), None, "{functions}");
    assert_eq!(
        check_wat(needed - 1, functions, reserves),
        Some(StackRefusal::Exceeded {
            chain: chain.to_vec(),
            needed: u64::from(needed),
            available: needed - 1,
        }),
        "{functions}"
    );
}

fn frame(name: &str, bytes: u32) -> StackCharge {
    StackCharge::Function {
        name: name.to_string(),
        bytes,
    }
}

fn reserve(export: &str, bytes: u32) -> StackCharge {
    StackCharge::Reserve {
        export: export.to_string(),
        bytes,
    }
}

fn unbounded(cycle: &[&str]) -> Option<StackRefusal> {
    Some(StackRefusal::Unbounded {
        cycle: cycle.iter().map(|name| (*name).to_string()).collect(),
    })
}

#[test]
fn a_chain_may_fill_the_stack_exactly_and_no_more() {
    let functions = [
        framed("a", 32, "call $b"),
        r#"(func $b call $c) (export "a" (func $a))"#.to_string(),
        framed("c", 16, ""),
    ]
    .concat();
    assert_deepest(
        &functions,
        &[("a", 16)],
        &[reserve("a", 16), frame("a", 32), frame("b", 0), frame("c", 16)],
    );
}

#[test]
fn the_deepest_chain_is_the_longest_sum_not_the_widest_frame() {
    // One 100-byte frame against three that add up to 112.
    let functions = [
        framed("wide", 100, ""),
        framed("a", 48, "call $leaf call $b"),
        framed("b", 40, "call $leaf"),
        framed("leaf", 24, ""),
    ]
    .concat();
    assert_deepest(
        &functions,
        &[],
        &[frame("a", 48), frame("b", 40), frame("leaf", 24)],
    );
}

#[test]
fn a_diamond_takes_its_wider_side_and_counts_the_join_once() {
    for (left, right, side) in [(32, 48, "right"), (48, 32, "left")] {
        let functions = [
            framed("top", 16, "call $left call $right call $left"),
            framed("left", left, "call $bottom"),
            framed("right", right, "call $bottom"),
            framed("bottom", 16, ""),
        ]
        .concat();
        assert_deepest(
            &functions,
            &[],
            &[frame("top", 16), frame(side, 48), frame("bottom", 16)],
        );
    }
}

#[test]
fn a_module_without_frames_fits_an_empty_stack() {
    assert_eq!(check_wat(0, "(func $a call $b) (func $b)", &[]), None);
    assert_eq!(
        check_wat(0, &framed("a", 1, ""), &[]),
        Some(StackRefusal::Exceeded {
            chain: vec![frame("a", 1)],
            needed: 1,
            available: 0,
        })
    );
}

#[test]
fn a_reserve_is_charged_where_its_export_is_entered() {
    // `inner` has the reserve, and `outer` calls it from inside the module.
    let nested = [
        framed("outer", 64, "call $inner"),
        framed("inner", 16, ""),
        r#"(export "outer" (func $outer)) (export "inner" (func $inner))"#.to_string(),
    ]
    .concat();
    assert_deepest(&nested, &[], &[frame("outer", 64), frame("inner", 16)]);
    assert_deepest(
        &nested,
        &[("inner", 40)],
        &[frame("outer", 64), frame("inner", 16)],
    );
    // Entered from outside, `inner` can still be the deepest.
    assert_deepest(
        &nested,
        &[("inner", 80)],
        &[reserve("inner", 80), frame("inner", 16)],
    );
    assert_deepest(
        &nested,
        &[("outer", 8), ("inner", 40)],
        &[reserve("outer", 8), frame("outer", 64), frame("inner", 16)],
    );
}

#[test]
fn a_reserve_applies_to_an_export_without_a_frame() {
    assert_deepest(
        r#"(func $a) (export "a" (func $a))"#,
        &[("a", 16)],
        &[reserve("a", 16), frame("a", 0)],
    );
}

#[test]
fn a_function_exported_twice_is_charged_its_larger_reserve() {
    let functions = framed("f", 16, "") + r#"(export "one" (func $f)) (export "two" (func $f))"#;
    for (one, two, larger) in [(8, 24, "two"), (24, 8, "one")] {
        assert_deepest(
            &functions,
            &[("one", one), ("two", two)],
            &[reserve(larger, 24), frame("f", 16)],
        );
    }
}

#[test]
fn a_reserve_for_anything_but_a_function_export_is_ignored() {
    // `__stack_pointer` is the export of global 0, and `f` is function 0.
    let functions = framed("f", 16, "") + r#"(export "f" (func $f))"#;
    assert_deepest(
        &functions,
        &[("absent", 4096), ("__stack_pointer", 4096), ("f", 0)],
        &[frame("f", 16)],
    );
}

#[test]
fn an_import_costs_nothing_and_shifts_the_indices() {
    let imports = r#"(import "host" "one" (func $one))
        (import "host" "two" (func $two (param i32)))"#;
    let functions = framed("a", 32, "call $one i32.const 0 call $two call $b")
        + &framed("b", 16, "call $one");
    let measured =
        |stack| try_check(&module_with_imports(imports, stack, &functions), &[]).expect("measured");
    assert_eq!(measured(48), None);
    assert_eq!(
        measured(47),
        Some(StackRefusal::Exceeded {
            chain: vec![frame("a", 32), frame("b", 16)],
            needed: 48,
            available: 47,
        })
    );
}

#[test]
fn a_cycle_through_a_frame_is_refused_and_named() {
    let on_a_cycle = |name: &str, callee: &str| framed(name, 16, &format!("call ${callee}"));
    let functions = [
        // Not on the cycle, although it reaches it.
        framed("entry", 16, "call $a"),
        on_a_cycle("a", "b"),
        framed("b", 16, "call $leaf call $c"),
        on_a_cycle("c", "a"),
        framed("leaf", 16, ""),
    ]
    .concat();
    assert_eq!(check_wat(4096, &functions, &[]), unbounded(&["a", "b", "c"]));

    let itself = on_a_cycle("a", "a");
    assert_eq!(check_wat(4096, &itself, &[]), unbounded(&["a"]));

    let shortest = [
        framed("a", 16, "call $detour call $b"),
        "(func $detour call $b)".to_string(),
        on_a_cycle("b", "a"),
    ]
    .concat();
    assert_eq!(check_wat(4096, &shortest, &[]), unbounded(&["a", "b"]));
}

#[test]
fn a_cycle_is_named_from_the_member_with_the_frame() {
    let functions = "(func $a call $b) (func $b call $c)".to_string()
        + &framed("c", 16, "call $a")
        + "(func $unrelated call $unrelated)";
    assert_eq!(check_wat(4096, &functions, &[]), unbounded(&["c", "a", "b"]));
}

#[test]
fn a_frameless_cycle_costs_what_it_calls() {
    // The chain enters the cycle at `b` or `a`, and only `a` leaves it.
    let functions = [
        framed("entry", 8, "call $b"),
        "(func $a call $b call $c) (func $b call $a)".to_string(),
        framed("c", 16, ""),
    ]
    .concat();
    assert_deepest(
        &functions,
        &[],
        &[frame("entry", 8), frame("b", 0), frame("a", 0), frame("c", 16)],
    );
    assert_eq!(check_wat(0, "(func $a call $b) (func $b call $a)", &[]), None);
}

#[test]
fn a_function_out_of_canonical_form_is_refused_wherever_it_is() {
    let no_epilogue = "(func $odd (local i32)
        global.get $sp i32.const 16 i32.sub local.tee 0 global.set $sp)";
    let reset = "(func $odd i32.const 0 global.set $sp)";
    for odd in [no_epilogue, reset] {
        for around in [
            framed("a", 16, "call $odd"),
            framed("a", 16, ""),
            // Reported ahead of a cycle and of an exceeded stack.
            framed("a", 16, "call $a"),
            framed("a", 8192, ""),
        ] {
            assert_eq!(
                check_wat(4096, &(around.clone() + odd), &[]),
                Some(StackRefusal::NotCanonical {
                    function: "odd".to_string()
                }),
                "{around}{odd}"
            );
        }
    }
    // Two of them: the first by index.
    let two = "(func $first global.get $sp drop) (func $second global.get $sp drop)";
    assert_eq!(
        check_wat(4096, two, &[]),
        Some(StackRefusal::NotCanonical {
            function: "first".to_string()
        })
    );
}

#[test]
fn an_indirect_call_reaches_the_functions_of_its_signature() {
    let caller = |call: &str| framed("a", 16, call);
    let unary = "(func $unary (type $unary) (local i32)
        global.get $sp i32.const 64 i32.sub local.tee 1 global.set $sp
        local.get 1 i32.const 64 i32.add global.set $sp)";
    let through_unary = "i32.const 0 i32.const 0 call_indirect (type $unary)";

    assert_deepest(
        &(caller(through_unary) + unary),
        &[],
        &[frame("a", 16), frame("unary", 64)],
    );
    // `$a` has the other signature, so it is not on a cycle, and a signature no
    // function has reaches nothing.
    assert_deepest(&caller(through_unary), &[], &[frame("a", 16)]);
    // Through its own signature it is, and `$unary` is no part of it.
    assert_eq!(
        check_wat(
            4096,
            &(caller("i32.const 0 call_indirect (type $void)") + unary),
            &[]
        ),
        unbounded(&["a"])
    );
    // A second type with the same shape is the same signature.
    let same_shape = "(type $also_unary (func (param i32)))".to_string()
        + &caller("i32.const 0 i32.const 0 call_indirect (type $also_unary)")
        + unary;
    assert_deepest(&same_shape, &[], &[frame("a", 16), frame("unary", 64)]);
}

#[test]
fn an_unmodeled_operator_is_an_error_and_not_a_missed_call() {
    // A tail call is an operator the merge refuses, but it is still a call.
    let tail_call = "(func $a return_call $b)".to_string() + &framed("b", 16, "");
    assert_deepest(&tail_call, &[], &[frame("a", 0), frame("b", 16)]);
    let indirect_tail_call = "(func $a i32.const 0 i32.const 0 return_call_indirect (type $unary))"
        .to_string()
        + "(func $unary (type $unary) (local i32)
             global.get $sp i32.const 16 i32.sub local.tee 1 global.set $sp
             local.get 1 i32.const 16 i32.add global.set $sp)";
    assert_deepest(
        &indirect_tail_call,
        &[],
        &[frame("a", 0), frame("unary", 16)],
    );

    let by_reference = "(func $a (param (ref null $void)) local.get 0 call_ref $void)";
    let error = try_check(&module(64, by_reference), &[]).expect_err("`call_ref` is not modeled");
    assert!(
        matches!(error, LinkError::UnsupportedConstruct(_)),
        "{error:?}"
    );
}

#[test]
fn a_call_of_something_undeclared_is_an_error() {
    for body in ["call 9", "i32.const 0 call_indirect (type 9)"] {
        let error = try_check(&module(64, &format!("(func $a {body})")), &[])
            .expect_err("the callee is not declared");
        assert!(
            matches!(&error, LinkError::Parse(message) if message.contains(" 9, ")),
            "{body}: {error:?}"
        );
    }
}

#[test]
fn a_verification_only_block_does_not_stop_the_measurement() {
    use wasm_encoder::{
        CodeSection, ConstExpr, ExportKind, ExportSection, Function, FunctionSection,
        GlobalSection, GlobalType, MemorySection, MemoryType, Module, TypeSection, ValType,
    };

    // `forall`, `exists`, `assume` and `unique` around a call, a branch to the
    // block, and an uzumaki value. The `wat` crate assembles none of them.
    for block in [0x3a_u8, 0x3b, 0x3c, 0x3d] {
        let mut types = TypeSection::new();
        types.ty().function([], []);
        let mut functions = FunctionSection::new();
        functions.function(0).function(0);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(31),
        );
        let mut exports = ExportSection::new();
        exports.export("__stack_pointer", ExportKind::Global, 0);

        let mut code = CodeSection::new();
        for inside in [
            &[0x10, 1, 0xfc, 0x31, 0x0d, 0][..], // call 1; i32.uzumaki; br_if 0
            &[],
        ] {
            let mut body = Function::new([(1, ValType::I32)]);
            // global.get 0; i32.const 16; i32.sub; local.tee 0; global.set 0
            body.raw([0x23, 0, 0x41, 16, 0x6b, 0x22, 0, 0x24, 0]);
            body.raw([0xfc, block, 0x40]);
            body.raw(inside.iter().copied());
            body.raw([0x0b]);
            // local.get 0; i32.const 16; i32.add; global.set 0; end
            body.raw([0x20, 0, 0x41, 16, 0x6a, 0x24, 0, 0x0b]);
            code.function(&body);
        }

        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&memories)
            .section(&globals)
            .section(&exports)
            .section(&code);
        let parsed = ParsedModule::parse(&module.finish()).expect("parse");
        assert_eq!(
            try_check(&parsed, &[]).expect("measured"),
            Some(StackRefusal::Exceeded {
                chain: vec![frame("function 0", 16), frame("function 1", 16)],
                needed: 32,
                available: 31,
            }),
            "block 0x{block:x}"
        );
    }
}

#[test]
fn the_initial_pointer_is_read_unsigned() {
    let functions = framed("a", 1 << 30, "call $b") + &framed("b", 1 << 30, "");
    assert_deepest(&functions, &[], &[frame("a", 1 << 30), frame("b", 1 << 30)]);
    assert_eq!(check_wat(0xffff_fff0, &functions, &[]), None);
}

#[test]
fn a_sum_past_32_bits_does_not_wrap() {
    // Three frames of 2^31 - 1 bytes and a reserve; modulo 2^32 they would fit.
    const HALF: u32 = i32::MAX.cast_unsigned();
    let functions = [
        framed("a", HALF, "call $b"),
        framed("b", HALF, "call $c"),
        framed("c", HALF, ""),
        r#"(export "a" (func $a))"#.to_string(),
    ]
    .concat();
    assert_eq!(
        check_wat(u32::MAX, &functions, &[("a", u32::MAX)]),
        Some(StackRefusal::Exceeded {
            chain: vec![
                reserve("a", u32::MAX),
                frame("a", HALF),
                frame("b", HALF),
                frame("c", HALF),
            ],
            needed: 3 * u64::from(HALF) + u64::from(u32::MAX),
            available: u32::MAX,
        })
    );
}

#[test]
fn a_function_is_named_by_debug_name_then_export_then_index() {
    let unnamed = |export: &str, callee: &str| {
        framed("x", 16, callee).replacen("$x", export, 1)
    };
    let functions = [
        framed("debug", 16, "call 1").replacen("$debug", r#"$debug (export "exported")"#, 1),
        unnamed(r#"(export "first") (export "second")"#, "call 2"),
        unnamed("", ""),
        // A global exported under index 2 names no function.
        r#"(global $g i32 (i32.const 0)) (global $h i32 (i32.const 0)) (export "h" (global $h))"#
            .to_string(),
    ]
    .concat();
    assert_deepest(
        &functions,
        &[],
        &[
            frame("debug", 16),
            frame("first", 16),
            frame("function 2", 16),
        ],
    );
}

#[test]
fn a_chain_deeper_than_the_native_stack_is_measured() {
    const DEPTH: u32 = 20_000;
    let mut functions: String = (1..DEPTH)
        .rev()
        .map(|i| format!("(func $f{i} call $f{})", i - 1))
        .collect();
    functions.push_str(&framed("f0", 16, ""));
    assert_eq!(check_wat(16, &functions, &[]), None);
    let Some(StackRefusal::Exceeded { chain, .. }) = check_wat(15, &functions, &[]) else {
        panic!("the frame at the end of the chain must be counted");
    };
    assert_eq!(chain.len(), DEPTH as usize);
}

/// Every `.wasm` under `dir`, apart from `out` directories, which hold whatever
/// a local `infs build` last left there.
fn wasm_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a readable directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "out") {
                wasm_files(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "wasm") {
            found.push(path);
        }
    }
}

/// Holds the matcher to what code generation emits: if either changes, some
/// function here leaves the canonical form.
///
/// A module without a recognized stack pointer is passed over. Those are the
/// modules `infc` gave no memory, and one `rustc` artifact, whose pointer is not
/// exported.
#[test]
fn every_checked_in_module_infc_built_is_canonical_and_fits_its_stack() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("test_data");
    let mut files = Vec::new();
    wasm_files(&root, &mut files);

    let mut modules = 0;
    let mut frames = 0;
    for path in &files {
        let shown = path.display();
        let bytes = std::fs::read(path).expect("a readable file");
        let module = ParsedModule::parse(&bytes).unwrap_or_else(|e| panic!("{shown}: {e}"));
        let Some(stack_pointer) = module.stack_pointer() else {
            let unexported = path.ends_with(Path::new("wasmlib").join("rustlib.wasm"));
            assert_eq!(
                module.globals.is_empty(),
                !unexported,
                "{shown}: a global that is not recognized as the stack pointer"
            );
            continue;
        };
        let refusal = check(&module, stack_pointer, &BTreeMap::new())
            .unwrap_or_else(|e| panic!("{shown}: {e}"));
        assert_eq!(refusal, None, "{shown}");
        modules += 1;
        // The check just passed, so each function naming the pointer has a frame.
        frames += module
            .local_funcs
            .iter()
            .filter(|local| {
                let body = FunctionBody::new(BinaryReader::new(&local.body, 0));
                let ops = collect_operators(&body).expect("operators");
                ops.iter().any(|op| {
                    matches!(op, Operator::GlobalSet { global_index }
                        if *global_index == stack_pointer.index)
                })
            })
            .count();
    }
    assert!(
        modules >= 150 && frames >= 700,
        "only {frames} framed functions in {modules} modules were looked at"
    );
}
