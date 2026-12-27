#![warn(clippy::pedantic)]

//! # Inference Compiler CLI (infc)
//!
//! Standalone command line interface for the Inference programming language compiler.
//!
//! This is the legacy compiler CLI. For most users, the unified `infs` toolchain
//! CLI is recommended. Use `infc` directly when you need fine-grained control over
//! compilation phases or are integrating Inference compilation into build systems.
//!
//! ## Compilation Phases
//!
//! The Inference compiler operates in three distinct phases:
//!
//! 1. **Parse** (`--parse`) – Builds the typed AST using the custom parser
//!    - Reads the source file
//!    - Runs the Inference parser
//!    - Constructs arena-allocated AST nodes
//!    - Validates syntax and basic structure
//!    - Reports parsing errors if any
//!
//! 2. **Analyze** (`--analyze`) – Performs type checking and semantic validation
//!    - Type inference and checking
//!    - Symbol resolution
//!    - Semantic validation
//!    - Reports type errors and semantic issues
//!
//! 3. **Codegen** (`--codegen`) – Emits WebAssembly binary
//!    - Generates WebAssembly binary from typed AST
//!    - Supports non-deterministic instructions (uzumaki, forall, exists, assume, unique)
//!    - Optionally translates to Rocq (.v) format for formal verification
//!
//! ## Phase Execution
//!
//! Phases execute in canonical order (parse → analyze → codegen) regardless of
//! the order flags appear on the command line. Each phase depends on the previous:
//!
//! - `--parse` runs standalone
//! - `--analyze` automatically runs parse first
//! - `--codegen` automatically runs parse and analyze first
//!
//! ## Default Behavior
//!
//! When no phase flags are given, `infc` defaults to full compilation and writes
//! the WASM binary to disk — equivalent to `--codegen -o`. This matches
//! conventional compiler UX (e.g. `gcc foo.c`).
//!
//! ```bash
//! infc example.inf              # parse → codegen → write out/example.wasm
//! infc example.inf -v           # implies --mode proof → both out/example.wasm and out/example.v
//! infc example.inf --mode proof # proof mode (keeps specs); implies -v → writes both files
//! infc example.inf --mode compile -v # opt back into stripped-spec V output
//! infc example.inf -v --adopt-external-specs # also carry linked libraries' obligations
//! ```
//!
//! Supplying any explicit phase flag overrides the default:
//!
//! ```bash
//! infc example.inf --parse    # parse only, no output files
//! infc example.inf --analyze  # parse + analyze only, no output files
//! ```
//!
//! ## Output Artifacts
//!
//! By default, all output files are written to an `out/` directory relative to
//! the current working directory:
//!
//! - `out/<source_name>.wasm` – WebAssembly binary (when `-o` is specified)
//! - `out/<source_name>.v` – Rocq translation (when `-v` is specified)
//!
//! The `--out-dir <path>` flag overrides the directory (still relative to CWD
//! unless an absolute path is given); it applies to both the `.wasm` and the
//! `.v`. The output directory is created automatically if it doesn't exist.
//!
//! ## Linked Libraries' Proof Obligations
//!
//! A library compiled with `--mode proof` ships the obligations its author
//! stated about its own code. Linking it folds in only the executable bodies a
//! satisfied import reaches, so those obligations are not part of the merged
//! module and a build that writes a `.v` reports that they were left behind.
//!
//! `--adopt-external-specs` carries each contributing library's universal
//! (`forall`) obligations into the program's own verification sections instead,
//! namespaced under the logical module the library is bound as, and reports the
//! reachability (`exists`/`unique`) obligations it could not carry. An adopted
//! obligation is a claim to be re-proved against the merged module, never a
//! proof imported from the library. The flag requires proof mode; pairing it
//! with a compile-mode build is an error rather than a silent no-op.
//!
//! ## Host Imports
//!
//! A `use { f } from host::<module>;` clause binds `f` to a function the
//! embedder registers rather than to one this build links, so the artifact
//! ships the import and instantiates only against a host that offers it. Every
//! build that ships one prints a `host imports:` line naming each pair, which
//! is the only place a clause silently reinterpreted by the `host` reservation
//! surfaces at compile time.
//!
//! `--host-imports=<list>` is the policy those bindings are held to: the pairs
//! a build may bind, written `module.field` and comma separated. The `=` is
//! required so that `--host-imports=` — a declared, empty allowlist admitting
//! none — is spellable; omitting the flag applies no policy at all. A build
//! that writes a `.v` is refused outright, because a function the embedder
//! supplies lies outside the artifact a proof is written about.
//!
//! See `book/src/external-functions-and-wasm-linking.md` for the surface, what
//! each layer refuses, and what `mut` does and does not prove at a host
//! position.
//!
//! ## Error Handling
//!
//! The compiler reports errors to stderr with descriptive messages:
//!
//! - **Parse errors**: Syntax errors, malformed AST nodes
//! - **Type errors**: Type mismatches, undefined symbols
//! - **Codegen errors**: WebAssembly generation failures
//! - **IO errors**: File not found, permission issues
//!
//! All errors cause the process to exit with code 1.
//!
//! ## Exit Codes
//!
//! | Code | Meaning                                    |
//! |------|--------------------------------------------|
//! | 0    | Success - all requested phases completed   |
//! | 1    | Failure - usage, IO, or compilation error  |
//!
//! ## Examples
//!
//! Parse and validate syntax:
//! ```bash
//! infc example.inf --parse
//! ```
//!
//! Type check without generating code:
//! ```bash
//! infc example.inf --analyze
//! ```
//!
//! Full compilation to WebAssembly (default — no flags needed):
//! ```bash
//! infc example.inf
//! ```
//!
//! Compile and generate Rocq translation:
//! ```bash
//! infc example.inf -v
//! ```
//!
//! Full compilation with explicit flags (equivalent to the default):
//! ```bash
//! infc example.inf --codegen -o
//! ```
//!
//! Only generate Rocq (no WASM file):
//! ```bash
//! infc example.inf --codegen -v
//! ```
//!
//! ## Relationship to `infs`
//!
//! The Inference ecosystem provides two CLI tools:
//!
//! - **`infc`** (this binary) - Standalone compiler
//! - **`infs`** - Unified toolchain CLI with project management and toolchain installation
//!
//! See `apps/infs/README.md` for the full-featured toolchain interface.
//!
//! ## Current Limitations
//!
//! - Single-file compilation only (multi-file projects not yet supported)
//! - Output directory defaults to `out/` relative to CWD (not the source file
//!   location); override with `--out-dir <path>`
//! - Analysis phase is work-in-progress
//!
//! ## Tests
//!
//! Integration tests in `tests/cli_integration.rs` verify:
//! - Flag validation and error handling
//! - Phase execution correctness
//! - Output file generation
//! - Error message formatting
//!
//! See `README.md` in this crate for comprehensive usage documentation.

mod parser;
pub(crate) mod toolchain;
use clap::Parser;
use inference::wasm_link::{
    host_import_label, resolve_external_modules, HostImport, ManifestDeps, ResolvedExternalModule,
    ResolvedExternals, SearchPath,
};
use inference::{
    AnalysisOptions, ExternKind, ExternalSpecPolicy, FrameRefusal, HOST_SEGMENT, LinkError,
    LinkOptions, analyze_with_options, link_resolved, parse_project, type_check, wasm_to_v,
};
use inference_compiler_interface::STELLAR_RESULT_SLOT_BYTES;
use inference_wasm_codegen::{
    EmitFeatures, MemoryImport, MemoryLayout, MemoryLayoutSource, MemoryRequest,
};
use parser::{Cli, CliMode};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{self},
};
use toolchain::BuildProfile;

/// Environment variable holding a `PATH`-style list of directories to search
/// for external `.wasm` modules, after any `-L` directories.
const WASM_LIB_PATH_ENV: &str = "INFERENCE_WASM_LIB_PATH";

/// Builds the manifest-declared dependency map from `--wasm-dep <name>=<path>`
/// entries.
///
/// `infs build` forwards one entry per `Inference.toml [wasm-dependencies]`
/// declaration; these bind a logical module name directly to a `.wasm` file and
/// take precedence over every search directory. A malformed entry (no `=`, or an
/// empty name) is a hard error so a typo never silently falls through to the
/// search path.
///
/// A name whose first segment is [`HOST_SEGMENT`] is refused here. Unrefused,
/// `--wasm-dep host=x.wasm` would bind a file under the name a `use … from
/// host::…;` clause reserves for the embedder — the search-path substitution the
/// reservation exists to make impossible, reached through the one door that
/// skips the search path entirely. `infs` refuses an `Inference.toml
/// [wasm-dependencies]` key under the segment itself, before it asks `infc` to
/// build, so this refusal is the backstop: it is what a direct `--wasm-dep`
/// caller meets, and what a manifest key meets when it is forwarded by an `infs`
/// that predates that check. The manifest-facing copy of the rule is
/// `validate_wasm_dependency_key` in `apps/infs/src/project/manifest.rs`, whose
/// refusal follows this one, shortened, ending on its closing clause verbatim.
///
/// The refusal carries the two source-level reservations' "reserved in this
/// position and no longer resolves to a file" clause verbatim, and that clause
/// is the whole of what makes the three one rule rather than three rules. Its
/// reader may have typed nothing new — a script that has passed `--wasm-dep
/// host=…` for months, a project an older `infs` built yesterday — and without
/// the clause they read a rule they broke instead of a migration they owe.
///
/// The remedy is two branches because this is the only one of the three that can
/// fire on a program whose *source* is already correct. An author with a working
/// `use { clock_ms } from host::env;` who also writes a `host::env` dependency
/// entry beside it — plausible, since every other `from` clause needs one — is
/// not mistaken about the clause: the entry is the redundant half, and deleting
/// it is the fix. Issuing the rename unconditionally would tell them to turn a
/// working host binding into a linked module, which is the provider substitution
/// this refusal exists to prevent. The delete branch is phrased on what the
/// entry was written *for* rather than on the key's own spelling, because a bare
/// `host` key has no host clause to correspond to — `use … from host;` is
/// refused by the front end — and a sentence keyed on the name would read as an
/// invitation to write one. The rename branch is kept for the reader who did
/// mean a linked module, and is stated second because it is the one that changes
/// a program that works.
///
/// The match is on the first segment and is exact: not a prefix, so `hostlib`
/// binds; not case-insensitive, so `Host` binds; not a substring, so `a::host`
/// binds.
fn parse_manifest_deps(entries: &[String]) -> anyhow::Result<ManifestDeps> {
    let mut deps = ManifestDeps::new();
    for entry in entries {
        let (name, path) = entry.split_once('=').ok_or_else(|| {
            anyhow::anyhow!("invalid --wasm-dep `{entry}`: expected `<name>=<path>`")
        })?;
        if name.is_empty() {
            anyhow::bail!("invalid --wasm-dep `{entry}`: module name is empty");
        }
        if name.split("::").next() == Some(HOST_SEGMENT) {
            anyhow::bail!(
                "invalid --wasm-dep `{entry}`: a dependency key names the module a `use … from` \
                 clause refers to, and `{HOST_SEGMENT}` is reserved as the first segment there \
                 for imports the embedder supplies, so no linked module can be named under it. If \
                 this entry was written for a host import, delete it: a `use … from \
                 {HOST_SEGMENT}::<module>;` clause needs no dependency entry at all, because the \
                 embedder supplies the function and no file is named. Rename the module — and the \
                 `use … from` clause that binds it — to a name outside `{HOST_SEGMENT}` only if \
                 you meant a linked `.wasm` module named `{name}`: a module path whose first \
                 segment is `{HOST_SEGMENT}` is reserved in this position and no longer resolves \
                 to a file"
            );
        }
        deps.insert(name, PathBuf::from(path));
    }
    Ok(deps)
}

/// Resolves and validates every external `.wasm` module the program binds.
///
/// Resolution priority, highest first:
/// 1. manifest dependencies (`--wasm-dep`, forwarded from
///    `Inference.toml [wasm-dependencies]`),
/// 2. `-L` / `--wasm-lib-dir` directories,
/// 3. `INFERENCE_WASM_LIB_PATH` environment directories.
fn resolve_externals(
    typed_context: &inference::TypedContext,
    lib_dirs: &[PathBuf],
    manifest_deps: &ManifestDeps,
) -> anyhow::Result<ResolvedExternals> {
    let mut search_path = SearchPath::new();
    for dir in lib_dirs {
        search_path.push_lib_dir(dir.clone());
    }
    if let Some(env_path) = std::env::var_os(WASM_LIB_PATH_ENV) {
        for dir in env_search_dirs(&env_path) {
            search_path.push_env_dir(dir);
        }
    }
    Ok(resolve_external_modules(
        typed_context,
        &search_path,
        Some(manifest_deps),
    )?)
}

/// Splits an `INFERENCE_WASM_LIB_PATH`-style value into search directories,
/// dropping empty entries.
///
/// An empty entry (a leading/trailing/interior separator, or a wholly-empty
/// value) would otherwise yield an empty `PathBuf` whose `join(relative)`
/// resolves against the process CWD — silently turning the build directory into
/// a `.wasm` search root. Dropping it makes `""` and `":"` behave exactly like
/// the variable being unset.
fn env_search_dirs(env_path: &std::ffi::OsStr) -> Vec<PathBuf> {
    std::env::split_paths(env_path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

/// Applies default phase normalization to parsed CLI arguments.
///
/// When no phase flag (`--parse`, `--analyze`, `--codegen`) is given, defaults
/// to full pipeline + WASM output — equivalent to `--codegen -o`.
///
/// Mode/`-v` resolution rules (symmetric):
/// - `--mode proof` implies `-v` because the `.v` artifact is what proof mode
///   is for; emitting only `.wasm` in proof mode would silently waste the
///   unoptimized spec preservation work.
/// - `-v` with no explicit `--mode` implies `--mode proof` because `compile`
///   mode strips spec functions and would produce a near-empty `.v` (no
///   per-spec definitions or theorems). Users who legitimately want V output
///   from a spec-stripped WASM can pass `--mode compile -v` explicitly.
///
/// After this function, `args.mode` is always `Some(..)`.
pub(crate) fn normalize_args(args: &mut Cli) {
    // Detect explicit proof-mode combined with a non-codegen phase BEFORE the
    // default-normalization runs, so we can warn that the .v output will not
    // be produced. The warning is purely informational; exit code is unchanged.
    if matches!(args.mode, Some(CliMode::Proof)) && (args.parse || args.analyze) && !args.codegen {
        let flag = if args.parse { "--parse" } else { "--analyze" };
        eprintln!("warning: --mode proof is ignored when {flag} is set; no .v will be written");
    }
    if !args.parse && !args.analyze && !args.codegen {
        args.codegen = true;
        args.generate_wasm_output = true;
    }
    let effective_mode = match (args.mode, args.generate_v_output) {
        (Some(m), _) => m,
        (None, true) => CliMode::Proof,
        (None, false) => CliMode::Compile,
    };
    args.mode = Some(effective_mode);
    if matches!(effective_mode, CliMode::Proof) {
        args.generate_v_output = true;
    }
}

/// The external-specification policy a build runs the merge under.
///
/// The warning is keyed on whether this build writes a proof artifact rather
/// than on the mode alone, because `--mode compile -v` is explicitly supported
/// and `.v` generation is gated on `generate_v_output` alone: such a build does
/// write a `.v` that silently omits a linked library's obligations, which is the
/// defect this policy exists to retire. A build that writes no `.v` gets
/// [`ExternalSpecPolicy::Ignore`], because a report about obligations nothing
/// would have consumed is noise on every compile of every program that links a
/// proof-mode library.
///
/// The compile-mode `adopt` pair is unreachable — [`run`] refuses it before any
/// phase — and `Ignore` is the fail-safe reading of it regardless, since writing
/// verification sections into an artifact that carries none of its own is the
/// one outcome that must not happen by accident. It keeps its own arm rather
/// than being folded into the catch-all it agrees with today: the two say
/// different things, and merging them would leave the fail-safe reading of an
/// unreachable request depending on an unrelated arm's value.
#[allow(clippy::match_same_arms)]
fn external_spec_policy(
    mode: CliMode,
    generate_v_output: bool,
    adopt: bool,
) -> ExternalSpecPolicy {
    match (mode, adopt) {
        (CliMode::Proof, true) => ExternalSpecPolicy::Adopt,
        (CliMode::Compile, true) => ExternalSpecPolicy::Ignore,
        (_, false) if generate_v_output => ExternalSpecPolicy::Warn,
        (_, false) => ExternalSpecPolicy::Ignore,
    }
}

/// Resolves the `--wasm-features` entries into the emission flags code generation
/// takes.
///
/// Validation is [`inference_compiler_interface::resolve_wasm_features`] — the
/// same vocabulary and the same wording `infs` uses for the manifest key, so a
/// name rejected in one place is rejected identically in the other. Its
/// `WasmFeatureError` carries the whole diagnostic, so this surfaces it unchanged.
///
/// The mapping is an exhaustive match with no wildcard arm: a feature name cannot
/// be added to the shared vocabulary without a codegen effect being decided for
/// it here, which is why there is no "recognized but unsupported" state to
/// report.
///
/// # Errors
///
/// Returns the shared diagnostic for the first entry that is not a valid,
/// not-yet-seen feature name.
fn resolve_emit_features(entries: &[String]) -> anyhow::Result<EmitFeatures> {
    use inference_compiler_interface::{WasmFeatureName, WasmFeatureSource};

    let requested =
        inference_compiler_interface::resolve_wasm_features(entries, WasmFeatureSource::Flag)?;
    let mut features = EmitFeatures::default();
    for name in requested {
        match name {
            WasmFeatureName::BulkMemory => features.bulk_memory = true,
        }
    }
    Ok(features)
}

/// Resolves the `--target` name, or the default one when the flag is absent.
///
/// Validation is [`inference_compiler_interface::resolve_target`] — the same
/// vocabulary and the same wording `infs` uses for the `[build] target` key, so a
/// name rejected in one place is rejected identically in the other. Its
/// `TargetError` carries the whole diagnostic, so this surfaces it unchanged.
///
/// It returns the name rather than an emission target because two phases read
/// it: analysis measures the program against the runtime the name stands for,
/// and [`emission_target`] maps it onto what code generation builds.
///
/// # Errors
///
/// Returns the shared diagnostic when `requested` names no target this compiler
/// builds for.
fn resolve_target_flag(
    requested: Option<&str>,
) -> anyhow::Result<inference_compiler_interface::TargetName> {
    use inference_compiler_interface::{TargetName, TargetSource};

    Ok(match requested {
        Some(entry) => inference_compiler_interface::resolve_target(entry, TargetSource::Flag)?,
        None => TargetName::DEFAULT,
    })
}

/// Resolves the `--bounds-checks` policy, or the default one when the flag is
/// absent.
///
/// Validation is [`inference_compiler_interface::resolve_bounds_checks`] — the
/// same vocabulary and the same wording `infs` uses for the `[build]
/// bounds-checks` key, so a value rejected in one place is rejected identically
/// in the other.
///
/// Two phases read the result: analysis computes the accesses it proved in
/// bounds only for a policy that omits their guards, and code generation omits
/// them.
///
/// # Errors
///
/// Returns the shared diagnostic when `requested` names no policy.
fn resolve_bounds_checks_flag(
    requested: Option<&str>,
) -> anyhow::Result<inference_compiler_interface::BoundsChecks> {
    use inference_compiler_interface::{BoundsChecks, BoundsChecksSource};

    Ok(match requested {
        Some(entry) => {
            inference_compiler_interface::resolve_bounds_checks(entry, BoundsChecksSource::Flag)?
        }
        None => BoundsChecks::DEFAULT,
    })
}

/// The memory layout the command line's memory flags ask for, every flag left
/// off still unset for [`MemoryLayout::resolve`] to fill.
///
/// The one place a flag becomes a request field, so the build and the tests of
/// the flags resolve the same request.
fn memory_request(args: &Cli) -> MemoryRequest {
    MemoryRequest {
        pages: args.memory_pages,
        max_pages: args.max_memory_pages,
        stack_size: args.stack_size,
        import: args.import_memory,
    }
}

/// The emission target code generation takes for a requested target name.
///
/// The mapping is an exhaustive match with no wildcard arm: a name cannot be
/// added to the shared vocabulary without an emission target being decided for it
/// here, which is why there is no "recognized but unsupported" state to report.
/// A wildcard would let a new name silently resolve to the default and ship an
/// artifact built for the wrong runtime.
fn emission_target(
    name: inference_compiler_interface::TargetName,
) -> inference_wasm_codegen::Target {
    use inference_compiler_interface::TargetName;

    match name {
        TargetName::Wasm32 => inference_wasm_codegen::Target::Wasm32,
        TargetName::Stellar => inference_wasm_codegen::Target::Stellar,
        TargetName::SpaceWasm => inference_wasm_codegen::Target::SpaceWasm,
    }
}

/// The one line a Stellar build prints beside its progress lines: what the
/// contract exposes, at which environment protocol, and how large it is.
///
/// Printed only by a build that writes the module. The size is the size of a
/// file, and a build asked for no file has none to report — while the rewrite
/// itself still runs, so a phase-only build is held to everything a writing one
/// is held to.
///
/// The arity is the *value* arity — the number of 64-bit words a host passes —
/// which is the source parameter count, since every admissible parameter takes
/// exactly one word and a returned value takes none. Printing it is what makes
/// a wrong call site diagnosable from the build log: a Soroban host reports an
/// arity mismatch without naming the arity it expected, and it reports a wrong
/// argument type as an undiscriminated trap.
fn stellar_summary(exports: &[inference_wasm_codegen::ExportSignature], size: usize) -> String {
    let methods = exports
        .iter()
        .map(|export| format!("{}/{}", export.name, export.params.len()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Stellar contract: {methods}; env protocol {}; {size} bytes",
        inference_stellar_abi::STELLAR_ENV_PROTOCOL,
    )
}

/// The stack each exported function's caller has already taken when `target`'s
/// artifact runs, by export name, for the linker to charge.
///
/// Only a Stellar contract has any: the wrapper around a method returning a
/// 128-bit integer lends it a result slot, and it is added after the link. The
/// figure is the one analysis rule A036 charges the program's own frames with.
fn entry_stack_reserves(
    target: inference_wasm_codegen::Target,
    exports: &[inference_wasm_codegen::ExportSignature],
) -> BTreeMap<String, u32> {
    use inference_wasm_codegen::{AbiReturn, AbiType, Target};

    if target != Target::Stellar {
        return BTreeMap::new();
    }
    exports
        .iter()
        .filter(|export| matches!(export.ret, AbiReturn::Sret(AbiType::I128 | AbiType::U128)))
        .map(|export| (export.name.clone(), STELLAR_RESULT_SLOT_BYTES))
        .collect()
}

/// What to change in the build to get past a refused link, when the build and
/// not the source is what to change. The linker cannot say, because it knows
/// neither the target nor the memory settings.
fn link_error_help(
    error: &anyhow::Error,
    target: inference_wasm_codegen::Target,
    layout: MemoryLayout,
    data_bytes: u64,
) -> Option<String> {
    match error.downcast_ref::<LinkError>()? {
        LinkError::StackBudgetExceeded {
            needed, available, ..
        } => {
            let layout = layout.with_static_data(data_bytes).ok()?;
            // A program without a memory runs on a stack a library brought, and
            // then this build's layout is not the one that was exceeded.
            if layout.stack_size() != *available {
                return None;
            }
            let needed = u32::try_from(*needed).ok()?;
            let request = layout.request_to_fit(needed, data_bytes)?;
            Some(format!(
                "give the stack the {needed} bytes it needs: {}",
                request.as_settings()
            ))
        }
        LinkError::LibraryFrameRefused {
            reason: FrameRefusal::LargeFrame { .. },
            ..
        } if target == inference_wasm_codegen::Target::Wasm32 => Some(
            "or rebuild the library with bulk memory, which zeroes a frame of any size in one \
             instruction: `wasm-features = [\"bulk-memory\"]` under `[build]`, or \
             `--wasm-features bulk-memory`"
                .to_string(),
        ),
        _ => None,
    }
}

/// The refusal owed to a foreign module a build for `target` cannot carry, or
/// `None` when every external clears the instruction set that target is held
/// to.
///
/// A target that answers
/// [`inference_wasm_codegen::Target::requires_wasm1_externals`] ships an
/// artifact that is WebAssembly 1.0 throughout, and that artifact is the
/// program *and* every external merged into it. The linker is deliberately
/// more permissive — it accepts sign extension, bulk memory and mutable
/// globals, which is what an ordinary foreign toolchain emits — so without
/// this the first thing to notice a post-1.0 external is a whole-artifact
/// check, by which point the offending instruction sits at an offset into
/// merged bytes that came from no single file, and the message can neither
/// name the artifact nor suggest anything to do about it.
///
/// Asked of each external before the merge, the same question names the module,
/// the file it resolved to and a remedy, and the validator's offset points into
/// that file.
///
/// The sentence is target-neutral because the fact is: what each of these
/// targets does with the merged module differs — one rewrites it into a
/// contract, another hands it to a flight interpreter — but neither can carry
/// an instruction its runtime does not decode, and a reason that named one
/// runtime would be wrong about the other.
fn foreign_module_refusal(
    target: inference_wasm_codegen::Target,
    externals: &[ResolvedExternalModule],
) -> Option<String> {
    externals.iter().find_map(|external| {
        let reason = inference_target_conformance::check_wasm1(&external.bytes).err()?;
        let logical = &external.logical_module;
        Some(format!(
            "The `{}` target: the external module `{logical}`, resolved to {}, is not a \
             WebAssembly 1.0 module: {reason}. This target's artifact is WebAssembly 1.0 \
             throughout and this module is merged into it, so the artifact is refused as a \
             whole rather than in part. Rebuild `{logical}` for the WebAssembly 1.0 \
             instruction set — a stock Rust `wasm32-unknown-unknown` build emits \
             sign-extension instructions by default — or build this program at --target {}, \
             which links the module as it is.",
            target.as_str(),
            external.path.display(),
            inference_compiler_interface::TargetName::DEFAULT.as_str(),
        ))
    })
}

/// The refusal owed to a `.v` request whose target rewrites the module after the
/// translation would have read it, or `None` when the pairing is sound.
///
/// The Stellar target ships a module the Val-ABI rewriter produced, and that
/// pass runs after linking — after the only bytes `wasm_to_v` ever sees. A proof
/// artifact written from those bytes would describe a module whose exports
/// point at different functions, with none of the value-ABI wrappers and none
/// of the three contract sections the rewrite appends, while claiming to be
/// about the artifact beside it on disk. That is worse than no `.v` at all, so
/// the pairing is refused rather than qualified.
///
/// Only compile mode reaches here. `--mode proof` and a bare `-v` both resolve
/// to proof mode in [`normalize_args`], and a proof-mode build for a target that
/// does not support it is refused by code generation in its own words; adding a
/// second refusal for the same thing would be a second wording to keep in step.
/// What is left is `--mode compile -v`, the one spelling that keeps compile mode
/// and still asks for a translation.
///
/// The condition names one target rather than asking a predicate, and that is
/// deliberate: what it refuses is a *rewrite*, and only that target performs
/// one. A target that adds nothing to the module falls through and gets the `.v`
/// a `wasm32` compile-mode build of the same source writes — byte for byte,
/// because that is what the bytes on disk are. Widening this to "any non-default
/// target" would refuse the pairing that is most worth having, in a message
/// about a rewrite that never happened.
///
/// Its neighbour [`foreign_module_refusal`] *is* asked through a predicate, and
/// the difference is the whole point: that one asks what a runtime decodes, a
/// question every narrowed target answers the same way, while this one asks
/// what this compiler does to the module after the translation has read it —
/// which is nothing, for every target but one. A reader generalizing the two
/// Stellar-gated refusals in this file together deletes a legitimate build.
fn proof_artifact_refusal(
    target: inference_wasm_codegen::Target,
    mode: Option<CliMode>,
    generate_v_output: bool,
) -> Option<String> {
    if target != inference_wasm_codegen::Target::Stellar
        || !generate_v_output
        || !matches!(mode, Some(CliMode::Compile))
    {
        return None;
    }
    Some(format!(
        "Error: -v cannot be combined with --target {}. The module this target \
         ships is rewritten into the Stellar value ABI after linking, and the \
         Rocq translation reads the pre-rewrite bytes: the .v would describe a \
         module whose exports point at different functions, with none of the \
         value-ABI wrappers and none of the three contract sections the \
         rewrite appends, not the .wasm written beside it. Build the same \
         source at --target {} to obtain a .v — code generation is \
         target-blind, so the pre-rewrite bytes of the two builds are the same \
         module.",
        inference_compiler_interface::TargetName::Stellar.as_str(),
        inference_compiler_interface::TargetName::DEFAULT.as_str(),
    ))
}

/// Refuses a build that would write a `.v` for a source file whose name is not
/// valid UTF-8.
///
/// The `.v` takes its module name from the source file's stem: the module
/// record, its validity theorem and every spec proof name are spelled from it,
/// and a stem that is not UTF-8 cannot spell them. The `.wasm` falls back to
/// the name `module`, but that is a name this compiler chose rather than the
/// user's, and the proof contract declares `module` too, so the translation
/// would refuse it as `module`, a name the user never wrote, and print the
/// file name with its invalid bytes replaced by U+FFFD.
///
/// The fallback is shared: a real `module.inf` builds to the same
/// `out/module.wasm` and `out/module.v`, so the stale-output clearing that runs
/// before this refusal removes that file's artifacts too, as a default-mode
/// build of a non-UTF-8 file name overwrites them.
///
/// A path with no stem at all (`..`, a root) is not refused here: it names no
/// file, and reading it fails with the error that says so.
///
/// Keyed on `writes_v`, whether this run will write a `.v`, rather than on the
/// request alone: `--parse --mode proof` asks for a `.v` and writes none, and
/// must still succeed. A run that writes no `.v` keeps the fallback, which
/// names nothing in Rocq, and which `infs run` relies on to find the `.wasm`.
fn non_utf8_stem_refusal(path: &Path, writes_v: bool) -> Option<String> {
    match path.file_stem().map(std::ffi::OsStr::to_str) {
        Some(None) if writes_v => {
            // `Debug` escapes the bytes that are not UTF-8 (`"caf\xE9.inf"`),
            // plus quotes and backslashes, where `Display` would replace the
            // offending bytes with U+FFFD and lose them.
            #[allow(clippy::unnecessary_debug_formatting)]
            let message = format!(
                "error: the source file name {:?} is not valid UTF-8, so the .v has no name to \
                 give its Rocq module.\n\n  \
                 The .v names its Rocq module after the source file: the module record, its \
                 validity theorem and every spec proof name are spelled from the file's stem. \
                 Rename the source file to an ASCII name of letters, digits and underscores, \
                 such as 'program.inf'.",
                path.file_name().unwrap_or_default()
            );
            Some(message)
        }
        _ => None,
    }
}

/// The host imports a build is allowed to bind, keyed by import module.
///
/// A map of modules to fields rather than a flat set of pairs, because the
/// refusal asks two questions of it and only one of them is about a pair. "Is
/// `env`.`clock_ms` listed?" decides whether to refuse; "does `env` have an
/// entry at all?" decides which edit the refusal asks for, and a flat set can
/// answer the second only by scanning. The ordering is the rendering order: a
/// build is told what it was given as a sorted list, so two invocations that
/// name the same imports in different orders read alike.
type HostImportAllowlist = std::collections::BTreeMap<String, std::collections::BTreeSet<String>>;

/// Reads `--host-imports` into the policy a build runs under.
///
/// Each entry is one host import written `module.field` — the two strings an
/// embedder registers a function under, joined by a dot. The dot is the only
/// separator: an import module string is flat, so a name with a second dot in
/// it could never match a declaration and is a typo rather than a nested path.
///
/// `::` is that same mistake made with the source's own spelling, and it gets
/// a sentence of its own rather than the shared one. It is the likeliest entry
/// anybody writes, because the clause being transcribed is
/// `use { clock_ms } from host::env;` and both halves of it mislead:
/// `env::clock_ms` keeps the path separator, and `host::env.clock_ms` keeps a
/// segment that names the provider and is never part of an import name.
/// Neither can match a declaration — the type checker strips `host` and keeps
/// exactly one segment — so under the shared message the first reads as
/// malformed for no stated reason, while the second is taken for a module
/// named `host::env`, refused by the allowlist two phases later, and read as
/// the allowlist mechanism being broken rather than as a typo. The sentence is
/// [`path_separator_refusal`]'s, which also spells the entry its author meant.
///
/// An empty entry is the flag's third state and reaches clap as one empty
/// value, not as none: `--host-imports=` parses to `[""]`. That spelling is a
/// *declared and empty* allowlist, which admits nothing, and it is the whole
/// reason the flag is an `Option` — see [`Cli::host_imports`]. Only a
/// single-entry list means it. An empty entry inside a list that names
/// something is a stray or trailing comma, and is told so in its own words:
/// the refusal below quotes the entry it rejected, and quoting an empty one
/// would name neither the comma nor the empty-allowlist spelling it is one
/// character away from.
///
/// Entries are trimmed before they are read, because the inventory line a
/// successful build prints exists to be copied back into this flag and renders
/// its pairs `env.clock_ms, fprime_core.telemetry`. A paste inside quotes keeps
/// the separator's space — an unquoted one never reaches this function, since
/// the shell splits it into separate arguments first — and a refusal whose
/// offending character is an invisible leading space inside backticks is one
/// nobody can act on. The single-empty-entry check above reads the values as
/// given, so trimming cannot turn a list of blanks into the empty-allowlist
/// policy.
///
/// # Errors
///
/// Returns the shared diagnostic for the first entry that is not two non-empty
/// names joined by exactly one dot, the `::` diagnostic for the first entry
/// written with the source's path separator, or the stray-comma diagnostic for
/// the first entry that is empty once trimmed.
fn parse_host_import_allowlist(entries: &[String]) -> anyhow::Result<HostImportAllowlist> {
    let mut allowed = HostImportAllowlist::new();
    if entries.len() == 1 && entries[0].is_empty() {
        return Ok(allowed);
    }
    for entry in entries {
        let entry = entry.trim();
        if entry.is_empty() {
            anyhow::bail!(
                "invalid `--host-imports`: the list has an empty entry, which is a stray or \
                 trailing comma. `--host-imports=` on its own is the empty allowlist; a list \
                 names `module.field` pairs, as in \
                 `--host-imports=env.clock_ms,fprime_core.command`."
            );
        }
        if entry.contains("::") {
            anyhow::bail!("{}", path_separator_refusal(entry));
        }
        let pair = entry.split_once('.').filter(|(module, field)| {
            !module.is_empty() && !field.is_empty() && !field.contains('.')
        });
        let Some((module, field)) = pair else {
            anyhow::bail!(
                "invalid `--host-imports` entry `{entry}`: each entry is a host import in \
                 `module.field` form, as in `--host-imports=env.clock_ms,fprime_core.command`."
            );
        };
        allowed
            .entry(module.to_string())
            .or_default()
            .insert(field.to_string());
    }
    Ok(allowed)
}

/// The refusal for an allowlist entry written with the source's `::`, naming
/// the entry its author meant wherever one can be read out of it.
///
/// A rule and an unrelated example are less than such a reader needs. The entry
/// is almost always a transcription of one `use` clause, and a transcription
/// has exactly one right spelling: so a leading `host::` is stripped — it names
/// the provider and is never part of an import name — and what is left is
/// split once, on `::` or failing that on the dot, and rendered back as
/// `module.field`. That is a correction only where it yields two non-empty
/// names with no separator left in either. `a::b::c` holds three names, and
/// picking two of them would be a guess presented as a fix, so it gets the
/// generic example instead.
///
/// The fault is named by what the entry carries. `host::env.clock_ms` already
/// separates its pair with a dot, and telling its author the separator is wrong
/// would send them to the one part of it that is right.
fn path_separator_refusal(entry: &str) -> String {
    let unprefixed = entry
        .strip_prefix(HOST_SEGMENT)
        .and_then(|rest| rest.strip_prefix("::"));
    let rest = unprefixed.unwrap_or(entry);
    let fault = match (unprefixed, rest.contains("::")) {
        (None, _) => "the separator here is a dot, not `::`".to_string(),
        (Some(_), false) => format!("the `{HOST_SEGMENT}::` prefix is not part of an import name"),
        (Some(_), true) => format!(
            "the separator here is a dot, not `::`, and the `{HOST_SEGMENT}::` prefix is not \
             part of an import name"
        ),
    };
    let meant = rest
        .split_once("::")
        .or_else(|| rest.split_once('.'))
        .filter(|&(module, field)| {
            [module, field]
                .iter()
                .all(|name| !name.is_empty() && !name.contains("::") && !name.contains('.'))
        });
    let correction = match meant {
        Some((module, field)) => format!("Write it `{module}.{field}`."),
        None => format!(
            "For example, `use {{ clock_ms }} from {HOST_SEGMENT}::env;` is written \
             `env.clock_ms`."
        ),
    };
    format!(
        "invalid `--host-imports` entry `{entry}`: {fault}. An entry names the WebAssembly \
         import module and field an embedder registers a function under: an import module \
         string is flat, and `{HOST_SEGMENT}` names the provider, so neither `::` nor a \
         `{HOST_SEGMENT}` segment ever appears in the artifact. {correction}"
    )
}

/// Every host import the program binds, as the label a diagnostic names one by,
/// sorted and deduplicated.
///
/// Read off the typed context rather than off the linker driver's answer,
/// because the one refusal that needs it runs before resolution. Two
/// declarations of one `(module, field)` — the same function reached from two
/// files — are one import to an embedder and must be one name in a message, so
/// the list is deduplicated here exactly as resolution deduplicates its own.
fn host_import_labels(typed_context: &inference::TypedContext) -> Vec<String> {
    let origins = typed_context.extern_origins();
    let mut labels: Vec<String> = origins
        .iter()
        .filter(|origin| origin.kind == ExternKind::Host)
        .map(|origin| host_import_label(&origin.logical_module, &origin.export_field))
        .collect();
    labels.sort();
    labels.dedup();
    labels
}

/// The refusal owed to a build that writes a proof artifact and binds a host
/// import, or `None` when it binds none.
///
/// A host import has no body in this build: the embedder supplies it at
/// instantiation, and nothing the translation reads describes what it does. A
/// `.v` written anyway would be a proof about a module with a hole in it, and
/// the hole is invisible in the artifact — which is worse than no proof, so the
/// pairing is refused rather than qualified.
///
/// Code generation refuses the same pairing in its own words, and this is not
/// that refusal moved: this one runs before external resolution, and the
/// ordering is what it is for. A program that binds both a host import and a
/// linked module is refused by resolution as mixed, and that refusal's first
/// remedy is to bind every extern to `host::…` — advice a proof build must not
/// be given, since following it lands the author here having rewritten every
/// `use` clause for nothing. Asked first, the reader hears the refusal that
/// actually governs the build they asked for.
///
/// The remedy names the requests rather than a mode, because the gate does not
/// read the mode: `-v` requests a `.v` on its own, so "build with `--mode
/// compile`" clears `--mode proof` and sends `--mode compile -v` round the same
/// refusal having changed nothing. It asks for every request to go, since a
/// build can pass both and a reader who drops one of two meets this refusal
/// again. And it names the one request a reader may not have typed: `infs
/// build` passes `--mode proof` itself for a project whose manifest sets that
/// mode, and a reader told only to drop flags would search a command line that
/// holds none.
///
/// Takes the rendered labels rather than the typed context because that is the
/// whole of what the message needs, and because the plural agreement is the
/// only decision in it: one import is what the wording was written for, and a
/// program binding three must not be told about "its" behavior.
fn host_import_proof_refusal(host: &[String]) -> Option<String> {
    if host.is_empty() {
        return None;
    }
    let (subject, verb, possessive, object) = if host.len() == 1 {
        (host[0].clone(), "is", "its", "the host import")
    } else {
        (host.join(", "), "are", "their", "the host imports")
    };
    Some(format!(
        "Error: Host imports are not yet modeled in the proof translation. {subject} {verb} \
         satisfied by the embedder, so {possessive} behavior is outside the artifact a proof is \
         written about, and the translation has no way to state an assumption about it. Build \
         this program without a proof artifact, or remove {object} from the program. `-v` and \
         `--mode proof` each request a `.v` on their own, so drop every one of them this build \
         passed; `infs build` passes `--mode proof` on a project's behalf when its \
         Inference.toml sets `[build] mode = \"proof\"`, and there the request to drop is that \
         setting: make it `\"compile\"`."
    ))
}

/// The refusal owed to a build that writes a proof artifact and imports its
/// linear memory, or `None` when the module defines its memory.
///
/// The proof contract builds a `module_runtime` by instantiating a module on
/// its own, with an empty import list, so no runtime exists for a module that
/// imports its memory. Every obligation that needs one — over memory, globals,
/// calls, `exists` or `unique` — would be stated in the `.v` as a theorem
/// nothing can discharge, and an artifact full of those is worse than none.
///
/// Code generation refuses `proof` mode with an imported memory for the same
/// reason, and the first two sentences here are its own. This refusal is asked
/// on a different predicate, though: "this build writes a `.v`" rather than
/// the mode, so it also catches `--mode compile -v`, which code generation lets
/// through. Compile mode emits no verification section for code generation to
/// refuse, but the `.v` translated from its bytes is a record of the same
/// module, with the same import no runtime can be built for.
///
/// Asked before any phase runs, because the layout alone decides it: it needs
/// no typed context, and a refusal of the build's own flags is owed before the
/// parse and type check it would make the reader discard.
///
/// The remedy differs from [`host_import_proof_refusal`]'s, which tells a
/// project to make its mode `"compile"`: a program binding a host import has
/// no proof artifact left to keep, so the setting serves nothing. A program
/// that imports its memory still has one, built with a defined memory, so a
/// project's proof mode is worth keeping for that build, and the import-mode
/// build overrides it for itself with `infs build --mode compile`.
fn imported_memory_proof_refusal(layout: MemoryLayout) -> Option<String> {
    if !layout.is_imported() {
        return None;
    }
    let memory = format!("{}.{}", MemoryImport::MODULE, MemoryImport::FIELD);
    Some(format!(
        "Error: An imported linear memory is outside the proof contract. The contract \
         instantiates a module on its own, with an empty import list, so a module importing \
         `{memory}` cannot be instantiated the way an obligation over memory, globals, calls, \
         `exists` or `unique` requires, and such an obligation would be a theorem no proof can \
         discharge. Build the proof without `[memory] import` / `--import-memory`, and build \
         the imported-memory module without a `.v`: `-v` and `--mode proof` each request one \
         on their own, so drop every one of them this build passed; `infs build` passes \
         `--mode proof` on a project's behalf when its Inference.toml sets \
         `[build] mode = \"proof\"`, and `infs build --mode compile` overrides that setting."
    ))
}

/// The `Inference.toml [host-imports]` edit that would admit `fields` under
/// `module`.
///
/// The table holds one array per module — the shape the Host Imports section of
/// `book/src/external-functions-and-wasm-linking.md` documents — so the edit is
/// not one shape but two: a module with no entry needs its key written, and a
/// module that has one needs names added to the array already there. Deciding
/// which is the compiler's job, because the compiler is the one holding the
/// allowlist; a message that made the reader go and check would be asking for
/// work already done. Reading the table's keys off the flag is sound because
/// `infs` refuses an empty array on load, so every key it forwards arrives as at
/// least one pair.
///
/// `fields` is every unadmitted field of `module`; why they arrive together is
/// [`host_import_allowlist_refusal`]'s.
fn host_import_table_edit(
    module: &str,
    fields: &std::collections::BTreeSet<&str>,
    has_entry: bool,
) -> String {
    if has_entry {
        let quoted = fields
            .iter()
            .map(|field| format!("`\"{field}\"`"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("add {quoted} to the `{module}` entry")
    } else {
        let array = fields
            .iter()
            .map(|field| format!("\"{field}\""))
            .collect::<Vec<_>>()
            .join(", ");
        format!("add `{module} = [{array}]`")
    }
}

/// The refusal owed to a build whose allowlist does not admit every host import
/// it resolved, or `None` when no allowlist was given or every import is in it.
///
/// Asked of what resolution produced rather than of the declarations, so a pair
/// two files declare is judged once, under the one signature they had to agree
/// on to get this far.
///
/// One paragraph per import *module*, naming every unadmitted field of it, and
/// all of them printed together. Reporting one finding per build would make a
/// program binding four unadmitted functions four builds to correct; reporting
/// one paragraph per *import* would hand the reader edits that collide, because
/// both mechanisms hold one list per module. Two paragraphs asking separately
/// for `env` ask for a duplicate key in a table and for two halves of one list
/// on a command line, and applying either pair literally loses an import or
/// fails to parse. Grouped, a paragraph asks for the whole edit for its module
/// and the paragraphs can be applied in any order.
///
/// The source-level remedy names the module and the unadmitted fields rather
/// than quoting a `use` clause: `fields` is the unadmitted subset of a set
/// deduplicated across the program, so a clause spelled from it need not exist
/// in any file, and the refusal carries no file or line to navigate by instead.
/// For the same reason it asks for "every" binding of those names rather than
/// "the" one: a field two files bind is one import here, and the refusal sees
/// the deduplicated name, never the clauses behind it, so it cannot count them.
/// "Drop every `host::env` binding of `clock_ms` and `sleep_ms`" holds of one
/// clause carrying both names, of one per file, and of any mix of the two.
///
/// `infc` is handed a flag and has no manifest, so the flag is named as the
/// mechanism and the manifest as where `infs` fills it from — not the other way
/// round, and in both branches. Inverting it would describe a file this
/// invocation never read, to a caller who may not have one, and the edit it
/// asked for would be in a syntax the flag refuses: `--host-imports` takes
/// `module.field`, never a TOML array. The manifest sentence is there for the
/// other reader, who reached this refusal through `infs build` or `infs run`
/// and never typed the flag at all: `infs` filled it from their `[host-imports]`
/// table, and the table is the thing they edit, in its own syntax. That holds
/// for the empty policy as much as for a listed one — `infs` forwards
/// `--host-imports=` from a header with no keys — so both branches spell the
/// table edit, and the empty one spells it as a new key, since that table has
/// none.
fn host_import_allowlist_refusal(
    allowlist: Option<&HostImportAllowlist>,
    declared: &[HostImport],
) -> Option<String> {
    let allowed = allowlist?;
    let mut unadmitted: std::collections::BTreeMap<&str, std::collections::BTreeSet<&str>> =
        std::collections::BTreeMap::new();
    for import in declared {
        if allowed
            .get(&import.module)
            .is_some_and(|fields| fields.contains(&import.field))
        {
            continue;
        }
        unadmitted
            .entry(import.module.as_str())
            .or_default()
            .insert(import.field.as_str());
    }
    if unadmitted.is_empty() {
        return None;
    }
    let given = allowed
        .iter()
        .flat_map(|(module, fields)| fields.iter().map(move |field| format!("{module}.{field}")))
        .collect::<Vec<_>>()
        .join(", ");
    let mut blocks = Vec::new();
    for (module, fields) in &unadmitted {
        let labels = fields
            .iter()
            .map(|field| host_import_label(module, field))
            .collect::<Vec<_>>()
            .join(", ");
        let (noun, verb, pronoun) = if fields.len() == 1 {
            ("host import", "is", "it")
        } else {
            ("host imports", "are", "them")
        };
        let pairs = fields
            .iter()
            .map(|field| format!("{module}.{field}"))
            .collect::<Vec<_>>()
            .join(",");
        let names = serial_list(
            &fields
                .iter()
                .map(|field| format!("`{field}`"))
                .collect::<Vec<_>>(),
        );
        let remedy = format!(
            "Add `{pairs}` to `--host-imports` to admit {pronoun}, or drop every \
             `{HOST_SEGMENT}::{module}` binding of {names}."
        );
        if allowed.is_empty() {
            let table_edit = host_import_table_edit(module, fields, false);
            blocks.push(format!(
                "Error: {noun} {labels} {verb} not in this build's host-import allowlist: the \
                 allowlist is present and empty, which forbids every host import. The allowlist \
                 (`--host-imports`) names every host function the program may bind, and \
                 `--host-imports=` declares that it binds none. {remedy} `infs` fills the flag \
                 from the `[host-imports]` table in Inference.toml, where this empty policy is \
                 the table with no keys and the same edit is to {table_edit} under it."
            ));
        } else {
            let table_edit = host_import_table_edit(module, fields, allowed.contains_key(*module));
            blocks.push(format!(
                "Error: {noun} {labels} {verb} not in this build's host-import allowlist. The \
                 allowlist (`--host-imports`) names every host function the program may bind, \
                 and this build was given `{given}`. {remedy} `infs` fills the flag from the \
                 `[host-imports]` table in Inference.toml, where the same edit is to \
                 {table_edit}."
            ));
        }
    }
    Some(blocks.join("\n\n"))
}

/// `items` as an English list: `a`, `a and b`, `a, b, and c`.
fn serial_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [init @ .., last] => format!("{}, and {last}", init.join(", ")),
    }
}

/// The one line a build that ships host imports prints: which functions the
/// artifact will ask an embedder for, and whether a reviewed policy admitted
/// them.
///
/// The parenthetical is the load-bearing half. Reserving `host` positionally
/// means a two-segment `use { io_write } from host::io;` clause that used to
/// link `host/io.wasm` now declares a host import of `io` instead — the file is
/// no longer read, the embedder becomes responsible for the function, and
/// nothing else in the toolchain says so. This line is the only compile-time
/// surface that will ever tell that author, so it names every import rather
/// than counting them.
///
/// The qualifier separates an import admitted by a policy from one admitted by
/// the absence of one, which is the distinction a reviewer reading a build log
/// needs and cannot otherwise recover: the two builds print the same names.
///
/// The pairs are rendered `env.clock_ms`, not the backticked
/// [`host_import_label`] a diagnostic uses. A build-log line is read as plain
/// text and its names are copied into `--host-imports`, which spells them this
/// way; a diagnostic is read as prose, where the two halves have to be told
/// apart from the dot joining them.
///
/// Sorted by `(module, field)`, which `declared` already is.
fn host_import_inventory(declared: &[HostImport], allowlisted: bool) -> Option<String> {
    if declared.is_empty() {
        return None;
    }
    let names = declared
        .iter()
        .map(|import| format!("{}.{}", import.module, import.field))
        .collect::<Vec<_>>()
        .join(", ");
    let qualifier = if allowlisted { "" } else { " (no allowlist)" };
    Some(format!("host imports{qualifier}: {names}"))
}

/// Renders a `wasm_to_v` failure with the user-facing diagnostic shape
/// described in plan §6: a dedicated message for Rocq-stdlib shadowing,
/// dedicated guidance for the `__` collision, and a generic invalid-Rocq-identifier
/// fallthrough for the remaining reasons.
///
/// A structurally invalid name can be either the source-derived module name
/// or a spec name declared in the source (`translate()` validates each spec
/// name up-front), so those diagnostics use neutral phrasing: the CLI cannot
/// tell which of the two the name came from. A stdlib or keyword collision is
/// always the module name's, because a spec name is not held to those lists.
///
/// `source` is the file the build compiled, whose name a module-name rename
/// hint spells, extension included.
#[allow(clippy::too_many_lines)]
fn eprint_translation_error(e: &anyhow::Error, source: &Path) {
    use inference::{InvalidIdentifierReason, WasmToVError};
    if let Some(wte) = e.downcast_ref::<WasmToVError>() {
        match wte {
            WasmToVError::RocqStdlibShadow { name } => {
                // Only the output module name is held to the stdlib list: a
                // spec name is emitted joined to the module name and shadows
                // nothing.
                eprintln!(
                    "error: the output module name '{name}' would shadow the Rocq \
                     stdlib name '{name}'. The module name comes from the source \
                     filename. Rename the source file: {}.",
                    source_file_rename(source, &format!("{name}_module"))
                );
                return;
            }
            WasmToVError::InvalidRocqIdentifier {
                name,
                reason: InvalidIdentifierReason::ContainsDoubleUnderscore,
            } => {
                eprintln!(
                    "error: '{name}' contains '__' which is reserved as the \
                     module/spec name separator in the emitted Rocq output. \
                     Use a single underscore or a different name."
                );
                return;
            }
            WasmToVError::InvalidRocqIdentifier {
                reason: InvalidIdentifierReason::EmptyName,
                ..
            } => {
                eprintln!(
                    "error: empty Rocq identifier — the source filename has no \
                     usable stem (e.g. \".inf\" with no name), or a spec block has \
                     no name.\n\n  Rename the source file."
                );
                return;
            }
            WasmToVError::InvalidRocqIdentifier { name, reason } => {
                eprintln!(
                    "error: '{name}' is not a valid Rocq identifier.\n\n  \
                     A Rocq identifier (used for both module names and spec \
                     names) must:\n    \
                     - start with a letter (A-Z or a-z)\n    \
                     - contain only letters, digits, and underscores\n    \
                     - not contain '__' (reserved as the module/spec name separator)\n    \
                     - not collide with Rocq stdlib types or reserved keywords\n\n  \
                     Rename the source file or the spec block (e.g. 'list_utils') \
                     and re-run.\n  (specifically: {reason})"
                );
                return;
            }
            WasmToVError::EmbeddedModuleNameMismatch {
                requested,
                embedded,
            } => {
                eprintln!(
                    "error: internal inconsistency: the module was built under \
                     the name '{embedded}' but its Rocq translation was \
                     requested under '{requested}'.\n\n  \
                     This is a compiler bug; please file an issue with the .inf \
                     source attached."
                );
                return;
            }
            WasmToVError::EmbeddedSpecMismatch { .. } => {
                eprintln!(
                    "error: internal inconsistency — the codegen-emitted spec map \
                     and the embedded `inference.spec_funcs` section disagree.\n\n  \
                     This is a compiler bug; please file an issue with the .inf \
                     source attached."
                );
                return;
            }
            WasmToVError::SpecNameReservesSeparator {
                offender_kind,
                offender,
                joined,
                fix_hint,
            } => {
                eprint_spec_join_boundary_error(offender_kind, offender, joined, fix_hint, source);
                return;
            }
            WasmToVError::ModuleNameReserved {
                name,
                owner,
                fix_hint,
            } => {
                if eprint_module_name_reserved_error(name, *owner, fix_hint, source) {
                    return;
                }
            }
            WasmToVError::WasmParse(msg) => {
                eprintln!(
                    "error: malformed WebAssembly binary: {msg}\n\n  \
                     The WASM input could not be parsed. If this binary was \
                     produced by `infc`, please file a bug. If it came from \
                     another source, the file may be corrupted or use an \
                     unsupported extension."
                );
                return;
            }
            WasmToVError::UnsupportedFeature { description } => {
                eprintln!(
                    "error: this module cannot be translated to Rocq: {description}\n\n  \
                     The proof model a .v targets describes a subset of \
                     WebAssembly, and this construct falls outside it. That is a \
                     property of the model rather than unfinished work, so no \
                     flag enables it.\n\n  \
                     The module can still be compiled and run — drop '-v' (and \
                     any explicit '--mode proof') to build the .wasm without a \
                     proof artifact."
                );
                return;
            }
            // WasmToVError is #[non_exhaustive]; the wildcard handles future
            // variants by falling through to the generic message below.
            _ => {}
        }
    }
    eprintln!("WASM->V translation failed: {e}");
}

/// Renders the educational diagnostic for a spec/module name whose trailing `_`
/// fabricates Rocq's reserved `__` separator when joined into the proof grammar.
/// The fix differs by which component offended (rename the source file vs. the
/// spec block); both are surfaced as a concrete rename. A file rename spells
/// `source`, the file the build compiled, with its own extension.
fn eprint_spec_join_boundary_error(
    offender_kind: &str,
    offender: &str,
    joined: &str,
    fix_hint: &str,
    source: &Path,
) {
    let rename = if offender_kind == "output module name" {
        format!(
            "Rename the source file: {}.",
            source_file_rename(source, fix_hint)
        )
    } else {
        format!("Rename the spec: 'spec {offender}' -> 'spec {fix_hint}'.")
    };
    eprintln!(
        "error: the {offender_kind} '{offender}' ends with '_', so it joins \
         into the reserved '__' run in the Rocq proof name '{joined}'.\n\n  \
         The emitted proof grammar is '<module>__<spec>_specs', where '__' \
         separates the module from the spec; a trailing '_' on either side \
         fabricates that separator. {rename}\n\n  \
         Why not auto-encode: proof-mode names appear verbatim in your .v \
         file, so they are kept readable rather than escaped into noise."
    );
}

/// Renders the diagnostic for an output module name the generated `.v`
/// reserves, in the words its owner needs. Returns `false`, having printed
/// nothing, for an owner added after this CLI was written (`ReservedNameOwner`
/// is `#[non_exhaustive]`), so the caller's generic message renders it from the
/// error's own description instead.
fn eprint_module_name_reserved_error(
    name: &str,
    owner: inference::ReservedNameOwner,
    fix_hint: &str,
    source: &Path,
) -> bool {
    use inference::ReservedNameOwner;
    let rename = source_file_rename(source, fix_hint);
    match owner {
        ReservedNameOwner::PreambleHelper => {
            eprint_module_name_preamble_helper_error(name, &rename);
        }
        ReservedNameOwner::Contract { library } => eprint_module_name_contract_error(
            name,
            library,
            owner.is_imported_conditionally(),
            &rename,
        ),
        ReservedNameOwner::HostSectionBinder => {
            eprint_module_name_host_binder_error(name, &rename);
        }
        _ => return false,
    }
    true
}

/// The file rename that frees a reserved module name, as the diagnostics print
/// it: the source file as given, then `fix_hint` with the same extension, so
/// `host.inf` becomes `'host.inf' -> 'host_module.inf'` and `ho.txt` becomes
/// `'ho.txt' -> 'ho_module.txt'`.
fn source_file_rename(source: &Path, fix_hint: &str) -> String {
    let file_name = source
        .file_name()
        .unwrap_or(source.as_os_str())
        .to_string_lossy();
    let extension = source
        .extension()
        .map_or_else(String::new, |extension| format!(".{}", extension.to_string_lossy()));
    format!("'{file_name}' -> '{fix_hint}{extension}'")
}

/// Renders the diagnostic for an output module name the generated `.v` already
/// spends on one of its preamble helpers. The module name comes from the source
/// file's stem, so the concrete fix is `rename`, a file rename.
fn eprint_module_name_preamble_helper_error(name: &str, rename: &str) {
    eprintln!(
        "error: the output module name '{name}' is one of the helper definitions \
         every generated .v opens with, so '{name}' would name two top-level \
         definitions in one file.\n\n  \
         The module name comes from the source filename, and the .v spends it \
         again on 'Definition {name}' for the module record and on 'Theorem \
         valid_{name}'. Rocq definitions are not overloadable, so a name claimed \
         twice makes the whole file fail to compile. Rename the source file: \
         {rename}.\n\n  \
         Why not auto-rename: proof-mode names appear verbatim in your .v file, \
         so a proof that imports '{name}' would silently lose its subject."
    );
}

/// Renders the diagnostic for an output module name the proof contract
/// declares. The `.v` may define it, but the record then shadows the library's
/// name, in a proof that imports the `.v` after the library and wherever the
/// `.v` spells the name again. Code written for the library's name then gets
/// the record. That usually fails to compile, but not always: a shadowed
/// nullary constructor in a pattern silently becomes a pattern variable.
///
/// `imported_conditionally` qualifies the one claim that is not true of every
/// library: a `.v` imports `WasmVerifier.Exists` only when the program has a
/// reachability obligation, so for a name that library declares the message
/// says when the import happens, and why the name is refused without one.
fn eprint_module_name_contract_error(
    name: &str,
    library: &str,
    imported_conditionally: bool,
    rename: &str,
) {
    let (imported, why_refused_without_one) = if imported_conditionally {
        (
            "the generated .v imports whenever the program has a reachability ('exists' or \
             'unique') obligation",
            "\n\n  Why refuse it in a program without one: the name is reserved in every .v, \
             so adding an 'exists' or 'unique' obligation later never makes the file name \
             invalid.",
        )
    } else {
        ("every generated .v imports", "")
    };
    eprintln!(
        "error: the output module name '{name}' is already declared by '{library}', a proof \
         library {imported}.\n\n  \
         The module name comes from the source filename, and the .v gives it to the module \
         record: 'Definition {name} : module'. Rocq lets that definition shadow the library's \
         '{name}': in any proof that imports this .v after the library, and in this .v \
         wherever it spells '{name}' again, '{name}' names your module record, so code \
         written for the library's '{name}' breaks there. Rename the source file: \
         {rename}.{why_refused_without_one}\n\n  \
         Why not auto-rename: the module name is the .v's identity — its file name, the \
         subject of 'Theorem valid_{name}', and the prefix of every spec proof name — so \
         renaming it silently would rename the artifact your proofs import."
    );
}

/// Renders the diagnostic for an output module name spelled like the binder
/// every generated `.v` gives its host instance. Inside `Section Host` the
/// name means the host instance, which is not a module, so every theorem that
/// names the module record there fails to type-check.
fn eprint_module_name_host_binder_error(name: &str, rename: &str) {
    eprintln!(
        "error: the output module name '{name}' is the name every generated .v gives its \
         host instance ('Section Host. Context `{{{name}: host}}.'), so inside that section \
         '{name}' would mean the host instance, not your module record.\n\n  \
         The theorems name the module record inside that section — 'Theorem valid_{name} : \
         ValidModule {name}' — where '{name}' is the host instance, which is not a module, \
         so the file fails to compile. Rename the source file: {rename}.\n\n  \
         Why not auto-rename: the module name is the .v's identity — its file name, the \
         subject of 'Theorem valid_{name}', and the prefix of every spec proof name — so \
         renaming it silently would rename the artifact your proofs import. Nor is the \
         binder renamed: it is the proof library's own name for the host instance, and the \
         spec theorems take the instance as an implicit argument named '{name}', which \
         proofs may pass as '({name} := h)'."
    );
}

/// Removes any pre-existing output artifacts a prior build left, so a compile
/// that is later rejected leaves no runnable stale file behind, and a plain
/// compile does not leave a stale proof describing a since-changed program.
///
/// Both the `.wasm` and the `.v` are cleared together whenever the run will write
/// *at least one* artifact, regardless of which one. A run that writes any output
/// recompiles this source name and may be rejected at codegen or `wasm_to_v`; the
/// would-be `.wasm` and `.v` for that name are stale the moment such a run starts,
/// so a leftover from an earlier build must not survive — a `--codegen -v` run
/// (which writes only `.v`) must still invalidate the `.wasm` an earlier
/// `--codegen -o` or default build wrote, or a rejection would leave a runnable
/// artifact describing the old program. The success path rewrites whichever
/// artifacts this invocation requests, so clearing both up front costs nothing
/// there. A no-output dry run (`--codegen` with neither `-o` nor `-v`) writes
/// nothing, so its caller does not invoke this — a dry run leaves existing
/// artifacts untouched.
///
/// A missing file is not an error (nothing to clear), and neither is an output
/// path that is not a directory. Any other removal failure
/// is: an artifact that could not be removed is still on disk, and a run that
/// went on would end with the old `.v` beside a new `.wasm`, or the old `.wasm`
/// after a rejection, which is what this function exists to prevent. The later
/// write cannot be relied on to surface the problem, since a plain compile
/// never writes the `.v` it failed to remove. The directory itself is left
/// untouched — it is created on the success path exactly as before.
///
/// # Errors
///
/// Returns the message to print when an artifact exists and cannot be removed.
fn clear_stale_outputs(output_dir: &std::path::Path, source_fname: &str) -> Result<(), String> {
    for extension in ["wasm", "v"] {
        let stale = output_dir.join(format!("{source_fname}.{extension}"));
        match fs::remove_file(&stale) {
            Ok(()) => {}
            // No file is there, or the output path is not a directory at all,
            // which creating it reports in its own words once the build has
            // something to write.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => {
                return Err(format!(
                    "Error: cannot remove `{}`, which an earlier build left: {e}. Nothing was \
                     built, because the new artifacts would sit beside it and describe a \
                     different program. Remove it, or choose another --out-dir.",
                    stale.display()
                ));
            }
        }
    }
    Ok(())
}

/// The artifact path of this build that is the source file itself, if one is.
///
/// A build clears `<stem>.wasm` and `<stem>.v` in the output directory before it
/// reads the source, so a source that carries one of those names in that
/// directory (`infc program.wasm --out-dir .`) would be deleted as its own stale
/// output. Paths are compared after resolving links, and only when both exist:
/// a directory that is not there yet holds no source.
fn output_that_is_the_source(
    source: &std::path::Path,
    output_dir: &std::path::Path,
    source_fname: &str,
) -> Option<PathBuf> {
    let source = fs::canonicalize(source).ok()?;
    ["wasm", "v"]
        .into_iter()
        .map(|extension| output_dir.join(format!("{source_fname}.{extension}")))
        .find(|artifact| fs::canonicalize(artifact).is_ok_and(|artifact| artifact == source))
}

/// One artifact of a build: where it goes, its bytes, and the name the
/// messages about it use (`WASM`, `V`).
struct Artifact<'a> {
    path: PathBuf,
    bytes: &'a [u8],
    label: &'static str,
}

/// Writes every artifact of a build, or none of them.
///
/// Each artifact is first written in full beside its destination, under a name
/// no build reads, and only once every one is on disk are they moved into
/// place. A failure at any point removes whatever this call wrote, the ones
/// already moved included, so a build that asked for a `.wasm` and a `.v` never
/// exits with one and not the other. The destinations hold nothing to restore:
/// [`clear_stale_outputs`] emptied them before the build ran.
///
/// # Errors
///
/// Returns the message to print when the directory or an artifact cannot be
/// written.
fn publish_artifacts(output_dir: &std::path::Path, artifacts: &[Artifact<'_>]) -> Result<(), String> {
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("Failed to create output directory: {e}"))?;
    // A staging name is short and does not contain the artifact's: an artifact
    // whose own name is at the file system's length limit still has one.
    let staged: Vec<PathBuf> = artifacts
        .iter()
        .enumerate()
        .map(|(index, artifact)| {
            artifact
                .path
                .with_file_name(format!(".infc-{}-{index}.tmp", process::id()))
        })
        .collect();
    let discard = |published: usize| {
        for path in &staged {
            let _ = fs::remove_file(path);
        }
        for artifact in &artifacts[..published] {
            let _ = fs::remove_file(&artifact.path);
        }
    };
    for (artifact, staged_path) in artifacts.iter().zip(&staged) {
        if let Err(e) = fs::write(staged_path, artifact.bytes) {
            discard(0);
            return Err(format!("Failed to write {} file: {e}", artifact.label));
        }
    }
    for (index, (artifact, staged_path)) in artifacts.iter().zip(&staged).enumerate() {
        if let Err(e) = fs::rename(staged_path, &artifact.path) {
            discard(index);
            return Err(format!("Failed to write {} file: {e}", artifact.label));
        }
    }
    Ok(())
}

/// Runs the compiler driver on an explicitly sized stack.
///
/// The compiler's phases recurse with the input's syntactic nesting depth, and the
/// platform's default main-thread stack is too small to survive input the front end
/// is expected to accept. Exit codes are what they were: `process::exit` terminates
/// the process identically from the scoped worker thread, and a panic inside the
/// driver is re-raised on the main thread with its original payload, printed once.
/// The only stderr difference is that a panic header now names the compile thread
/// rather than `main`.
fn main() {
    inference::with_compiler_stack(run);
}

/// The Inference compiler CLI driver, run by [`main`] on a compiler-sized stack.
///
/// ## Execution Flow
///
/// 1. **Parse command line arguments** using clap
/// 2. **Validate input**: verify source file exists
/// 3. **Apply default normalization**: when no phase flags are given, defaults
///    to full pipeline (`--codegen -o`) so that `infc file.inf` just works
/// 4. **Execute compilation phases** in canonical order:
///    - Parse: Build typed AST from source using the custom parser
///    - Analyze: Type check and semantic validation
///    - Codegen: Generate WebAssembly binary from typed AST
/// 5. **Generate output files** (if requested):
///    - Write WASM binary with `-o` flag (set by default when no flags given)
///    - Write Rocq translation with `-v` flag
///
/// ## Error Handling
///
/// All errors are reported to stderr with descriptive messages and cause
/// process exit with code 1. Error categories:
///
/// - **Usage errors**: Invalid arguments
/// - **IO errors**: File not found, permission denied, output write failures
/// - **Compilation errors**: Parse errors, type errors, codegen failures
///
/// ## Phase Coordination
///
/// The function ensures correct phase dependencies:
/// - Parse phase always runs first when any phase is requested
/// - Analyze phase requires parse output (typed AST)
/// - Codegen phase requires analyze output (typed context)
///
/// Phase outputs are stored in `Option` types and unwrapped only when
/// guaranteed to be present by prior validation logic.
///
/// ## Output Management
///
/// Output files are written to the output directory (`out/` by default, relative
/// to CWD; overridable via `--out-dir <path>`):
/// - Directory is created if it doesn't exist
/// - File names are derived from source file stem
/// - Both `-o` and `-v` flags can be used simultaneously
/// - `--out-dir` redirects both the `.wasm` and the `.v`
///
/// ## Implementation Notes
///
/// - Uses `anyhow::Result` for error propagation from library functions
/// - Reports every phase failure as a diagnostic and calls `process::exit(1)`
///   explicitly, rather than aborting the process. Code generation is fail-closed
///   for this reason: a construct that reaches it without a lowering is recorded
///   as a `CodegenError` and returned, and this function renders it as
///   `Codegen failed: …`. The property is enforced by the `panic_free` sweep in
///   `tests/src/panic_free.rs`, which runs the whole pipeline over every fixture
///   in the repository in both compilation modes inside `catch_unwind`
/// - Reads entire source file into memory (limitation: no streaming)
/// - Phase execution is sequential (no parallelization)
#[allow(clippy::too_many_lines)]
fn run() {
    let mut args = Cli::parse();

    if args.commit_hash {
        println!("{}", env!("INFC_GIT_COMMIT"));
        process::exit(0);
    }

    if args.abi_version {
        println!(
            "{}.{}",
            inference_compiler_interface::COMPILER_ABI_MAJOR,
            inference_compiler_interface::COMPILER_ABI_MINOR,
        );
        process::exit(0);
    }

    let Some(path) = args.path.clone() else {
        eprintln!("Error: source file argument required");
        process::exit(1);
    };
    if !path.exists() {
        eprintln!("Error: path not found");
        process::exit(1);
    }

    normalize_args(&mut args);

    // Refuse a proof-only request against a compile-mode build here, where the
    // effective mode is already resolved, so `--adopt-external-specs` with
    // neither `-v` nor `--mode` is refused exactly like `--mode compile
    // --adopt-external-specs`. Before any phase runs, so nothing is written.
    if args.adopt_external_specs && matches!(args.mode, Some(CliMode::Compile)) {
        eprintln!(
            "Error: --adopt-external-specs requires proof mode; this build resolves to compile \
             mode, which strips the program's own specification functions and emits no \
             verification section for a linked library's obligations to join. Pass -v (or --mode \
             proof), or drop --adopt-external-specs."
        );
        process::exit(1);
    }

    // Resolve the requested instruction set before any phase runs: a misspelled
    // feature is a mistake about the artifact, and reporting it after a full
    // parse and type check would bury it under work the user has to discard
    // anyway.
    let emit_features = match resolve_emit_features(&args.wasm_features) {
        Ok(features) => features,
        Err(e) => {
            eprintln!("{e}");
            process::exit(1);
        }
    };

    // Resolve the target for the same reason and at the same point: naming a
    // runtime this compiler does not build for is a mistake about the artifact,
    // and it must be reported before a parse and a type check the user then has
    // to discard.
    let target_name = match resolve_target_flag(args.target.as_deref()) {
        Ok(name) => name,
        Err(e) => {
            eprintln!("{e}");
            process::exit(1);
        }
    };
    let target = emission_target(target_name);

    // Resolve the bounds-check policy for the same reason and at the same point:
    // a misspelled policy is a mistake about the artifact.
    let bounds_checks = match resolve_bounds_checks_flag(args.bounds_checks.as_deref()) {
        Ok(policy) => policy,
        Err(e) => {
            eprintln!("{e}");
            process::exit(1);
        }
    };

    // Refuse a proof artifact for a target whose shipped module is not the one
    // the translation would read, before any phase runs. See
    // `proof_artifact_refusal` for why compile mode is the only spelling this
    // has to catch.
    if let Some(message) = proof_artifact_refusal(target, args.mode, args.generate_v_output) {
        eprintln!("{message}");
        process::exit(1);
    }

    // Resolve the memory layout here for the same reason, and because both the
    // analysis phase and code generation need it: A036 measures call chains
    // against this stack size and the emitter lays every frame out in it, so the
    // two must be handed one value rather than each reaching for a default.
    let layout = match MemoryLayout::resolve(memory_request(&args), MemoryLayoutSource::Flag) {
        Ok(layout) => layout,
        Err(e) => {
            eprintln!("{e}");
            process::exit(1);
        }
    };

    // Refuse a layout the target cannot carry, a growable memory where its
    // runtime grows none or an imported memory where nothing supplies one, as
    // soon as both are known, for the reason the resolutions above run here:
    // the flags alone decide it. Ahead of the imported memory's proof refusal
    // below and of its binding refusal after analysis, as code generation
    // orders its own, so a build at such a target is not first told to drop a
    // `.v` or a binding when the import or the maximum has to go whatever else
    // it drops. (`proof_artifact_refusal` above still answers first for a
    // `stellar` `--mode compile -v`, which is refused whatever the layout.)
    // Only under `--codegen`, since a parse or an analysis builds no memory for
    // a target to refuse; code generation still asks the same question as its
    // backstop.
    if args.codegen
        && let Err(refusal) = inference_wasm_codegen::check_layout_target_support(layout, target)
    {
        eprintln!("Error: {refusal}");
        process::exit(1);
    }

    // Refuse a proof artifact for a module that imports its memory, as soon as
    // the layout is known: the layout alone decides it. The predicate is the
    // `.v` request, written only under `--codegen`, rather than the mode, so
    // `--mode compile -v` is refused with `--mode proof`; see
    // `imported_memory_proof_refusal` for why code generation's own refusal of
    // the mode cannot stand in for this one.
    if args.codegen
        && args.generate_v_output
        && let Some(message) = imported_memory_proof_refusal(layout)
    {
        eprintln!("{message}");
        process::exit(1);
    }

    // Read the host-import policy here for the reason the three resolutions
    // above are here: a malformed entry is a mistake about the build, not about
    // the program, and a policy reported after the parse and type check it was
    // written to gate is a policy the user has to discard work to act on.
    let host_allowlist = match args
        .host_imports
        .as_deref()
        .map(parse_host_import_allowlist)
        .transpose()
    {
        Ok(allowlist) => allowlist,
        Err(e) => {
            eprintln!("{e}");
            process::exit(1);
        }
    };

    let output_path = args
        .out_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("out"));
    let need_parse = args.parse;
    let need_analyze = args.analyze;
    let need_codegen = args.codegen;

    let source_fname = path
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("module")
        .to_string();

    // Clear any artifact a previous build left in the output directory before
    // this build runs, so a compile that is later rejected (by type check,
    // analysis, external resolution, codegen, or `wasm_to_v`) never leaves a
    // runnable stale `.wasm` (or its `.v`) on disk for `wasmtime` to execute.
    // Both artifacts are cleared whenever this run will write at least one of
    // them — independent of which one — because the run recompiles this source
    // name and any leftover for it is already stale; a `--codegen -v` run that
    // writes only `.v` must still drop an earlier build's `.wasm`. Clearing up
    // front means every rejection path exits with no artifact without each
    // `process::exit(1)` site having to clean up. A run that writes no output —
    // a parse/analyze-only run, or a `--codegen` dry run with neither `-o` nor
    // `-v` — must not disturb a previous build's artifacts, so clearing is gated
    // on this run actually emitting something.
    if need_codegen && (args.generate_wasm_output || args.generate_v_output) {
        if let Some(artifact) = output_that_is_the_source(&path, &output_path, &source_fname) {
            eprintln!(
                "Error: this build writes `{}`, which is the source file itself. Nothing was \
                 built. Give the source a name that does not end in `.wasm` or `.v`, such as \
                 `{source_fname}.inf`, or choose another --out-dir.",
                artifact.display()
            );
            process::exit(1);
        }
        if let Err(message) = clear_stale_outputs(&output_path, &source_fname) {
            eprintln!("{message}");
            process::exit(1);
        }
    }

    // Refuse a `.v` for a source file name that is not UTF-8 before any phase
    // runs, and after the clearing above, so the refusal leaves no artifact an
    // earlier build wrote under the `module` fallback, as the translation's own
    // module-name rejections (`Me.inf`, `host.inf`) leave none.
    let writes_v = need_codegen && args.generate_v_output;
    if let Some(message) = non_utf8_stem_refusal(&path, writes_v) {
        eprintln!("{message}");
        process::exit(1);
    }

    let mut t_ast = None;
    if need_codegen || need_analyze || need_parse {
        // Drive the multi-file front end. A single file with no path-form `use`
        // imports yields a one-file arena identical to the legacy single-file
        // parse, so existing single-file behavior is preserved; reachable
        // imported files are folded into the same arena.
        match parse_project(&path) {
            Ok(project) => {
                println!("Parsed: {}", path.display());
                for warning in &project.warnings {
                    eprintln!("{warning}");
                }
                t_ast = Some(project.arena);
            }
            Err(e) => {
                eprintln!("Parse error: {e}");
                process::exit(1);
            }
        }
    }

    let Some(arena) = t_ast else {
        eprintln!("Internal error: parse phase did not produce AST");
        process::exit(1);
    };

    let mut typed_context = None;
    // The array accesses the analysis proved in bounds, whose runtime guard
    // code generation omits under `--bounds-checks omit-proven`. Set only by a
    // passing analysis, which every path that reaches code generation runs
    // first, and empty under the default policy, which keeps every guard.
    let mut proven_in_bounds = None;

    if need_codegen || need_analyze {
        match type_check(arena) {
            Err(e) => {
                eprintln!("Type checking failed: {e}");
                process::exit(1);
            }
            Ok(tctx) => {
                // A036 and A058 measure the program against the memory this
                // build will actually emit — the layout code generation is handed
                // below, which both place the program's static data in the same
                // way — not the default one, and A055's limit is the one the requested
                // target's runtime sets. Analysis runs ahead of code generation
                // on every `infc` path that reaches it, which is what keeps a
                // program whose frame exceeds the stack a diagnostic here rather
                // than a panic in frame layout later, and a function over the
                // target's parameter words an error at its declaration rather
                // than a refusal of the finished module. The bounds-check policy
                // decides whether a passing analysis also proves the accesses
                // code generation may emit without a guard.
                let options = AnalysisOptions {
                    layout,
                    target: target_name,
                    bounds_checks,
                };
                match analyze_with_options(&tctx, options) {
                    Err(e) => {
                        eprintln!("{e}");
                        process::exit(1);
                    }
                    Ok(result) => {
                        if result.has_findings() {
                            eprintln!("{result}");
                        }
                        proven_in_bounds = Some(result.proven_in_bounds().clone());
                    }
                }
                typed_context = Some(tctx);
                println!("Analyzed: {}", path.display());
            }
        }
    }

    // Before external resolution, which is what makes this the refusal a mixed
    // proof build hears rather than the resolver's mixed-program one. See
    // `host_import_proof_refusal` for why that ordering is worth stating.
    //
    // The predicate is "this build writes a `.v`", which takes both halves: the
    // artifact is requested by `generate_v_output` and written only under
    // `need_codegen`. On the request alone it would also refuse `--analyze
    // --mode proof`, a run `normalize_args` has just warned writes no `.v` — an
    // artifact that is never written is not one this refusal is owed about.
    //
    // The request is read rather than the mode, for the reason
    // `external_spec_policy` gives: `--mode compile -v` is a supported spelling
    // that does write a `.v`, and a gate on the mode alone would let it through
    // with the imports quietly assumed away. `normalize_args` has already set
    // the flag for every proof-mode spelling, so one predicate covers both.
    if need_codegen
        && args.generate_v_output
        && let Some(tctx) = &typed_context
        && let Some(refusal) = host_import_proof_refusal(&host_import_labels(tctx))
    {
        eprintln!("{refusal}");
        process::exit(1);
    }

    // The target's refusal of a host import, asked before resolution for the
    // reason the proof refusal is: resolution and the allowlist below each have
    // a refusal whose remedy leads into this one — bind every extern to
    // `host::…`, admit the import — and at a target that binds no host, a
    // reader who follows either buys another build and, for the allowlist, a
    // policy entry nothing can use. The words are code generation's, which
    // still asks the same question as its own backstop.
    if need_codegen
        && let Some(tctx) = &typed_context
        && let Err(refusal) =
            inference_wasm_codegen::check_host_import_target_support(tctx, target)
    {
        eprintln!("Error: {refusal}");
        process::exit(1);
    }

    // The imported memory's refusal of a binding, asked before resolution for
    // the reason the target's is: a linked binding whose library is missing
    // would first read "External module resolution failed", and a host binding
    // named `env.memory` would be told by the `--host-imports` allowlist to
    // admit `env.memory`, and each remedy only leads into this refusal. Code
    // generation still asks it as its own backstop, in the same words.
    if need_codegen
        && let Some(tctx) = &typed_context
        && let Err(refusal) = inference_wasm_codegen::check_imported_memory_bindings(tctx, layout)
    {
        eprintln!("Error: {refusal}");
        process::exit(1);
    }

    // Resolve every external `.wasm` the program binds, ahead of codegen, so a
    // resolution or validation failure aborts before any output is produced.
    let manifest_deps = match parse_manifest_deps(&args.wasm_deps) {
        Ok(deps) => deps,
        Err(e) => {
            eprintln!("External module resolution failed: {e}");
            process::exit(1);
        }
    };
    let externals = match &typed_context {
        Some(tctx) if need_codegen => {
            match resolve_externals(tctx, &args.wasm_lib_dirs, &manifest_deps) {
                Ok(externals) => externals,
                Err(e) => {
                    eprintln!("External module resolution failed: {e}");
                    process::exit(1);
                }
            }
        }
        _ => ResolvedExternals::default(),
    };

    // The registration caps, asked of the declarations the program made rather
    // than of the import section they become. `spacewasm::check` over the
    // finished bytes remains the backstop and the two run one body, so this can
    // only bring the same finding forward — to a point where it can still name
    // the `external fn` the author wrote instead of a two-level string in a
    // module no file holds.
    //
    // Caps before policy, because an allowlist entry has to spell the import's
    // final name. Asked the other way round, the allowlist tells the reader to
    // admit a name no SpaceWasm embedder can register, the rename the caps then
    // ask for leaves that entry matching nothing, and the renamed import is
    // refused by the allowlist again: three builds, and a dead policy entry.
    //
    // Variant equality rather than a predicate: the reason is on
    // `spacewasm::check`, which is also where the post-link caller's identical
    // gate points.
    if target == inference_wasm_codegen::Target::SpaceWasm {
        let declared = externals
            .host_imports
            .iter()
            .map(
                |import| inference_target_conformance::spacewasm::DeclaredImportFacts {
                    module: &import.module,
                    field: &import.field,
                    params: import.signature.params.len(),
                    results: import.signature.results.len(),
                },
            )
            .collect::<Vec<_>>();
        if let Err(violations) =
            inference_target_conformance::spacewasm::check_host_imports(&declared)
        {
            // The subject completes "the host imports … declares", which the
            // declaration-level header opens with, so it names the program and
            // not a file: at this point in the build there is no file, and the
            // declarations are in the source whatever the output was to be
            // called.
            eprintln!("{}", violations.render("this program", "No file was written."));
            process::exit(1);
        }
    }

    // The allowlist is applied to what resolution produced, not to the
    // declarations: a `(module, field)` two files declare is one import to an
    // embedder, and a policy that refused it twice would ask for the same edit
    // twice.
    if let Some(refusal) =
        host_import_allowlist_refusal(host_allowlist.as_ref(), &externals.host_imports)
    {
        eprintln!("{refusal}");
        process::exit(1);
    }

    let external_modules = &externals.modules;
    if need_codegen {
        let Some(tctx) = typed_context else {
            eprintln!("Internal error: type check phase did not produce typed context");
            process::exit(1);
        };
        let Some(proven_in_bounds) = proven_in_bounds else {
            eprintln!("Internal error: analysis phase did not produce its bounds proofs");
            process::exit(1);
        };
        let profile = BuildProfile::default();
        let mode: inference_wasm_codegen::CompilationMode =
            args.mode.unwrap_or(CliMode::Compile).into();
        let opt_level = profile.resolve_opt_level(target, mode);
        let source_fname = source_fname.as_str();
        let codegen_output = match inference_wasm_codegen::codegen_with_proven_in_bounds(
            &tctx,
            source_fname,
            inference_wasm_codegen::CodegenOptions {
                target,
                mode,
                opt_level,
                features: emit_features,
                layout,
                bounds_checks,
            },
            proven_in_bounds.accesses(),
        ) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("Codegen failed: {e}");
                process::exit(1);
            }
        };
        println!("Codegen complete");

        // Held to the target's instruction set one file at a time, while each
        // artifact is still its own file and a refusal can say which one it is
        // about. After the merge there is only one module.
        if target.requires_wasm1_externals()
            && let Some(refusal) = foreign_module_refusal(target, external_modules)
        {
            eprintln!("{refusal}");
            process::exit(1);
        }

        // Fold the resolved external modules into the codegen output, or — for a
        // program whose externs are host imports — ship the codegen bytes with
        // the imports intact. The merge branch produces a single self-contained
        // module with no cross-module imports: each external is paired with the
        // logical module it was bound under, so the merge matches each import's
        // recorded `(module, field)` against the right external. With no externs
        // this is a byte-identical pass-through.
        //
        // Through `link_resolved` rather than the linker entry point directly,
        // because resolution's answer decides which of two paths the artifact
        // takes: a program whose externs are host imports has nothing to merge
        // and must keep the imports it emitted, checked against the declarations
        // that asked for them. The memory configuration is the second input: an
        // artifact that imports its memory has nothing to merge either, and
        // keeps that import, checked against the layout that asked for it.
        //
        // The warning-carrying entry point, not the discarding `link`: the merge
        // reports where its own guarantee stops short of what a reader would
        // assume, and a diagnostic nobody prints is one nobody acts on.
        //
        // The checked write-set mode: every declaration this program made is in
        // `externals.contracts`, so each merged body is held to what its
        // `external fn` says it may write through — and an import no declaration
        // covers is held to writing nothing at all.
        let external_specs = external_spec_policy(
            args.mode.unwrap_or(CliMode::Compile),
            args.generate_v_output,
            args.adopt_external_specs,
        );
        let linked = match link_resolved(
            codegen_output.wasm(),
            &externals,
            layout.memory_import(),
            &LinkOptions {
                external_specs,
                entry_stack_reserves: entry_stack_reserves(
                    target,
                    codegen_output.export_signatures(),
                ),
            },
        ) {
            Ok(linked) => linked,
            Err(e) => {
                eprintln!("Link step failed: {e}");
                let data_bytes = tctx.static_data().size();
                if let Some(help) = link_error_help(&e, target, layout, data_bytes) {
                    eprintln!("help: {help}");
                }
                process::exit(1);
            }
        };
        for warning in &linked.warnings {
            eprintln!("warning: {warning}");
        }
        let wasm_owned = linked.wasm;
        if !external_modules.is_empty() {
            println!("Linked {} external module(s)", external_modules.len());
        }
        // Mutually exclusive with the line above: a program that binds both
        // kinds is refused at resolution, so an artifact either merged modules
        // or kept imports and never both. Two independent `if`s rather than an
        // `else`, because the exclusivity is the resolver's invariant and not
        // this block's — an `else` would silently hide the second line if that
        // ever changed.
        if let Some(inventory) =
            host_import_inventory(&externals.host_imports, host_allowlist.is_some())
        {
            println!("{inventory}");
        }

        // The Stellar value ABI is a post-link rewrite, not an emission: the
        // bytes above are the same module the default target produces, and this
        // is the only step that makes them a contract. It runs before any file
        // is written so a refusal here leaves no artifact, exactly like the
        // translation below.
        //
        // The rewrite runs whether or not a file is asked for, so no refusal it
        // owns is skipped by a build that writes nothing; only the summary is
        // withheld, because it describes an artifact and reports its size.
        let wasm_owned = if target == inference_wasm_codegen::Target::Stellar {
            match inference_stellar_abi::rewrite(
                &wasm_owned,
                codegen_output.export_signatures(),
                inference_stellar_abi::STELLAR_ENV_PROTOCOL,
            ) {
                Ok(contract) => {
                    if args.generate_wasm_output {
                        println!(
                            "{}",
                            stellar_summary(codegen_output.export_signatures(), contract.len())
                        );
                    }
                    contract
                }
                Err(e) => {
                    eprintln!("Stellar contract rewrite failed: {e}");
                    process::exit(1);
                }
            }
        } else {
            wasm_owned
        };
        let wasm_bytes = wasm_owned.as_slice();

        // The conformance check runs on the bytes that ship: after the rewrite
        // branch above, so a target that both rewrites and checks checks what
        // it produced, and before the translation and every file write, so a
        // refusal leaves nothing on disk. SpaceWasm performs no rewrite, which
        // is what makes the two orderings indistinguishable here — the
        // placement is for the target that comes after it.
        //
        // The summary is printed whatever the build was asked to write, unlike
        // `stellar_summary` next door, which is withheld from a build that
        // writes no file because it reports that file's size. This line reports
        // properties of the module, which a `--codegen` run has just as much as
        // a writing one.
        //
        // Variant equality rather than a predicate: the reason is on
        // `spacewasm::check`, which is also where `infs`'s identical gate in
        // `wasm_opt.rs` points.
        if target == inference_wasm_codegen::Target::SpaceWasm {
            match inference_target_conformance::spacewasm::check(wasm_bytes) {
                Ok(report) => {
                    println!("{}", report.summary_line());
                    for warning in report.budget_warnings() {
                        eprintln!("warning: {warning}");
                    }
                }
                Err(violations) => {
                    let subject = if args.generate_wasm_output {
                        output_path
                            .join(format!("{source_fname}.wasm"))
                            .display()
                            .to_string()
                    } else {
                        String::from("the linked module")
                    };
                    eprintln!("{}", violations.render(&subject, "No file was written."));
                    process::exit(1);
                }
            }
        }

        // Run the Rocq translation *before* writing any file: a `wasm_to_v`
        // rejection (e.g. a spec or file named after a Rocq stdlib type) must not
        // leave a runnable `.wasm` on disk at a non-zero exit. The translation
        // output is held in memory and the artifacts are written only once the
        // whole requested pipeline has succeeded, so every rejection path exits
        // with no partial artifact. When `-v` is not requested this is skipped and
        // the `.wasm` write below is the first and only output step.
        let v_output = if args.generate_v_output {
            // The spec-function indices codegen records are in the *pre-link*
            // space; the linker rewrote the embedded `inference.spec_funcs`
            // section into the post-link space. When externals were merged the
            // pre-link map is stale, so defer entirely to the embedded post-link
            // section (an empty explicit map makes the translator adopt it).
            // With no externals the merge is a byte-identical pass-through and
            // the explicit map still cross-checks against the embedded one. A
            // program binding a host import has externs and no external module,
            // but it never reaches this block: the proof-artifact refusal runs
            // before external resolution, so `external_modules` is empty here
            // only for a program that binds no extern at all.
            let empty_spec_funcs = inference::FxHashMap::default();
            let explicit_spec_funcs = if external_modules.is_empty() {
                codegen_output.spec_func_indices_by_spec()
            } else {
                &empty_spec_funcs
            };
            // Same policy for the `inference.hspecs` obligations as for
            // `inference.spec_funcs`: with externals the pre-link map is stale
            // (the linker rewrote the embedded section), so pass an empty map
            // and defer to the embedded post-link section; without externals
            // the merge is a byte-identical pass-through and the explicit map
            // still cross-checks against the embedded one.
            let empty_hspecs = inference::HSpecMap::default();
            let explicit_hspecs = if external_modules.is_empty() {
                codegen_output.hspecs()
            } else {
                &empty_hspecs
            };
            match wasm_to_v(
                source_fname,
                wasm_bytes,
                explicit_spec_funcs,
                explicit_hspecs,
            ) {
                Ok(v) => Some(v),
                Err(e) => {
                    eprint_translation_error(&e, &path);
                    process::exit(1);
                }
            }
        } else {
            None
        };

        let mut artifacts = Vec::new();
        if args.generate_wasm_output {
            artifacts.push(Artifact {
                path: output_path.join(format!("{source_fname}.wasm")),
                bytes: wasm_bytes,
                label: "WASM",
            });
        }
        if let Some(v_output) = &v_output {
            artifacts.push(Artifact {
                path: output_path.join(format!("{source_fname}.v")),
                bytes: v_output.as_bytes(),
                label: "V",
            });
        }
        if !artifacts.is_empty() {
            if let Err(message) = publish_artifacts(&output_path, &artifacts) {
                eprintln!("{message}");
                process::exit(1);
            }
            for artifact in &artifacts {
                println!(
                    "{} generated at: {}",
                    artifact.label,
                    artifact.path.to_string_lossy()
                );
            }
        }
    }
    process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use inference_wasm_codegen::MemoryLayoutError;
    use std::path::{Path, PathBuf};

    fn make_args(parse: bool, analyze: bool, codegen: bool) -> Cli {
        Cli {
            path: Some(PathBuf::from("test.inf")),
            out_dir: None,
            parse,
            analyze,
            codegen,
            generate_wasm_output: false,
            generate_v_output: false,
            mode: None,
            wasm_lib_dirs: Vec::new(),
            wasm_deps: Vec::new(),
            host_imports: None,
            target: None,
            wasm_features: Vec::new(),
            memory_pages: None,
            max_memory_pages: None,
            stack_size: None,
            import_memory: false,
            bounds_checks: None,
            adopt_external_specs: false,
            commit_hash: false,
            abi_version: false,
        }
    }

    /// Every cell of the external-specification policy, so no arm can be
    /// widened or narrowed without a failure naming the pairing it changed.
    ///
    /// The two `false` rows are the ones that carry the design: the report is
    /// owed to a build that writes a `.v`, whatever mode produced it, and to no
    /// other. Keying the policy on the mode instead would silence
    /// `--mode compile -v`, which does write a `.v` that omits the library's
    /// obligations, and would report on a plain compile that consumes nothing.
    #[test]
    fn external_spec_policy_maps_every_cell() {
        assert_eq!(
            external_spec_policy(CliMode::Proof, true, true),
            ExternalSpecPolicy::Adopt,
            "a proof build that asked to adopt must adopt"
        );
        assert_eq!(
            external_spec_policy(CliMode::Proof, true, false),
            ExternalSpecPolicy::Warn,
            "a proof build that did not ask must be told what it did not get"
        );
        assert_eq!(
            external_spec_policy(CliMode::Compile, true, false),
            ExternalSpecPolicy::Warn,
            "`--mode compile -v` writes a .v, so it is owed the same report"
        );
        assert_eq!(
            external_spec_policy(CliMode::Compile, false, false),
            ExternalSpecPolicy::Ignore,
            "a build that writes no .v must not report obligations nothing would consume"
        );
        assert_eq!(
            external_spec_policy(CliMode::Proof, false, false),
            ExternalSpecPolicy::Ignore,
            "the report follows the artifact, not the mode"
        );
        assert_eq!(
            external_spec_policy(CliMode::Compile, false, true),
            ExternalSpecPolicy::Ignore,
            "the unreachable compile-mode adopt pairing must fail safe"
        );
    }

    /// A resolved host import with the empty signature, for the message tests
    /// below: nothing they assert reads the signature, and spelling one out
    /// would suggest it does.
    fn host_import(module: &str, field: &str) -> HostImport {
        HostImport {
            module: module.to_string(),
            field: field.to_string(),
            signature: inference::wasm_link::DeclaredSignature {
                params: Vec::new(),
                results: Vec::new(),
            },
        }
    }

    /// The three states `--host-imports` has to distinguish, read back off clap
    /// rather than assumed.
    ///
    /// The middle row is the one the `Option` exists for and the one clap's
    /// shape decides: `--host-imports=` arrives as a single empty value, not as
    /// no values, so "declared and empty" is `Some([""])` on the way in and has
    /// to be recognised rather than filtered. Pinning it here means a clap
    /// upgrade that starts yielding `Some([])` — or `None` — fails on the parser
    /// instead of silently turning the strictest policy into the absent one.
    ///
    /// The last case is what `require_equals` buys: without it clap reads the
    /// source path as the flag's value, and the build then fails on a missing
    /// file rather than on the policy the author was writing.
    #[test]
    fn host_imports_flag_round_trips_its_three_states() {
        let absent = Cli::try_parse_from(["infc", "a.inf"]).unwrap();
        assert_eq!(absent.host_imports, None, "no flag is no policy");

        let empty = Cli::try_parse_from(["infc", "a.inf", "--host-imports="]).unwrap();
        assert_eq!(
            empty.host_imports,
            Some(vec![String::new()]),
            "`--host-imports=` must stay distinguishable from an absent flag"
        );

        let listed = Cli::try_parse_from(["infc", "a.inf", "--host-imports=env.clock_ms,f.command"])
            .unwrap();
        assert_eq!(
            listed.host_imports,
            Some(vec!["env.clock_ms".to_string(), "f.command".to_string()]),
            "one occurrence carries a comma separated list"
        );

        assert!(
            Cli::try_parse_from(["infc", "--host-imports", "a.inf"]).is_err(),
            "a bare --host-imports must not swallow the source path"
        );
    }

    /// The same three states after parsing, plus the entries that are not a host
    /// import at all.
    ///
    /// The empty-allowlist row is asserted as an empty *map*, not as an error:
    /// the single empty entry is a policy and not a typo. The malformed rows are
    /// what separate it from a stray comma — an entry with no dot, an empty
    /// half, or a second dot could never match an import module string.
    ///
    /// The paste row is what trimming is for: the flag's own list separator is
    /// a comma, but the build-log line these names are read off of separates
    /// them with `, `, and a policy that refused a quoted paste of it would
    /// refuse it over a character the reader cannot see inside the backticks
    /// quoting it.
    ///
    /// The `::` rows are transcriptions of a `use { f } from host::m;` clause,
    /// and none may reach the shared message. `env::clock_ms` would be called
    /// malformed without being told what is wrong with it, and
    /// `host::env.clock_ms` is not malformed at all under the shared rule — it
    /// parses as a module named `host::env`, which no declaration can produce,
    /// so it would be accepted here and refused two phases later by the
    /// allowlist, reading as a broken mechanism rather than as a typo.
    ///
    /// Each row pins the fault the entry actually carries and the one spelling
    /// its author meant, whole: a refusal that gave every author the same
    /// `env.clock_ms` example would pass a test asserting only the rule. The
    /// `host::env.clock_ms` row is the one where naming the separator would be
    /// wrong, since that entry already uses a dot; the three-name row is the
    /// one where a correction would be a guess, and falls back to the example.
    #[test]
    fn parse_host_import_allowlist_reads_the_three_states() {
        assert!(
            parse_host_import_allowlist(&[String::new()])
                .unwrap()
                .is_empty(),
            "`--host-imports=` is a declared and empty policy, not a malformed entry"
        );

        let listed = parse_host_import_allowlist(&[
            "env.clock_ms".to_string(),
            "env.sleep_ms".to_string(),
            "fprime_core.telemetry".to_string(),
        ])
        .unwrap();
        assert_eq!(listed.len(), 2, "entries are grouped by import module");
        assert_eq!(
            listed["env"].iter().cloned().collect::<Vec<_>>(),
            vec!["clock_ms".to_string(), "sleep_ms".to_string()]
        );

        let pasted =
            parse_host_import_allowlist(&["env.clock_ms".to_string(), " env.sleep_ms".to_string()])
                .unwrap();
        assert_eq!(
            pasted["env"].iter().cloned().collect::<Vec<_>>(),
            vec!["clock_ms".to_string(), "sleep_ms".to_string()],
            "a list pasted out of the inventory line keeps its `, ` separators"
        );

        for malformed in ["env", ".clock_ms", "env.", "a.b.c"] {
            let err = parse_host_import_allowlist(&[
                "fprime_core.telemetry".to_string(),
                malformed.to_string(),
            ])
            .expect_err("an entry that is not a `module.field` pair must be refused");
            let rendered = err.to_string();
            assert!(
                rendered.contains(&format!("entry `{malformed}`")),
                "the refusal quotes the whole entry it rejected: {rendered}"
            );
            assert!(
                rendered.contains("`module.field` form"),
                "the refusal states the form an entry takes: {rendered}"
            );
        }

        let separator = "the separator here is a dot, not `::`.";
        let prefix = "the `host::` prefix is not part of an import name.";
        let example = "For example, `use { clock_ms } from host::env;` is written `env.clock_ms`.";
        for (transcribed, fault, correction) in [
            ("env::clock_ms", separator, "Write it `env.clock_ms`."),
            ("fprime_core::telemetry", separator, "Write it `fprime_core.telemetry`."),
            (
                "host::fprime_core::telemetry",
                "the separator here is a dot, not `::`, and the `host::` prefix is not part of \
                 an import name.",
                "Write it `fprime_core.telemetry`.",
            ),
            ("host::env.clock_ms", prefix, "Write it `env.clock_ms`."),
            ("host::env", prefix, example),
            ("a::b::c", separator, example),
        ] {
            let err = parse_host_import_allowlist(&[
                "fprime_core.telemetry".to_string(),
                transcribed.to_string(),
            ])
            .expect_err("an entry written with the source's path separator must be refused");
            let rendered = err.to_string();
            assert!(
                rendered.starts_with(&format!(
                    "invalid `--host-imports` entry `{transcribed}`: {fault} "
                )),
                "the refusal quotes the whole entry and names the fault it carries: {rendered}"
            );
            assert!(
                rendered.ends_with(correction),
                "the refusal ends at the spelling `{transcribed}` was meant to be: {rendered}"
            );
        }

        for stray in ["", "  "] {
            let err = parse_host_import_allowlist(&[
                "fprime_core.telemetry".to_string(),
                stray.to_string(),
            ])
            .expect_err("a list that names something and also carries a blank entry is a typo");
            let rendered = err.to_string();
            assert!(
                rendered.contains("the list has an empty entry, which is a stray or trailing \
                                   comma"),
                "a blank entry is named rather than quoted back as nothing: {rendered}"
            );
            assert!(
                rendered.contains("`--host-imports=` on its own is the empty allowlist"),
                "the refusal separates the typo from the policy it looks like: {rendered}"
            );
        }
    }

    /// One host import reads as one, two read as two.
    ///
    /// The wording was written for a single import, and a program binding
    /// several must not be told about "its" behavior — nor asked to remove "the
    /// host imports" when it binds one. Nothing else in the message varies, so
    /// the agreement is the whole of what this function decides, and both ends
    /// of the sentence are asserted at both arities.
    ///
    /// The remedy is asserted whole at both, too. It asks for *every* request
    /// for a `.v` to go, since a build passing both `-v` and `--mode proof` that
    /// drops one is refused again; and it names the manifest setting, since a
    /// project build receives `--mode proof` from `infs` and its author typed no
    /// flag to drop.
    #[test]
    fn host_import_proof_refusal_agrees_with_its_subject() {
        assert_eq!(
            host_import_proof_refusal(&[]),
            None,
            "no host import, no refusal"
        );

        let one = host_import_proof_refusal(&["`env`.`clock_ms`".to_string()]).unwrap();
        assert!(
            one.contains("`env`.`clock_ms` is satisfied by the embedder, so its behavior"),
            "{one}"
        );
        assert!(
            one.contains("or remove the host import from the program."),
            "one import is removed in the singular: {one}"
        );

        let many = host_import_proof_refusal(&[
            "`env`.`clock_ms`".to_string(),
            "`fprime_core`.`telemetry`".to_string(),
        ])
        .unwrap();
        assert!(
            many.contains(
                "`env`.`clock_ms`, `fprime_core`.`telemetry` are satisfied by the embedder, so \
                 their behavior"
            ),
            "{many}"
        );
        assert!(
            many.contains("or remove the host imports from the program."),
            "two imports are removed in the plural: {many}"
        );

        for refusal in [&one, &many] {
            assert!(
                refusal.contains(
                    "Build this program without a proof artifact, or remove the host import"
                ),
                "the remedy is the artifact, not a mode: {refusal}"
            );
            assert!(
                refusal.contains(
                    "`-v` and `--mode proof` each request a `.v` on their own, so drop every one \
                     of them this build passed;"
                ),
                "the remedy asks for every request to go, not one of two: {refusal}"
            );
            assert!(
                refusal.ends_with(
                    "`infs build` passes `--mode proof` on a project's behalf when its \
                     Inference.toml sets `[build] mode = \"proof\"`, and there the request to \
                     drop is that setting: make it `\"compile\"`."
                ),
                "a project build's author is told where the request they never typed comes \
                 from: {refusal}"
            );
            assert!(
                !refusal.contains("whichever"),
                "a build passing both requests must not be told to drop one: {refusal}"
            );
        }
    }

    /// The imported-memory proof refusal is owed to a layout that imports its
    /// memory and to no other, and it carries the whole remedy.
    ///
    /// The growable row is the one that keeps the predicate on the import: it is
    /// the other non-default memory a build reaches this refusal with, and a
    /// predicate keyed on "not the default layout" would refuse it too. The two
    /// imported rows are a fixed and a growable import, so the predicate cannot
    /// be reading the maximum instead.
    ///
    /// The remedy is asserted fragment by fragment, for the reason the host-import
    /// refusal's is: it asks for every request for a `.v` to go, since a build
    /// passing both `-v` and `--mode proof` that drops one is refused again, and
    /// it names the manifest setting a project build's `--mode proof` comes from.
    /// Unlike that refusal it must not ask for the setting to be made
    /// `"compile"`: the proof built with a defined memory still needs it, so the
    /// remedy is the per-build override instead.
    #[test]
    fn imported_memory_proof_refusal_is_owed_to_an_imported_memory_alone() {
        assert_eq!(
            imported_memory_proof_refusal(MemoryLayout::default()),
            None,
            "a module that defines its memory has a proof artifact"
        );
        let growable = layout_from(&["--max-memory-pages", "8"]).expect("a growable memory");
        assert!(growable.is_growable() && !growable.is_imported());
        assert_eq!(
            imported_memory_proof_refusal(growable),
            None,
            "a growable memory the module defines is no reason to refuse a proof"
        );

        for argv in [
            &["--import-memory"][..],
            &["--import-memory", "--memory-pages", "2", "--max-memory-pages", "8"][..],
        ] {
            let layout = layout_from(argv).expect("an imported memory resolves");
            let refusal = imported_memory_proof_refusal(layout)
                .unwrap_or_else(|| panic!("{argv:?}: an imported memory has no proof artifact"));
            assert!(
                refusal.starts_with("Error: An imported linear memory is outside the proof \
                                     contract."),
                "{argv:?}: the refusal is a driver error opening on its reason: {refusal}"
            );
            assert!(
                refusal.contains("a module importing `env.memory` cannot be instantiated"),
                "{argv:?}: the refusal names the import it is about: {refusal}"
            );
            for fragment in [
                "Build the proof without `[memory] import` / `--import-memory`, and build the \
                 imported-memory module without a `.v`:",
                "`-v` and `--mode proof` each request one on their own, so drop every one of \
                 them this build passed;",
                "`infs build` passes `--mode proof` on a project's behalf when its \
                 Inference.toml sets `[build] mode = \"proof\"`,",
            ] {
                assert!(
                    refusal.contains(fragment),
                    "{argv:?}: the remedy must carry `{fragment}`: {refusal}"
                );
            }
            assert!(
                refusal.ends_with("`infs build --mode compile` overrides that setting."),
                "{argv:?}: a project build is told the override, not a manifest edit: {refusal}"
            );
            assert!(
                !refusal.contains("make it `\"compile\"`") && !refusal.contains("whichever"),
                "{argv:?}: the project's proof setting is worth keeping, and a build passing \
                 both requests must not be told to drop one: {refusal}"
            );
        }
    }

    /// `infc`'s proof refusal of an imported memory states code generation's own
    /// reason, word for word, so the two copies of it cannot drift apart.
    ///
    /// `infc` refuses before any phase runs and code generation refuses the same
    /// build as its backstop, so a reader meets one copy or the other depending
    /// on the driver, and the reason no proof can be built is the same for both.
    /// Only the remedy is the driver's own, because only the driver knows its
    /// flags; the cut is therefore taken at the end of the reason, and what
    /// follows it is asserted to differ, since the backstop's remedy names a mode
    /// where `infc`'s names every request for a `.v`.
    ///
    /// The defined-memory build of the same program is the control: it passes
    /// code generation in proof mode, so the error read off the imported build
    /// is the import's and not some other refusal of the fixture.
    #[test]
    fn imported_memory_proof_refusal_states_code_generations_reason() {
        let imported = layout_from(&["--import-memory"]).expect("an imported memory resolves");
        let options = |layout| inference_wasm_codegen::CodegenOptions {
            mode: inference_wasm_codegen::CompilationMode::Proof,
            layout,
            ..inference_wasm_codegen::CodegenOptions::default()
        };
        let arena =
            inference::parse("pub fn f() -> i32 { return 1; }").expect("the fixture parses");
        let typed = type_check(arena).expect("the fixture type-checks");

        assert!(
            inference_wasm_codegen::codegen(&typed, "m", options(MemoryLayout::default())).is_ok(),
            "the fixture builds in proof mode with a defined memory"
        );
        let backstop = inference_wasm_codegen::codegen(&typed, "m", options(imported))
            .expect_err("code generation refuses a proof build that imports its memory")
            .to_string();
        let end_of_reason = "no proof can discharge.";
        let Some(at) = backstop.find(end_of_reason) else {
            panic!("the backstop states the reason: {backstop}");
        };
        let (reason, backstop_remedy) = backstop.split_at(at + end_of_reason.len());

        let refusal = imported_memory_proof_refusal(imported).expect("an imported memory");
        let body = refusal
            .strip_prefix("Error: ")
            .unwrap_or_else(|| panic!("the driver's refusal is an error line: {refusal}"));
        assert!(
            body.starts_with(reason),
            "infc's refusal must open with code generation's reason, word for word\n\
             codegen: {reason}\n   infc: {body}"
        );
        assert_ne!(
            &body[reason.len()..],
            backstop_remedy,
            "the remedy is the driver's own, naming its flags"
        );
    }

    /// Asserts that `rendered` names the `[host-imports]` table `infs` fills the
    /// flag from, in the present tense, and spells the table edit — the half of
    /// the remedy a project build's reader acts on — in the empty policy's own
    /// sentence when the allowlist is empty.
    fn assert_names_the_host_imports_table(rendered: &str, empty_policy: bool) {
        let table_sentence = if empty_policy {
            "`infs` fills the flag from the `[host-imports]` table in Inference.toml, \
             where this empty policy is the table with no keys and the same edit is to add"
        } else {
            "`infs` fills the flag from the `[host-imports]` table in Inference.toml, \
             where the same edit is to add"
        };
        assert!(
            rendered.contains(table_sentence),
            "every branch names the table `infs` fills the flag from, and its edit: {rendered}"
        );
        for retired in ["table exists", "today `infs`"] {
            assert!(
                !rendered.contains(retired),
                "the table exists, so `{retired}` must not come back: {rendered}"
            );
        }
    }

    /// The edit an allowlist refusal asks for follows the allowlist it was
    /// given: a module with no entry needs the key written, a module that has
    /// one needs names added to the array it already has.
    ///
    /// The compiler is holding the allowlist, so a message that made the reader
    /// check would be asking for work already done — and the two edits are not
    /// interchangeable in a TOML table.
    ///
    /// Both branches are asserted to name `--host-imports` and to spell the
    /// flag's own `module.field` edit, because that is the only remedy a direct
    /// `infc` caller can perform: they have no manifest, and `--host-imports`
    /// refuses the TOML array spelling the same sentence hands an `infs`
    /// reader. Both are asserted to name the `[host-imports]` table and its edit
    /// too, in the present tense, for the `infs` reader whose flag was filled
    /// from it — and neither may carry the retired sentence that told that
    /// reader the table did not exist yet.
    ///
    /// The source-level half of the remedy is asserted to name the bindings
    /// rather than to quote a `use` clause. The partial-admission row is what
    /// separates the two: `fields` is the unadmitted subset of a deduplicated
    /// set, so a clause rendered from it can be one no file contains, and a
    /// reader who greps for it finds nothing. For the same reason every row
    /// asserts "every … binding" and none "the … binding": a deduplicated name
    /// may stand for a clause in each of several files, which the refusal
    /// cannot count. The two- and three-name rows pin the names as one list
    /// under that quantifier.
    #[test]
    fn host_import_allowlist_refusal_branches_on_the_module_entry() {
        let declared = [host_import("env", "clock_ms")];

        assert_eq!(
            host_import_allowlist_refusal(None, &declared),
            None,
            "no allowlist is no policy"
        );

        let listed = parse_host_import_allowlist(&["env.clock_ms".to_string()]).unwrap();
        assert_eq!(
            host_import_allowlist_refusal(Some(&listed), &declared),
            None,
            "an admitted import is not refused"
        );

        let other_module =
            parse_host_import_allowlist(&["fprime_core.telemetry".to_string()]).unwrap();
        let refusal = host_import_allowlist_refusal(Some(&other_module), &declared).unwrap();
        assert!(
            refusal.contains("add `env = [\"clock_ms\"]`"),
            "a module with no entry needs the key written: {refusal}"
        );

        let same_module = parse_host_import_allowlist(&["env.sleep_ms".to_string()]).unwrap();
        let refusal = host_import_allowlist_refusal(Some(&same_module), &declared).unwrap();
        assert!(
            refusal.contains("add `\"clock_ms\"` to the `env` entry"),
            "a module that already has an entry needs a name added to it: {refusal}"
        );

        let empty = parse_host_import_allowlist(&[String::new()]).unwrap();
        let refusal = host_import_allowlist_refusal(Some(&empty), &declared).unwrap();
        assert!(
            refusal.contains("the allowlist is present and empty, which forbids every host import"),
            "an empty allowlist says so rather than reporting an empty list: {refusal}"
        );
        assert!(
            refusal.contains("the same edit is to add `env = [\"clock_ms\"]` under it."),
            "the empty policy's table has no keys, so its edit writes one: {refusal}"
        );

        for allowlist in [&other_module, &same_module, &empty] {
            let rendered = host_import_allowlist_refusal(Some(allowlist), &declared).unwrap();
            assert!(
                rendered.contains(
                    "Add `env.clock_ms` to `--host-imports` to admit it, or drop every \
                     `host::env` binding of `clock_ms`."
                ),
                "every branch names the one mechanism this build has, in its own syntax: \
                 {rendered}"
            );
            assert_names_the_host_imports_table(&rendered, allowlist.is_empty());
        }

        let both = [host_import("env", "clock_ms"), host_import("env", "sleep_ms")];
        let rendered = host_import_allowlist_refusal(Some(&same_module), &both).unwrap();
        assert!(
            rendered.contains("or drop every `host::env` binding of `clock_ms`."),
            "only the unadmitted name is named, and not as a clause: {rendered}"
        );
        assert!(
            !rendered.contains("the `host::env` binding"),
            "a deduplicated name must not be told it has exactly one binding: {rendered}"
        );
        assert!(
            !rendered.contains("use {"),
            "no `use` clause is quoted, since the one rendered here is in no file: {rendered}"
        );

        let two = [host_import("env", "clock_ms"), host_import("env", "sleep_ms")];
        let grouped = host_import_allowlist_refusal(Some(&other_module), &two).unwrap();
        assert!(
            !grouped.contains("\n\n"),
            "one module is one paragraph however many of its fields are unadmitted: {grouped}"
        );
        for fragment in [
            "host imports `env`.`clock_ms`, `env`.`sleep_ms` are not in this build's",
            "Add `env.clock_ms,env.sleep_ms` to `--host-imports` to admit them",
            "drop every `host::env` binding of `clock_ms` and `sleep_ms`.",
            "add `env = [\"clock_ms\", \"sleep_ms\"]`",
        ] {
            assert!(
                grouped.contains(fragment),
                "the grouped refusal must carry `{fragment}`:\n{grouped}"
            );
        }

        let three = [
            host_import("env", "clock_ms"),
            host_import("env", "sleep_ms"),
            host_import("env", "wake"),
        ];
        let listed = host_import_allowlist_refusal(Some(&other_module), &three).unwrap();
        assert!(
            listed.contains(
                "drop every `host::env` binding of `clock_ms`, `sleep_ms`, and `wake`."
            ),
            "three names read as a list, not as one clause carrying them: {listed}"
        );

        // A second module is a second paragraph, which is what makes the
        // grouping a grouping rather than one block for everything.
        let across = [host_import("env", "clock_ms"), host_import("io", "write")];
        let split = host_import_allowlist_refusal(Some(&other_module), &across).unwrap();
        assert_eq!(
            split.matches("\n\n").count(),
            1,
            "two modules are two paragraphs: {split}"
        );
    }

    /// The inventory line names every pair and says whether a policy admitted
    /// them.
    ///
    /// The qualifier is the only difference between the two lines a reviewer
    /// sees, and the pairs are rendered the way `--host-imports` spells them so
    /// a name read out of a build log can be pasted straight back into the flag.
    #[test]
    fn host_import_inventory_marks_an_unpoliced_build() {
        assert_eq!(host_import_inventory(&[], false), None);

        let declared = [
            host_import("env", "clock_ms"),
            host_import("fprime_core", "telemetry"),
        ];
        assert_eq!(
            host_import_inventory(&declared, true).unwrap(),
            "host imports: env.clock_ms, fprime_core.telemetry"
        );
        assert_eq!(
            host_import_inventory(&declared, false).unwrap(),
            "host imports (no allowlist): env.clock_ms, fprime_core.telemetry"
        );
    }

    #[test]
    fn normalize_sets_full_pipeline_when_no_flags() {
        let mut args = make_args(false, false, false);
        normalize_args(&mut args);
        assert!(args.codegen);
        assert!(args.generate_wasm_output);
        assert!(!args.generate_v_output);
    }

    #[test]
    fn normalize_does_not_override_explicit_parse() {
        let mut args = make_args(true, false, false);
        normalize_args(&mut args);
        assert!(!args.codegen);
        assert!(!args.generate_wasm_output);
    }

    #[test]
    fn normalize_does_not_override_explicit_analyze() {
        let mut args = make_args(false, true, false);
        normalize_args(&mut args);
        assert!(!args.codegen);
    }

    #[test]
    fn normalize_does_not_override_explicit_codegen() {
        let mut args = make_args(false, false, true);
        normalize_args(&mut args);
        assert!(args.codegen);
        assert!(!args.generate_wasm_output);
    }

    #[test]
    fn normalize_proof_mode_implies_v_output() {
        let mut args = make_args(false, false, false);
        args.mode = Some(CliMode::Proof);
        normalize_args(&mut args);
        assert!(
            args.codegen,
            "proof mode should still trigger default codegen"
        );
        assert!(
            args.generate_wasm_output,
            "proof mode should still emit wasm"
        );
        assert!(
            args.generate_v_output,
            "proof mode must imply -v so the .v artifact is written"
        );
        assert_eq!(
            args.mode,
            Some(CliMode::Proof),
            "explicit proof mode must be preserved"
        );
    }

    #[test]
    fn normalize_dash_v_implies_proof_mode() {
        let mut args = make_args(false, false, false);
        args.generate_v_output = true;
        normalize_args(&mut args);
        assert_eq!(
            args.mode,
            Some(CliMode::Proof),
            "-v alone must promote effective mode to proof so specs survive codegen"
        );
        assert!(args.generate_v_output);
    }

    #[test]
    fn normalize_explicit_compile_plus_v_keeps_compile() {
        let mut args = make_args(false, false, false);
        args.mode = Some(CliMode::Compile);
        args.generate_v_output = true;
        normalize_args(&mut args);
        assert_eq!(
            args.mode,
            Some(CliMode::Compile),
            "explicit --mode compile must not be overridden by -v"
        );
        assert!(
            args.generate_v_output,
            "explicit -v must be preserved even in compile mode"
        );
    }

    #[test]
    fn normalize_no_flags_resolves_mode_to_compile() {
        let mut args = make_args(false, false, false);
        normalize_args(&mut args);
        assert_eq!(
            args.mode,
            Some(CliMode::Compile),
            "absence of --mode and -v must resolve to compile"
        );
        assert!(!args.generate_v_output);
    }

    /// A path with no file stem at all names no file, so it is left to the read
    /// that reports exactly that, even when the run would write a `.v`.
    #[test]
    fn non_utf8_stem_refusal_leaves_a_missing_stem_to_the_read_error() {
        for path in ["..", "dir/..", ""] {
            for writes_v in [true, false] {
                assert_eq!(
                    non_utf8_stem_refusal(Path::new(path), writes_v),
                    None,
                    "`{path}` has no stem to refuse (writes_v = {writes_v})"
                );
            }
        }
    }

    /// Any UTF-8 stem passes, however unusual: whether it is a legal module
    /// name is the translation's question, which answers it with a diagnostic
    /// that names the stem.
    #[test]
    fn non_utf8_stem_refusal_accepts_every_utf8_stem() {
        for path in [
            "prog.inf",
            "dir/prog.inf",
            "prog",
            "a.b.inf",
            ".inf",
            "módulo.inf",
            "module.inf",
        ] {
            assert_eq!(
                non_utf8_stem_refusal(Path::new(path), true),
                None,
                "`{path}` has a UTF-8 stem"
            );
        }
    }

    /// A stem that is not UTF-8 is refused when the run writes a `.v`, naming
    /// the file with only its invalid bytes escaped. Built from raw bytes,
    /// which `OsStrExt::from_bytes` takes on Unix only.
    #[cfg(unix)]
    #[test]
    fn non_utf8_stem_refusal_refuses_a_non_utf8_stem() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new("dir").join(std::ffi::OsStr::from_bytes(b"caf\xe9.inf"));
        assert_eq!(
            non_utf8_stem_refusal(&path, true).as_deref(),
            Some(
                "error: the source file name \"caf\\xE9.inf\" is not valid UTF-8, so the .v has \
                 no name to give its Rocq module.\n\n  \
                 The .v names its Rocq module after the source file: the module record, its \
                 validity theorem and every spec proof name are spelled from the file's stem. \
                 Rename the source file to an ASCII name of letters, digits and underscores, \
                 such as 'program.inf'."
            ),
        );
        assert_eq!(
            non_utf8_stem_refusal(&path, false),
            None,
            "a run that writes no .v keeps the fallback"
        );
    }

    /// The same refusal on Windows, where a file name is UTF-16 and may be ill
    /// formed: an unpaired surrogate has no UTF-8 spelling either.
    #[cfg(windows)]
    #[test]
    fn non_utf8_stem_refusal_refuses_an_ill_formed_utf16_stem() {
        use std::os::windows::ffi::OsStringExt;
        let wide: Vec<u16> = "caf"
            .encode_utf16()
            .chain([0xD800])
            .chain(".inf".encode_utf16())
            .collect();
        let name = std::ffi::OsString::from_wide(&wide);
        let path = Path::new(&name);
        assert!(
            non_utf8_stem_refusal(path, true).is_some(),
            "an ill-formed UTF-16 stem must be refused when a .v is written"
        );
        assert_eq!(
            non_utf8_stem_refusal(path, false),
            None,
            "a run that writes no .v keeps the fallback"
        );
    }

    /// Returns the path to the test data directory.
    #[allow(dead_code)]
    pub(crate) fn get_test_data_path() -> std::path::PathBuf {
        let current_dir = std::env::current_dir().unwrap();
        current_dir
            .parent() // inference
            .unwrap()
            .join("test_data")
    }

    /// Returns the path to the output directory for test artifacts.
    #[allow(dead_code)]
    fn get_out_path() -> std::path::PathBuf {
        get_test_data_path().parent().unwrap().join("out")
    }

    #[test]
    fn parse_manifest_deps_binds_name_to_path() {
        let deps =
            parse_manifest_deps(&["arith=/libs/arith.wasm".to_string()]).expect("should parse");
        assert_eq!(deps.get("arith"), Some(Path::new("/libs/arith.wasm")));
    }

    #[test]
    fn parse_manifest_deps_accepts_multiple_entries() {
        let deps = parse_manifest_deps(&[
            "arith=/libs/arith.wasm".to_string(),
            "crypto=/vendor/sha256.wasm".to_string(),
        ])
        .expect("should parse");
        assert_eq!(deps.get("arith"), Some(Path::new("/libs/arith.wasm")));
        assert_eq!(deps.get("crypto"), Some(Path::new("/vendor/sha256.wasm")));
    }

    #[test]
    fn parse_manifest_deps_preserves_path_with_equals() {
        // Only the first `=` separates name from path; later ones belong to the
        // path so values like `a=b=c` survive intact.
        let deps = parse_manifest_deps(&["arith=/odd=dir/arith.wasm".to_string()])
            .expect("should parse");
        assert_eq!(deps.get("arith"), Some(Path::new("/odd=dir/arith.wasm")));
    }

    #[test]
    fn parse_manifest_deps_rejects_missing_separator() {
        let err = parse_manifest_deps(&["arith".to_string()]).unwrap_err();
        assert!(err.to_string().contains("expected `<name>=<path>`"));
    }

    #[test]
    fn parse_manifest_deps_rejects_empty_name() {
        let err = parse_manifest_deps(&["=/libs/arith.wasm".to_string()]).unwrap_err();
        assert!(err.to_string().contains("module name is empty"));
    }

    #[test]
    fn parse_manifest_deps_empty_input_yields_empty_map() {
        let deps = parse_manifest_deps(&[]).expect("should parse");
        assert!(deps.get("anything").is_none());
    }

    /// `infs` refuses a `[wasm-dependencies]` key under the contract crate's
    /// copy of the reserved segment, and this binary refuses the `--wasm-dep`
    /// under the type checker's. This crate is the one that sees both, so it is
    /// where they are held equal: the tests on either side spell `host` out, and
    /// a rename of one copy alone would pass every one of them.
    #[test]
    fn the_host_segment_infs_refuses_is_the_one_the_compiler_reserves() {
        assert_eq!(
            HOST_SEGMENT,
            inference_compiler_interface::HOST_SEGMENT,
            "the reserved segment has one spelling on both sides of the infs/infc contract"
        );
    }

    #[test]
    fn empty_wasm_lib_path_resolves_like_unset() {
        // H5: a wholly-empty value, and a lone separator, must each yield zero
        // search directories — identical to the variable being unset — rather
        // than injecting the process CWD as a silent `.wasm` search root.
        use std::ffi::OsString;

        let empty = env_search_dirs(&OsString::from(""));
        assert!(empty.is_empty(), "empty value yields no dirs: {empty:?}");

        // A lone PATH list separator (`:` on Unix, `;` on Windows) splits into
        // two empty entries; both must be dropped.
        let list_sep = if cfg!(windows) { ";" } else { ":" };
        let bare = env_search_dirs(&OsString::from(list_sep));
        assert!(bare.is_empty(), "a lone list separator yields no dirs: {bare:?}");
    }

    #[test]
    fn wasm_lib_path_keeps_real_dirs_and_drops_empties() {
        // `"/real/dir<sep>"` (a trailing separator) must keep the real directory
        // and drop only the empty trailing entry.
        use std::ffi::OsString;

        let list_sep = if cfg!(windows) { ";" } else { ":" };
        let value = OsString::from(format!("real{list_sep}"));
        let dirs = env_search_dirs(&value);
        assert_eq!(dirs, [PathBuf::from("real")]);
    }

    fn features(raw: &[&str]) -> anyhow::Result<EmitFeatures> {
        resolve_emit_features(&raw.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
    }

    fn feature_error(raw: &[&str]) -> String {
        features(raw)
            .expect_err("the request must be rejected")
            .to_string()
    }

    #[test]
    fn no_wasm_features_flag_emits_wasm_1_0() {
        assert_eq!(features(&[]).unwrap(), EmitFeatures::default());
    }

    #[test]
    fn bulk_memory_sets_its_emission_flag() {
        assert_eq!(
            features(&["bulk-memory"]).unwrap(),
            EmitFeatures { bulk_memory: true }
        );
    }

    #[test]
    fn unknown_feature_is_rejected_with_the_shared_wording() {
        let err = feature_error(&["simd"]);
        assert!(err.contains("unknown WebAssembly feature"), "{err}");
        // The flag, not the manifest key, is what an `infc` caller must edit.
        assert!(err.contains("`--wasm-features`"), "{err}");
    }

    #[test]
    fn instruction_name_is_rejected_with_the_did_you_mean() {
        let err = feature_error(&["memory.fill"]);
        assert!(err.contains("is an instruction, not a feature"), "{err}");
        assert!(err.contains("write `bulk-memory`"), "{err}");
    }

    #[test]
    fn duplicate_feature_is_rejected() {
        let err = feature_error(&["bulk-memory", "bulk-memory"]);
        assert!(err.contains("listed more than once"), "{err}");
    }

    /// Omitting `--target` must land on the same emission target the flag's
    /// default name selects, not on a second idea of what the default is.
    #[test]
    fn an_absent_bounds_checks_flag_keeps_every_guard() {
        assert_eq!(
            resolve_bounds_checks_flag(None).expect("no policy named"),
            inference_compiler_interface::BoundsChecks::All
        );
    }

    #[test]
    fn every_bounds_check_policy_resolves_from_its_flag_spelling() {
        for policy in inference_compiler_interface::BoundsChecks::ALL {
            assert_eq!(
                resolve_bounds_checks_flag(Some(policy.as_str())).expect("a supported policy"),
                policy
            );
        }
    }

    /// The flag's rejection is the shared one, naming the flag rather than the
    /// manifest key.
    #[test]
    fn an_unknown_bounds_check_policy_is_refused_naming_the_flag() {
        let err = resolve_bounds_checks_flag(Some("off"))
            .expect_err("`off` is not a policy")
            .to_string();
        assert!(err.contains("`--bounds-checks`"), "{err}");
        assert!(!err.contains("[build]"), "{err}");
    }

    #[test]
    fn an_absent_target_flag_resolves_like_the_default_name() {
        use inference_compiler_interface::TargetName;

        let absent = resolve_target_flag(None).expect("no target named");
        let named = resolve_target_flag(Some(TargetName::DEFAULT.as_str()))
            .expect("the default name is requestable");
        assert_eq!(absent, named);
        assert_eq!(emission_target(absent), inference_wasm_codegen::Target::Wasm32);
    }

    /// Every requestable name must reach an emission target through the flag,
    /// or the flag accepts a name the compiler then cannot build for — and must
    /// resolve to itself, since analysis reads the name the flag resolves to.
    #[test]
    fn every_requestable_target_resolves_through_the_flag() {
        use inference_compiler_interface::TargetName;

        for name in TargetName::ALL {
            let resolved = resolve_target_flag(Some(name.as_str()))
                .unwrap_or_else(|e| panic!("`{}` must resolve: {e}", name.as_str()));
            assert_eq!(resolved, name);
            assert_eq!(name.as_str(), emission_target(resolved).as_str());
        }
    }

    #[test]
    fn an_unknown_target_is_rejected_with_the_shared_wording() {
        let err = resolve_target_flag(Some("wasm64"))
            .expect_err("`wasm64` names no target")
            .to_string();
        assert!(err.contains("unknown compilation target"), "{err}");
        // The flag, not the manifest key, is what an `infc` caller must edit.
        assert!(err.contains("`--target`"), "{err}");
    }

    /// Both accepted spellings reach the same flags: `--wasm-features a,b` is the
    /// canonical form and repetition is accepted, so `infs` can forward one comma
    /// list without callers who repeat the flag getting different output.
    #[test]
    fn comma_list_and_repetition_parse_alike() {
        let comma = Cli::try_parse_from(["infc", "x.inf", "--wasm-features", "bulk-memory"])
            .expect("comma form parses");
        let repeated = Cli::try_parse_from([
            "infc",
            "x.inf",
            "--wasm-features",
            "bulk-memory",
            "--wasm-features",
            "bulk-memory",
        ])
        .expect("repetition parses");
        assert_eq!(comma.wasm_features, ["bulk-memory"]);
        assert_eq!(repeated.wasm_features, ["bulk-memory", "bulk-memory"]);
        assert_eq!(
            resolve_emit_features(&comma.wasm_features).unwrap(),
            EmitFeatures { bulk_memory: true }
        );
        // The same name twice is a duplicate however it was spelled.
        assert!(resolve_emit_features(&repeated.wasm_features).is_err());
    }

    #[test]
    fn comma_separated_entries_split_into_separate_names() {
        let cli = Cli::try_parse_from(["infc", "x.inf", "--wasm-features", "bulk-memory,simd"])
            .expect("a comma list parses into entries");
        assert_eq!(cli.wasm_features, ["bulk-memory", "simd"]);
    }

    // Memory layout flags ---

    /// The layout the flags on `argv` resolve to, or the rejection.
    fn layout_from(argv: &[&str]) -> Result<MemoryLayout, MemoryLayoutError> {
        let mut full = vec!["infc", "x.inf"];
        full.extend_from_slice(argv);
        let cli = Cli::try_parse_from(full).expect("the flags under test parse");
        MemoryLayout::resolve(memory_request(&cli), MemoryLayoutSource::Flag)
    }

    #[test]
    fn no_memory_flags_yields_the_default_layout() {
        assert_eq!(layout_from(&[]), Ok(MemoryLayout::default()));
    }

    /// Each flag is independently settable, and the unset one keeps its default.
    /// Without this a user who wants a larger memory would have to restate the
    /// stack size — and would silently get a different stack if they got it wrong.
    #[test]
    fn each_memory_flag_can_be_given_alone() {
        let pages_only = layout_from(&["--memory-pages", "4"]).expect("four pages is admissible");
        assert_eq!(pages_only.pages(), 4);
        assert_eq!(
            pages_only.stack_size(),
            MemoryLayout::default().stack_size(),
            "an unset --stack-size must keep the default stack"
        );

        let stack_only =
            layout_from(&["--stack-size", "32768"]).expect("half a page of stack is admissible");
        assert_eq!(
            stack_only.pages(),
            MemoryLayout::default().pages(),
            "an unset --memory-pages must keep the default memory"
        );
        assert_eq!(stack_only.stack_size(), 32_768);
    }

    #[test]
    fn both_memory_flags_together_reach_the_layout() {
        let layout =
            layout_from(&["--memory-pages", "2", "--stack-size", "32768"]).expect("admissible");
        assert_eq!(layout.pages(), 2);
        assert_eq!(layout.stack_size(), 32_768);
    }

    /// A rejection names the flag spelling rather than the manifest one, which is
    /// the only thing the surface changes — the verdict itself is shared.
    #[test]
    fn an_unusable_layout_is_rejected_naming_the_flags() {
        let err = layout_from(&["--memory-pages", "0"]).expect_err("a zero-page memory is refused");
        let rendered = err.to_string();
        assert!(rendered.contains("`--memory-pages`"), "{rendered}");
        assert!(rendered.contains("at least one 64 KiB page"), "{rendered}");

        let err = layout_from(&["--stack-size", "1000"])
            .expect_err("a stack off the frame-alignment grid is refused");
        let rendered = err.to_string();
        assert!(rendered.contains("`--stack-size`"), "{rendered}");
        assert!(
            rendered.contains("multiple of the 16-byte frame alignment"),
            "{rendered}"
        );
    }

    /// A flag value legal on its own is still judged against the layout it
    /// completes to, so the fill-then-check order survives the flag surface.
    #[test]
    fn a_stack_larger_than_the_default_memory_is_rejected_alone() {
        let err = layout_from(&["--stack-size", "131072"])
            .expect_err("a 128 KiB stack does not fit the default single page");
        assert!(
            err.reason.contains("does not fit in the linear memory"),
            "{err}"
        );
        assert!(
            layout_from(&["--memory-pages", "4", "--stack-size", "131072"]).is_ok(),
            "the same stack is fine once --memory-pages makes room for it"
        );
    }

    /// `--max-memory-pages` raises the ceiling alone or beside the size, and
    /// leaving it off keeps the memory fixed at whatever size was asked for —
    /// not at the default single page, which would refuse every larger memory.
    #[test]
    fn the_maximum_flag_raises_the_ceiling_and_its_absence_keeps_the_memory_fixed() {
        let fixed = layout_from(&["--memory-pages", "4"]).expect("four fixed pages");
        assert_eq!((fixed.pages(), fixed.max_pages()), (4, 4));

        let alone = layout_from(&["--max-memory-pages", "8"]).expect("a maximum alone");
        assert_eq!((alone.pages(), alone.max_pages()), (1, 8));

        let both =
            layout_from(&["--memory-pages", "2", "--max-memory-pages", "8"]).expect("admissible");
        assert_eq!((both.pages(), both.max_pages()), (2, 8));
        assert!(both.is_growable());
    }

    /// A maximum below the size is refused naming the flag spelling.
    #[test]
    fn a_maximum_below_the_size_is_rejected_naming_the_flags() {
        let err = layout_from(&["--memory-pages", "4", "--max-memory-pages", "2"])
            .expect_err("a maximum below the size is refused");
        let rendered = err.to_string();
        assert!(rendered.contains("`--max-memory-pages`"), "{rendered}");
        assert!(rendered.contains("is below its size"), "{rendered}");
    }

    /// `--import-memory` is off unless given, and reaches the layout as an import
    /// whose limits are the memory's own size and maximum.
    ///
    /// The default row is what keeps every existing build defining its memory: a
    /// flag that defaulted on would turn each one into a module no embedder
    /// without an `env.memory` can instantiate. The limit rows pin that the import
    /// takes its numbers from `--memory-pages` and `--max-memory-pages` and not
    /// from defaults of its own, including the maximum's fallback to the size
    /// when it is left unset, and each is held to the same flags without the
    /// import: the import changes where the memory comes from, never its size or
    /// the stack.
    ///
    /// The clap rows pin the flag's shape. It is a switch and takes no value, so
    /// `--import-memory=false` is refused rather than read as a request to turn
    /// it on, or ignored; it swallows no following argument, so a source path
    /// after it stays the path; and a repeated switch is refused rather than
    /// counted.
    #[test]
    fn import_memory_flag_defaults_off() {
        let absent = Cli::try_parse_from(["infc", "x.inf"]).expect("no flag parses");
        assert!(!absent.import_memory, "no flag defines the memory");
        let present =
            Cli::try_parse_from(["infc", "x.inf", "--import-memory"]).expect("the switch parses");
        assert!(present.import_memory, "the switch imports the memory");
        let before_path =
            Cli::try_parse_from(["infc", "--import-memory", "x.inf"]).expect("the switch parses");
        assert!(before_path.import_memory);
        assert_eq!(
            before_path.path,
            Some(PathBuf::from("x.inf")),
            "the switch must not swallow the source path after it"
        );

        let defined = layout_from(&[]).expect("the default layout");
        assert!(!defined.is_imported(), "the default layout defines its memory");
        assert_eq!(defined.memory_import(), None);

        for (argv, expected) in [
            (
                &["--import-memory"][..],
                MemoryImport {
                    minimum: 1,
                    maximum: 1,
                },
            ),
            (
                &["--import-memory", "--memory-pages", "2", "--max-memory-pages", "8"][..],
                MemoryImport {
                    minimum: 2,
                    maximum: 8,
                },
            ),
            (
                &["--import-memory", "--memory-pages", "3"][..],
                MemoryImport {
                    minimum: 3,
                    maximum: 3,
                },
            ),
            (
                &["--import-memory", "--max-memory-pages", "4"][..],
                MemoryImport {
                    minimum: 1,
                    maximum: 4,
                },
            ),
            (
                &["--memory-pages", "2", "--stack-size", "32768", "--import-memory"][..],
                MemoryImport {
                    minimum: 2,
                    maximum: 2,
                },
            ),
        ] {
            let imported = layout_from(argv).expect("an imported memory resolves");
            assert!(imported.is_imported(), "{argv:?}: the layout imports its memory");
            assert_eq!(imported.memory_import(), Some(expected), "{argv:?}");

            let without = argv
                .iter()
                .copied()
                .filter(|arg| *arg != "--import-memory")
                .collect::<Vec<_>>();
            let defined = layout_from(&without).expect("the same memory, defined");
            assert_eq!(
                (imported.pages(), imported.max_pages(), imported.stack_size()),
                (defined.pages(), defined.max_pages(), defined.stack_size()),
                "{argv:?}: the import must not change the memory's size or the stack"
            );
            assert_eq!(defined.memory_import(), None, "{without:?}");
        }

        for spelled in ["--import-memory=false", "--import-memory=true", "--import-memory="] {
            let Err(err) = Cli::try_parse_from(["infc", "x.inf", spelled]) else {
                panic!("`{spelled}`: a switch given a value must not parse");
            };
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::TooManyValues,
                "`{spelled}`: {err}"
            );
        }
        let Err(err) = Cli::try_parse_from(["infc", "x.inf", "--import-memory", "--import-memory"])
        else {
            panic!("a repeated switch must not parse");
        };
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{err}"
        );
    }

    /// A non-numeric or negative value is refused by the parser rather than
    /// reaching the resolver, so the memory flags cannot carry a nonsense value.
    #[test]
    fn memory_flags_reject_a_non_numeric_value() {
        for argv in [
            ["--memory-pages", "many"],
            ["--stack-size", "-16"],
            ["--memory-pages", "1.5"],
            ["--max-memory-pages", "-1"],
            ["--max-memory-pages", "unbounded"],
        ] {
            assert!(
                Cli::try_parse_from(["infc", "x.inf", argv[0], argv[1]]).is_err(),
                "`{} {}` must not parse",
                argv[0],
                argv[1]
            );
        }
    }

    /// A set of artifacts is published whole or not at all: when the second
    /// cannot be moved into place, the first, already in place, is removed
    /// again and no staging file is left (#381).
    #[test]
    fn publish_artifacts_removes_what_it_published_when_a_later_one_fails() {
        let dir = std::env::temp_dir().join(format!("infc-publish-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        let blocked = dir.join("main.v");
        fs::create_dir_all(blocked.join("occupied")).unwrap();
        let artifacts = [
            Artifact {
                path: dir.join("main.wasm"),
                bytes: b"\0asm",
                label: "WASM",
            },
            Artifact {
                path: blocked,
                bytes: b"(* proof *)",
                label: "V",
            },
        ];

        let error = publish_artifacts(&dir, &artifacts).unwrap_err();

        let left: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(error.starts_with("Failed to write V file"), "{error}");
        assert_eq!(left, ["main.v"], "only the pre-existing directory remains");
    }

    /// An artifact whose name is as long as a file name may be is published:
    /// staging it must not need a longer name than the artifact has.
    #[cfg(unix)]
    #[test]
    fn publish_artifacts_stages_under_a_name_no_longer_than_the_artifact() {
        let dir = std::env::temp_dir().join(format!("infc-publish-long-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        let name = format!("{}.wasm", "m".repeat(250));
        assert_eq!(name.len(), 255);
        let artifacts = [Artifact {
            path: dir.join(&name),
            bytes: b"\0asm",
            label: "WASM",
        }];

        let outcome = publish_artifacts(&dir, &artifacts);

        let written = fs::read(dir.join(&name));
        let _ = fs::remove_dir_all(&dir);
        outcome.unwrap();
        assert_eq!(written.unwrap(), b"\0asm");
    }

    /// Every artifact of a successful publication is in place with its bytes.
    #[test]
    fn publish_artifacts_writes_every_artifact() {
        let dir = std::env::temp_dir().join(format!("infc-publish-ok-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        let artifacts = [
            Artifact {
                path: dir.join("main.wasm"),
                bytes: b"\0asm",
                label: "WASM",
            },
            Artifact {
                path: dir.join("main.v"),
                bytes: b"(* proof *)",
                label: "V",
            },
        ];

        publish_artifacts(&dir, &artifacts).unwrap();

        let wasm = fs::read(dir.join("main.wasm")).unwrap();
        let v = fs::read(dir.join("main.v")).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!((wasm.as_slice(), v.as_slice()), (&b"\0asm"[..], &b"(* proof *)"[..]));
    }

    /// A program without a memory runs on the stack its libraries declare. When
    /// that is the one exceeded, a larger `--stack-size` changes nothing, so the
    /// help must not suggest one.
    #[test]
    fn a_stack_size_is_suggested_only_when_this_builds_stack_was_exceeded() {
        let layout = MemoryLayout::default();
        let help = |available| {
            let error = LinkError::StackBudgetExceeded {
                chain: Vec::new(),
                needed: 65_552,
                available,
            };
            link_error_help(&error.into(), inference_wasm_codegen::Target::Wasm32, layout, 0)
        };
        let suggested = help(layout.stack_size()).expect("this build's stack was exceeded");
        assert!(suggested.contains("`--stack-size 65552 --memory-pages 2`"), "{suggested}");
        assert_eq!(help(16), None);
    }
}
