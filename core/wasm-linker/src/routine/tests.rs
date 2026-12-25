use super::*;

/// A module offering one of everything a body can name. Function 0 is imported,
/// so the functions of `items` start at 2.
fn module(items: &str) -> ParsedModule {
    let bytes = wat::parse_str(format!(
        "(module (type $unary (func (param i32) (result i32)))
           (import \"env\" \"host\" (func $host (@name \"__inf_host\") (type $unary)))
           (table 1 funcref) (memory 1) (global $g (mut i32) (i32.const 0))
           (func $other (type $unary) local.get 0)
           {items}
           (elem declare func $other) (data $d \"a\"))"
    ))
    .unwrap_or_else(|e| panic!("invalid WAT fixture: {e}\n{items}"));
    ParsedModule::parse(&bytes).expect("parses")
}

/// The index of the first function of `items`.
const FIRST: u32 = 2;

fn qualifies(function: &str) -> bool {
    Routine::of(&module(function), FIRST).is_some()
}

#[test]
fn a_body_that_names_only_the_memory_qualifies() {
    for body in [
        "",
        "(local i32 i64) local.get 1 local.set 1",
        "local.get 0 i32.eqz if unreachable end",
        "block loop local.get 0 br_if 1 br 0 end end",
        "block block local.get 0 br_table 0 1 end end",
        "i32.const 1 if (result i64) i64.const 1 else i64.const 2 end drop",
        "i64.const 7 i64.const 3 i64.div_u i64.clz drop",
        "local.get 0 i64.const 1 i64.store offset=8 local.get 0 i32.load drop",
        "memory.size drop i32.const 1 memory.grow drop",
        "local.get 0 i32.const 0 i32.const 8 memory.fill",
        "local.get 0 local.get 0 i32.const 8 memory.copy",
    ] {
        assert!(qualifies(&format!("(func $__inf_x (param i32) {body})")), "{body}");
    }
}

#[test]
fn a_body_that_names_something_of_its_module_does_not_qualify() {
    for body in [
        "local.get 0 call $other drop",
        "i32.const 0 return_call $unit",
        "local.get 0 i32.const 0 call_indirect (type $unary) drop",
        "ref.func $other drop",
        "global.get $g drop",
        "i32.const 1 global.set $g",
        "i32.const 0 table.get 0 drop",
        "table.size 0 drop",
        "i32.const 0 i32.const 0 i32.const 1 memory.init $d",
        "data.drop $d",
        "local.get 0 block (type $unary) end drop",
        "local.get 0 loop (type $unary) end drop",
        "local.get 0 i32.const 1 if (type $unary) else end drop",
        "block (result funcref) unreachable end drop",
        "(local funcref)",
    ] {
        let function = format!(
            "(func $__inf_x (param i32) {body}) (func $unit (param i32))"
        );
        assert!(!qualifies(&function), "{body}");
    }
}

/// A body cut short names nothing the scan can see, which must not read as
/// naming nothing at all.
#[test]
fn a_body_that_does_not_decode_does_not_qualify() {
    // No locals, then `nop end`.
    assert!(is_self_contained(&[0x00, 0x01, 0x0b]));
    for body in [
        // No locals count, a locals group that is missing, and one without a type.
        &[][..],
        &[0x01],
        &[0x01, 0x01],
        // No locals, then an `i32.const` without its value.
        &[0x00, 0x41],
    ] {
        assert!(!is_self_contained(body), "{body:02x?}");
    }
}

#[test]
fn only_a_reserved_identifier_qualifies() {
    for (id, qualified) in [
        ("$__inf_x", true),
        ("$__inf_", true),
        ("", false),
        ("$helper", false),
        ("$_inf_x", false),
        ("$x__inf_x", false),
        ("$__INF_x", false),
        ("$\"__inf_x::y\"", false),
        ("$\"__inf_::#x\"", false),
        ("$\"lib::#__inf_x\"", false),
        ("$\"__inf_x:y\"", false),
        // A method of a struct, and a function of a file, named with the prefix.
        ("$__inf_Acc.twice", false),
        ("$__inf_math.add", false),
    ] {
        assert_eq!(qualifies(&format!("(func {id} (param i32))")), qualified, "`{id}`");
    }
}

#[test]
fn an_import_and_an_index_out_of_range_are_no_routine() {
    let module = module("(func $__inf_x (param i32))");
    assert_eq!(module.func_name(0), Some("__inf_host"));
    for (index, qualified) in [(0, false), (FIRST, true), (FIRST + 1, false), (u32::MAX, false)] {
        assert_eq!(Routine::of(&module, index).is_some(), qualified, "{index}");
    }
}

#[test]
fn two_routines_are_one_only_when_name_signature_and_body_agree() {
    let of = |function: &str| module(&format!("(func $before) {function}"));
    let one = of("(func $__inf_x (param i32) (result i32) local.get 0)");
    let one = Routine::of(&one, FIRST + 1).expect("a routine");
    // The same function at another index and under another type index.
    let same = module("(func $__inf_x (param i32) (result i32) local.get 0)");
    assert!(Routine::of(&same, FIRST).expect("a routine") == one);
    for (what, function) in [
        ("name", "(func $__inf_y (param i32) (result i32) local.get 0)"),
        ("parameter", "(func $__inf_x (param i64) (result i64) local.get 0)"),
        ("more parameters", "(func $__inf_x (param i32 i32) (result i32) local.get 0)"),
        ("body", "(func $__inf_x (param i32) (result i32) i32.const 0)"),
        ("nop", "(func $__inf_x (param i32) (result i32) nop local.get 0)"),
        ("locals", "(func $__inf_x (param i32) (result i32) (local i32) local.get 0)"),
    ] {
        let other = of(function);
        assert!(Routine::of(&other, FIRST + 1).expect("a routine") != one, "{what}");
    }
}

#[test]
fn a_programs_copy_is_known_by_its_output_index() {
    let program = module(
        "(func $__inf_x (param i32)) (func $__inf_y (param i32) i32.const 1 drop)
         (func (@name \"__inf_x\") (param i32))",
    );
    let x = |index| Routine::of(&program, index).expect("a routine");
    for base in [0, 7] {
        let applied = BTreeSet::new();
        let copies = RoutineCopies::of_program(&program, base, &applied);
        // `$other` is the first function the program defines. Of two equal copies
        // the first is used.
        assert_eq!(copies.get(&x(FIRST)), Some(base + 1));
        assert_eq!(copies.get(&x(FIRST + 2)), Some(base + 1));
        assert_eq!(copies.get(&x(FIRST + 1)), Some(base + 2));
    }
}

#[test]
fn a_specification_function_of_the_program_is_not_a_copy_but_keeps_its_name() {
    let mut program = module("(func $__inf_x (param i32))");
    let library = module("(func $__inf_x (param i32))");
    let routine = || Routine::of(&library, FIRST).expect("a routine");
    program.spec_funcs = Some(vec![("Other".into(), vec![]), ("S".into(), vec![FIRST])]);
    let applied = BTreeSet::new();
    let mut copies = RoutineCopies::of_program(&program, 0, &applied);
    assert_eq!(copies.get(&routine()), None);
    assert_eq!(copies.append(routine(), 9, "lib"), "lib::#__inf_x");
    assert_eq!(copies.get(&routine()), Some(9));
    program.spec_funcs = Some(vec![("S".into(), vec![1])]);
    let copies = RoutineCopies::of_program(&program, 0, &applied);
    assert_eq!(copies.get(&routine()), Some(1));
}

#[test]
fn an_appended_routine_is_bare_only_while_its_name_is_free() {
    let program = module("(func $__inf_taken (param i32) (result i32) call $host)");
    let library = module(
        "(func $__inf_x (param i32)) (func (@name \"__inf_x\") (param i32) nop)
         (func $__inf_taken (param i32)) (func (@name \"__inf_host\") (param i32))
         (func $__inf_applied (param i32))",
    );
    let routine = |offset| Routine::of(&library, FIRST + offset).expect("a routine");
    let applied = BTreeSet::from(["__inf_applied".to_string()]);
    let mut copies = RoutineCopies::of_program(&program, 0, &applied);
    for (offset, name) in [
        (0, "__inf_x"),
        (1, "lib::#__inf_x"),
        (2, "lib::#__inf_taken"),
        // The program only imports this one, and no import is left in the output.
        (3, "__inf_host"),
        // An obligation of the program applies this one, and it has no such function.
        (4, "lib::#__inf_applied"),
    ] {
        assert_eq!(copies.get(&routine(offset)), None, "{name}");
        assert_eq!(copies.append(routine(offset), 20 + offset, "lib"), name);
    }
    for offset in 0..5 {
        assert_eq!(copies.get(&routine(offset)), Some(20 + offset));
    }
}
