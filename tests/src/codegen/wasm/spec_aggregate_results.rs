// The scalar adapters a proof build appends for the functions whose struct or
// array result its obligations read (#560): one per component read, each making
// the same call and returning that component.
//
// - `module_shape_tests`: the committed module of `spec_aggregate_results.inf`,
//   where the adapters are in it, and that those of one function differ only in
//   the component they load;
// - `behaviour_tests`: each adapter run against the bytes the function behind it
//   writes to its result, and against an ordinary function that reads them;
// - `program_shape_tests`: claims about functions of a struct state, compiled
//   with no function added to the program for the sake of the claim.

#[cfg(test)]
mod module_shape_tests {
    use crate::codegen::wasm::adapter_runtime::adapters;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        assert_golden_in_corpus, validate_upstream,
    };
    use crate::codegen::wasm::wide_runtime::bodies;
    use crate::utils::{
        assert_wasms_modules_equivalence, assert_wat_equivalence, codegen_output_with_mode,
        get_test_data_path, get_test_wasm_path, get_test_wat_path,
    };
    use inference_wasm_codegen::{CodegenOutput, CompilationMode};

    const NAME: &str = "spec_aggregate_results";

    fn build(mode: CompilationMode) -> CodegenOutput {
        let path = get_test_data_path().join("inf").join(format!("{NAME}.inf"));
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        codegen_output_with_mode(&source, mode)
    }

    /// The fixture's proof build is the committed module, which any WebAssembly 1.0
    /// tool reads.
    #[test]
    fn the_proof_build_matches_its_golden() {
        let proof = build(CompilationMode::Proof);
        validate_upstream(proof.wasm(), false, NAME);
        let path = get_test_wasm_path(module_path!(), NAME);
        let golden = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        assert_wasms_modules_equivalence(&golden, proof.wasm());
        assert!(get_test_wat_path(module_path!(), NAME).exists(), "the WAT golden is missing");
        assert_wat_equivalence(proof.wasm(), module_path!(), NAME);
        assert_golden_in_corpus(module_path!(), NAME);
    }

    /// One adapter per component read, however many obligations read it, after
    /// every function of the program: by callee, and within a callee in the order
    /// of the components.
    #[test]
    fn the_adapters_come_last_by_callee_and_then_by_component() {
        let proof = build(CompilationMode::Proof);
        let found = adapters(proof.wasm());
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "encode$result.whole",
                "encode$result.rem",
                "advance$result.whole",
                "advance$result.rem",
                "swap$result.0",
                "swap$result.1",
                "older$result",
            ]
        );
        let functions = bodies(proof.wasm()).len();
        let first = u32::try_from(functions - names.len()).expect("few functions");
        let indices: Vec<u32> = found.iter().map(|&(index, _)| index).collect();
        assert_eq!(indices, (first..first + 7).collect::<Vec<_>>());
    }

    #[test]
    fn a_compile_build_carries_no_adapter() {
        assert_eq!(adapters(build(CompilationMode::Compile).wasm()), []);
    }

    /// The instructions of each adapter of `callee` in the fixture's module.
    fn operators(callee: &str) -> Vec<Vec<String>> {
        let proof = build(CompilationMode::Proof);
        bodies(proof.wasm())
            .into_iter()
            .filter(|body| body.name.starts_with(&format!("{callee}$result.")))
            .map(|body| {
                let reader = inf_wasmparser::BinaryReader::new(&body.bytes, 0);
                let function = inf_wasmparser::FunctionBody::new(reader);
                function
                    .get_operators_reader()
                    .expect("the body reads")
                    .into_iter()
                    .map(|operator| format!("{:?}", operator.expect("an instruction")))
                    .collect()
            })
            .collect()
    }

    /// The components of one result are read by functions that make one call, in
    /// frames laid out alike, and differ in one load after it. So they trap on the
    /// same arguments, and an obligation may read the components one by one.
    #[test]
    fn adapters_of_one_function_differ_in_one_load() {
        for (callee, load) in [("encode", "Load"), ("advance", "Load"), ("swap", "I32Load16S")] {
            let [first, second] = operators(callee)
                .try_into()
                .unwrap_or_else(|found| panic!("two adapters of `{callee}`: {found:?}"));
            assert_eq!(first.len(), second.len(), "{callee}");
            let differing: Vec<usize> =
                (0..first.len()).filter(|&at| first[at] != second[at]).collect();
            let [at] = differing[..] else {
                panic!("`{callee}`: {first:?}\nagainst {second:?}");
            };
            for operators in [&first, &second] {
                assert!(operators[at].contains(load), "`{callee}`: {}", operators[at]);
                assert!(operators[..at].iter().any(|operator| operator.starts_with("Call")));
            }
        }
    }

    mod regenerate {
        use super::{NAME, build, get_test_data_path};
        use crate::utils::regenerate_wat;
        use inference_wasm_codegen::CompilationMode;

        #[test]
        #[ignore]
        fn regenerate_spec_aggregate_results_wasm() {
            let dir = get_test_data_path().join("codegen").join("wasm").join(NAME);
            std::fs::create_dir_all(&dir).expect("the golden directory");
            let proof = build(CompilationMode::Proof);
            let path = dir.join(format!("{NAME}.wasm"));
            std::fs::write(&path, proof.wasm())
                .unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
            println!("Regenerated: {} ({} bytes)", path.display(), proof.wasm().len());
            regenerate_wat(proof.wasm(), &dir, NAME);
        }
    }
}

/// Each adapter against the function behind it, called the way compiled code calls
/// it: with the address of a region for the result and the address of every struct
/// or array argument. The bytes it leaves in the region are read here, at offsets
/// written out by hand.
#[cfg(test)]
mod behaviour_tests {
    use crate::codegen::wasm::adapter_runtime::{Runner, WORDS, drawn, stored};

    /// A scalar inside a struct or an array: its source type and its offset.
    type Leaf = (&'static str, usize);

    enum Param {
        Scalar(&'static str),
        /// A struct or an array, passed by address.
        Region(&'static [Leaf]),
    }
    use Param::{Region, Scalar};

    fn width(ty: &str) -> usize {
        match ty {
            "bool" | "u8" | "i8" => 1,
            "u16" | "i16" => 2,
            "i32" | "u32" => 4,
            "i64" | "u64" => 8,
            other => panic!("no width is recorded for `{other}`"),
        }
    }

    const RESULT: usize = 64;
    const ARGUMENTS: usize = 256;
    const REGION: usize = 128;

    /// Runs `callee` over words outside its parameters' types as well as inside
    /// them, and the adapter of each component of its result over the same words.
    /// `result` lists the components by path. A `bool` stored in memory is drawn
    /// from the words whose stored byte is one a program can store.
    fn assert_components_agree(
        source: &str,
        callee: &str,
        params: &[Param],
        result: &[(&str, Leaf)],
    ) {
        let mut runner = Runner::of(source);
        for round in 0..WORDS.len() {
            // What the adapter takes, and what the function behind it takes.
            let mut leaves = Vec::new();
            let mut args = vec![i64::try_from(RESULT).expect("a small address")];
            for (position, param) in params.iter().enumerate() {
                match param {
                    Scalar(ty) => {
                        let word = drawn(ty, round, leaves.len());
                        leaves.push(word);
                        args.push(word);
                    }
                    Region(region) => {
                        let base = ARGUMENTS + position * REGION;
                        for &(ty, offset) in *region {
                            let word = drawn(ty, round, leaves.len());
                            runner.write(base + offset, &word.to_le_bytes()[..width(ty)]);
                            leaves.push(word);
                        }
                        args.push(i64::try_from(base).expect("a small address"));
                    }
                }
            }
            runner.write(RESULT, &[0xAA; REGION]);
            assert_eq!(runner.call(callee, &args), None);
            for &(path, (ty, offset)) in result {
                let mut word = [0; 8];
                word[..width(ty)].copy_from_slice(&runner.read(RESULT + offset, width(ty)));
                assert_eq!(
                    runner.call(&format!("{callee}$result.{path}"), &leaves),
                    Some(stored(ty, i64::from_le_bytes(word))),
                    "{callee}$result.{path} on {leaves:x?}, in:\n{source}"
                );
            }
        }
    }

    /// One component of every width between two others, from scalars. A narrow
    /// scalar argument is passed on as it comes, and cut where it is stored.
    #[test]
    fn a_component_of_every_width_is_read_back_as_stored() {
        for ty in ["bool", "u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64"] {
            let offset = width(ty);
            assert_components_agree(
                &format!(
                    "struct Cell {{ low: u8; value: {ty}; high: i16; }}\n\
                     pub fn cell(low: u8, value: {ty}, high: i16) -> Cell {{\n\
                       return Cell {{ low: low, value: value, high: high }}; }}\n\
                     spec S {{ fn f() forall {{ let v: {ty} = @; let c: Cell = cell(1, v, -2); \
                     assert(c.low == 1 && c.value == v && c.high == -2); }} }}"
                ),
                "cell",
                &[Scalar("u8"), Scalar(ty), Scalar("i16")],
                &[
                    ("low", ("u8", 0)),
                    ("value", (ty, offset)),
                    ("high", ("i16", (2 * offset).max(2))),
                ],
            );
        }
    }

    /// A struct and a scalar in, a struct out: the voting power of a head.
    #[test]
    fn a_struct_from_a_struct_keeps_its_components_apart() {
        assert_components_agree(
            "struct Head { whole: u64; rem: u32; }\n\
             pub fn advance(h: Head, x: u64) -> Head {\n\
               return Head { whole: wrapping(h.whole + x), rem: h.rem }; }\n\
             spec S { fn f(h: Head) forall { let g: Head = advance(h, 1); assert(g == h); } }",
            "advance",
            &[Region(&[("u64", 0), ("u32", 8)]), Scalar("u64")],
            &[("whole", ("u64", 0)), ("rem", ("u32", 8))],
        );
    }

    /// A struct that holds an array, from a scalar, an array and another such
    /// struct, by a function with a frame of its own.
    #[test]
    fn a_struct_that_holds_an_array_is_read_field_by_field() {
        const ROW: &[Leaf] = &[("u8", 0), ("i16", 2), ("i16", 4), ("bool", 6), ("u32", 8)];
        assert_components_agree(
            "struct Row { tag: u8; cells: [i16; 2]; ok: bool; n: u32; }\n\
             pub fn merge(k: u32, a: [i16; 3], r: Row) -> Row {\n\
               let mut cells: [i16; 2] = [a[2], r.cells[0]];\n\
               if r.ok { cells[0] = a[1]; }\n\
               return Row { tag: r.tag, cells: cells, ok: !r.ok, n: k ^ r.n }; }\n\
             spec S { fn f() forall { let a: [i16; 3] = @; let r: Row = @;\n\
               let m: Row = merge(3, a, r); assert(m == r); } }",
            "merge",
            &[Scalar("u32"), Region(&[("i16", 0), ("i16", 2), ("i16", 4)]), Region(ROW)],
            &[
                ("tag", ROW[0]),
                ("cells.0", ROW[1]),
                ("cells.1", ROW[2]),
                ("ok", ROW[3]),
                ("n", ROW[4]),
            ],
        );
    }

    #[test]
    fn the_elements_of_an_array_result_keep_their_places() {
        assert_components_agree(
            "pub fn turn(a: [i8; 3]) -> [i8; 3] { return [a[1], a[2], a[0]]; }\n\
             spec S { fn f() forall { let a: [i8; 3] = @; let b: [i8; 3] = turn(a); \
             assert(a == b); } }",
            "turn",
            &[Region(&[("i8", 0), ("i8", 1), ("i8", 2)])],
            &[("0", ("i8", 0)), ("1", ("i8", 1)), ("2", ("i8", 2))],
        );
        assert_components_agree(
            "pub fn turned(m: [[u16; 2]; 2], k: u16) -> [[u16; 2]; 2] {\n\
               let t: [[u16; 2]; 2] = [[m[0][0], m[1][0]], [m[0][1], k]]; return t; }\n\
             spec S { fn f() forall { let m: [[u16; 2]; 2] = @; \
             let t: [[u16; 2]; 2] = turned(m, 5); assert(m == t); } }",
            "turned",
            &[Region(&[("u16", 0), ("u16", 2), ("u16", 4), ("u16", 6)]), Scalar("u16")],
            &[
                ("0.0", ("u16", 0)),
                ("0.1", ("u16", 2)),
                ("1.0", ("u16", 4)),
                ("1.1", ("u16", 6)),
            ],
        );
    }

    /// An enum component is its variant's tag.
    #[test]
    fn an_enum_component_is_its_tag() {
        assert_components_agree(
            "enum Side { Left, Right }\n\
             struct Turn { pad: u8; side: Side; }\n\
             pub fn flip(t: bool, pad: u8) -> Turn {\n\
               if t { return Turn { pad: pad, side: Side::Right }; }\n\
               return Turn { pad: pad, side: Side::Left }; }\n\
             spec S { fn f() forall { let t: Turn = flip(true, 1); \
             assert(t.side == Side::Right && t.pad == 1); } }",
            "flip",
            &[Scalar("bool"), Scalar("u8")],
            &[("pad", ("u8", 0)), ("side", ("i32", 4))],
        );
    }

    /// A trap of the function behind them is a trap of every adapter of it, and of
    /// none of them where it returns.
    #[test]
    fn the_adapters_of_one_function_trap_on_the_same_arguments() {
        let mut runner = Runner::of(
            "pub fn step(a: [i32; 2], k: i32) -> [i32; 2] { return [a[0], a[1] + k]; }\n\
             spec S { fn f() forall { let a: [i32; 2] = @; let b: [i32; 2] = step(a, 0); \
             assert(b == a); } }",
        );
        for (args, result) in [
            ([1, 2, 3], Some([1, 5])),
            ([4, i64::from(i32::MAX), 0], Some([4, i64::from(i32::MAX)])),
            ([4, i64::from(i32::MAX), 1], None),
            ([0, i64::from(i32::MIN), -1], None),
        ] {
            for component in 0..2 {
                let name = format!("step$result.{component}");
                match result {
                    Some(result) => assert_eq!(runner.call(&name, &args), Some(result[component])),
                    None => {
                        let trap = runner.try_call(&name, &args).expect_err("the sum overflows");
                        assert_eq!(
                            trap.downcast_ref::<wasmtime::Trap>(),
                            Some(&wasmtime::Trap::UnreachableCodeReached),
                            "{name} on {args:?}"
                        );
                    }
                }
            }
        }
    }
}

/// Programs whose state is a struct that functions take and return, with claims
/// that name the program's own functions. Before a call could return a struct,
/// each of them needed a second function per component, written for the claim
/// alone.
#[cfg(test)]
mod program_shape_tests {
    use crate::codegen::wasm::wide_runtime::bodies;
    use crate::utils::codegen_output_with_mode;
    use inference_hassert::{HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HTerm};
    use inference_wasm_codegen::{CodegenOutput, CompilationMode};

    /// A balance that decays linearly, held as a quotient and a remainder.
    const DECAY: &str = "\
const PERIOD: u128 = 86400;
struct Head { whole: u64; rem: u32; }

fn encode(n: u128) -> Head {
  return Head { whole: (n / PERIOD) as u64, rem: (n % PERIOD) as u32 };
}

fn advance(h: Head, rate: u64, elapsed: u64) -> Head {
  let n: u128 = PERIOD * (h.whole as u128) + (h.rem as u128);
  return encode(n - (rate as u128) * (elapsed as u128));
}

fn advance_often(h: Head, rate: u64, step: u64, count: u32) -> Head {
  let mut at: Head = h;
  let mut i: u32 = 0;
  loop i < count {
    let next: Head = advance(at, rate, step);
    at = next;
    i = i + 1;
  }
  return at;
}

spec Decay {
  fn an_update_equals_a_repricing(n: u128, rate: u64, elapsed: u64) forall {
    assume {
      assert(n < 1000000000000 && rate < 1000 && elapsed < 86400);
      assert((rate as u128) * (elapsed as u128) <= n);
    }
    let before: Head = encode(n);
    let updated: Head = advance(before, rate, elapsed);
    let repriced: Head = encode(n - (rate as u128) * (elapsed as u128));
    assert(updated == repriced);
  }

  fn two_updates_equal_one(h: Head, rate: u64, d1: u64, d2: u64) forall {
    let mid: Head = advance(h, rate, d1);
    let twice: Head = advance(mid, rate, d2);
    let once: Head = advance(h, rate, d1 + d2);
    assert(twice == once);
  }

  fn many_updates_equal_one(h: Head, rate: u64, step: u64, count: u32) forall {
    let often: Head = advance_often(h, rate, step, count);
    let once: Head = advance(h, rate, step * (count as u64));
    assert(often == once);
  }
}
";

    /// 128-bit products over a struct of four 32-bit limbs.
    const LIMBS: &str = "\
struct Limbs { w0: u32; w1: u32; w2: u32; w3: u32; }

fn low(x: u64) -> u32 {
  return wrapping(x as u32);
}

fn mul32(a: u32, b: u32) -> Limbs {
  let p: u64 = (a as u64) * (b as u64);
  return Limbs { w0: low(p), w1: low(p >> 32), w2: 0, w3: 0 };
}

fn mul_by(a: Limbs, m: u32) -> Limbs {
  let p0: Limbs = mul32(a.w0, m);
  let p1: Limbs = mul32(a.w1, m);
  let p2: Limbs = mul32(a.w2, m);
  let p3: Limbs = mul32(a.w3, m);
  let s1: u64 = (p0.w1 as u64) + (p1.w0 as u64);
  let s2: u64 = (p1.w1 as u64) + (p2.w0 as u64) + (s1 >> 32);
  let s3: u64 = (p2.w1 as u64) + (p3.w0 as u64) + (s2 >> 32);
  return Limbs { w0: p0.w0, w1: low(s1), w2: low(s2), w3: low(s3) };
}

spec Products {
  fn mul32_is_exact(a: u32, b: u32) forall {
    let p: Limbs = mul32(a, b);
    assert((((p.w1 as u64) << 32) | (p.w0 as u64)) == (a as u64) * (b as u64));
    assert(p.w2 == 0 && p.w3 == 0);
  }

  fn mul_by_is_exact_on_64_bits(hi: u32, lo: u32, m: u32) forall {
    let a: Limbs = Limbs { w0: lo, w1: hi, w2: 0, w3: 0 };
    let p: Limbs = mul_by(a, m);
    let n: u64 = ((hi as u64) << 32) | (lo as u64);
    assert((((p.w1 as u64) << 32) | (p.w0 as u64)) == n * (m as u64));
    assert(p.w3 == 0);
  }
}
";

    fn proof(source: &str) -> CodegenOutput {
        codegen_output_with_mode(source, CompilationMode::Proof)
    }

    fn function_names(output: &CodegenOutput) -> Vec<String> {
        bodies(output.wasm()).into_iter().map(|body| body.name).collect()
    }

    fn obligation(output: &CodegenOutput, spec: &str, function: &str) -> HAssert {
        let entries = &output.hspecs()[spec];
        let symbol = HFnRef(format!("{spec}.{function}"));
        let entry = entries.iter().find(|entry| entry.fn_symbol == symbol);
        entry.unwrap_or_else(|| panic!("no obligation `{symbol:?}`")).hassert.clone()
    }

    /// Every equation of two applications in `a`: what comparing two results
    /// leaves, component by component.
    fn equated_calls(a: &HAssert) -> Vec<(&HTerm, &HTerm)> {
        match a {
            HAssert::TermEq(l @ HTerm::App(..), r @ HTerm::App(..)) => vec![(l, r)],
            HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => equated_calls(x),
            HAssert::And(l, r) | HAssert::Or(l, r) | HAssert::Imp(l, r) => {
                let mut found = equated_calls(l);
                found.extend(equated_calls(r));
                found
            }
            _ => Vec::new(),
        }
    }

    fn local(n: u32) -> HTerm {
        HTerm::Local(n)
    }

    /// The component `path` of what `callee` returns for `args`.
    fn component(callee: &str, path: &str, args: &[HTerm]) -> HTerm {
        HTerm::App(HFnRef(format!("{callee}$result.{path}")), args.to_vec())
    }

    fn head(callee: &str, args: &[HTerm]) -> [HTerm; 2] {
        ["whole", "rem"].map(|path| component(callee, path, args))
    }

    fn binop(ty: HNumType, op: HBinop, l: HTerm, r: HTerm) -> HTerm {
        HTerm::Binop(ty, op, Box::new(l), Box::new(r))
    }

    fn widened(term: HTerm) -> HTerm {
        HTerm::Cvt(HCvt::ExtendU, Box::new(term))
    }

    /// The module holds the program, the claims, the shared 128-bit routines and one
    /// adapter per component read: nothing had to be written for the claims.
    #[test]
    fn a_decaying_balance_needs_no_function_for_its_claims() {
        assert_eq!(
            function_names(&proof(DECAY)),
            [
                "encode",
                "advance",
                "advance_often",
                "an_update_equals_a_repricing",
                "two_updates_equal_one",
                "many_updates_equal_one",
                "__inf_mul128_u",
                "__inf_divmod128_u",
                "encode$result.whole",
                "encode$result.rem",
                "advance$result.whole",
                "advance$result.rem",
                "advance_often$result.whole",
                "advance_often$result.rem",
            ]
        );
    }

    #[test]
    fn two_updates_and_one_are_equated_component_by_component() {
        let output = proof(DECAY);
        let obligation = obligation(&output, "Decay", "two_updates_equal_one");
        // `h.whole`, `h.rem`, `rate`, `d1`, `d2`.
        let [whole, rem] = head("advance", &[local(0), local(1), local(2), local(3)]);
        let [twice_whole, twice_rem] = head("advance", &[whole, rem, local(2), local(4)]);
        let sum = binop(HNumType::I64, HBinop::Add, local(3), local(4));
        let [once_whole, once_rem] = head("advance", &[local(0), local(1), local(2), sum]);
        assert_eq!(
            equated_calls(&obligation),
            [(&twice_whole, &once_whole), (&twice_rem, &once_rem)]
        );
    }

    #[test]
    fn many_updates_and_one_are_equated_component_by_component() {
        let output = proof(DECAY);
        let obligation = obligation(&output, "Decay", "many_updates_equal_one");
        let [often_whole, often_rem] =
            head("advance_often", &[local(0), local(1), local(2), local(3), local(4)]);
        let total = binop(HNumType::I64, HBinop::Mul, local(3), widened(local(4)));
        let [once_whole, once_rem] = head("advance", &[local(0), local(1), local(2), total]);
        assert_eq!(
            equated_calls(&obligation),
            [(&often_whole, &once_whole), (&often_rem, &once_rem)]
        );
    }

    /// The 128-bit balance is two words, in the drawn one and in the repriced one.
    #[test]
    fn an_update_and_a_repricing_are_equated_component_by_component() {
        let output = proof(DECAY);
        let obligation = obligation(&output, "Decay", "an_update_equals_a_repricing");
        let [before_whole, before_rem] = head("encode", &[local(0), local(1)]);
        let updated = head("advance", &[before_whole, before_rem, local(2), local(3)]);
        let found = equated_calls(&obligation);
        assert_eq!(found.len(), 2, "{found:?}");
        let mut balances = Vec::new();
        for ((left, right), (updated, path)) in
            found.into_iter().zip(updated.iter().zip(["whole", "rem"]))
        {
            assert_eq!(left, updated);
            let HTerm::App(HFnRef(symbol), args) = right else { panic!("{right:?}") };
            assert_eq!(symbol, &format!("encode$result.{path}"));
            assert_eq!(args.len(), 2, "{args:?}");
            balances.push(args);
        }
        assert_eq!(balances[0], balances[1], "both components are of one balance");
    }

    #[test]
    fn a_product_of_limbs_needs_no_function_for_its_claims() {
        assert_eq!(
            function_names(&proof(LIMBS)),
            [
                "low",
                "mul32",
                "mul_by",
                "mul32_is_exact",
                "mul_by_is_exact_on_64_bits",
                "mul32$result.w0",
                "mul32$result.w1",
                "mul32$result.w2",
                "mul32$result.w3",
                "mul_by$result.w0",
                "mul_by$result.w1",
                "mul_by$result.w3",
            ]
        );
    }

    /// The two obligations, whole.
    #[test]
    fn a_product_is_claimed_limb_by_limb() {
        let output = proof(LIMBS);
        let relop = |ty, l, r| {
            let holds = HTerm::Relop(ty, HRelop::Eq, Box::new(l), Box::new(r));
            HAssert::Not(Box::new(HAssert::TermEq(holds, HTerm::Const(HConst::I32(0)))))
        };
        let and = |l, r| HAssert::And(Box::new(l), Box::new(r));
        let slot = |n| HAssert::HasType(local(n), HNumType::I32);
        let i64_of = |op, l, r| binop(HNumType::I64, op, l, r);
        let joined = |high: HTerm, low: HTerm| {
            let shift = HTerm::Const(HConst::I64(32));
            i64_of(HBinop::Or, i64_of(HBinop::Shl, widened(high), shift), widened(low))
        };
        let zero = || HTerm::Const(HConst::I32(0));

        let limb = |path| component("mul32", path, &[local(0), local(1)]);
        let product = i64_of(HBinop::Mul, widened(local(0)), widened(local(1)));
        assert_eq!(
            obligation(&output, "Products", "mul32_is_exact"),
            HAssert::Imp(
                Box::new(and(slot(0), slot(1))),
                Box::new(and(
                    relop(HNumType::I64, joined(limb("w1"), limb("w0")), product),
                    and(
                        relop(HNumType::I32, limb("w2"), zero()),
                        relop(HNumType::I32, limb("w3"), zero())
                    )
                ))
            )
        );

        let args = [local(1), local(0), zero(), zero(), local(2)];
        let limb = |path| component("mul_by", path, &args);
        let product = i64_of(HBinop::Mul, joined(local(0), local(1)), widened(local(2)));
        assert_eq!(
            obligation(&output, "Products", "mul_by_is_exact_on_64_bits"),
            HAssert::Imp(
                Box::new(and(slot(0), and(slot(1), slot(2)))),
                Box::new(and(
                    relop(HNumType::I64, joined(limb("w1"), limb("w0")), product),
                    relop(HNumType::I32, limb("w3"), zero())
                ))
            )
        );
    }

    /// The `let`s in the claims above are required: analysis keeps a call that
    /// returns a struct out of any other place in a specification, as it does in
    /// executable code (A016).
    #[test]
    fn a_result_has_to_be_bound_before_it_is_read() {
        for (claim, calls) in [
            ("assert(mul32(1, 2).w0 == 2);", 1),
            ("assert(mul32(1, 2) == mul32(2, 1));", 2),
            ("let p: Limbs = mul_by(mul32(1, 2), 3); assert(p.w3 == 0);", 1),
            ("mul32(1, 2);", 1),
        ] {
            let source = format!("{LIMBS}spec Unbound {{ fn f() forall {{ {claim} }} }}");
            let context = crate::utils::build_ast(source);
            let context = inference_type_checker::TypeCheckerBuilder::build_typed_context(context)
                .expect("it type-checks")
                .typed_context();
            let refused = inference_analysis::analyze(&context).expect_err(claim).to_string();
            assert_eq!(refused.matches("A016").count(), calls, "{claim}: {refused}");
        }
    }
}
