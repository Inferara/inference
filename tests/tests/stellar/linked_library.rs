//! A contract that links a library with stack frames.
//!
//! The wrapper around a method returning a 128-bit integer takes a result slot
//! from the program's stack before the method runs, and the library's frames come
//! off the same stack below the method's own. The rewrite that adds the wrapper
//! runs after the link and finds the stack by the exported pointer.

use inference_tests::corpus::link_library_for_target;
use inference_wasm_codegen::Target;

use crate::support::{Decoded, call, decode, host, session, u32_val, upload};
use crate::wide_wrappers::{Wide, read};

const LIBRARY: &str = "\
pub fn high(a: u32, b: u32) -> u64 {
    let xs: [u64; 2] = [a as u64, b as u64];
    let p: u128 = ((xs[0] as u128) << 40) * (xs[1] as u128);
    return wrapping((p >> 8) as u64);
}";

/// `product` returns 0 when the library's call changed its own frame.
const PROGRAM: &str = "\
external fn high(a: u32, b: u32) -> u64;
use { high } from mathlib;
pub fn product(a: u32, b: u32) -> u128 {
    let guard: [u32; 4] = [a, b, 77, 78];
    let h: u64 = high(a, b);
    if guard[0] != a { return 0; }
    if guard[1] != b { return 0; }
    if guard[2] != 77 { return 0; }
    if guard[3] != 78 { return 0; }
    return ((h as u128) << 64) | (b as u128);
}";

/// The program has no frame, so the linker brings the stack in for the library.
const FRAMELESS: &str = "\
external fn high(a: u32, b: u32) -> u64;
use { high } from mathlib;
pub fn low(a: u32, b: u32) -> u32 { return wrapping(high(a, b) as u32) ^ b; }";

fn contract(program: &str) -> Vec<u8> {
    let (linked, output) =
        link_library_for_target(program, "mathlib", LIBRARY, Target::Stellar).expect("links");
    inference_stellar_abi::rewrite(
        &linked,
        output.export_signatures(),
        inference_stellar_abi::STELLAR_ENV_PROTOCOL,
    )
    .expect("a contract")
}

/// What `high` computes.
fn high(a: u32, b: u32) -> u64 {
    (((u128::from(a) << 40) * u128::from(b)) >> 8) as u64
}

const ARGUMENTS: [(u32, u32); 3] = [(3, 5), (u32::MAX, u32::MAX), (0x1234_5678, 1)];

#[test]
fn a_wide_method_calling_a_library_with_frames_answers_on_the_host() {
    let _session = session();
    let host = host();
    let address = upload(&host, &contract(PROGRAM)).expect("the host accepts it");
    for (a, b) in ARGUMENTS {
        let returned = call(&host, address, "product", &[u32_val(a), u32_val(b)]).expect("no trap");
        let want = (u128::from(high(a, b)) << 64) | u128::from(b);
        assert_eq!(read(&host, returned).1, Wide::U(want), "{a:#x} {b:#x}");
    }
}

#[test]
fn a_contract_without_frames_of_its_own_takes_the_librarys_stack() {
    let _session = session();
    let host = host();
    let address = upload(&host, &contract(FRAMELESS)).expect("the host accepts it");
    for (a, b) in ARGUMENTS {
        let returned = call(&host, address, "low", &[u32_val(a), u32_val(b)]).expect("no trap");
        assert_eq!(decode(returned), Decoded::U32(high(a, b) as u32 ^ b), "{a:#x} {b:#x}");
    }
}
