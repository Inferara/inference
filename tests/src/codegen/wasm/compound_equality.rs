//! `==` and `!=` over structs and arrays compare values (#384).
//!
//! A struct or an array lowers to the address of its bytes, so comparing two of
//! them with the instruction that compares two scalars compares where they are
//! stored: two bindings holding the same value compared unequal, and only a
//! binding compared with itself was equal. Every function below builds its
//! operands in separate bindings, so an address comparison answers `false`
//! wherever the values are equal, and the answers are read back from the
//! running module at both instruction levels.

#[cfg(test)]
mod compound_equality_tests {
    use crate::utils::{wasm_codegen, wasm_codegen_with_features};
    use inference_wasm_codegen::EmitFeatures;
    use wasmtime::{Engine, Instance, Module, Store, WasmParams, WasmResults};

    const SOURCE: &str = r#"
enum Color { Red, Green, Blue }

struct Point { x: i32; }
struct Mixed { a: u8; b: i64; ok: bool; c: u16; tag: Color; w: i128; }
struct Line { start: Point; end: Point; }
struct Grid { cells: [[u8; 3]; 2]; origin: Point; }
struct Row { id: u8; values: [i64; 20]; }

fn origin() -> Point {
    return Point { x: 0 };
}

fn mixed() -> Mixed {
    return Mixed { a: 200, b: -5, ok: true, c: 65535, tag: Color::Green, w: -1 };
}

pub fn equal_values() -> bool {
    let first: Point = Point { x: 7 };
    let second: Point = Point { x: 7 };
    return first == second;
}

pub fn points_equal(x: i32, y: i32) -> bool {
    let first: Point = Point { x: x };
    let second: Point = Point { x: y };
    return first == second;
}

pub fn points_differ(x: i32, y: i32) -> bool {
    let first: Point = Point { x: x };
    let second: Point = Point { x: y };
    return first != second;
}

pub fn a_binding_equals_itself() -> bool {
    let first: Point = Point { x: 7 };
    return first == first && !(first != first);
}

pub fn two_calls_are_equal() -> bool {
    let first: Point = origin();
    let second: Point = origin();
    return first == second;
}

pub fn mixed_with_one_field_changed(field: i32) -> bool {
    let first: Mixed = mixed();
    let mut second: Mixed = mixed();
    if field == 0 { second.a = 201; }
    if field == 1 { second.b = -6; }
    if field == 2 { second.ok = false; }
    if field == 3 { second.c = 65534; }
    if field == 4 { second.tag = Color::Blue; }
    if field == 5 { second.w = -18446744073709551617; }
    if field == 6 { second.w = -2; }
    return first == second;
}

pub fn lines_equal(x: i32) -> bool {
    let first: Line = Line { start: Point { x: 1 }, end: Point { x: 2 } };
    let second: Line = Line { start: Point { x: 1 }, end: Point { x: x } };
    return first == second;
}

pub fn short_arrays_equal(last: i32) -> bool {
    let first: [i32; 4] = [1, 2, 3, 4];
    let second: [i32; 4] = [1, 2, 3, last];
    return first == second;
}

pub fn long_arrays_equal(at: i32, value: i64) -> bool {
    let first: [i64; 100] = [5; 100];
    let mut second: [i64; 100] = [5; 100];
    if at >= 0 && at < 100 { second[at] = value; }
    return first == second;
}

pub fn long_arrays_differ(at: i32, value: i64) -> bool {
    let first: [i64; 100] = [5; 100];
    let mut second: [i64; 100] = [5; 100];
    if at >= 0 && at < 100 { second[at] = value; }
    return first != second;
}

pub fn grids_equal(row: i32, column: i32, value: u8) -> bool {
    let first: Grid = Grid { cells: [[1, 2, 3], [4, 5, 6]], origin: Point { x: 9 } };
    let mut second: Grid = Grid { cells: [[1, 2, 3], [4, 5, 6]], origin: Point { x: 9 } };
    if row >= 0 && row < 2 && column >= 0 && column < 3 { second.cells[row][column] = value; }
    return first == second;
}

pub fn rows_equal(row: i32, at: i32, value: i64) -> bool {
    let first: [Row; 3] = [Row { id: 1, values: [3; 20] }; 3];
    let mut second: [Row; 3] = [Row { id: 1, values: [3; 20] }; 3];
    if row >= 0 && row < 3 && at >= 0 && at < 20 { second[row].values[at] = value; }
    return first == second;
}

pub fn equality_is_an_operand(x: i32) -> i32 {
    let first: Point = Point { x: x };
    let second: Point = Point { x: 7 };
    let forward: [Point; 2] = [first, second];
    let backward: [Point; 2] = [second, first];
    if first == second && forward == backward {
        return 1;
    }
    return 0;
}
"#;

    fn call<P: WasmParams + Copy, R: WasmResults + PartialEq + std::fmt::Debug>(
        name: &str,
        params: P,
    ) -> R {
        let lowered = run::<P, R>(&wasm_codegen(SOURCE), name, params);
        let bulk = run::<P, R>(
            &wasm_codegen_with_features(SOURCE, EmitFeatures { bulk_memory: true }),
            name,
            params,
        );
        assert_eq!(lowered, bulk, "`{name}` differs between instruction levels");
        lowered
    }

    fn run<P: WasmParams, R: WasmResults>(wasm: &[u8], name: &str, params: P) -> R {
        inf_wasmparser::validate(wasm).unwrap_or_else(|e| panic!("invalid module: {e}"));
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).unwrap_or_else(|e| panic!("module rejected: {e}"));
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[])
            .unwrap_or_else(|e| panic!("module failed to instantiate: {e}"));
        instance
            .get_typed_func::<P, R>(&mut store, name)
            .unwrap_or_else(|e| panic!("`{name}` is not exported with that signature: {e}"))
            .call(&mut store, params)
            .unwrap_or_else(|e| panic!("`{name}` trapped: {e}"))
    }

    /// The program of the report: two bindings, one value.
    #[test]
    fn two_structs_holding_the_same_value_are_equal() {
        cov_mark::check!(wasm_codegen_compound_equality);
        assert_eq!(call::<(), i32>("equal_values", ()), 1);
    }

    #[test]
    fn struct_equality_follows_the_field_values() {
        assert_eq!(call::<(i32, i32), i32>("points_equal", (3, 3)), 1);
        assert_eq!(call::<(i32, i32), i32>("points_equal", (3, 4)), 0);
        assert_eq!(call::<(i32, i32), i32>("points_differ", (3, 3)), 0);
        assert_eq!(call::<(i32, i32), i32>("points_differ", (3, 4)), 1);
        assert_eq!(call::<(), i32>("a_binding_equals_itself", ()), 1);
        assert_eq!(call::<(), i32>("two_calls_are_equal", ()), 1);
    }

    /// One field of every width, with padding between them: a change to any one
    /// field, and to either word of the 128-bit one, makes the structs differ.
    #[test]
    fn every_field_of_a_struct_takes_part_in_its_equality() {
        assert_eq!(call::<(i32,), i32>("mixed_with_one_field_changed", (-1,)), 1);
        for field in 0..=6 {
            assert_eq!(
                call::<(i32,), i32>("mixed_with_one_field_changed", (field,)),
                0,
                "a change to field {field} went unnoticed"
            );
        }
    }

    #[test]
    fn nested_structs_are_compared_by_value() {
        assert_eq!(call::<(i32,), i32>("lines_equal", (2,)), 1);
        assert_eq!(call::<(i32,), i32>("lines_equal", (3,)), 0);
    }

    #[test]
    fn a_short_array_is_compared_element_by_element() {
        assert_eq!(call::<(i32,), i32>("short_arrays_equal", (4,)), 1);
        assert_eq!(call::<(i32,), i32>("short_arrays_equal", (5,)), 0);
    }

    /// An array too long to compare inline is compared by a loop, which has to
    /// reach the first element and the last.
    #[test]
    fn a_long_array_is_compared_element_by_element() {
        cov_mark::check!(wasm_codegen_compound_equality_loop);
        assert_eq!(call::<(i32, i64), i32>("long_arrays_equal", (-1, 0)), 1);
        assert_eq!(call::<(i32, i64), i32>("long_arrays_equal", (50, 5)), 1);
        for at in [0, 1, 50, 98, 99] {
            assert_eq!(
                call::<(i32, i64), i32>("long_arrays_equal", (at, 6)),
                0,
                "a change to element {at} went unnoticed"
            );
            assert_eq!(call::<(i32, i64), i32>("long_arrays_differ", (at, 1 << 40)), 1);
        }
        assert_eq!(call::<(i32, i64), i32>("long_arrays_differ", (-1, 0)), 0);
    }

    #[test]
    fn arrays_inside_structs_and_structs_inside_arrays_are_compared_by_value() {
        assert_eq!(call::<(i32, i32, i32), i32>("grids_equal", (-1, 0, 0)), 1);
        assert_eq!(call::<(i32, i32, i32), i32>("grids_equal", (1, 2, 6)), 1);
        assert_eq!(call::<(i32, i32, i32), i32>("grids_equal", (0, 0, 9)), 0);
        assert_eq!(call::<(i32, i32, i32), i32>("grids_equal", (1, 2, 7)), 0);

        // A loop over the rows with a loop over each row's values inside it.
        assert_eq!(call::<(i32, i32, i64), i32>("rows_equal", (-1, 0, 0)), 1);
        assert_eq!(call::<(i32, i32, i64), i32>("rows_equal", (2, 19, 3)), 1);
        for (row, at) in [(0, 0), (1, 7), (2, 19)] {
            assert_eq!(
                call::<(i32, i32, i64), i32>("rows_equal", (row, at, 4)),
                0,
                "a change to row {row}, value {at} went unnoticed"
            );
        }
    }

    #[test]
    fn a_compound_comparison_composes_with_other_operators() {
        assert_eq!(call::<(i32,), i32>("equality_is_an_operand", (7,)), 1);
        assert_eq!(call::<(i32,), i32>("equality_is_an_operand", (8,)), 0);
    }
}
