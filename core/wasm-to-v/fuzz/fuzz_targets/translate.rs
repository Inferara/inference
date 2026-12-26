//! libFuzzer harness over
//! [`inference_wasm_to_v_translator::wasm_parser::translate_bytes`].
//!
//! The translator turns a `.wasm` into the Rocq module the proofs are written
//! against. The bytes it reads can be foreign or statically linked, so they are
//! untrusted input: the translator must never panic, hang or run out of memory
//! on any of them, and what it does emit is a proof artifact.
//!
//! Each input is one module, translated with no specification payload. The
//! target holds `translate_bytes` to three properties:
//!
//! - it returns: a panic, an abort, a timeout or an out-of-memory is a crash;
//! - an `Ok` has no dangling cons, a line of code that starts with `::`. That
//!   is the mark of a list element that printed as nothing, which Rocq cannot
//!   parse (#365). String literals and comments are left out of the scan,
//!   because they carry names copied from the module;
//! - an `Err` downcasts to `WasmToVError`, so the CLI can classify every
//!   refusal. This is the `rejection_totality` unit test of the crate, on
//!   inputs nobody wrote by hand.
//!
//! ## Running
//!
//! `cargo-fuzz` and a nightly toolchain are required and are not part of the
//! default workspace (this crate declares its own `[workspace]`). From the
//! repository root:
//!
//! ```text
//! cargo install cargo-fuzz
//! mkdir -p ~/.cache/inference-fuzz/translate
//! cargo +nightly fuzz run --fuzz-dir core/wasm-to-v/fuzz translate \
//!     ~/.cache/inference-fuzz/translate core/wasm-to-v/fuzz/seeds/translate
//! ```
//!
//! The first directory is the corpus the fuzzer writes to; the committed seeds
//! after it are only read.
//!
//! ## Seed corpus
//!
//! `core/wasm-to-v/fuzz/seeds/translate/` holds the shapes the #365 audit found
//! by hand, with modules that translate as positive controls.
//! `core/wasm-to-v/tests/fuzz_seeds.rs` builds every seed from source, holds
//! the committed files to that table, and replays each through the checks
//! below on every stable `cargo test`.

#![no_main]

use inference_hassert::HSpecMap;
use inference_wasm_to_v_translator::errors::WasmToVError;
use inference_wasm_to_v_translator::wasm_parser::translate_bytes;
use libfuzzer_sys::fuzz_target;
use rustc_hash::FxHashMap;

/// The module name every input is translated under. Kept the same as
/// `MODULE_NAME` in `core/wasm-to-v/tests/fuzz_seeds.rs`.
const MODULE_NAME: &str = "Fuzzed";

/// Kept the same as `code_only` in `core/wasm-to-v/tests/fuzz_seeds.rs`.
///
/// `v` with the contents of every string literal and every comment removed,
/// leaving what Rocq reads as code.
///
/// A WASM name is data: an import or export name is copied into a string
/// literal and a local name into a comment, and either may hold a newline
/// followed by `::`. That text is not a list element, so the dangling-cons
/// scan must not see it. Rocq nests comments, lexes string literals inside
/// them, and escapes a quote in a literal by doubling it.
fn code_only(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars().peekable();
    let mut comment_depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                while let Some(inner) = chars.next() {
                    if inner == '"' && chars.next_if_eq(&'"').is_none() {
                        break;
                    }
                }
                if comment_depth == 0 {
                    out.push_str("\"\"");
                }
            }
            '(' if chars.next_if_eq(&'*').is_some() => comment_depth += 1,
            '*' if comment_depth > 0 && chars.next_if_eq(&')').is_some() => comment_depth -= 1,
            _ if comment_depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fuzz_target!(|data: &[u8]| {
    match translate_bytes(
        MODULE_NAME,
        data,
        &FxHashMap::default(),
        &HSpecMap::default(),
    ) {
        Ok(v) => {
            let code = code_only(&v);
            if let Some(line) = code
                .lines()
                .find(|line| line.trim_start().starts_with("::"))
            {
                panic!("the emitted `.v` has a dangling cons, `{line}`:\n{v}");
            }
        }
        Err(e) => assert!(
            e.downcast_ref::<WasmToVError>().is_some(),
            "a rejection must be a `WasmToVError`, got an untyped {e:?}"
        ),
    }
});
