# `inference-wasm-to-v-translator` fuzz target

Coverage-guided fuzzing over the translator's public entry point,
`inference_wasm_to_v_translator::wasm_parser::translate_bytes`. The `.wasm` it
reads can be foreign or statically linked, so the bytes are untrusted input, and
what it emits is the Rocq module the proofs are written against.

This crate is **detached from the main Inference workspace** (it declares its own
`[workspace]` table), like `core/wasm-linker/fuzz`, because `cargo-fuzz` and a
nightly toolchain are not part of the default build. `cargo build` / `cargo test`
at the repo root never touch it.

## Target

- **`translate`**: translates each input as one module, with no specification
  payload. A panic, abort, timeout or out-of-memory is a crash. An `Ok` whose
  text has a line starting with `::` is a crash: that dangling cons is a list
  element that printed as nothing, which Rocq cannot parse (#365). An `Err`
  that does not downcast to `WasmToVError` is a crash: the CLI classifies a
  refusal by that type.

## Running

From the repository root, with a nightly toolchain and `cargo-fuzz`:

```sh
cargo install cargo-fuzz
mkdir -p ~/.cache/inference-fuzz/translate
cargo +nightly fuzz run --fuzz-dir core/wasm-to-v/fuzz translate \
    ~/.cache/inference-fuzz/translate core/wasm-to-v/fuzz/seeds/translate
```

The first directory is the corpus the fuzzer writes to; the committed seeds
after it are only read.

ClusterFuzzLite builds the target with `.clusterfuzzlite/build.sh` and runs it on
pull requests (`.github/workflows/cflite_pr.yml`) and every six hours on `main`
(`cflite_batch.yml`), seeding it from `seeds/translate/` and from the `.wasm`
files under `tests/test_data`.

## Seed corpus

`seeds/translate/` holds the shapes the #365 audit found by hand: GC composites,
empty and multi-member recursion groups, truncated and oversized locals,
truncated operator streams, component and unknown-version preambles, duplicate
and out-of-order sections, and modules that translate as positive controls.

`core/wasm-to-v/tests/fuzz_seeds.rs` builds every seed from source and runs on
stable `cargo test`. It holds each seed, and every truncation of each seed, to
the target's checks, pins the outcome each seed was built for, and fails when the
committed files and the seed table differ. To rewrite the files after changing
the table:

```sh
cargo test -p inference-wasm-to-v-translator --test fuzz_seeds regenerate -- --ignored
```
