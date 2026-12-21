// Functions returning `u128` and `i128` (#559).
//
// A 128-bit result is two words and WebAssembly 1.0 returns at most one value,
// so a function returning one declares no WebAssembly result and takes a
// hidden leading `i32` result pointer: the callee stores the low word at `+0`
// and the high word at `+8`. A caller passes the address of a 16-byte, 8-aligned
// staging region it reserves last in its own frame, and loads both words back
// as soon as the call returns; a discarded call loads nothing.
//
// - `results`: every position a 128-bit call can take, and every expression a
//   128-bit `return` can carry, run in Wasmtime at both instruction levels for
//   both types, measured against Rust over edge vectors whose two words vary
//   independently, and read back by the host through the result pointer;
// - `recursion`: a recursive 128-bit-returning function, one staging region per
//   activation;
// - `shapes`: the instructions the call, the reload, the callee's store and the
//   discarded call emit, and the frame a caller gains or does not;
// - `host_sret`: an exported 128-bit result read by a host from exported
//   memory, with the neighbouring bytes and the stack pointer checked;
// - `proof_mode`: what a proof build does with a 128-bit-returning call;
// - `linked_library`: the linker's verdict on a library that calls a
//   128-bit-returning function internally.

/// Two 128-bit patterns whose four 64-bit words all differ.
#[cfg(test)]
const X: u128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;

#[cfg(test)]
const Y: u128 = 0x8000_0000_0000_0001_7FFF_FFFF_FFFF_FFFE;

/// The edge bit patterns every result is measured on, read as `u128` or as
/// `i128`: 0, 1, 2^64-1, 2^64, 2^63, 2^127 (`i128::MIN`), 2^127-1
/// (`i128::MAX`), `u128::MAX` (-1), two mixed patterns, and values whose two
/// words differ only in one of them.
#[cfg(test)]
fn edges() -> Vec<u128> {
    vec![
        0,
        1,
        u128::from(u64::MAX),
        1 << 64,
        1 << 63,
        1 << 127,
        (1 << 127) - 1,
        u128::MAX,
        X,
        Y,
        1 << 64 | 7,
        u128::MAX << 64 | 1,
    ]
}

/// The two 128-bit types, each with the bits of its extreme module constant
/// and of a literal past the low word, and the conversion of an `i64` named
/// `v` to it: wrapping where a negative `v` is out of range, plain where none
/// is, since a `wrapping` that governs nothing is A053.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct Wide {
    name: &'static str,
    signed: bool,
    constant: &'static str,
    constant_bits: u128,
    literal: &'static str,
    literal_bits: u128,
    sign_extension: &'static str,
}

#[cfg(test)]
const WIDES: [Wide; 2] = [
    Wide {
        name: "u128",
        signed: false,
        constant: "340282366920938463463374607431768211455",
        constant_bits: u128::MAX,
        literal: "18446744073709551616",
        literal_bits: 1 << 64,
        sign_extension: "wrapping(v as u128)",
    },
    Wide {
        name: "i128",
        signed: true,
        constant: "-170141183460469231731687303715884105728",
        constant_bits: 1 << 127,
        literal: "-18446744073709551617",
        literal_bits: (-(1i128 << 64) - 1) as u128,
        sign_extension: "v as i128",
    },
];

#[cfg(test)]
impl Wide {
    /// `template` with `{T}`, `{K}`, `{L}` and `{X}` replaced by the type,
    /// its constant, its literal and its sign extension.
    fn fill(self, template: &str) -> String {
        template
            .replace("{X}", self.sign_extension)
            .replace("{T}", self.name)
            .replace("{K}", self.constant)
            .replace("{L}", self.literal)
    }

    /// `a < b` for the bits of two values of this type.
    fn lt(self, a: u128, b: u128) -> bool {
        if self.signed { (a as i128) < (b as i128) } else { a < b }
    }
}

/// The module for `source` at both instruction levels, each validated at its
/// own upstream feature level (WebAssembly 1.0, and 1.0 plus bulk memory) and
/// instantiated. `analysis` says whether the build runs analysis first.
#[cfg(test)]
fn runners_with(
    source: &str,
    analysis: crate::utils::AnalysisMode,
) -> [crate::codegen::wasm::wide_harness::wide_harness_support::Runner; 2] {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Runner, validate_upstream};
    use inference_wasm_codegen::{CompilationMode, EmitFeatures, Target};

    let build = |bulk_memory: bool| {
        let target = Target::default();
        let wasm = crate::utils::codegen_impl_with_features(
            source,
            target,
            CompilationMode::Compile,
            target.default_opt_level(),
            analysis,
            EmitFeatures { bulk_memory },
        )
        .unwrap_or_else(|e| panic!("`{source}` must compile: {e}"))
        .wasm()
        .to_vec();
        inf_wasmparser::validate(&wasm).unwrap_or_else(|e| panic!("invalid module: {e}"));
        validate_upstream(&wasm, bulk_memory, source);
        Runner::new(&wasm)
    };
    [build(false), build(true)]
}

/// [`runners_with`], analysis run, as a real build runs it.
#[cfg(test)]
fn runners(source: &str) -> [crate::codegen::wasm::wide_harness::wide_harness_support::Runner; 2] {
    runners_with(source, crate::utils::AnalysisMode::Run)
}

/// The trimmed instruction lines of the function `$name` in `wasm`'s WAT.
#[cfg(test)]
fn body_of(wasm: &[u8], name: &str) -> Vec<String> {
    let wat = wasmprinter::print_bytes(wasm).expect("printable module");
    let head = format!("(func ${name} ");
    let start = wat.find(&head).unwrap_or_else(|| panic!("no `{name}` in:\n{wat}"));
    let rest = &wat[start..];
    let end = rest[head.len()..].find("(func $").map_or(rest.len(), |e| e + head.len());
    rest[..end].lines().map(|l| l.trim().to_string()).collect()
}

/// Every position a call returning a 128-bit integer can take, and every kind
/// of expression a 128-bit `return` can carry, for one type at a time.
///
/// Every export that returns a 128-bit value is read by the host through its
/// result pointer, so each one checks the callee's store of both words as well
/// as whatever inner calls it made; every export returning something narrower
/// observes the inner calls' results through a comparison, a bitwise operator
/// or a conversion. The oracle is Rust's own arithmetic on the same bits.
#[cfg(test)]
mod results {
    use super::{WIDES, Wide, X, Y, edges, runners};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg,
        Arg::{I32, I64, W},
        Runner,
    };
    use wasmtime::Trap;

    const SOURCE: &str = "\
const K: {T} = {K};
struct P { a: u8; w: {T}; b: i64; }
struct B { tag: u8; w: {T};
    fn get(self) -> {T} { return self.w; }
    fn mix(self, x: {T}) -> {T} { return inv(self.w) & x; }
    fn make(x: {T}, y: {T}) -> {T} { return x ^ y; }
}
fn id(x: {T}) -> {T} { return x; }
fn inv(x: {T}) -> {T} { return ~x; }
fn and2(a: {T}, b: {T}) -> {T} { return a & b; }
fn xor2(a: {T}, b: {T}) -> {T} { return a ^ b; }
fn via(x: {T}) -> {T} { return inv(id(x)); }
pub fn nested(x: {T}, y: {T}) -> {T} { return xor2(inv(x), and2(id(y), x)); }
pub fn deep(x: {T}, y: {T}) -> {T} { return xor2(via(via(x)), inv(and2(inv(y), via(x)))); }
pub fn discard(x: {T}, y: {T}) -> {T} { inv(x); id(y); xor2(x, y); return and2(x, y); }
pub fn discard_only(x: {T}) -> i32 { inv(x); B::make(x, x); return 7; }
pub fn as_argument(x: {T}) -> {T} { return id(inv(x)); }
pub fn compare(x: {T}, y: {T}) -> i32 { let mut r: i32 = 0; if inv(x) < inv(y) { r = r | 1; } if id(x) == y { r = r | 2; } if inv(x) >= id(y) { r = r | 4; } return r; }
pub fn bitwise(x: {T}, y: {T}) -> {T} { return (inv(x) & id(y)) | ~xor2(x, y); }
pub fn low(x: {T}) -> u64 { return wrapping(inv(x) as u64); }
pub fn narrow(x: {T}) -> i8 { return wrapping(id(x) as i8); }
pub fn same(x: {T}, y: {T}) -> bool { return inv(x) == inv(y); }
pub fn both(x: {T}, y: {T}) -> {T} { return inv(x) & inv(y); }
pub fn let_init(x: {T}) -> {T} { let a: {T} = inv(x); let b: {T} = id(a); return b ^ a ^ inv(b); }
pub fn assign_local(x: {T}, y: {T}) -> {T} { let mut a: {T} = y; a = inv(x); return a; }
pub fn assign_field(x: {T}, y: {T}) -> {T} { let mut p: P = P { a: 7, w: y, b: -3 }; p.w = inv(x); if p.a == 7 { if p.b == -3 { return p.w; } } return y; }
pub fn assign_elem(x: {T}, y: {T}, i: u32) -> {T} { let mut a: [{T}; 3] = [y, y, y]; if i < 3 { a[i] = inv(x); } return xor2(a[0], inv(a[1])) ^ (a[2] & x); }
pub fn in_array(x: {T}, y: {T}, i: u32) -> {T} { let a: [{T}; 3] = [inv(x), id(y), and2(x, y)]; if i < 3 { return a[i]; } return K; }
pub fn in_struct(x: {T}, y: {T}) -> {T} { let p: P = P { a: 9, w: xor2(x, y), b: 5 }; if p.a == 9 { if p.b == 5 { return p.w; } } return K; }
pub fn in_if(x: {T}, y: {T}) -> i32 { if inv(x) == y { return 1; } return 0; }
pub fn in_loop(x: {T}) -> i32 { let mut v: {T} = x; let mut k: i32 = 0; loop id(v) == x { k = k + 1; if k == 3 { v = inv(x); } } return k; }
pub fn in_assert(x: {T}, e: {T}) -> i32 { assert(inv(x) == e); return 1; }
pub fn method(x: {T}, y: {T}) -> {T} { let b: B = B { tag: 3, w: y }; return b.mix(x); }
pub fn getter(y: {T}) -> {T} { let b: B = B { tag: 3, w: y }; return b.get(); }
pub fn assoc(x: {T}, y: {T}) -> {T} { return B::make(x, y); }
pub fn ret_lit() -> {T} { return {L}; }
pub fn ret_ident(x: {T}) -> {T} { let a: {T} = x; return a; }
pub fn ret_param(x: {T}) -> {T} { return x; }
pub fn ret_const() -> {T} { return K; }
pub fn ret_ucast(v: u64) -> {T} { return v as {T}; }
pub fn ret_scast(v: i64) -> {T} { return {X}; }
pub fn ret_bits(x: {T}, y: {T}) -> {T} { return (x & y) | ~(x ^ y); }
pub fn ret_paren(x: {T}) -> {T} { return (~(x)); }
pub fn ret_field(x: {T}) -> {T} { let p: P = P { a: 1, w: x, b: 2 }; return p.w; }
pub fn ret_elem(x: {T}, y: {T}, i: u32) -> {T} { let a: [{T}; 2] = [x, y]; if i < 2 { return a[i]; } return 0; }
pub fn ret_call(x: {T}) -> {T} { return inv(x); }
pub fn ret_branch(c: bool, x: {T}, y: {T}) -> {T} { if c { return id(x); } return inv(y); }
";

    /// A scalar export's result, with the stack pointer checked to be back
    /// where it was.
    fn scalar(run: &mut Runner, name: &str, args: &[Arg]) -> i128 {
        let before = run.stack_pointer();
        let value = run.value(name, args);
        assert_eq!(run.stack_pointer(), before, "`{name}{args:?}` restores `__stack_pointer`");
        value
    }

    /// A 128-bit export's result, read by the host through the result
    /// pointer, against `want`, naming which word is wrong.
    fn assert_wide(run: &mut Runner, ty: Wide, name: &str, args: &[Arg], want: u128) {
        let got = run.wide(name, args);
        assert_eq!(
            got, want,
            "{}::{name}{args:?}: got {got:#034x}, want {want:#034x} (low word {}, high word {})",
            ty.name,
            if got as u64 == want as u64 { "right" } else { "WRONG" },
            if got >> 64 == want >> 64 { "right" } else { "WRONG" },
        );
    }

    /// Two-argument results over the cross product of the edges.
    #[test]
    fn calls_in_every_position_return_both_words() {
        for ty in WIDES {
            let source = ty.fill(SOURCE);
            for mut run in runners(&source) {
                let edges = edges();
                for &x in &edges {
                    for &y in &edges {
                        let args = [W(x), W(y)];
                        assert_wide(&mut run, ty, "nested", &args, !x ^ (y & x));
                        assert_wide(&mut run, ty, "deep", &args, x ^ (x | y));
                        assert_wide(&mut run, ty, "discard", &args, x & y);
                        assert_wide(&mut run, ty, "bitwise", &args, (!x & y) | !(x ^ y));
                        assert_wide(&mut run, ty, "both", &args, !x & !y);
                        assert_wide(&mut run, ty, "assign_local", &args, !x);
                        assert_wide(&mut run, ty, "assign_field", &args, !x);
                        assert_wide(&mut run, ty, "in_struct", &args, x ^ y);
                        assert_wide(&mut run, ty, "method", &args, !y & x);
                        assert_wide(&mut run, ty, "assoc", &args, x ^ y);
                        assert_wide(&mut run, ty, "ret_bits", &args, (x & y) | !(x ^ y));
                        let mut r = 0;
                        if ty.lt(!x, !y) {
                            r |= 1;
                        }
                        if x == y {
                            r |= 2;
                        }
                        if !ty.lt(!x, y) {
                            r |= 4;
                        }
                        assert_eq!(
                            scalar(&mut run, "compare", &args),
                            r,
                            "{}::compare({x:#x}, {y:#x})",
                            ty.name
                        );
                        assert_eq!(
                            scalar(&mut run, "same", &args),
                            i128::from(x == y),
                            "{}::same",
                            ty.name
                        );
                        assert_eq!(
                            scalar(&mut run, "in_if", &args),
                            i128::from(!x == y),
                            "{}::in_if",
                            ty.name
                        );
                        assert_eq!(
                            scalar(&mut run, "in_if", &[W(x), W(!x)]),
                            1,
                            "{}::in_if",
                            ty.name
                        );
                        assert_wide(&mut run, ty, "ret_branch", &[I32(1), W(x), W(y)], x);
                        assert_wide(&mut run, ty, "ret_branch", &[I32(0), W(x), W(y)], !y);
                        for i in 0..4u32 {
                            let index = I32(i as i32);
                            let mut a = [y; 3];
                            if let Some(slot) = a.get_mut(i as usize) {
                                *slot = !x;
                            }
                            let want = a[0] ^ !a[1] ^ (a[2] & x);
                            assert_wide(&mut run, ty, "assign_elem", &[W(x), W(y), index], want);
                            let literal = [!x, y, x & y];
                            let want = literal.get(i as usize).copied().unwrap_or(ty.constant_bits);
                            assert_wide(&mut run, ty, "in_array", &[W(x), W(y), index], want);
                            let want = [x, y].get(i as usize).copied().unwrap_or(0);
                            assert_wide(&mut run, ty, "ret_elem", &[W(x), W(y), index], want);
                        }
                    }
                }
            }
        }
    }

    /// One-argument results, conversions and the no-argument returns.
    #[test]
    fn every_expression_kind_can_be_returned() {
        for ty in WIDES {
            let source = ty.fill(SOURCE);
            for mut run in runners(&source) {
                for x in edges() {
                    let args = [W(x)];
                    assert_wide(&mut run, ty, "as_argument", &args, !x);
                    assert_wide(&mut run, ty, "let_init", &args, x);
                    assert_wide(&mut run, ty, "getter", &args, x);
                    assert_wide(&mut run, ty, "ret_ident", &args, x);
                    assert_wide(&mut run, ty, "ret_param", &args, x);
                    assert_wide(&mut run, ty, "ret_paren", &args, !x);
                    assert_wide(&mut run, ty, "ret_field", &args, x);
                    assert_wide(&mut run, ty, "ret_call", &args, !x);
                    assert_eq!(
                        scalar(&mut run, "low", &args),
                        i128::from(!x as u64 as i64),
                        "{}::low",
                        ty.name
                    );
                    assert_eq!(
                        scalar(&mut run, "narrow", &args),
                        i128::from(x as i8),
                        "{}::narrow",
                        ty.name
                    );
                    assert_eq!(
                        scalar(&mut run, "discard_only", &args),
                        7,
                        "{}::discard_only",
                        ty.name
                    );
                    assert_eq!(scalar(&mut run, "in_loop", &args), 3, "{}::in_loop", ty.name);
                    let word = x as u64;
                    assert_wide(&mut run, ty, "ret_ucast", &[I64(word as i64)], u128::from(word));
                    let signed = i128::from(word as i64) as u128;
                    assert_wide(&mut run, ty, "ret_scast", &[I64(word as i64)], signed);
                }
                assert_wide(&mut run, ty, "ret_lit", &[], ty.literal_bits);
                assert_wide(&mut run, ty, "ret_const", &[], ty.constant_bits);
            }
        }
    }

    /// A 128-bit call in an `assert` condition passes the assertion exactly
    /// when its result, in both words, is the one expected, and traps
    /// otherwise.
    #[test]
    fn a_call_in_an_assert_condition_is_compared_in_both_words() {
        for ty in WIDES {
            let source = ty.fill(SOURCE);
            for mut run in runners(&source) {
                for x in edges() {
                    assert_eq!(
                        scalar(&mut run, "in_assert", &[W(x), W(!x)]),
                        1,
                        "{}::in_assert",
                        ty.name
                    );
                    for wrong in [!x ^ 1, !x ^ 1 << 64, !x ^ 1 << 127] {
                        assert_eq!(
                            run.call("in_assert", &[W(x), W(wrong)]),
                            Err(Trap::UnreachableCodeReached),
                            "{}::in_assert({x:#x}, {wrong:#x}) must trap",
                            ty.name
                        );
                    }
                }
            }
        }
    }

    /// Calls between the two fixed patterns, for a readable failure ahead of
    /// the matrices: if this fails, the matrices fail with it.
    #[test]
    fn the_two_mixed_patterns_round_trip() {
        for ty in WIDES {
            for mut run in runners(&ty.fill(SOURCE)) {
                assert_wide(&mut run, ty, "ret_param", &[W(X)], X);
                assert_wide(&mut run, ty, "ret_call", &[W(Y)], !Y);
                assert_wide(&mut run, ty, "nested", &[W(X), W(Y)], !X ^ (Y & X));
            }
        }
    }
}

/// A recursive function returning a 128-bit integer: each activation stages
/// its callee's result in its own frame, so a result loaded back after the
/// inner call returns is the inner call's, whatever the depth. A035 rejects
/// recursion, so these builds skip analysis.
#[cfg(test)]
mod recursion {
    use super::{WIDES, edges, runners_with};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{I32, W};
    use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt};

    const SOURCE: &str = "\
fn inv(x: {T}) -> {T} { return ~x; }
fn xor2(a: {T}, b: {T}) -> {T} { return a ^ b; }
fn walk(x: {T}, n: i32) -> {T} { if n == 0 { return x; } return xor2(walk(inv(x), n - 1), x); }
pub fn rec(x: {T}, n: i32) -> {T} { return walk(x, n); }
pub fn rec_pair(x: {T}, n: i32, e: {T}) -> bool { return walk(x, n) == e; }
";

    fn walk(x: u128, n: i32) -> u128 {
        if n == 0 { x } else { walk(!x, n - 1) ^ x }
    }

    #[test]
    fn a_recursive_wide_result_is_correct_at_every_depth() {
        for ty in WIDES {
            let source = ty.fill(SOURCE);
            match codegen_attempt(&source, AnalysisMode::Run) {
                CodegenAttempt::Rejected(message) => {
                    assert!(message.contains("A035"), "{message}");
                }
                CodegenAttempt::Ok(_) => panic!("A035 rejects the recursion"),
                CodegenAttempt::Panicked(payload) => panic!("panicked: {payload}"),
            }
            for mut run in runners_with(&source, AnalysisMode::Skip) {
                for x in edges() {
                    for n in [0, 1, 2, 3, 7, 40] {
                        let want = walk(x, n);
                        assert_eq!(
                            run.wide("rec", &[W(x), I32(n)]),
                            want,
                            "{}: rec({x:#x}, {n})",
                            ty.name
                        );
                        assert!(run.truth("rec_pair", &[W(x), I32(n), W(want)]), "{}", ty.name);
                        assert!(
                            !run.truth("rec_pair", &[W(x), I32(n), W(want ^ 1 << 64)]),
                            "{}",
                            ty.name
                        );
                    }
                }
            }
        }
    }
}

/// The instructions each part of the convention emits, and the frame it
/// costs.
#[cfg(test)]
mod shapes {
    use super::body_of;
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;
    use crate::utils::{codegen_output, wasm_codegen};

    /// One call: `__frame_ptr` (plus the region's offset when it is not 0)
    /// ahead of the arguments, and both words loaded back right after the
    /// `call`, low word first, from the same address.
    #[test]
    fn a_call_passes_its_staging_address_and_reloads_both_words() {
        let source = "fn g(x: u128) -> u128 { return x; }\npub fn f(x: u128) -> bool { return g(x) == x; }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_wide_result_call, 1);
            cov_mark::check_count!(wasm_codegen_emit_wide_result_return, 1);
            cov_mark::check_count!(wasm_codegen_discarded_wide_result_call, 0);
            wasm_codegen(source)
        };
        let lines = body_of(&wasm, "f");
        let call = lines.iter().position(|l| l == "call $g").expect("a call");
        assert_eq!(
            lines[call - 3..call],
            ["local.get $__frame_ptr", "local.get $x.lo", "local.get $x.hi"],
            "the staging address is the first argument: {lines:#?}"
        );
        assert_eq!(
            lines[call + 1..call + 5],
            ["local.get $__frame_ptr", "i64.load", "local.get $__frame_ptr", "i64.load offset=8"],
            "the low word, then the high word 8 bytes on: {lines:#?}"
        );
    }

    /// A region after an array is aligned to 8 and the call addresses it by
    /// its offset, as do both loads.
    #[test]
    fn a_staging_region_after_other_slots_is_addressed_by_its_offset() {
        let source = "fn g(x: u128) -> u128 { return x; }\npub fn f(p: i32, x: u128) -> bool { let a: [i32; 3] = [p, p, p]; return g(x) == x; }";
        let wasm = wasm_codegen(source);
        let lines = body_of(&wasm, "f");
        let call = lines.iter().position(|l| l == "call $g").expect("a call");
        assert_eq!(
            lines[call - 5..call],
            [
                "local.get $__frame_ptr",
                "i32.const 16",
                "i32.add",
                "local.get $x.lo",
                "local.get $x.hi",
            ],
            "12 bytes of array, the region at the next multiple of 8: {lines:#?}"
        );
        assert_eq!(
            lines[call + 1..call + 5],
            [
                "local.get $__frame_ptr",
                "i64.load offset=16",
                "local.get $__frame_ptr",
                "i64.load offset=24",
            ],
            "{lines:#?}"
        );
        let output = codegen_output(source);
        let frame = output
            .frame_sizes()
            .iter()
            .find(|(k, _)| k.to_string() == "f")
            .map(|(_, &b)| b);
        assert_eq!(frame, Some(32), "12 bytes, 4 of padding, 16 of region");
    }

    /// The callee stores through `$sret`, its first parameter: the low word
    /// at the pointer, the high word 8 bytes on. Its WebAssembly type has no
    /// result.
    #[test]
    fn the_callee_stores_both_words_through_its_leading_pointer() {
        let source = "pub fn g(a: i32, x: i128) -> i128 { if a == 0 { return 5; } return ~x; }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_emit_wide_result_return, 2);
            cov_mark::check_count!(wasm_codegen_emit_wide_result_call, 0);
            wasm_codegen(source)
        };
        let lines = body_of(&wasm, "g");
        assert!(
            lines[0].starts_with("(func $g (;0;) (type 0) (param $sret i32) (param $a i32) (param $x.lo i64) (param $x.hi i64)")
                && !lines[0].contains("result"),
            "{lines:#?}"
        );
        assert_eq!(lines.iter().filter(|l| *l == "local.get $sret").count(), 2, "{lines:#?}");
        assert_eq!(lines.iter().filter(|l| *l == "i64.store").count(), 2, "{lines:#?}");
        assert_eq!(
            lines.iter().filter(|l| *l == "i64.store offset=8").count(),
            2,
            "{lines:#?}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("__frame_ptr")),
            "returning one needs no frame: {lines:#?}"
        );
    }

    /// A discarded call passes its staging address and loads nothing back:
    /// no `i64.load` and no `drop` follow it.
    #[test]
    fn a_discarded_call_loads_and_drops_nothing() {
        let source = "\
struct S { a: i32;
    fn m(self, x: u128) -> u128 { return x; }
    fn n(x: u128) -> u128 { return x; }
}
fn g(x: u128) -> u128 { return x; }
pub fn f(x: u128) -> i32 { g(x); let s: S = S { a: 1 }; s.m(x); S::n(x); return 3; }";
        let wasm = {
            cov_mark::check_count!(wasm_codegen_discarded_wide_result_call, 3);
            cov_mark::check_count!(wasm_codegen_emit_wide_result_call, 3);
            wasm_codegen(source)
        };
        let lines = body_of(&wasm, "f");
        assert_eq!(lines.iter().filter(|l| l.starts_with("call ")).count(), 3, "{lines:#?}");
        assert!(!lines.iter().any(|l| l == "drop"), "{lines:#?}");
        assert!(!lines.iter().any(|l| l.starts_with("i64.load")), "{lines:#?}");
        for mut run in super::runners(source) {
            let before = run.stack_pointer();
            assert_eq!(run.value("f", &[Arg::W(super::X)]), 3);
            assert_eq!(run.stack_pointer(), before);
        }
    }

    /// Every call site fires the call mark once, in any position, through
    /// any callee form; a non-wide call fires nothing.
    #[test]
    fn every_wide_call_site_is_counted_once() {
        let source = "\
struct S { a: u128;
    fn m(self) -> u128 { return self.a; }
    fn n(x: u128) -> u128 { return x; }
}
fn g(x: u128) -> u128 { return x; }
fn h(x: u128) -> i64 { return 1; }
pub fn f(x: u128) -> bool { let s: S = S { a: x }; let a: [u128; 2] = [g(x), s.m()]; if S::n(a[0]) == g(a[1]) { return h(x) == 1; } return false; }";
        cov_mark::check_count!(wasm_codegen_emit_wide_result_call, 4);
        cov_mark::check_count!(wasm_codegen_emit_wide_result_return, 3);
        cov_mark::check_count!(wasm_codegen_discarded_wide_result_call, 0);
        wasm_codegen(source);
    }

    /// A function that makes no 128-bit-returning call keeps having no frame,
    /// and one with a frame keeps its size, though the module now holds
    /// 128-bit-returning functions and 128-bit locals.
    #[test]
    fn a_function_without_a_wide_call_gains_no_frame() {
        let source = "\
fn g(x: u128) -> u128 { return x; }
pub fn plain(x: u128) -> bool { let y: u128 = ~x; return y == x; }
pub fn arrays(p: i32) -> i32 { let a: [i32; 3] = [p, p, p]; return a[1]; }
pub fn narrow(x: u128) -> u64 { return wrapping(x as u64); }
pub fn caller(x: u128) -> bool { return g(x) == x; }";
        let output = codegen_output(source);
        let frame = |name: &str| {
            output
                .frame_sizes()
                .iter()
                .find(|(k, _)| k.to_string() == name)
                .map(|(_, &b)| b)
                .unwrap_or_else(|| panic!("no frame entry for `{name}`"))
        };
        assert_eq!(frame("g"), 0, "returning one costs no frame");
        assert_eq!(frame("plain"), 0);
        assert_eq!(frame("narrow"), 0);
        assert_eq!(frame("arrays"), 16);
        assert_eq!(frame("caller"), 16, "the region alone, 16 bytes");
        for name in ["g", "plain", "narrow"] {
            let lines = body_of(output.wasm(), name);
            assert!(
                !lines.iter().any(|l| l.starts_with("global.")),
                "`{name}` touches no stack pointer: {lines:#?}"
            );
        }
        let without = codegen_output(
            "pub fn arrays(p: i32) -> i32 { let a: [i32; 3] = [p, p, p]; return a[1]; }",
        );
        let instructions = |wasm: &[u8]| {
            let lines = body_of(wasm, "arrays");
            lines[1..lines.len() - 2].to_vec()
        };
        assert_eq!(
            instructions(output.wasm()),
            instructions(without.wasm()),
            "a function with no 128-bit call is emitted as it was before"
        );
    }
}

/// An exported function returning a 128-bit integer, called by a host that
/// owns the result memory, and the parameters that follow the hidden pointer.
#[cfg(test)]
mod host_sret {
    use super::{WIDES, edges, runners};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{I32, W},
        halves,
    };

    /// The narrow parameters after the result pointer are normalized at
    /// their own positions, one further on: a host passing garbage above an
    /// `u8` or an `i16` gets the value the declaration says.
    #[test]
    fn narrow_parameters_after_the_pointer_are_normalized_in_place() {
        for ty in WIDES {
            let source = ty.fill(
                "pub fn f(a: u8, x: {T}, b: i16) -> {T} { if a == 255 { if b == -1 { return x; } } return ~x; }",
            );
            for mut run in runners(&source) {
                for x in edges() {
                    assert_eq!(
                        run.wide("f", &[I32(0x1FF), W(x), I32(0x7_FFFF)]),
                        x,
                        "{}: {x:#x}",
                        ty.name
                    );
                    assert_eq!(
                        run.wide("f", &[I32(0xFE), W(x), I32(-1)]),
                        !x,
                        "{}: {x:#x}",
                        ty.name
                    );
                }
            }
        }
    }

    /// The pointer is where the callee writes, not a slot in its own frame:
    /// two hosts' pointers, two results, both in place.
    #[test]
    fn the_result_lands_at_the_pointer_the_host_passes() {
        let source = "pub fn f(x: u128) -> u128 { return x; }";
        let wasm = crate::utils::wasm_codegen(source);
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, &wasm).expect("a module");
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).expect("an instance");
        let f = instance
            .get_typed_func::<(i32, i64, i64), ()>(&mut store, "f")
            .expect("`f` is `(i32, i64, i64) -> ()`");
        let memory = instance.get_memory(&mut store, "memory").expect("exported memory");
        for (addr, value) in [(2048usize, super::X), (4096 + 8, super::Y), (8, u128::MAX)] {
            let [lo, hi] = halves(value);
            f.call(&mut store, (addr as i32, lo, hi)).expect("no trap");
            let mut bytes = [0u8; 16];
            memory.read(&store, addr, &mut bytes).expect("in bounds");
            assert_eq!(u128::from_le_bytes(bytes), value, "at {addr}");
            assert_eq!(&bytes[..8], &(value as u64).to_le_bytes(), "the low word first, at {addr}");
        }
    }
}

/// A proof build and a call returning a 128-bit integer: an executable
/// function compiles as it does in a compile build, and a specification body
/// that calls one, as a statement or inside a term, is refused with P004 —
/// its callee takes a hidden pointer no specification term can name.
#[cfg(test)]
mod proof_mode {
    use crate::utils::{
        AnalysisMode, CodegenAttempt, assert_wasms_modules_equivalence, codegen_attempt_with_mode,
    };
    use inference_wasm_codegen::CompilationMode;

    fn attempt(source: &str, mode: CompilationMode) -> CodegenAttempt {
        codegen_attempt_with_mode(source, AnalysisMode::Run, mode)
    }

    #[test]
    fn executable_wide_results_compile_alike_in_both_modes() {
        let source = "fn g(x: u128) -> u128 { return ~x; }\npub fn f(x: u128) -> u128 { g(x); return g(g(x)); }";
        let (CodegenAttempt::Ok(compile), CodegenAttempt::Ok(proof)) =
            (attempt(source, CompilationMode::Compile), attempt(source, CompilationMode::Proof))
        else {
            panic!("both modes compile `{source}`");
        };
        assert_wasms_modules_equivalence(compile.wasm(), proof.wasm());
    }

    /// The statement form is refused by its own mark; the term form by the
    /// term rule. Each names the type and #559, never panics, and a compile
    /// build strips the specification and succeeds.
    #[test]
    fn a_wide_returning_call_in_a_specification_is_p004() {
        for ty in ["u128", "i128"] {
            let statement = format!(
                "fn g(x: i32) -> {ty} {{ return 1; }}\nspec S {{ fn r() forall {{ let n: i32 = @; g(n); assert(n == n); }} }}\npub fn main() -> i32 {{ return 0; }}"
            );
            let term = format!(
                "fn g(x: i32) -> {ty} {{ return 1; }}\nspec S {{ fn r() forall {{ let n: i32 = @; assert(g(n) == g(n)); }} }}\npub fn main() -> i32 {{ return 0; }}"
            );
            let statement_message = {
                cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 1);
                match attempt(&statement, CompilationMode::Proof) {
                    CodegenAttempt::Rejected(message) => message,
                    CodegenAttempt::Ok(_) => panic!("`{statement}` must be refused"),
                    CodegenAttempt::Panicked(payload) => {
                        panic!("`{statement}` panicked: {payload}")
                    }
                }
            };
            let term_message = {
                cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 0);
                match attempt(&term, CompilationMode::Proof) {
                    CodegenAttempt::Rejected(message) => message,
                    CodegenAttempt::Ok(_) => panic!("`{term}` must be refused"),
                    CodegenAttempt::Panicked(payload) => panic!("`{term}` panicked: {payload}"),
                }
            };
            let statement_reason =
                format!("this call returns `{ty}` through a hidden result pointer");
            let term_reason = format!("type `{ty}` cannot appear in a specification term yet");
            for (source, message, reason) in [
                (&statement, statement_message, statement_reason),
                (&term, term_message, term_reason),
            ] {
                assert!(message.contains("P004"), "{source}: {message}");
                assert!(message.contains(&reason), "{source}: {message}");
                assert!(message.contains("#559"), "{source}: {message}");
                match attempt(source, CompilationMode::Compile) {
                    CodegenAttempt::Ok(_) => {}
                    CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                        panic!("a compile build strips the specification: {source}: {m}")
                    }
                }
            }
        }
        let narrow = "fn g(x: i32) -> i64 { return 1; }\nspec S { fn r() forall { let n: i32 = @; g(n); assert(n == n); } }\npub fn main() -> i32 { return 0; }";
        cov_mark::check_count!(wasm_codegen_hassert_wide_result_call_rejected, 0);
        match attempt(narrow, CompilationMode::Proof) {
            CodegenAttempt::Ok(_) => {}
            CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => {
                panic!("the same statement call at `i64` is translated: {m}")
            }
        }
    }
}

/// What the linker makes of a library that calls a 128-bit-returning function
/// internally.
///
/// An Inference-built function with a shadow-stack frame addresses memory
/// through `__stack_pointer`, a global, so provenance cannot derive those
/// accesses from the exported function's parameters and the link is refused
/// as needing a relocatable build. A call to a 128-bit-returning function
/// gives its caller a frame, for the staging region, exactly as a call to a
/// struct-returning one does; 128-bit locals alone do not, and such a library
/// links as pure arithmetic and runs.
#[cfg(test)]
mod linked_library {
    use std::path::Path;

    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use inference::wasm_link::{SearchPath, resolve_external_modules};
    use inference::{LinkOptions, link_with_options, parse, type_check};
    use inference_wasm_codegen::{CodegenOptions, CompilationMode, Target};

    /// The program: it imports `mix` from `mathlib` and exports a caller.
    const MAIN: &str = "external fn mix(a: u64, b: u64) -> u64;\nuse { mix } from mathlib;\npub fn run(a: u64, b: u64) -> u64 { return mix(a, b); }";

    /// `mix` computes with 128-bit locals and makes no 128-bit-returning call.
    const LOCALS_ONLY: &str = "pub fn mix(a: u64, b: u64) -> u64 { let w: u128 = (a as u128) ^ ~(b as u128); return wrapping(w as u64); }";

    /// The same computation, through a helper returning the 128-bit value.
    const WIDE_CALL: &str = "fn widen(a: u64, b: u64) -> u128 { return (a as u128) ^ ~(b as u128); }\npub fn mix(a: u64, b: u64) -> u64 { return wrapping(widen(a, b) as u64); }";

    /// The same computation, through a helper returning a struct.
    const STRUCT_CALL: &str = "struct W { lo: u64; }\nfn widen(a: u64, b: u64) -> W { let w: W = W { lo: a ^ ~b }; return w; }\npub fn mix(a: u64, b: u64) -> u64 { let w: W = widen(a, b); return w.lo; }";

    fn compile(source: &str, mode: CompilationMode) -> Vec<u8> {
        let arena = parse(source).expect("parses");
        let typed = type_check(arena).expect("type-checks");
        if mode == CompilationMode::Compile {
            inference_analysis::analyze(&typed).expect("passes analysis");
        }
        inference_wasm_codegen::codegen(
            &typed,
            "mathlib_impl",
            CodegenOptions { target: Target::Wasm32, mode, ..Default::default() },
        )
        .expect("codegen succeeds")
        .wasm()
        .to_vec()
    }

    /// Links [`MAIN`] against `library` built as `mathlib`, returning the
    /// merged module and its warnings, or the linker's refusal.
    fn link(library: &str) -> Result<(Vec<u8>, usize), String> {
        let dir = tempfile::tempdir().expect("a library directory");
        std::fs::write(dir.path().join("mathlib.wasm"), compile(library, CompilationMode::Compile))
            .expect("write the library");
        link_in(dir.path())
    }

    fn link_in(dir: &Path) -> Result<(Vec<u8>, usize), String> {
        link_program(MAIN, dir)
    }

    /// Links `program` against the libraries in `dir`.
    fn link_program(program: &str, dir: &Path) -> Result<(Vec<u8>, usize), String> {
        let typed = type_check(parse(program).expect("parses")).expect("type-checks");
        let mut search_path = SearchPath::new();
        search_path.push_lib_dir(dir.to_path_buf());
        let externals =
            resolve_external_modules(&typed, &search_path, None).expect("the external resolves");
        link_with_options(
            &compile(program, CompilationMode::Compile),
            &externals.module_bytes(),
            Some(&externals.contracts),
            &LinkOptions::default(),
        )
        .map(|output| (output.wasm, output.warnings.len()))
        .map_err(|e| e.to_string())
    }

    /// The library alone exports `mix` with the expected value, so a refusal
    /// below is about the link and not a broken library.
    fn library_value(library: &str, a: u64, b: u64) -> i64 {
        let wasm = compile(library, CompilationMode::Compile);
        let mut run = Runner::new(&wasm);
        let value = run.value("mix", &[Arg::I64(a as i64), Arg::I64(b as i64)]);
        i64::try_from(value).expect("an `i64` result")
    }

    /// Whether the library's `mix` reads the stack pointer or touches memory,
    /// the two things that separate Tier A from the rest.
    fn mix_touches_memory(library: &str) -> bool {
        let wasm = compile(library, CompilationMode::Compile);
        super::body_of(&wasm, "mix").iter().any(|line| {
            line.starts_with("global.")
                || line.starts_with("i64.load")
                || line.starts_with("i64.store")
                || line.starts_with("i32.load")
                || line.starts_with("i32.store")
        })
    }

    #[test]
    fn a_library_with_128_bit_locals_links_as_pure_arithmetic_and_runs() {
        assert!(!mix_touches_memory(LOCALS_ONLY), "128-bit locals are WebAssembly locals");
        let (merged, warnings) = link(LOCALS_ONLY).unwrap_or_else(|e| panic!("must link: {e}"));
        assert_eq!(warnings, 0, "no warning");
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, &merged).expect("the merged module");
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).expect("instantiates");
        let run = instance
            .get_typed_func::<(i64, i64), i64>(&mut store, "run")
            .expect("`run` is exported");
        for (a, b) in [(0u64, 0u64), (u64::MAX, 1), (0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210)] {
            let want = (a ^ !b) as i64;
            assert_eq!(run.call(&mut store, (a as i64, b as i64)).expect("no trap"), want);
        }
    }

    #[test]
    fn a_library_calling_a_128_bit_returning_function_needs_a_relocatable_build() {
        for library in [WIDE_CALL, STRUCT_CALL] {
            assert!(mix_touches_memory(library), "the inner call stages its result in a frame");
            for (a, b) in [(0u64, 0u64), (u64::MAX, 1), (0x0123_4567_89AB_CDEF, 5)] {
                assert_eq!(library_value(library, a, b), (a ^ !b) as i64, "{library}");
            }
            let refusal = match link(library) {
                Ok(_) => panic!("a library whose function has a frame must be refused:\n{library}"),
                Err(message) => message,
            };
            assert!(
                refusal.contains("external function `mix` requires a relocatable build"),
                "{library}: {refusal}"
            );
            assert!(
                refusal.contains("not derived from the exported function's parameters"),
                "{library}: {refusal}"
            );
        }
        assert_eq!(
            link(WIDE_CALL).unwrap_err(),
            link(STRUCT_CALL).unwrap_err(),
            "a 128-bit-returning inner call is refused exactly as a struct-returning one"
        );
    }

    /// `mix` multiplies two words into a 128-bit product.
    const MUL: &str = "pub fn mix(a: u64, b: u64) -> u64 { let p: u128 = (a as u128) * (b as u128); return wrapping((p >> 64) as u64) ^ wrapping(p as u64); }";

    /// `mix` divides a 128-bit value.
    const DIV: &str = "pub fn mix(a: u64, b: u64) -> u64 { let w: u128 = ((a as u128) << 64) | (b as u128); return wrapping((w % ((b as u128) + 1)) as u64); }";

    fn mul_value(a: u64, b: u64) -> u64 {
        let p = u128::from(a) * u128::from(b);
        (p >> 64) as u64 ^ p as u64
    }

    fn div_value(a: u64, b: u64) -> u64 {
        let w = u128::from(a) << 64 | u128::from(b);
        (w % (u128::from(b) + 1)) as u64
    }

    /// A product or a division gives `mix` a frame for its staging region, so
    /// a library that multiplies or divides is refused exactly as one making
    /// a 128-bit-returning call is — and runs on its own.
    #[test]
    fn a_library_that_multiplies_or_divides_needs_a_relocatable_build() {
        for (library, value) in [(MUL, mul_value as fn(u64, u64) -> u64), (DIV, div_value)] {
            assert!(mix_touches_memory(library), "the staging region is a frame: {library}");
            for (a, b) in [(0u64, 0u64), (u64::MAX, u64::MAX), (0x0123_4567_89AB_CDEF, 5)] {
                assert_eq!(library_value(library, a, b), value(a, b) as i64, "{library}");
            }
            assert_eq!(
                link(library).expect_err("a library whose function has a frame is refused"),
                link(WIDE_CALL).unwrap_err(),
                "{library} is refused as a 128-bit-returning call is"
            );
        }
    }

    /// The program's own products and divisions call routines the program
    /// carries; linking a pure-arithmetic library leaves them, their names
    /// and their callers intact, and the merged module runs.
    #[test]
    fn a_program_that_multiplies_and_divides_links_and_runs() {
        let program = "external fn mix(a: u64, b: u64) -> u64;\nuse { mix } from mathlib;\n\
                       pub fn run(a: u64, b: u64) -> u64 { let p: u128 = (mix(a, b) as u128) * (b as u128); \
                       return wrapping((p / 3) as u64) ^ wrapping((p % 1000) as u64); }\n\
                       pub fn signed(a: i64, b: i64) -> i64 { let p: i128 = (a as i128) * (b as i128); \
                       return wrapping((p / 7) as i64) ^ wrapping((p % 5) as i64); }";
        let dir = tempfile::tempdir().expect("a library directory");
        std::fs::write(
            dir.path().join("mathlib.wasm"),
            compile(LOCALS_ONLY, CompilationMode::Compile),
        )
        .expect("write the library");
        let (merged, warnings) =
            link_program(program, dir.path()).unwrap_or_else(|e| panic!("must link: {e}"));
        assert_eq!(warnings, 0, "no warning");
        let routines = super::super::wide_runtime::routine_names(&merged);
        assert_eq!(
            routines,
            ["__inf_mul128_u", "__inf_mul128_s", "__inf_divmod128_u", "__inf_divmod128_s"],
            "each routine survives the link once, under its name"
        );
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, &merged).expect("the merged module");
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).expect("instantiates");
        let run = instance
            .get_typed_func::<(i64, i64), i64>(&mut store, "run")
            .expect("`run` is exported");
        let signed = instance
            .get_typed_func::<(i64, i64), i64>(&mut store, "signed")
            .expect("`signed` is exported");
        for (a, b) in [(0u64, 0u64), (u64::MAX, 1), (u64::MAX, u64::MAX), (0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210)] {
            let p = u128::from(a ^ !b) * u128::from(b);
            let want = (p / 3) as u64 ^ (p % 1000) as u64;
            assert_eq!(run.call(&mut store, (a as i64, b as i64)).expect("no trap"), want as i64);
            let (sa, sb) = (a as i64, b as i64);
            let q = i128::from(sa) * i128::from(sb);
            let want = (q / 7) as i64 ^ (q % 5) as i64;
            assert_eq!(signed.call(&mut store, (sa, sb)).expect("no trap"), want);
        }
    }
}
