//! A linked library with stack frames, on the flight interpreter.

use inference_tests::corpus::link_library_for_target;
use inference_wasm_codegen::Target;
use spacewasm::Value;

use crate::support::{FUEL, Outcome, SpaceWasmSession, decode};

/// The library's `mix` stages a 128-bit product and keeps an array in its frame.
const LIBRARY: &str = "\
pub fn mix(a: u64, b: u64) -> u64 {
    let xs: [u64; 2] = [a, b];
    let p: u128 = (xs[0] as u128) * (xs[1] as u128);
    return wrapping((p >> 64) as u64) ^ wrapping(p as u64);
}";

/// Returns 0 when the call changed the program's own frame.
const PROGRAM: &str = "\
external fn mix(a: u64, b: u64) -> u64;
use { mix } from mathlib;
pub fn run(a: u64, b: u64) -> u64 {
    let guard: [u64; 3] = [a, b, 77];
    let r: u64 = mix(a, b);
    if guard[0] != a { return 0; }
    if guard[1] != b { return 0; }
    if guard[2] != 77 { return 0; }
    return r;
}";

#[test]
fn a_library_with_frames_passes_the_target_check_and_runs() {
    let (linked, _) =
        link_library_for_target(PROGRAM, "mathlib", LIBRARY, Target::SpaceWasm).expect("links");
    inference_target_conformance::spacewasm::check(&linked)
        .unwrap_or_else(|v| panic!("{}", v.render("the linked module", "")));

    let mut session = SpaceWasmSession::acquire();
    let mut module = decode(&mut session, &linked).expect("decodes");
    for (a, b) in [(1u64, 9u64), (u64::MAX, u64::MAX - 1), (0x0123_4567_89AB_CDEF, 5)] {
        let p = u128::from(a) * u128::from(b);
        let want = (p >> 64) as u64 ^ p as u64;
        let args = [Value::I64(a.cast_signed()), Value::I64(b.cast_signed())];
        assert_eq!(
            module.invoke("run", &args, FUEL),
            Outcome::Value(Some(Value::I64(want.cast_signed()))),
            "{a:#x} {b:#x}"
        );
    }
}
