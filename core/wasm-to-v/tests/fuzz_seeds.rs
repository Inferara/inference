//! Seed corpus for the `cargo-fuzz` `translate` target, and the guard that
//! keeps it honest under stable `cargo test`.
//!
//! The libFuzzer harness in `core/wasm-to-v/fuzz/fuzz_targets/translate.rs`
//! cannot run on the default toolchain (`cargo-fuzz` and nightly are detached
//! from the workspace). Its seed corpus is committed, at
//! `core/wasm-to-v/fuzz/seeds/translate/`, so a fuzzing run starts from the
//! shapes the #365 audit found by hand:
//!
//! ```text
//! cargo +nightly fuzz run --fuzz-dir core/wasm-to-v/fuzz translate \
//!     <corpus> core/wasm-to-v/fuzz/seeds/translate
//! ```
//!
//! libFuzzer writes new inputs into the first directory it is given, so the
//! committed seeds go after it.
//!
//! Three tests keep the corpus trustworthy on every `cargo test`:
//!
//! - [`every_seed_holds_the_fuzz_target_properties`] runs each seed of the table
//!   through the fuzz target's checks, and checks each still reaches the
//!   outcome it was built for, so a seed that stops exercising its path is
//!   caught.
//! - [`committed_fuzz_seeds_match_the_seed_table`] holds the committed files to
//!   the table, in both directions.
//! - [`regenerate_fuzz_seeds`] (`#[ignore]`d) rewrites the files from the table,
//!   so the binary blobs are reproducible. Run it with
//!   `cargo test -p inference-wasm-to-v-translator --test fuzz_seeds regenerate -- --ignored`.

use inference_hassert::HSpecMap;
use inference_wasm_to_v_translator::errors::WasmToVError;
use inference_wasm_to_v_translator::wasm_parser::translate_bytes;
use rustc_hash::FxHashMap;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// The module name every input is translated under. Kept the same as
/// `MODULE_NAME` in `fuzz_targets/translate.rs`.
const MODULE_NAME: &str = "Fuzzed";

/// The committed seed-corpus directory for the `translate` fuzz target.
fn seed_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fuzz")
        .join("seeds")
        .join("translate")
}

/// What a seed was built to reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// A `.v` is emitted.
    Translates,
    /// The module is refused.
    Rejected,
}

/// Kept the same as `code_only` in `fuzz_targets/translate.rs`.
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

/// The fuzz target's checks, mirrored here so the replay is faithful: the call
/// returns, an `Ok` has no dangling cons, and an `Err` is a `WasmToVError`.
fn run(label: &str, bytes: &[u8]) -> Outcome {
    match translate_bytes(
        MODULE_NAME,
        bytes,
        &FxHashMap::default(),
        &HSpecMap::default(),
    ) {
        Ok(v) => {
            let code = code_only(&v);
            if let Some(line) = code
                .lines()
                .find(|line| line.trim_start().starts_with("::"))
            {
                panic!("{label}: the emitted `.v` has a dangling cons, `{line}`:\n{v}");
            }
            Outcome::Translates
        }
        Err(e) => {
            assert!(
                e.downcast_ref::<WasmToVError>().is_some(),
                "{label}: a rejection must be a `WasmToVError`, got an untyped {e:?}"
            );
            Outcome::Rejected
        }
    }
}

const PREAMBLE: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

/// A module of the given `(section id, body)` pairs, each length one LEB byte.
fn raw(sections: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = PREAMBLE.to_vec();
    for (id, body) in sections {
        out.push(*id);
        out.push(u8::try_from(body.len()).expect("a seed section is small"));
        out.extend_from_slice(body);
    }
    out
}

/// A one-function module of type `() -> ()` whose code entry is `body`: the
/// locals vector, then the operator stream.
fn module_with_body(body: &[u8]) -> Vec<u8> {
    let mut code = vec![0x01];
    code.push(u8::try_from(body.len()).expect("a seed body is small"));
    code.extend_from_slice(body);
    raw(&[
        (1, &[0x01, 0x60, 0x00, 0x00]),
        (3, &[0x01, 0x00]),
        (10, &code),
    ])
}

fn wat(source: &str) -> Vec<u8> {
    wat::parse_str(source).expect("seed WAT assembles")
}

/// Every seed: its file name, the outcome it was built for, and its bytes.
fn seeds() -> Vec<(&'static str, Outcome, Vec<u8>)> {
    use Outcome::{Rejected, Translates};
    vec![
        // Positive controls: modules inside the proof contract.
        ("empty_module", Translates, PREAMBLE.to_vec()),
        (
            "exported_add",
            Translates,
            wat(r#"(module
                     (func (export "add") (param i32 i32) (result i32)
                       local.get 0
                       local.get 1
                       i32.add))"#),
        ),
        (
            "memory_global_data",
            Translates,
            wat(r#"(module
                     (memory (export "memory") 1)
                     (global $sp (mut i32) (i32.const 1024))
                     (data (i32.const 0) "seed")
                     (func (export "peek") (result i32)
                       (local i64)
                       global.get $sp
                       i32.load))"#),
        ),
        (
            "control_flow_and_call",
            Translates,
            wat(r#"(module
                     (import "env" "host" (func $host (param i32)))
                     (func $leaf (param i32) (result i32)
                       local.get 0
                       if (result i32)
                         i32.const 1
                       else
                         i32.const 2
                       end)
                     (func (export "run") (param i32)
                       block
                         loop
                           local.get 0
                           call $leaf
                           br_if 1
                           br 0
                         end
                       end
                       i32.const 0
                       call $host))"#),
        ),
        // Names are data. A newline then `::` inside an import or export name
        // lands in a string literal of the `.v`, not in a list.
        (
            "names_spelling_a_cons",
            Translates,
            wat(r#"(module
                     (import "\n::" "\n::\"\n::" (func))
                     (memory 1)
                     (export "\n::" (memory 0)))"#),
        ),
        // The #365 headline: type entries that print as nothing must not leave
        // a dangling cons behind.
        (
            "empty_rec_group",
            Translates,
            raw(&[(1, &[0x01, 0x4e, 0x00])]),
        ),
        (
            "multi_member_rec_group",
            Translates,
            wat(r#"(module (rec (type $a (func)) (type $b (func (param i32)))))"#),
        ),
        // GC composites and subtyping: no `function_type` to carry them.
        (
            "gc_struct_type",
            Rejected,
            wat(r#"(module (type $s (struct (field i32))))"#),
        ),
        (
            "gc_array_type",
            Rejected,
            wat(r#"(module (type $a (array i32)))"#),
        ),
        (
            "cont_type",
            Rejected,
            wat(r#"(module (type $ft (func)) (type $ct (cont $ft)))"#),
        ),
        (
            "declared_subtype",
            Rejected,
            wat(r#"(module (rec (type $base (sub (func (param i32)))))
                     (type $derived (sub $base (func (param i32)))))"#),
        ),
        (
            "shared_composite",
            Rejected,
            raw(&[(1, &[0x01, 0x65, 0x60, 0x00, 0x00])]),
        ),
        // Truncated and oversized locals and operator streams. The oversized
        // count is the seven-byte declaration that got the process killed for
        // memory before #365.
        (
            "truncated_locals_count",
            Rejected,
            module_with_body(&[0x80]),
        ),
        (
            "truncated_locals_entry",
            Rejected,
            module_with_body(&[0x01, 0x01]),
        ),
        (
            "oversized_locals_count",
            Rejected,
            module_with_body(&[0x01, 0xc0, 0x9a, 0x0c, 0x7f, 0x0b]),
        ),
        (
            "truncated_operator",
            Rejected,
            module_with_body(&[0x00, 0x41]),
        ),
        (
            "unterminated_if",
            Rejected,
            module_with_body(&[0x00, 0x41, 0x00, 0x04, 0x40]),
        ),
        (
            "operators_after_end",
            Rejected,
            raw(&[
                (1, &[0x01, 0x60, 0x00, 0x01, 0x7f]),
                (3, &[0x01, 0x00]),
                (10, &[0x01, 0x07, 0x00, 0x41, 0x01, 0x0b, 0x41, 0x02, 0x0b]),
            ]),
        ),
        (
            "truncated_function_section",
            Rejected,
            [
                &PREAMBLE[..],
                &[0x01, 0x04, 0x01, 0x60, 0x00, 0x00, 0x03, 0x01, 0x01],
            ]
            .concat(),
        ),
        // Preambles the translator must not read as a core module.
        (
            "component_preamble",
            Rejected,
            vec![0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00],
        ),
        (
            "unknown_core_version",
            Rejected,
            vec![0x00, 0x61, 0x73, 0x6d, 0x02, 0x00, 0x00, 0x00],
        ),
        // Section structure the binary asserts about itself.
        (
            "duplicate_type_section",
            Rejected,
            raw(&[
                (1, &[0x01, 0x60, 0x00, 0x00]),
                (1, &[0x01, 0x60, 0x01, 0x7f, 0x00]),
            ]),
        ),
        (
            "sections_out_of_order",
            Rejected,
            raw(&[(5, &[0x01, 0x00, 0x01]), (4, &[0x01, 0x70, 0x00, 0x01])]),
        ),
        (
            "data_count_mismatch",
            Rejected,
            raw(&[
                (5, &[0x01, 0x00, 0x01]),
                (12, &[0x03]),
                (11, &[0x01, 0x00, 0x41, 0x00, 0x0b, 0x01, 0x78]),
            ]),
        ),
        (
            "function_and_code_lengths_disagree",
            Rejected,
            raw(&[
                (1, &[0x01, 0x60, 0x00, 0x00]),
                (3, &[0x02, 0x00, 0x00]),
                (10, &[0x01, 0x02, 0x00, 0x0b]),
            ]),
        ),
        ("unknown_section", Rejected, raw(&[(0x0e, &[0xaa])])),
        // Shapes outside the proof contract.
        (
            "ref_null_operator",
            Rejected,
            wat(r#"(module (func (result i32) ref.null func drop i32.const 0))"#),
        ),
        (
            "float_operator",
            Rejected,
            wat(r#"(module (func f32.const 1 drop))"#),
        ),
        ("table64", Rejected, raw(&[(4, &[0x01, 0x70, 0x04, 0x01])])),
        (
            "tag_section",
            Rejected,
            wat(r#"(module (tag $e (param i32)) (func nop))"#),
        ),
    ]
}

#[test]
#[cfg_attr(miri, ignore)]
fn every_seed_holds_the_fuzz_target_properties() {
    for (name, expected, bytes) in seeds() {
        assert_eq!(
            run(name, &bytes),
            expected,
            "{name}: the seed no longer reaches the outcome it was built for"
        );
    }
}

/// A prefix of a seed is the first mutation a fuzzer makes. Every one of them
/// has to hold the same properties.
#[test]
#[cfg_attr(miri, ignore)]
fn every_truncation_of_a_seed_holds_the_fuzz_target_properties() {
    for (name, _, bytes) in seeds() {
        for len in 0..bytes.len() {
            run(&format!("{name} cut to {len} bytes"), &bytes[..len]);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn committed_fuzz_seeds_match_the_seed_table() {
    let dir = seed_dir();
    let mut expected = BTreeSet::new();
    for (name, _, bytes) in seeds() {
        assert!(expected.insert(name), "{name}: two seeds share a name");
        let committed = fs::read(dir.join(name)).unwrap_or_else(|e| {
            panic!("{name}: the seed is not committed ({e}); run `regenerate_fuzz_seeds`")
        });
        assert_eq!(
            committed, bytes,
            "{name}: the committed seed is stale; run `regenerate_fuzz_seeds`"
        );
    }
    for entry in fs::read_dir(&dir).expect("the seed directory is committed") {
        let file = entry.expect("a readable directory entry").file_name();
        let file = file.to_string_lossy();
        assert!(
            expected.contains(file.as_ref()),
            "{file}: a committed seed the seed table does not build"
        );
    }
}

#[test]
#[ignore = "rewrites the committed seed corpus"]
fn regenerate_fuzz_seeds() {
    let dir = seed_dir();
    fs::create_dir_all(&dir).expect("the seed directory can be created");
    for (name, _, bytes) in seeds() {
        fs::write(dir.join(name), bytes).expect("a seed can be written");
    }
}

/// The scan reads code only: a `::` that opens a line inside a string literal
/// or a comment is name text, and one in code is still found.
#[test]
fn code_only_drops_literals_and_comments() {
    assert_eq!(code_only("a \"x\n:: y\" ::\nb"), "a \"\" ::\nb");
    assert_eq!(code_only("a \"q\"\"\n::\" b"), "a \"\" b");
    assert_eq!(code_only("a (* c\n:: (* d *)\n:: *) b"), "a  b");
    assert_eq!(code_only("a (* \"*)\n::\" *) b"), "a  b");
    assert_eq!(code_only("x ::\n  :: nil"), "x ::\n  :: nil");
}
