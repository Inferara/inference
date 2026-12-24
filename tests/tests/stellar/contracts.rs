//! The deployment tier: real Inference source, compiled by the real compiler
//! path, uploaded to the real Soroban host and invoked.
//!
//! Everything above this file measures a piece. `wrappers` measures the
//! marshalling sequences against hand-assembled modules, `envelope` measures
//! what the host accepts of a module's shape, and the unit tests in
//! `core/stellar-abi` measure the rewrite against synthetic descriptors. None
//! of them compiles a program. This one starts at `.inf` source, runs code
//! generation at the Stellar target, the link and the Val-ABI rewrite — the
//! same three steps `infc --target stellar` runs — and then asks the host to
//! execute the result.
//!
//! # The transparency comparison
//!
//! Every fixture is answered twice: once by the default build under the
//! in-process `wasmtime` tier the rest of this repository uses, and once by the
//! Stellar build under the Soroban host. The two answers must be equal. That is
//! the assertion this tier exists for. Code generation reads no target, so the
//! two artifacts hold the same computation; if the wrapper did anything beyond
//! marshalling — read a different parameter, sign-extend where it should not,
//! keep a payload in the wrong half of the word — the two answers would part.
//! It is also what
//! makes "prove the default build, deploy the Stellar one" a claim about the
//! deployed artifact rather than about its ancestor.
//!
//! The default-build side reads its results as the type the fixture declares,
//! because `u32`, `i32` and `bool` are all one `i32` in an ordinary
//! WebAssembly signature and a raw result cannot say which it is. Only the
//! value is under test there. The *type* is under test on the Stellar side,
//! where the wrapper writes a tag and the host rejects a word whose tag and
//! body disagree.

use inference_tests::corpus::{
    codegen_for_target, compile_for_stellar, compile_for_stellar_with_stack_no_analysis,
    test_data_path, wasm_for_target,
};
use inference_wasm_codegen::Target;
use soroban_env_host::{Host, Val};
use wasmparser::ExternalKind;

use crate::support::{
    Decoded, bool_val, call, decode, describe, fn_call_events, host, i32_val, session, u32_val,
    upload, void_val,
};
use crate::wide_wrappers::{Wide, i128_values, read, u128_values};

/// One argument to a contract method, in the source's own terms.
///
/// The two sides encode it differently — a tagged 64-bit word for the host, a
/// plain `i32` or a pair of `i64` words for the default build — which is exactly
/// the difference under test, so the case table names the source value and each
/// side encodes it.
#[derive(Clone, Copy, Debug)]
enum Arg {
    U32(u32),
    I32(i32),
    Bool(bool),
    Wide(Wide),
}

impl Arg {
    /// The tagged word a contract caller passes.
    fn as_val(self, host: &Host) -> Val {
        match self {
            Self::U32(v) => u32_val(v),
            Self::I32(v) => i32_val(v),
            Self::Bool(v) => bool_val(v),
            Self::Wide(v) => v.val(host),
        }
    }

    /// The plain values an ordinary WebAssembly caller passes: one, or the low
    /// and the high word of a 128-bit integer.
    fn as_core(self) -> Vec<wasmtime::Val> {
        match self {
            Self::U32(v) => vec![wasmtime::Val::I32(v.cast_signed())],
            Self::I32(v) => vec![wasmtime::Val::I32(v)],
            Self::Bool(v) => vec![wasmtime::Val::I32(i32::from(v))],
            Self::Wide(v) => {
                let (lo, hi) = v.words();
                [lo, hi].map(|word| wasmtime::Val::I64(word.cast_signed())).to_vec()
            }
        }
    }
}

/// What a contract method answered, in the source's own terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    U32(u32),
    I32(i32),
    Bool(bool),
    Wide(Wide),
    Void,
}

impl Answer {
    /// Reads the word a contract returned.
    ///
    /// # Panics
    ///
    /// Panics on a word no contract method answers with, and on a 128-bit value
    /// in the other of its two forms than the one the host itself gives it.
    fn read_val(host: &Host, returned: Val) -> Self {
        match decode(returned) {
            Decoded::U32(v) => Self::U32(v),
            Decoded::I32(v) => Self::I32(v),
            Decoded::Bool(v) => Self::Bool(v),
            Decoded::Void => Self::Void,
            Decoded::Other { .. } => {
                let (form, value) = read(host, returned);
                assert_eq!(form, value.canonical_form(), "{value:?} came back as {form:?}");
                Self::Wide(value)
            }
            Decoded::Malformed { tag, body } => {
                panic!("the contract returned a malformed word: tag {tag}, body {body:#x}")
            }
        }
    }

    /// Reads a plain WebAssembly result list as the type this answer names.
    ///
    /// # Panics
    ///
    /// Panics if the result list does not have the shape the declared return
    /// type calls for — no results for a `()` (or omitted) return type, one
    /// `i32` otherwise. A 128-bit result is not in the list at all; see
    /// [`default_target_answers`].
    fn read_from(self, results: &[wasmtime::Val]) -> Self {
        if matches!(self, Self::Void) {
            assert!(results.is_empty(), "a unit method returned {results:?}");
            return Self::Void;
        }
        let [wasmtime::Val::I32(raw)] = results else {
            panic!("expected exactly one i32 result, got {results:?}")
        };
        match self {
            Self::U32(_) => Self::U32(raw.cast_unsigned()),
            Self::I32(_) => Self::I32(*raw),
            Self::Bool(_) => Self::Bool(*raw != 0),
            Self::Wide(_) => panic!("a 128-bit result is stored, not returned"),
            Self::Void => unreachable!("the unit case returned above"),
        }
    }
}

/// One invocation of one contract method, with the answer the source says it
/// must give.
struct Case {
    /// The fixture file under `test_data/stellar`, without its extension.
    fixture: &'static str,
    method: &'static str,
    args: &'static [Arg],
    expect: Answer,
}

/// The scalar set in every position a contract method has.
///
/// Read down the `fixture` column: parameters with no answer, an answer with
/// no parameters, neither, both together, a boolean round trip, a boolean
/// computed from an unsigned argument, a negative integer round trip, the most
/// negative integer there is, two methods in one contract, the widest method
/// the host will dispatch to, a body that needs linear memory, a private
/// function sitting ahead of the exported ones, `main` beside another
/// method, a method reading a module constant from the data segment, and the
/// 128-bit integers alone and beside everything else. Their boundary values are
/// swept by [`both_builds_echo_every_128_bit_boundary_value`].
const CASES: &[Case] = &[
    Case {
        fixture: "params_only",
        method: "record",
        args: &[Arg::U32(7), Arg::I32(-9), Arg::Bool(true)],
        expect: Answer::Void,
    },
    Case { fixture: "return_only", method: "answer", args: &[], expect: Answer::U32(42) },
    Case { fixture: "zero_parameter", method: "tick", args: &[], expect: Answer::Void },
    Case {
        fixture: "mixed",
        method: "choose",
        args: &[Arg::U32(1), Arg::I32(-5), Arg::Bool(true)],
        expect: Answer::I32(-5),
    },
    Case {
        fixture: "mixed",
        method: "choose",
        args: &[Arg::U32(1), Arg::I32(-5), Arg::Bool(false)],
        expect: Answer::I32(0),
    },
    Case {
        fixture: "bool_round_trip",
        method: "negate",
        args: &[Arg::Bool(true)],
        expect: Answer::Bool(false),
    },
    Case {
        fixture: "bool_round_trip",
        method: "negate",
        args: &[Arg::Bool(false)],
        expect: Answer::Bool(true),
    },
    Case {
        fixture: "bool_from_u32",
        method: "is_zero",
        args: &[Arg::U32(0)],
        expect: Answer::Bool(true),
    },
    Case {
        fixture: "bool_from_u32",
        method: "is_zero",
        args: &[Arg::U32(1)],
        expect: Answer::Bool(false),
    },
    Case {
        fixture: "negative_i32",
        method: "negate_i32",
        args: &[Arg::I32(7)],
        expect: Answer::I32(-7),
    },
    Case {
        fixture: "negative_i32",
        method: "negate_i32",
        args: &[Arg::I32(-7)],
        expect: Answer::I32(7),
    },
    Case {
        fixture: "i32_min",
        method: "passthrough",
        args: &[Arg::I32(i32::MIN)],
        expect: Answer::I32(i32::MIN),
    },
    Case {
        fixture: "i32_min",
        method: "passthrough",
        args: &[Arg::I32(i32::MAX)],
        expect: Answer::I32(i32::MAX),
    },
    Case {
        fixture: "u32_methods",
        method: "identity",
        args: &[Arg::U32(u32::MAX)],
        expect: Answer::U32(u32::MAX),
    },
    Case {
        fixture: "u32_methods",
        method: "identity",
        args: &[Arg::U32(0)],
        expect: Answer::U32(0),
    },
    Case {
        fixture: "u32_methods",
        method: "add",
        args: &[Arg::U32(2), Arg::U32(40)],
        expect: Answer::U32(42),
    },
    Case {
        fixture: "max_arity",
        method: "widest",
        args: WIDEST_ARGS,
        expect: Answer::U32(1217),
    },
    Case {
        fixture: "const_table",
        method: "rate",
        args: &[Arg::U32(2)],
        expect: Answer::U32(25),
    },
    Case {
        fixture: "const_table",
        method: "rate",
        args: &[Arg::U32(7)],
        expect: Answer::U32(0),
    },
    Case {
        fixture: "array_local",
        method: "pick",
        args: &[Arg::I32(0)],
        expect: Answer::U32(10),
    },
    Case {
        fixture: "array_local",
        method: "pick",
        args: &[Arg::I32(3)],
        expect: Answer::U32(40),
    },
    Case {
        fixture: "private_helper",
        method: "tripled",
        args: &[Arg::U32(4)],
        expect: Answer::U32(12),
    },
    Case {
        fixture: "private_helper",
        method: "plain",
        args: &[Arg::U32(9)],
        expect: Answer::U32(9),
    },
    Case { fixture: "entry_main", method: "main", args: &[], expect: Answer::I32(3) },
    Case {
        fixture: "entry_main",
        method: "beside",
        args: &[Arg::U32(9)],
        expect: Answer::U32(9),
    },
    Case {
        fixture: "wide_u128",
        method: "echo",
        args: &[Arg::Wide(Wide::U(u128::MAX))],
        expect: Answer::Wide(Wide::U(u128::MAX)),
    },
    // Both arguments are small and the sum is not.
    Case {
        fixture: "wide_u128",
        method: "add",
        args: &[Arg::Wide(Wide::U((1 << 56) - 1)), Arg::Wide(Wide::U(1))],
        expect: Answer::Wide(Wide::U(1 << 56)),
    },
    // A carry out of the low word.
    Case {
        fixture: "wide_u128",
        method: "add",
        args: &[Arg::Wide(Wide::U(1 << 64)), Arg::Wide(Wide::U(u64::MAX as u128))],
        expect: Answer::Wide(Wide::U((2 << 64) - 1)),
    },
    Case {
        fixture: "wide_i128",
        method: "echo",
        args: &[Arg::Wide(Wide::I(i128::MIN))],
        expect: Answer::Wide(Wide::I(i128::MIN)),
    },
    Case {
        fixture: "wide_i128",
        method: "difference",
        args: &[Arg::Wide(Wide::I(5)), Arg::Wide(Wide::I(12))],
        expect: Answer::Wide(Wide::I(-7)),
    },
    // Two objects whose difference is small.
    Case {
        fixture: "wide_i128",
        method: "difference",
        args: &[Arg::Wide(Wide::I(i128::MIN + 3)), Arg::Wide(Wide::I(i128::MIN))],
        expect: Answer::Wide(Wide::I(3)),
    },
    Case {
        fixture: "wide_mixed",
        method: "settle",
        args: &[
            Arg::U32(7),
            Arg::Wide(Wide::I(-(1 << 90))),
            Arg::Bool(true),
            Arg::Wide(Wide::U(1 << 100)),
        ],
        expect: Answer::Wide(Wide::I(-(1 << 90) - 7)),
    },
    Case {
        fixture: "wide_mixed",
        method: "settle",
        args: &[
            Arg::U32(7),
            Arg::Wide(Wide::I(1 << 90)),
            Arg::Bool(false),
            Arg::Wide(Wide::U(1000)),
        ],
        expect: Answer::Wide(Wide::I(0)),
    },
    Case {
        fixture: "wide_mixed",
        method: "within",
        args: &[Arg::Wide(Wide::U(41)), Arg::U32(41)],
        expect: Answer::Bool(true),
    },
    Case {
        fixture: "wide_mixed",
        method: "within",
        args: &[Arg::Wide(Wide::U((1 << 64) + 41)), Arg::U32(41)],
        expect: Answer::Bool(false),
    },
    Case {
        fixture: "wide_mixed",
        method: "widen",
        args: &[Arg::I32(-9)],
        expect: Answer::Wide(Wide::I(9)),
    },
    Case {
        fixture: "wide_mixed",
        method: "fee",
        args: &[Arg::U32(1)],
        expect: Answer::Wide(Wide::U(1 << 56)),
    },
    Case {
        fixture: "wide_mixed",
        method: "fee",
        args: &[Arg::U32(2)],
        expect: Answer::Wide(Wide::U(u128::MAX)),
    },
    Case {
        fixture: "wide_mixed",
        method: "narrow",
        args: &[Arg::U32(9)],
        expect: Answer::U32(9),
    },
];

/// Thirty-two arguments, the most the host will dispatch, each distinct so a
/// wrapper that unwrapped the wrong one would answer with the wrong number
/// rather than with the right one by coincidence.
const WIDEST_ARGS: &[Arg] = &[
    Arg::U32(1000), Arg::U32(1007), Arg::U32(1014), Arg::U32(1021),
    Arg::U32(1028), Arg::U32(1035), Arg::U32(1042), Arg::U32(1049),
    Arg::U32(1056), Arg::U32(1063), Arg::U32(1070), Arg::U32(1077),
    Arg::U32(1084), Arg::U32(1091), Arg::U32(1098), Arg::U32(1105),
    Arg::U32(1112), Arg::U32(1119), Arg::U32(1126), Arg::U32(1133),
    Arg::U32(1140), Arg::U32(1147), Arg::U32(1154), Arg::U32(1161),
    Arg::U32(1168), Arg::U32(1175), Arg::U32(1182), Arg::U32(1189),
    Arg::U32(1196), Arg::U32(1203), Arg::U32(1210), Arg::U32(1217),
];

/// The parts of a compiled contract's shape this tier asserts on.
struct Shape {
    /// Every export, in section order.
    exports: Vec<(String, ExternalKind)>,
    /// Each declared linear memory, as its minimum and maximum page counts.
    memories: Vec<(u64, Option<u64>)>,
    /// How many data segments the module carries.
    data_segments: usize,
}

impl Shape {
    /// Reads the sections a contract's shape is asserted on out of its bytes.
    ///
    /// # Panics
    ///
    /// Panics if `wasm` is not a readable WebAssembly module.
    fn of(wasm: &[u8]) -> Self {
        let mut shape = Self { exports: Vec::new(), memories: Vec::new(), data_segments: 0 };
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            match payload.expect("the compiled contract parses") {
                wasmparser::Payload::ExportSection(section) => {
                    for export in section {
                        let export = export.expect("a readable export entry");
                        shape.exports.push((export.name.to_owned(), export.kind));
                    }
                }
                wasmparser::Payload::MemorySection(section) => {
                    for memory in section {
                        let memory = memory.expect("a readable memory entry");
                        shape.memories.push((memory.initial, memory.maximum));
                    }
                }
                wasmparser::Payload::DataSection(section) => {
                    shape.data_segments +=
                        usize::try_from(section.count()).expect("a segment count fits in usize");
                }
                _ => {}
            }
        }
        shape
    }

    /// The names exported as functions, sorted.
    fn exported_functions(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .exports
            .iter()
            .filter(|(_, kind)| *kind == ExternalKind::Func)
            .map(|(name, _)| name.as_str())
            .collect();
        names.sort_unstable();
        names
    }

    /// Whether `name` is exported as `kind`.
    fn has_export(&self, name: &str, kind: ExternalKind) -> bool {
        self.exports.iter().any(|(n, k)| n == name && *k == kind)
    }
}

/// The fixture source behind a case.
#[must_use]
pub(crate) fn fixture_source(stem: &str) -> String {
    let path = test_data_path().join("stellar").join(format!("{stem}.inf"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read the fixture at {}: {e}", path.display()))
}

/// The cases of [`CASES`], grouped by fixture in table order, so each fixture
/// is compiled and uploaded once.
fn by_fixture() -> Vec<(&'static str, Vec<&'static Case>)> {
    let mut groups: Vec<(&'static str, Vec<&'static Case>)> = Vec::new();
    for case in CASES {
        if let Some((_, cases)) = groups.iter_mut().find(|(name, _)| *name == case.fixture) {
            cases.push(case);
        } else {
            groups.push((case.fixture, vec![case]));
        }
    }
    groups
}

/// Every fixture [`CASES`] invokes, once each, in table order: the fixture
/// list another module of this binary sweeps, read off the one table.
#[must_use]
pub(crate) fn fixture_names() -> Vec<&'static str> {
    by_fixture().into_iter().map(|(fixture, _)| fixture).collect()
}

/// Compiles `source` for Stellar, uploads it, and answers each case through
/// the host.
fn stellar_answers(source: &str, cases: &[&Case]) -> Vec<Answer> {
    let wasm = compile_for_stellar(source);
    let _guard = session();
    let host = host();
    let contract = upload(&host, &wasm).expect("the compiled contract uploads");
    cases
        .iter()
        .map(|case| {
            let args: Vec<Val> = case.args.iter().map(|arg| arg.as_val(&host)).collect();
            let returned = call(&host, contract, case.method, &args).unwrap_or_else(|e| {
                panic!("{}::{} was refused: {}", case.fixture, case.method, describe(&e))
            });
            Answer::read_val(&host, returned)
        })
        .collect()
}

/// Compiles `source` for the default target and answers each case under
/// `wasmtime`, the in-process tier the rest of this repository executes with.
///
/// A 128-bit result comes back the way an ordinary embedder receives it: the
/// caller passes the address of sixteen bytes ahead of the arguments and reads
/// the low word, then the high one. The bottom of the memory serves, being the
/// far end of a stack none of these fixtures fills.
fn default_target_answers(source: &str, cases: &[&Case]) -> Vec<Answer> {
    let wasm = wasm_for_target(source, Target::Wasm32);
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, &wasm).expect("the default build is a valid module");
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = wasmtime::Instance::new(&mut store, &module, &[])
        .expect("the default build instantiates");
    cases
        .iter()
        .map(|case| {
            let func = instance
                .get_func(&mut store, case.method)
                .unwrap_or_else(|| panic!("the default build exports no `{}`", case.method));
            let mut args: Vec<wasmtime::Val> =
                case.args.iter().flat_map(|arg| arg.as_core()).collect();
            if let Answer::Wide(_) = case.expect {
                args.insert(0, wasmtime::Val::I32(0));
            }
            let mut results = vec![wasmtime::Val::I32(0); func.ty(&store).results().len()];
            func.call(&mut store, &args, &mut results).unwrap_or_else(|e| {
                panic!("{}::{} trapped under wasmtime: {e}", case.fixture, case.method)
            });
            let Answer::Wide(expected) = case.expect else {
                return case.expect.read_from(&results);
            };
            assert!(results.is_empty(), "a 128-bit result was also returned: {results:?}");
            let mut stored = [0; 16];
            instance
                .get_memory(&mut store, "memory")
                .expect("a module returning a 128-bit integer exports its memory")
                .read(&store, 0, &mut stored)
                .expect("sixteen bytes at the bottom of the memory");
            let bits = u128::from_le_bytes(stored);
            Answer::Wide(match expected {
                Wide::U(_) => Wide::U(bits),
                Wide::I(_) => Wide::I(bits.cast_signed()),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The round trip
// ---------------------------------------------------------------------------

#[test]
fn every_fixture_round_trips_through_the_soroban_host() {
    for (fixture, cases) in by_fixture() {
        let answers = stellar_answers(&fixture_source(fixture), &cases);
        for (case, answer) in cases.iter().zip(answers) {
            assert_eq!(
                answer, case.expect,
                "{}::{}{:?} answered {answer:?}",
                case.fixture, case.method, case.args
            );
        }
    }
}

#[test]
fn the_default_build_and_the_stellar_build_agree_on_every_fixture() {
    for (fixture, cases) in by_fixture() {
        let source = fixture_source(fixture);
        let under_host = stellar_answers(&source, &cases);
        let under_wasmtime = default_target_answers(&source, &cases);
        for ((case, host_answer), core_answer) in
            cases.iter().zip(under_host).zip(under_wasmtime)
        {
            assert_eq!(
                host_answer, core_answer,
                "{}::{}{:?}: the Soroban host answered {host_answer:?} and the default build \
                 answered {core_answer:?}; the wrapper is doing more than marshalling",
                case.fixture, case.method, case.args
            );
        }
    }
}

/// Zero, both sides of the small form's edge, both sides of every word edge, the
/// ends of the range and negative values, through a compiled contract and
/// through the default build. The contract is also given each small value as a
/// host object, which a caller may send, and has to answer with the small form.
#[test]
fn both_builds_echo_every_128_bit_boundary_value() {
    for (fixture, values) in [("wide_u128", u128_values()), ("wide_i128", i128_values())] {
        let source = fixture_source(fixture);
        let wasm = compile_for_stellar(&source);
        let _guard = session();
        let host = host();
        let contract = upload(&host, &wasm).expect("the compiled contract uploads");
        for value in values {
            for argument in [value.val(&host), value.object(&host)] {
                let returned = call(&host, contract, "echo", &[argument])
                    .unwrap_or_else(|e| panic!("{value:?} was refused: {}", describe(&e)));
                assert_eq!(Answer::read_val(&host, returned), Answer::Wide(value));
            }
            let args: &'static [Arg] = Box::leak(Box::new([Arg::Wide(value)]));
            let case = Case { fixture, method: "echo", args, expect: Answer::Wide(value) };
            assert_eq!(default_target_answers(&source, &[&case]), [Answer::Wide(value)]);
        }
    }
}

/// A contract imports the host functions its signatures need and no other, and
/// one with no 128-bit integer in a signature imports nothing. `u128` inside a
/// body is not a signature.
#[test]
fn a_compiled_contract_imports_only_the_conversions_it_calls() {
    let imports = |source: &str| -> Vec<(String, String)> {
        let wasm = compile_for_stellar(source);
        wasmparser::Parser::new(0)
            .parse_all(&wasm)
            .filter_map(|payload| match payload.expect("the compiled contract parses") {
                wasmparser::Payload::ImportSection(section) => Some(section),
                _ => None,
            })
            .flat_map(wasmparser::ImportSectionReader::into_imports)
            .map(|import| {
                let import = import.expect("a readable import entry");
                (import.module.to_owned(), import.name.to_owned())
            })
            .collect()
    };
    let int = |fields: &[&str]| -> Vec<(String, String)> {
        fields.iter().map(|field| ("i".to_owned(), (*field).to_owned())).collect()
    };
    assert_eq!(imports(&fixture_source("wide_u128")), int(&["3", "4", "5"]));
    assert_eq!(imports(&fixture_source("wide_i128")), int(&["6", "7", "8"]));
    // `u128` in both positions, `i128` in both.
    assert_eq!(
        imports(&fixture_source("wide_mixed")),
        int(&["3", "4", "5", "6", "7", "8"])
    );
    assert_eq!(imports("pub fn f(x: u128) -> bool { return x > 1; }"), int(&["4", "5"]));
    assert_eq!(imports("pub fn f(x: i32) -> i128 { return x as i128; }"), int(&["6"]));
    assert_eq!(
        imports("pub fn f(x: u32) -> bool { return (x as u128) * 3 > 7; }"),
        int(&[])
    );
    for fixture in fixture_names().into_iter().filter(|name| !name.starts_with("wide_")) {
        assert_eq!(imports(&fixture_source(fixture)), int(&[]), "{fixture}");
    }
}

/// The sixteen bytes a wrapper takes for a 128-bit result are stack the
/// program itself never uses, so analysis has to know about them. This method's
/// frame fills a 16-byte stack: with 16 bytes more the contract answers, and
/// without them the frame lands below address zero and the call traps.
/// `the_wrapper_of_a_128_bit_result_is_charged_at_stellar` holds analysis to
/// refusing the second build.
#[test]
fn a_128_bit_result_needs_sixteen_bytes_of_stack_beyond_the_methods_frame() {
    let source = "pub fn f(index: i32) -> u128 { \
                  let table: [u8; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9]; \
                  if index < 0 || index >= 9 { return 0; } \
                  return table[index] as u128; }";
    let answer = |stack_size: u32| {
        let wasm = compile_for_stellar_with_stack_no_analysis(source, stack_size);
        let _guard = session();
        let host = host();
        let contract = upload(&host, &wasm).expect("the compiled contract uploads");
        call(&host, contract, "f", &[i32_val(8)])
            .map(|returned| Answer::read_val(&host, returned))
            .map_err(|e| describe(&e))
    };
    assert_eq!(answer(32), Ok(Answer::Wide(Wide::U(9))));
    let refusal = answer(16).expect_err("the frame has no room under the result slot");
    assert!(refusal.contains("WasmVm"), "{refusal}");
}

/// A fixture nobody invokes measures nothing. The directory and the case table
/// are the two halves of this tier, and a file added to one without the other
/// is the way a tier quietly stops covering what its directory listing claims.
#[test]
fn every_fixture_file_is_invoked_by_a_case() {
    let dir = test_data_path().join("stellar");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()))
        .map(|entry| entry.expect("a readable directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "inf"))
        .map(|path| path.file_stem().expect("a named file").to_string_lossy().into_owned())
        .collect();
    on_disk.sort();

    let mut invoked: Vec<String> =
        by_fixture().into_iter().map(|(name, _)| name.to_owned()).collect();
    invoked.sort();

    assert_eq!(on_disk, invoked, "the fixture directory and the case table disagree");
}

/// The same guard one level down. A method added to a fixture that already has
/// a case is wrapped, exported and invoked by nothing, and the file-level guard
/// above sees a directory that still matches. This one reads the exported names
/// off the compiled artifact and off the descriptor the rewriter is driven by,
/// and requires both to be exactly the methods the table calls.
#[test]
fn every_exported_method_is_invoked_by_a_case() {
    for (fixture, cases) in by_fixture() {
        let source = fixture_source(fixture);

        let output = codegen_for_target(&source, Target::Stellar)
            .unwrap_or_else(|e| panic!("{fixture} must compile for the Stellar target: {e}"));
        let mut described: Vec<&str> =
            output.export_signatures().iter().map(|signature| signature.name.as_str()).collect();
        described.sort_unstable();

        let contract = compile_for_stellar(&source);
        let shape = Shape::of(&contract);
        let exported = shape.exported_functions();

        let mut invoked: Vec<&str> = cases.iter().map(|case| case.method).collect();
        invoked.sort_unstable();
        invoked.dedup();

        assert_eq!(
            exported, invoked,
            "{fixture} exports {exported:?} and the case table invokes {invoked:?}"
        );
        assert_eq!(
            described, invoked,
            "{fixture}'s export descriptor names {described:?} and the case table invokes \
             {invoked:?}"
        );
    }
}

/// `MEASURED_ABI.md` states how much this tier covers, and prose does not go
/// red on its own. These are the two numbers it states.
#[test]
fn the_measured_record_states_the_counts_this_table_holds() {
    assert_eq!(
        by_fixture().len(),
        17,
        "MEASURED_ABI.md says seventeen fixtures"
    );
    assert_eq!(
        CASES.len(),
        39,
        "MEASURED_ABI.md says thirty-nine invocations"
    );
}

/// The one fixture whose body needs a frame, and a scalar-only fixture beside
/// it as the control.
///
/// A contract carrying linear memory is the shape the compiler produces for any
/// program holding a compound value, and it is the shape the export retarget
/// has to carry non-function entries through. The `wide_` fixtures have it too,
/// for their results; every other fixture's export section holds nothing but
/// functions.
#[test]
fn the_memory_fixture_deploys_with_linear_memory_and_its_two_exports() {
    let with_memory = Shape::of(&compile_for_stellar(&fixture_source("array_local")));

    assert_eq!(with_memory.memories.len(), 1, "a contract declares at most one memory");
    let (minimum, maximum) = with_memory.memories[0];
    assert!(minimum >= 1, "the declared memory holds no pages");
    assert_eq!(
        maximum,
        Some(minimum),
        "the emitter declares a fixed memory, minimum equal to maximum"
    );
    assert!(
        with_memory.has_export("memory", ExternalKind::Memory),
        "the contract does not export its memory: {:?}",
        with_memory.exports
    );
    assert!(
        with_memory.has_export("__stack_pointer", ExternalKind::Global),
        "the contract does not export its stack pointer: {:?}",
        with_memory.exports
    );
    assert!(
        with_memory.has_export("pick", ExternalKind::Func),
        "the wrapped method is gone from the export section: {:?}",
        with_memory.exports
    );
    assert_eq!(
        with_memory.data_segments, 0,
        "a local array is initialized by stores, not by a segment; only a module constant a \
         body reads puts bytes in the data section"
    );

    let with_data = Shape::of(&compile_for_stellar(&fixture_source("const_table")));
    assert_eq!(
        with_data.data_segments, 1,
        "a module constant a method reads is one active data segment, which the host writes \
         at instantiation; MEASURED_ABI.md records the shape"
    );
    assert_eq!(
        with_data.memories.len(),
        1,
        "the segment needs a memory to live in"
    );

    let scalar_only = Shape::of(&compile_for_stellar(&fixture_source("return_only")));
    assert!(
        scalar_only.memories.is_empty(),
        "memory is conditional on the program using a compound value, and this one does not"
    );
    assert!(
        scalar_only.exports.iter().all(|(_, kind)| *kind == ExternalKind::Func),
        "a scalar-only contract exports functions and nothing else: {:?}",
        scalar_only.exports
    );
}

// ---------------------------------------------------------------------------
// What a caller cannot do
//
// Each negative is paired with the control that differs from it in exactly the
// property being measured, because the host is the code under test here and
// cannot be neutralized: a refusal with no control beside it could as easily be
// the fixture being wrong as the rule being real.
// ---------------------------------------------------------------------------

#[test]
fn an_argument_with_the_wrong_tag_traps() {
    let wasm = compile_for_stellar(&fixture_source("u32_methods"));
    let _guard = session();
    let host = host();
    let contract = upload(&host, &wasm).expect("the compiled contract uploads");

    let control = call(&host, contract, "identity", &[u32_val(7)])
        .expect("the same method accepts a correctly tagged argument");
    assert_eq!(Answer::read_val(&host, control), Answer::U32(7));

    // A well-formed `Val` of the wrong type, and the one every uninitialized
    // slot decodes to: the two ways a caller gets the tag wrong.
    for arg in [i32_val(7), void_val()] {
        let err = call(&host, contract, "identity", &[arg])
            .expect_err("a wrongly tagged argument must not be accepted");
        let rendered = describe(&err);
        assert!(
            rendered.contains("Error(WasmVm, InvalidAction)")
                && rendered.contains("VM call trapped: UnreachableCodeReached"),
            "expected the unwrap guard's trap, got: {rendered}"
        );
    }
}

#[test]
fn a_call_with_the_wrong_number_of_arguments_is_refused() {
    let wasm = compile_for_stellar(&fixture_source("u32_methods"));
    let _guard = session();
    let host = host();
    let contract = upload(&host, &wasm).expect("the compiled contract uploads");

    let control = call(&host, contract, "add", &[u32_val(2), u32_val(40)])
        .expect("the same method accepts the arity it declares");
    assert_eq!(Answer::read_val(&host, control), Answer::U32(42));

    for args in [vec![u32_val(2)], vec![u32_val(2), u32_val(40), u32_val(1)]] {
        let err = call(&host, contract, "add", &args)
            .expect_err("a call of the wrong arity must not be accepted");
        let rendered = describe(&err);
        assert!(
            rendered.contains("Error(WasmVm, UnexpectedSize)")
                && rendered.contains("VM call failed: Func(MismatchingParameterLen)"),
            "expected the arity refusal, got: {rendered}"
        );
    }
}

// ---------------------------------------------------------------------------
// The boolean unwrap's laxity, and why it is unreachable
//
// The unwrap masks the low byte and refuses only a value above one, so a word
// whose tag is `True` but whose body is not empty passes the guard and yields
// `true`. The wrap side is strict about exactly that shape — `wrappers`
// measures the host refusing a returned `0x101` — so the two halves of the ABI
// disagree about it, and the reference SDK traps where we accept.
//
// The sequence is what was measured against the host and it is not changed for
// this. What the two tests below settle is whether the laxity is reachable:
// the first shows the host refusing such a word before any contract runs, the
// second shows the wrapper accepting it when the host is taken out of the way.
// Together they make the asymmetry a recorded choice rather than an accident.
// ---------------------------------------------------------------------------

/// A `True` (tag 1) whose body is not empty: bit 8 is set.
const BOOLEAN_WITH_A_DIRTY_BODY: u64 = 0x101;

#[test]
fn a_boolean_argument_with_a_nonzero_body_is_refused_on_both_routes_into_a_contract() {
    use soroban_env_host::{Env, EnvBase};

    let wasm = compile_for_stellar(&fixture_source("bool_round_trip"));
    let _guard = session();
    let host = host();
    let contract = upload(&host, &wasm).expect("the compiled contract uploads");

    let before_control = fn_call_events(&host);
    let control = call(&host, contract, "negate", &[bool_val(true)])
        .expect("the same method accepts a clean boolean");
    assert_eq!(Answer::read_val(&host, control), Answer::Bool(false));
    let after_control = fn_call_events(&host);
    assert_eq!(
        after_control,
        before_control + 1,
        "an invocation that reaches the contract records one `fn_call` event"
    );

    let dirty = Val::from_payload(BOOLEAN_WITH_A_DIRTY_BODY);
    let err = call(&host, contract, "negate", &[dirty])
        .expect_err("a boolean with a nonzero body must not be accepted");
    let rendered = describe(&err);
    assert!(
        rendered.contains("Error(Value, InvalidInput)"),
        "expected the host's own argument refusal, got: {rendered}"
    );
    assert_eq!(
        fn_call_events(&host),
        after_control,
        "the refused call recorded an invocation, so it did reach the contract"
    );

    // Attribution: the refusal is the argument *vector* constructor, not the
    // contract and not dispatch. The clean word passing the same constructor is
    // what makes that a statement about the body bits.
    host.vec_new_from_slice(&[bool_val(true)]).expect("a clean boolean is a valid argument");
    let err = host
        .vec_new_from_slice(&[dirty])
        .expect_err("a boolean with a nonzero body is not a valid argument");
    assert!(
        describe(&err).contains("Error(Value, InvalidInput)"),
        "expected the argument-vector refusal, got: {}",
        describe(&err)
    );

    // The other way to build an argument vector, and the reason one route is
    // not an argument about the surface: `vec_new_from_slice` runs the
    // integrity check itself, so a test using only it measures that check
    // rather than what a contract is reachable with. `vec_push_back` makes no
    // such call — and the word is refused anyway, one layer out, because the
    // blanket `impl Env` every host function is reached through checks each
    // `Val` argument before it reaches the implementation. So the vector cannot
    // be built, and there is no third call to make.
    let empty = host.vec_new().expect("an empty argument vector");
    let err = host
        .vec_push_back(empty, dirty)
        .expect_err("pushing the word onto an argument vector must not be accepted");
    assert!(
        describe(&err).contains("Error(Value, InvalidInput)"),
        "expected the host-function argument refusal, got: {}",
        describe(&err)
    );
    assert_eq!(
        fn_call_events(&host),
        after_control,
        "no invocation reached a contract after the control call"
    );
}

#[test]
fn the_boolean_unwrap_accepts_a_nonzero_body_when_the_host_is_not_in_the_way() {
    let wasm = compile_for_stellar(&fixture_source("bool_round_trip"));
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, &wasm).expect("the contract is a valid module");
    let mut store = wasmtime::Store::new(&engine, ());
    let instance =
        wasmtime::Instance::new(&mut store, &module, &[]).expect("the contract instantiates");
    let negate: wasmtime::TypedFunc<i64, i64> = instance
        .get_typed_func(&mut store, "negate")
        .expect("the contract exports the wrapped method");

    let returned = negate
        .call(&mut store, BOOLEAN_WITH_A_DIRTY_BODY.cast_signed())
        .expect("the guard passes a tag of one whatever the body holds");
    assert_eq!(
        decode(Val::from_payload(returned.cast_unsigned())),
        Decoded::Bool(false),
        "the wrapper read the dirty word as `true`, so `negate` answered `false`"
    );

    // The guard is live: it is the tag it checks, and only the tag.
    let err = negate
        .call(&mut store, 2)
        .expect_err("a tag above one must still trap");
    let trap = err
        .downcast_ref::<wasmtime::Trap>()
        .unwrap_or_else(|| panic!("expected a wasmtime Trap, got: {err:?}"));
    assert_eq!(*trap, wasmtime::Trap::UnreachableCodeReached);
}
