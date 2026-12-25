//! One copy of each routine code generation synthesizes: which functions of a
//! library are replaced by one the output already has, what the kept copy is
//! called, and what the records of the inputs then say about it.
//!
//! In most fixtures a routine adds a constant to its argument, so a call that
//! reaches another module's routine is a wrong result.

use std::collections::{BTreeMap, BTreeSet};

use inf_wasmparser::{KnownCustom, Name, Operator, Parser, Payload, TypeRef};
use inference_hassert::{HAssert, HFnRef, HSpecEntry, HSpecMap, HTerm, ReachMeta, SpecKind};
use inference_wasm_linker::{ExternalSpecPolicy, LinkError, LinkOptions, link_with_options};
use wasmtime::{Engine, Instance, Module, Store};

const CHECKED: &str = "inference.checked";
const ELIDED: &str = "inference.bounds_elided";
const SPEC_FUNCS: &str = "inference.spec_funcs";

/// The payload of a function-list section whose producer can no longer name the
/// functions.
const OPAQUE: &[u8] = &[2];

/// A library to link, by logical module.
type Library<'a> = (&'a str, &'a [u8]);

fn wasm(wat: &str) -> Vec<u8> {
    wat::parse_str(wat).unwrap_or_else(|e| panic!("invalid WAT fixture: {e}\n{wat}"))
}

/// The routine `__inf_x`, adding `n` to its argument.
fn adds(n: i32) -> String {
    format!("(func $__inf_x (param i32) (result i32) local.get 0 i32.const {n} i32.add)")
}

/// The library function `f`, returning what `__inf_x` does.
const F: &str = "(func $f (export \"f\") (param i32) (result i32) local.get 0 call $__inf_x)";

/// A library exporting [`F`] over the routine in `items`. `f` is function 0.
fn library(items: &str) -> Vec<u8> {
    wasm(&format!("(module {F} {items})"))
}

/// The program function `own`, returning what the program's `__inf_x` does.
const OWN: &str = "(func $own (export \"own\") (param i32) (result i32) local.get 0 call $__inf_x)";

/// A program that imports each `(module, field)` as `module.field` and exports a
/// function `module_field` calling it, beside `items`.
fn program(imports: &[(&str, &str)], items: &str) -> Vec<u8> {
    let mut declared = String::new();
    let mut callers = String::new();
    for (module, field) in imports {
        declared += &format!(
            "(import \"{module}\" \"{field}\" (func ${module}.{field} (param i32) (result i32)))"
        );
        callers += &format!(
            "(func ${module}_{field} (export \"{module}_{field}\") (param i32) (result i32)
               local.get 0 call ${module}.{field})"
        );
    }
    wasm(&format!("(module {declared} {callers} {items})"))
}

fn try_link(
    main: &[u8],
    libraries: &[Library],
    policy: ExternalSpecPolicy,
) -> Result<Vec<u8>, LinkError> {
    let options = LinkOptions {
        external_specs: policy,
        ..LinkOptions::default()
    };
    link_with_options(main, libraries, None, &options).map(|output| output.wasm)
}

fn link(main: &[u8], libraries: &[Library]) -> Vec<u8> {
    try_link(main, libraries, ExternalSpecPolicy::default())
        .unwrap_or_else(|e| panic!("links: {e}"))
}

/// One function a module defines.
struct Function {
    index: u32,
    /// Empty when the `name` section leaves it out.
    name: String,
    body: Vec<u8>,
    calls: Vec<u32>,
}

/// The functions `module` defines, in index order.
fn functions(module: &[u8]) -> Vec<Function> {
    let mut names = BTreeMap::new();
    let mut functions = Vec::new();
    let mut index = 0;
    for payload in Parser::new(0).parse_all(module) {
        match payload.expect("a valid module") {
            Payload::ImportSection(section) => {
                for import in section {
                    if matches!(import.expect("an import").ty, TypeRef::Func(_)) {
                        index += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let operators = body.get_operators_reader().expect("a body");
                let calls = operators
                    .into_iter()
                    .filter_map(|op| match op.expect("an operator") {
                        Operator::Call { function_index } => Some(function_index),
                        _ => None,
                    })
                    .collect();
                functions.push(Function {
                    index,
                    name: String::new(),
                    body: module[body.range()].to_vec(),
                    calls,
                });
                index += 1;
            }
            Payload::CustomSection(section) => {
                let KnownCustom::Name(subsections) = section.as_known() else {
                    continue;
                };
                for subsection in subsections {
                    if let Name::Function(map) = subsection.expect("a name subsection") {
                        for naming in map {
                            let naming = naming.expect("a name");
                            names.insert(naming.index, naming.name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for function in &mut functions {
        function.name = names.remove(&function.index).unwrap_or_default();
    }
    functions
}

/// The names of a linked module's functions, in index order. No two are equal.
fn names(module: &[u8]) -> Vec<String> {
    let names: Vec<String> = functions(module).into_iter().map(|f| f.name).collect();
    let distinct: BTreeSet<&String> = names.iter().collect();
    assert_eq!(distinct.len(), names.len(), "{names:?}");
    names
}

fn find(module: &[u8], name: &str) -> Function {
    functions(module)
        .into_iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function is named `{name}`"))
}

/// The name of the one function that `caller` calls.
fn callee(module: &[u8], caller: &str) -> String {
    let calls = find(module, caller).calls;
    assert_eq!(calls.len(), 1, "`{caller}`");
    functions(module)
        .into_iter()
        .find(|function| function.index == calls[0])
        .expect("a linked module defines what it calls")
        .name
}

fn call(module: &[u8], export: &str, argument: i32) -> i32 {
    let engine = Engine::default();
    let module = Module::new(&engine, module).expect("a valid module");
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).expect("instantiates");
    instance
        .get_typed_func::<i32, i32>(&mut store, export)
        .expect("exported")
        .call(&mut store, argument)
        .expect("no trap")
}

fn section(module: &[u8], name: &str) -> Option<Vec<u8>> {
    Parser::new(0)
        .parse_all(module)
        .find_map(|payload| match payload.expect("a valid module") {
            Payload::CustomSection(section) if section.name() == name => {
                Some(section.data().to_vec())
            }
            _ => None,
        })
}

/// `module` with one more custom section.
fn with_section(module: &[u8], name: &str, payload: &[u8]) -> Vec<u8> {
    use wasm_encoder::{CustomSection, Encode, Section};
    let section = CustomSection {
        name: name.into(),
        data: payload.into(),
    };
    let mut out = module.to_vec();
    out.push(section.id());
    section.encode(&mut out);
    out
}

/// The exact form of a function-list section, over small indices.
fn listing(module: &[u8], names: &[&str]) -> Vec<u8> {
    let mut payload = vec![1, u8::try_from(names.len()).expect("few")];
    payload.extend(names.iter().map(|name| small(find(module, name).index)));
    payload
}

/// `index` as the single LEB128 byte it takes.
fn small(index: u32) -> u8 {
    assert!(index < 0x80);
    u8::try_from(index).expect("small")
}

/// `module` with its function `function` listed under the specification `S`.
fn with_spec_function(module: &[u8], function: &str) -> Vec<u8> {
    let index = small(find(module, function).index);
    with_section(module, SPEC_FUNCS, &[1, 1, 1, b'S', 1, index])
}

/// Every order of `items`.
fn orders<T: Copy>(items: &[T]) -> Vec<Vec<T>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for (position, &first) in items.iter().enumerate() {
        let mut rest = items.to_vec();
        rest.remove(position);
        for mut order in orders(&rest) {
            order.insert(0, first);
            all.push(order);
        }
    }
    all
}

// ---------------------------------------------------------------------------
// What is shared.
// ---------------------------------------------------------------------------

#[test]
fn a_library_uses_the_programs_copy() {
    let main = program(&[("a", "f")], &format!("{OWN} {}", adds(10)));
    let linked = link(&main, &[("a", &library(&adds(10)))]);
    assert_eq!(names(&linked), ["a_f", "own", "__inf_x", "a::f"]);
    assert_eq!(callee(&linked, "a::f"), "__inf_x");
    assert_eq!(callee(&linked, "own"), "__inf_x");
    assert_eq!((call(&linked, "own", 5), call(&linked, "a_f", 5)), (15, 15));
}

#[test]
fn later_libraries_use_the_first_ones_copy() {
    let lib = library(&adds(10));
    let main = program(&[("a", "f"), ("b", "f"), ("c", "f")], "");
    let linked = link(&main, &[("a", &lib), ("b", &lib), ("c", &lib)]);
    assert_eq!(
        names(&linked),
        ["a_f", "b_f", "c_f", "a::f", "__inf_x", "b::f", "c::f"]
    );
    for module in ["a", "b", "c"] {
        assert_eq!(callee(&linked, &format!("{module}::f")), "__inf_x");
        assert_eq!(call(&linked, &format!("{module}_f"), 5), 15);
    }
}

#[test]
fn a_routine_is_found_whatever_index_and_types_its_module_gives_it() {
    let lib = wasm(&format!(
        "(module (type (func (param i64 i64))) (type (func (result i64)))
           (func $unused (type 0)) {} {F})",
        adds(10)
    ));
    let main = program(&[("a", "f")], &format!("{OWN} {}", adds(10)));
    assert_ne!(find(&lib, "__inf_x").index, find(&main, "__inf_x").index);
    let linked = link(&main, &[("a", &lib)]);
    assert_eq!(names(&linked), ["a_f", "own", "__inf_x", "a::f"]);
    assert_eq!(call(&linked, "a_f", 5), 15);
}

/// The routines code generation emits write their second word through a pointer,
/// so an access to the one memory must not stop them from being shared.
#[test]
fn a_routine_that_accesses_memory_is_shared() {
    let stores = "(func $__inf_x (param i32 i64) local.get 0 local.get 1 i64.const 3 i64.mul i64.store)";
    let module = |head: &str, name: &str, result: &str| {
        wasm(&format!(
            "(module {head} (memory (export \"memory\") 1 1)
               (global $sp (export \"__stack_pointer\") (mut i32) (i32.const 65536))
               (func ${name} (export \"{name}\") (param i32) (result i32) (local $fp i32) (local $r i32)
                 global.get $sp i32.const 16 i32.sub local.tee $fp global.set $sp
                 local.get $fp local.get 0 i64.extend_i32_s call $__inf_x
                 local.get $fp i32.load {result} local.set $r
                 local.get $r local.get $fp i32.const 16 i32.add global.set $sp)
               {stores})"
        ))
    };
    let import = "(import \"a\" \"f\" (func $f (param i32) (result i32)))";
    let main = module(import, "run", "call $f");
    let linked = link(&main, &[("a", &module("", "f", "i32.const 1 i32.add"))]);
    assert_eq!(names(&linked), ["run", "__inf_x", "a::f"]);
    assert_eq!(call(&linked, "run", 5), 46);
}

// ---------------------------------------------------------------------------
// What is not.
// ---------------------------------------------------------------------------

/// A library whose function differs from the program's in one respect.
struct Unshared {
    what: &'static str,
    /// The program's items beside [`OWN`], the first of which is function 3.
    program: String,
    library: Vec<u8>,
    /// Whether the two bodies are the same bytes, so that another reason keeps
    /// them apart.
    same_bytes: bool,
    /// The name of the library's own copy in the output.
    copy: &'static str,
    /// What the program's `own` and the library's `f` return for 5.
    results: (i32, i32),
}

#[test]
fn a_function_that_differs_in_one_respect_keeps_its_own_body() {
    let wide = "(func (export \"f\") (param i32) (result i32)
        local.get 0 i64.extend_i32_u call $__inf_x i32.wrap_i64 i32.const 1 i32.add)";
    let cases = [
        Unshared {
            what: "another body",
            program: adds(10),
            library: library(&adds(20)),
            same_bytes: false,
            copy: "a::#__inf_x",
            results: (15, 25),
        },
        Unshared {
            what: "a local more",
            program: adds(10),
            library: library(&adds(10).replace("(result i32)", "(result i32) (local i32)")),
            same_bytes: false,
            copy: "a::#__inf_x",
            results: (15, 15),
        },
        Unshared {
            what: "another signature",
            program: "(func $__inf_x (param i32) (result i32) local.get 0)".into(),
            library: wasm(&format!(
                "(module {wide} (func $__inf_x (param i64) (result i64) local.get 0))"
            )),
            same_bytes: true,
            copy: "a::#__inf_x",
            results: (5, 6),
        },
        Unshared {
            what: "a call",
            program: "(func $one (result i32) i32.const 10)
                (func $__inf_x (param i32) (result i32) local.get 0 call 3 i32.add)"
                .into(),
            library: library(
                "(func $a) (func $b)
                 (func $two (result i32) i32.const 20)
                 (func $__inf_x (param i32) (result i32) local.get 0 call 3 i32.add)",
            ),
            same_bytes: true,
            copy: "a::#__inf_x",
            results: (15, 25),
        },
        Unshared {
            what: "a global",
            program: "(global i32 (i32.const 10))
                (func $__inf_x (param i32) (result i32) local.get 0 global.get 0 i32.add)"
                .into(),
            library: library(
                "(global i32 (i32.const 20))
                 (func $__inf_x (param i32) (result i32) local.get 0 global.get 0 i32.add)",
            ),
            same_bytes: true,
            copy: "a::#__inf_x",
            results: (15, 25),
        },
        Unshared {
            what: "a name without the prefix",
            program: adds(10).replace("$__inf_x", "$__inf_x (@name \"helper\")"),
            library: library(&adds(10).replace("$__inf_x", "$__inf_x (@name \"helper\")")),
            same_bytes: true,
            copy: "a::#helper",
            results: (15, 15),
        },
        Unshared {
            what: "a name with the separator",
            program: adds(10).replace("$__inf_x", "$__inf_x (@name \"__inf_x::y\")"),
            library: library(&adds(10).replace("$__inf_x", "$__inf_x (@name \"__inf_x::y\")")),
            same_bytes: true,
            copy: "a::#__inf_x::y",
            results: (15, 15),
        },
        Unshared {
            what: "another routine's name",
            program: adds(10).replace("$__inf_x", "$__inf_x (@name \"__inf_y\")"),
            library: library(&adds(10)),
            same_bytes: true,
            copy: "__inf_x",
            results: (15, 15),
        },
        Unshared {
            what: "no name in the library",
            program: adds(10),
            library: wasm(
                "(module (func (export \"f\") (param i32) (result i32) local.get 0 call 1)
                   (func (param i32) (result i32) local.get 0 i32.const 10 i32.add))",
            ),
            same_bytes: true,
            copy: "a::#func_4",
            results: (15, 15),
        },
    ];
    for case in cases {
        let what = case.what;
        let main = program(&[("a", "f")], &format!("{OWN} {}", case.program));
        let callee_body = |module: &[u8], caller: usize| {
            let functions = functions(module);
            let callee = functions[caller].calls[0];
            let callee = functions.into_iter().find(|f| f.index == callee);
            callee.expect("defined").body
        };
        // `own` is the second function the program defines, `f` the library's first.
        assert_eq!(
            callee_body(&main, 1) == callee_body(&case.library, 0),
            case.same_bytes,
            "{what}"
        );
        let linked = link(&main, &[("a", &case.library)]);
        let names = names(&linked);
        assert_eq!(callee(&linked, "a::f"), case.copy, "{what}: {names:?}");
        assert_ne!(callee(&linked, "own"), case.copy, "{what}: {names:?}");
        assert_eq!(
            (call(&linked, "own", 5), call(&linked, "a_f", 5)),
            case.results,
            "{what}"
        );
    }
}

/// The program's copy is only known by its name, so without one the library's is
/// the first the output knows of.
#[test]
fn a_program_that_does_not_name_its_routine_does_not_lend_it() {
    // Two imports, their callers and `own` come before the routine.
    let own = "(func (export \"own\") (param i32) (result i32) local.get 0 call 5)
               (func (param i32) (result i32) local.get 0 i32.const 10 i32.add)";
    let main = program(&[("a", "f"), ("b", "f")], own);
    let lib = library(&adds(10));
    let linked = link(&main, &[("a", &lib), ("b", &lib)]);
    let all: Vec<String> = functions(&linked).into_iter().map(|f| f.name).collect();
    assert_eq!(all, ["a_f", "b_f", "", "", "a::f", "__inf_x", "b::f"]);
    for export in ["own", "a_f", "b_f"] {
        assert_eq!(call(&linked, export, 5), 15);
    }
}

/// The proof translation leaves specification functions out, so a body that
/// called one would have no callee there.
#[test]
fn a_specification_function_of_the_program_is_not_used() {
    let main = program(&[("a", "f"), ("b", "f")], &format!("{OWN} {}", adds(10)));
    let lib = library(&adds(10));
    let libraries: [Library; 2] = [("a", &lib), ("b", &lib)];
    let shared = link(&with_spec_function(&main, "own"), &libraries);
    assert_eq!(callee(&shared, "a::f"), "__inf_x");
    let linked = link(&with_spec_function(&main, "__inf_x"), &libraries);
    assert_eq!(callee(&linked, "own"), "__inf_x");
    for caller in ["a::f", "b::f"] {
        assert_eq!(callee(&linked, caller), "a::#__inf_x");
    }
    assert_eq!(names(&linked).len(), 7);
    assert_eq!((call(&linked, "a_f", 5), call(&linked, "b_f", 5)), (15, 15));
}

// ---------------------------------------------------------------------------
// Names and roots.
// ---------------------------------------------------------------------------

#[test]
fn a_second_body_under_one_name_is_marked_with_its_module() {
    let (ten, twenty) = (library(&adds(10)), library(&adds(20)));
    let main = program(&[("a", "f"), ("b", "f"), ("c", "f")], "");
    // `c` brings the second body again, which is found under its marked name.
    let linked = link(&main, &[("a", &ten), ("b", &twenty), ("c", &twenty)]);
    assert_eq!(
        names(&linked),
        ["a_f", "b_f", "c_f", "a::f", "__inf_x", "b::f", "b::#__inf_x", "c::f"]
    );
    assert_eq!(callee(&linked, "a::f"), "__inf_x");
    for caller in ["b::f", "c::f"] {
        assert_eq!(callee(&linked, caller), "b::#__inf_x");
    }
    for (export, want) in [("a_f", 15), ("b_f", 25), ("c_f", 25)] {
        assert_eq!(call(&linked, export, 5), want, "{export}");
    }
}

/// An obligation applies a root by its import field, so the routine a library
/// exports keeps a body under that name, and nobody else's calls go to it.
#[test]
fn an_exported_routine_keeps_its_own_body() {
    let a = library(&adds(10).replace("$__inf_x", "$__inf_x (export \"g\")"));
    let b = library(&adds(10));
    for own in [String::new(), format!("{OWN} {}", adds(10))] {
        for imports in orders(&[("a", "f"), ("a", "g"), ("b", "f")]) {
            let main = program(&imports, &own);
            let linked = link(&main, &[("a", &a), ("b", &b)]);
            let mut all: Vec<String> = names(&linked);
            all.retain(|name| name != "own");
            all.sort_unstable();
            assert_eq!(
                all,
                ["__inf_x", "a::f", "a::g", "a_f", "a_g", "b::f", "b_f"],
                "{imports:?}"
            );
            assert_eq!(callee(&linked, "a_g"), "a::g", "{imports:?}");
            assert_eq!(callee(&linked, "a::f"), "a::g", "{imports:?}");
            assert_eq!(callee(&linked, "b::f"), "__inf_x", "{imports:?}");
            for export in ["a_f", "a_g", "b_f"] {
                assert_eq!(call(&linked, export, 5), 15, "{imports:?}");
            }
        }
    }
}

#[test]
fn every_import_order_gives_the_same_functions_and_results() {
    let (ten, twenty) = (library(&adds(10)), library(&adds(20)));
    let libraries: [Library; 3] = [("a", &ten), ("b", &twenty), ("c", &ten)];
    for own in [None, Some(10), Some(20), Some(30)] {
        let items = own.map_or(String::new(), |n| format!("{OWN} {}", adds(n)));
        let mut seen = BTreeSet::new();
        for order in orders(&[0usize, 1, 2]) {
            let imports: Vec<(&str, &str)> = order.iter().map(|&i| (libraries[i].0, "f")).collect();
            let main = program(&imports, &items);
            let linked = link(&main, &libraries);
            let given: Vec<Library> = order.iter().map(|&i| libraries[i]).collect();
            assert_eq!(link(&main, &given), linked, "the libraries come in no order");
            for (export, want) in [("a_f", 15), ("b_f", 25), ("c_f", 15)] {
                assert_eq!(call(&linked, export, 5), want, "{imports:?}");
            }
            if let Some(n) = own {
                assert_eq!(call(&linked, "own", 5), n + 5, "{imports:?}");
            }
            let names = names(&linked);
            assert_eq!(names.iter().filter(|name| *name == "__inf_x").count(), 1, "{names:?}");
            // A caller's body holds an index, which the order may move.
            let mut bodies: Vec<Vec<u8>> = functions(&linked)
                .into_iter()
                .map(|f| if f.calls.is_empty() { f.body } else { Vec::new() })
                .collect();
            bodies.sort_unstable();
            seen.insert(bodies);
        }
        assert_eq!(seen.len(), 1, "one set of functions, whatever the order");
        let bodies = seen.first().expect("one");
        let routines = bodies.iter().filter(|body| !body.is_empty()).count();
        assert_eq!(routines, if own == Some(30) { 3 } else { 2 });
    }
}

// ---------------------------------------------------------------------------
// The records of which functions trap, and which lost a bounds check.
// ---------------------------------------------------------------------------

/// `main` with an `exists` obligation about its function `holds`.
fn with_exists_obligation(main: &[u8]) -> Vec<u8> {
    let meta = ReachMeta {
        entry_arity: 1,
        visible_locs: vec![0],
    };
    let entry = HSpecEntry::new(HFnRef("S.holds".into()), HAssert::True, SpecKind::Exists(meta));
    let mut obligations = HSpecMap::default();
    obligations.insert("S".into(), vec![entry]);
    let main = with_spec_function(main, "holds");
    with_section(
        &main,
        inference_hassert::HSPECS_SECTION_NAME,
        &inference_hassert::encode(&obligations),
    )
}

/// A program function that only calls `callee`.
fn holds(callee: &str) -> String {
    format!("(func $holds (param i32) local.get 0 call ${callee} drop)")
}

/// The function that a refused `exists` obligation reaches, and the library the
/// report blames.
fn reached(main: &[u8], libraries: &[Library]) -> (String, Option<String>) {
    match try_link(main, libraries, ExternalSpecPolicy::default()) {
        Err(LinkError::CheckedGuardUnderReachabilitySpec {
            guarded_function,
            external,
            ..
        }) => (guarded_function, external),
        Err(e) => panic!("refused for another reason: {e}"),
        Ok(_) => panic!("must be refused"),
    }
}

/// The body is the program's, whose own record says it does not trap.
#[test]
fn an_opaque_library_does_not_mark_the_programs_routine() {
    let lib = with_section(&library(&adds(10)), CHECKED, OPAQUE);
    let libraries: [Library; 1] = [("a", &lib)];
    let main = |reaches: &str| {
        let items = format!("{OWN} {} {}", adds(10), holds(reaches));
        with_exists_obligation(&program(&[("a", "f")], &items))
    };
    for own in ["__inf_x", "own"] {
        let linked = link(&main(own), &libraries);
        assert_eq!(callee(&linked, "a::f"), "__inf_x", "shared all the same");
        assert_eq!(section(&linked, CHECKED).as_deref(), Some(OPAQUE));
    }
    for library in ["a.f", "a_f"] {
        let (function, external) = reached(&main(library), &libraries);
        assert_eq!(external.as_deref(), Some("a"));
        assert!(function.contains("a function of linked module `a`"), "{function}");
    }
}

/// The program's own record says which of its functions trap, and the routine is
/// not among them.
#[test]
fn an_exact_program_answers_for_the_routine_an_opaque_library_shares() {
    let lib = with_section(&library(&adds(10)), CHECKED, OPAQUE);
    let items = format!("{OWN} {} {}", adds(10), holds("__inf_x"));
    let main = program(&[("a", "f")], &items);
    let main = with_section(&main, CHECKED, &listing(&main, &["own"]));
    let linked = link(&with_exists_obligation(&main), &[("a", &lib)]);
    assert_eq!(section(&linked, CHECKED).as_deref(), Some(OPAQUE));
}

/// `b` says that it has no trapping function, the routine included, whichever
/// library brought the copy.
#[test]
fn an_opaque_library_does_not_mark_a_routine_another_library_answers_for() {
    let opaque = with_section(&library(&adds(10)), CHECKED, OPAQUE);
    let plain = library(&adds(10));
    let libraries: [Library; 2] = [("a", &opaque), ("b", &plain)];
    for imports in orders(&[("a", "f"), ("b", "f")]) {
        let main = |reaches: &str| with_exists_obligation(&program(&imports, &holds(reaches)));
        let linked = link(&main("b.f"), &libraries);
        assert_eq!(callee(&linked, "a::f"), callee(&linked, "b::f"));
        assert_eq!(section(&linked, CHECKED).as_deref(), Some(OPAQUE));
        assert_eq!(reached(&main("a.f"), &libraries).1.as_deref(), Some("a"));
    }
}

#[test]
fn a_library_that_lists_the_shared_routine_marks_it() {
    let lib = library(&adds(10));
    let guarded = with_section(&lib, CHECKED, &listing(&lib, &["__inf_x"]));
    let items = format!("{OWN} {} {}", adds(10), holds("own"));
    let imports = [("a", "f"), ("b", "f")];
    let main = program(&imports, &items);
    for libraries in orders::<Library>(&[("a", &guarded), ("b", &lib)]) {
        let linked = link(&main, &libraries);
        assert_eq!(callee(&linked, "a::f"), "__inf_x");
        assert_eq!(section(&linked, CHECKED), Some(listing(&linked, &["__inf_x"])));
        let (function, external) = reached(&with_exists_obligation(&main), &libraries);
        assert!(function.starts_with("`__inf_x`"), "{function}");
        assert_eq!(external.as_deref(), Some("a"));
        // The program's own word comes first.
        let listed = with_section(&main, CHECKED, &listing(&main, &["__inf_x"]));
        let (function, external) = reached(&with_exists_obligation(&listed), &libraries);
        assert!(function.starts_with("`__inf_x`"), "{function}");
        assert_eq!(external, None);
    }
    // A list that names another function says the routine does not trap.
    let other = with_section(&lib, CHECKED, &listing(&lib, &["f"]));
    let linked = link(&with_exists_obligation(&main), &[("a", &other), ("b", &lib)]);
    assert_eq!(section(&linked, CHECKED), Some(listing(&linked, &["a::f"])));
}

#[test]
fn the_record_of_unchecked_accesses_follows_the_shared_routine() {
    let lib = library(&adds(10));
    let main = program(&[("a", "f"), ("b", "f")], &format!("{OWN} {}", adds(10)));
    let with = |payload: &[u8]| with_section(&lib, ELIDED, payload);
    let linked = |b: &[u8]| link(&main, &[("a", &lib), ("b", b)]);
    let exact = linked(&with(&listing(&lib, &["f", "__inf_x"])));
    let expected = listing(&exact, &["__inf_x", "b::f"]);
    assert_eq!(section(&exact, ELIDED), Some(expected));
    assert_eq!(section(&exact, CHECKED), None);
    let opaque = linked(&with(OPAQUE));
    assert_eq!(section(&opaque, ELIDED).as_deref(), Some(OPAQUE));
}

// ---------------------------------------------------------------------------
// Adopted obligations.
// ---------------------------------------------------------------------------

/// `module` shipping one universal obligation, under the specification `S`, that
/// applies `symbol`.
fn with_universal_obligation(module: &[u8], symbol: &str) -> Vec<u8> {
    let applied = HTerm::App(HFnRef(symbol.into()), vec![HTerm::Local(0)]);
    let entry = HSpecEntry::new(HFnRef("S.claim".into()), HAssert::nz(applied), SpecKind::Forall);
    let mut obligations = HSpecMap::default();
    obligations.insert("S".into(), vec![entry]);
    let module = with_section(module, SPEC_FUNCS, &[1, 1, 1, b'S', 0]);
    with_section(
        &module,
        inference_hassert::HSPECS_SECTION_NAME,
        &inference_hassert::encode(&obligations),
    )
}

/// The symbol the one obligation of `module` under `spec` applies.
fn applied_symbol(module: &[u8], spec: &str) -> String {
    let payload = section(module, inference_hassert::HSPECS_SECTION_NAME).expect("obligations");
    let obligations = inference_hassert::decode(&payload).expect("decodes");
    let [entry] = &obligations[spec][..] else {
        panic!("one obligation under `{spec}`");
    };
    let HAssert::Not(claim) = &entry.hassert else {
        panic!("{:?}", entry.hassert);
    };
    let HAssert::TermEq(HTerm::App(symbol, _), _) = &**claim else {
        panic!("{claim:?}");
    };
    symbol.0.clone()
}

/// An obligation of the program that applies a name none of its functions has is
/// refused. A library's routine does not answer for it.
#[test]
fn a_librarys_routine_does_not_answer_for_the_programs_obligation() {
    let twenty = library(&adds(20));
    let unnamed = adds(10).replace("$__inf_x", "$__inf_x (@name \"\")");
    for items in [String::new(), format!("{OWN} {unnamed}")] {
        let main = program(&[("a", "f")], &items);
        assert!(names(&link(&main, &[("a", &twenty)])).contains(&"__inf_x".to_string()));
        let error = try_link(
            &with_universal_obligation(&main, "__inf_x"),
            &[("a", &twenty)],
            ExternalSpecPolicy::default(),
        )
        .expect_err("no function of the program has the name");
        assert_eq!(
            error,
            LinkError::UnresolvedObligationSymbol {
                symbol: "__inf_x".into(),
                merged_roots: vec!["a::f".into()],
            }
        );
    }
}

#[test]
fn an_adopted_obligation_about_a_routine_names_the_kept_copy() {
    let (ten, twenty) = (library(&adds(10)), library(&adds(20)));
    let [a, b, c] = [&ten, &ten, &twenty].map(|lib| with_universal_obligation(lib, "__inf_x"));
    let libraries: [Library; 3] = [("a", &a), ("b", &b), ("c", &c)];
    let imports = [("a", "f"), ("b", "f"), ("c", "f")];
    for (own, [from_a, from_b, from_c]) in [
        (None, ["__inf_x", "__inf_x", "c::#__inf_x"]),
        (Some(10), ["__inf_x", "__inf_x", "c::#__inf_x"]),
        (Some(20), ["a::#__inf_x", "a::#__inf_x", "__inf_x"]),
    ] {
        let items = own.map_or(String::new(), |n| format!("{OWN} {}", adds(n)));
        let linked = try_link(&program(&imports, &items), &libraries, ExternalSpecPolicy::Adopt)
            .unwrap_or_else(|e| panic!("links: {e}"));
        for (module, symbol) in [("a", from_a), ("b", from_b), ("c", from_c)] {
            assert_eq!(applied_symbol(&linked, &format!("{module}_S")), symbol, "{own:?}");
            assert_eq!(callee(&linked, &format!("{module}::f")), symbol, "{own:?}");
        }
    }
}
