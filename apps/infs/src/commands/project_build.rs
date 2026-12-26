//! Shared project-build helper for the infs CLI.
//!
//! Both `infs build` (project mode) and `infs run` (project mode) need to
//! perform the *same* project compilation: resolve the conventional
//! `src/main.inf` entry point, run the `infc` compatibility handshake, spawn
//! `infc` with its working directory set to the project root so `out/` lands at
//! the root, and apply the optional `[build.wasm-opt]` post-build optimization
//! to the resulting executable. This module owns that shared logic so the two
//! command modules do not duplicate it (and so `run` inherits both the
//! handshake and the optimizer "for free", running exactly what it ships).
//!
//! `infc` compiles the whole import-reachable closure starting at
//! `src/main.inf` and is the sole authority on which files are part of the
//! build: it warns about genuinely-unreachable `src/**/*.inf` files itself.
//! Because `infc` is spawned with inherited stdio, those warnings (and any
//! errors) reach the user directly. `infs` therefore adds no file-discovery or
//! warning logic of its own.
//!
//! It lives under `commands/` rather than `project/` because it is
//! command-execution logic (subprocess spawning, exit-code propagation, the
//! ABI handshake), the same category as [`crate::commands::build`] and
//! [`crate::commands::run`]. The `project/` module is deliberately scoped to
//! filesystem walking and manifest parsing; placing subprocess-spawning code
//! there would blur that boundary.
//!
//! The compatibility handshake ([`probe_compiler_compatibility`]) also lives
//! here: it is part of "running a project build", and keeping it beside the
//! single spawning site keeps the coupling tight. Every caller wants the probed
//! capability, not just the pass/fail — the additive flags `infs` gates
//! (`--out-dir`, `--wasm-features`) are each checked against it.
//!
//! ## Which settings are parameters and which are read off the context
//!
//! [`run_project_build`] takes `mode`, `out_dir`, and `wasm_lib_dirs` as
//! parameters but reads `[build] wasm-features`, `[wasm-dependencies]` and
//! `[host-imports]` straight off `ctx`. The rule: a setting a CLI flag can
//! override, or that a caller must be able to suppress, is threaded so the
//! caller stays the single place that resolves it — `build` and `run` each own
//! their `-L` entries and pass them through, and `run` deliberately passes
//! `mode = None` to force compile mode. A setting only the manifest can express,
//! with no flag and nothing to suppress, is read from `ctx` — threading it would
//! let two callers disagree about a property of the project itself. An
//! instruction-set request is the latter, as is the set of external modules the
//! project links against, and the set of host functions it may bind: `build` and
//! `run` emitting different instruction levels — resolving one project's
//! `use { … } from <module>` against different `.wasm` files, or holding its
//! host imports to different policies — is a bug, not a configuration.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::commands::build::{BuildMode, format_wasm_dep_arg};
use crate::errors::InfsError;
use crate::project::ProjectContext;
use crate::project::manifest::{HostImports, MANIFEST_FILE_NAME, MemoryConfig, VerificationConfig};
use crate::toolchain::resolver::{ResolutionSource, find_infc_with_source};
use inference_compiler_interface::{
    BoundsChecks, COMPILER_ABI_MAJOR, COMPILER_ABI_MINOR, MemoryImport, MemoryLayout, TargetName,
    WasmFeatureName, render_feature_list,
};

/// Compiles the entry point of a discovered project (project mode).
///
/// Shared by `infs build` and `infs run`. Resolves the conventional
/// `src/main.inf` entry point, runs the `infc` compatibility handshake, then
/// spawns `infc` with its working directory set to the project root so that
/// `out/` lands at the root regardless of where the command was invoked. `infc`
/// follows the import-reachable closure from `src/main.inf` and reports
/// unreachable files itself; those messages reach the user through inherited
/// stdio.
///
/// The entry-point source is passed *relative to the root* (`src/main.inf`),
/// matching the CWD-relativity contract between `infs` and `infc`: `infc`
/// resolves both its source argument and `out/` against the inherited CWD.
///
/// The forwarded flags are passed explicitly rather than as a `BuildArgs` so
/// `run` need not depend on `build`'s argument struct. Only what the caller
/// resolved is forwarded; `infc::normalize_args` owns the `-v` ↔ `--mode proof`
/// implication, so mirroring it here would create a second source of truth that
/// could drift. The single forwarding/spawn site lives here so the ABI gate on
/// `--out-dir` sits next to the spawn.
///
/// `out_dir`, when `Some`, is forwarded as `--out-dir <dir>`; this is only ever
/// supplied by `build`'s effective-proof-mode path. The shared helper gates the
/// forward on the resolved `infc` actually supporting the flag and hard-errors
/// with remediation otherwise — it never emits the flag blind.
/// `infs run` always passes `out_dir = None` (and `mode = None`), so project
/// `run` always builds an executable in `out/`.
///
/// External-module resolution reaches `infc` as two flag families, so a project
/// whose sources bind `use { … } from <module>` can link: each `wasm_lib_dirs`
/// entry becomes `--wasm-lib-dir <dir>`, and each `[wasm-dependencies]` entry
/// becomes `--wasm-dep <name>=<path>` with the declared path resolved against
/// the project root. Neither is capability-gated, matching the single-file path:
/// both flags arrived with external-module support itself rather than at a
/// distinguishable ABI minor, so the handshake has nothing to check — an `infc`
/// old enough to lack them could not compile a `use { … } from <module>` binding
/// at all.
///
/// A lib dir is anchored to the *invocation* directory before it is forwarded,
/// precisely because this helper re-anchors the child process to the project
/// root: `-L ../libs` typed in `<root>/src` names `<root>/src/../libs`, and
/// forwarding it verbatim would have `infc` read it as `<root>/../libs` instead
/// — failing to link, or silently linking a same-named module that happens to
/// sit at the root-anchored path. Joining onto the invocation directory leaves
/// an absolute dir unchanged. Neither single-file path needs that treatment:
/// single-file `build` and `run` both let `infc` inherit the working directory,
/// so a relative dir already keeps its meaning and is forwarded verbatim.
///
/// The manifest's `[build] wasm-features` is read straight off `ctx` rather than
/// passed in, so `build` and `run` cannot disagree about the instruction level of
/// the module they produce, and it applies in both compile and proof mode — a
/// `.v` that described a different instruction set than the shipped `.wasm` would
/// be worthless. The forward is gated exactly like `--out-dir`, and the resolved
/// set is echoed to stdout.
///
/// After a successful `infc` exit, the optional `[build.wasm-opt]` post-build
/// optimization is applied to `<root>/out/main.wasm` (see
/// [`crate::commands::wasm_opt::post_build_optimize`]). `no_wasm_opt` (the
/// `--no-wasm-opt` flag) suppresses it, as do proof/`-v` builds; when no
/// `[build.wasm-opt]` table is present it is a no-op.
///
/// ## Errors
///
/// Returns an error if:
/// - The entry point `<root>/src/main.inf` does not exist
/// - infc compiler cannot be found
/// - infc reports a *major* ABI version mismatch (hard error with remediation)
/// - `out_dir` is requested but the resolved `infc` does not support `--out-dir`
/// - the manifest names a `target` the resolved `infc` cannot build for
/// - the manifest requests `wasm-features` the resolved `infc` cannot honor
/// - the manifest chooses a `bounds-checks` policy the resolved `infc` cannot
///   honor
/// - the manifest declares a `[memory]` table the resolved `infc` cannot honor
/// - the manifest asks to adopt external specifications on a proof-artifact
///   build and the resolved `infc` cannot honor the request
/// - the manifest declares a `[host-imports]` table and the resolved `infc`
///   cannot honor it
/// - a `[wasm-dependencies]` key is not a well-formed logical module name, or its
///   first segment is the reserved `host`
/// - a resolved `[wasm-dependencies]` path is not valid UTF-8
/// - lib dirs were passed and the current working directory cannot be determined
/// - infc exits with non-zero code (as `InfsError::ProcessExitCode`)
/// - post-build optimization is active and fails (missing/invalid artifact,
///   `wasm-opt` resolution, or the optimization itself)
pub(crate) fn run_project_build(
    ctx: &ProjectContext,
    generate_v_output: bool,
    mode: Option<BuildMode>,
    out_dir: Option<&Path>,
    wasm_lib_dirs: &[PathBuf],
    no_wasm_opt: bool,
) -> Result<()> {
    if !ctx.entry_point.is_file() {
        bail!(
            "Missing entry point: expected `{}`. Project mode compiles \
             `src/main.inf` by convention; create it, or pass a source file \
             path (`infs build path/to/file.inf`).",
            ctx.entry_point.display()
        );
    }

    let (infc_path, infc_source) = find_infc_with_source()?;
    let compat = probe_compiler_compatibility(&infc_path, infc_source)?;

    let entry_relative = ProjectContext::entry_relative();

    let mut cmd = Command::new(&infc_path);
    cmd.current_dir(&ctx.root).arg(&entry_relative);

    if generate_v_output {
        cmd.arg("-v");
    }

    // Forward only what the caller resolved (see module docs).
    if let Some(mode) = mode {
        cmd.arg("--mode").arg(mode_flag(mode));
    }

    // Forward `--out-dir` only to an infc known to support it; never blind.
    if let Some(dir) = out_dir {
        if !compat.supports_out_dir() {
            bail!(
                "the resolved infc does not support `--out-dir` (requires infc \
                 ABI ≥ 1.1); update the toolchain or remove `[verification] \
                 output-dir` from Inference.toml."
            );
        }
        cmd.arg("--out-dir").arg(dir);
    }

    if !wasm_lib_dirs.is_empty() {
        let cwd =
            std::env::current_dir().context("Failed to determine the current working directory")?;
        for dir in wasm_lib_dirs {
            cmd.arg("--wasm-lib-dir").arg(cwd.join(dir));
        }
    }

    for (name, path) in ctx.manifest.resolved_wasm_dependencies(&ctx.root)? {
        cmd.arg("--wasm-dep")
            .arg(format_wasm_dep_arg(&name, &path)?);
    }

    let manifest_path = ctx.root.join(MANIFEST_FILE_NAME);
    let target = ctx.manifest.build.resolved_target()?;
    forward_target(&mut cmd, compat, target, Some(&manifest_path))?;
    let features = ctx.manifest.build.resolved_wasm_features()?;
    forward_wasm_features(&mut cmd, compat, &features, Some(&manifest_path))?;
    let bounds_checks = ctx.manifest.build.resolved_bounds_checks()?;
    forward_bounds_checks(&mut cmd, compat, bounds_checks, Some(&manifest_path))?;
    forward_memory_layout(&mut cmd, compat, &ctx.manifest.memory, Some(&manifest_path))?;
    forward_adopt_external_specs(
        &mut cmd,
        compat,
        &ctx.manifest.verification,
        generate_v_output,
        mode,
        Some(&manifest_path),
    )?;
    forward_host_imports(
        &mut cmd,
        compat,
        ctx.manifest.host_imports.as_ref(),
        Some(&manifest_path),
    )?;

    let status = cmd
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .with_context(|| format!("Failed to execute infc at {}", infc_path.display()))?;

    if status.success() {
        crate::commands::wasm_opt::post_build_optimize(ctx, generate_v_output, mode, no_wasm_opt)?;
        Ok(())
    } else {
        let code = status.code().unwrap_or(1);
        Err(InfsError::process_exit_code(code).into())
    }
}

/// Maps a [`BuildMode`] to the `infc --mode` flag value.
///
/// Shared by the project path and the single-file path in
/// [`crate::commands::build`].
pub(crate) fn mode_flag(mode: BuildMode) -> &'static str {
    match mode {
        BuildMode::Proof => "proof",
        BuildMode::Compile => "compile",
    }
}

/// The capability of a resolved `infc`, as established by the handshake.
///
/// Distinguishes *tolerated* drift (which the handshake only warns about) from
/// *actively used* features such as `--out-dir`, which must only be sent to an
/// `infc` known to support them. `commit_matched` is the strongest signal — the
/// binaries were built from the same tree — and short-circuits the ABI probe
/// entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompilerCompat {
    /// `infc --commit-hash` matched `infs`'s build commit.
    pub commit_matched: bool,

    /// The probed `(major, minor)` ABI, or `None` if the binary does not
    /// understand `--abi-version` (old/unknown).
    pub abi: Option<(u32, u32)>,
}

impl CompilerCompat {
    /// Whether the resolved `infc` is known to support the additive `--out-dir`
    /// flag: either it is the same build (`commit_matched`) or it advertises an
    /// ABI minor ≥ 1 within the supported major. An unknown/old ABI is treated
    /// as unsupported.
    pub fn supports_out_dir(self) -> bool {
        self.supports_abi_minor(1)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--wasm-features` flag, which landed at ABI minor 2.
    ///
    /// The conservative reading matters more here than for `--out-dir`: an `infc`
    /// that predates the flag cannot honor an instruction-set request, and
    /// nothing in the ABI lets it say so. Refusing to build beats shipping a
    /// module at an instruction level the manifest did not ask for.
    pub fn supports_wasm_features(self) -> bool {
        self.supports_abi_minor(2)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--memory-pages` / `--stack-size` flags, which landed together at ABI
    /// minor 3.
    ///
    /// One predicate covers both flags because they are one capability: a layout
    /// is the pair of numbers, they shipped in the same minor, and no request
    /// forwards one without the gate having cleared the other. Splitting them
    /// would name the same minor twice with nothing to distinguish the two.
    ///
    /// The conservative reading is the same as for `--wasm-features`: an `infc`
    /// that predates the flags cannot honor a layout request, and refusing to
    /// build beats emitting a module whose memory is not the one the manifest
    /// asked for.
    pub fn supports_memory_layout(self) -> bool {
        self.supports_abi_minor(3)
    }

    /// Whether the resolved `infc` is known to be able to build for `target`.
    ///
    /// The one capability keyed on a value rather than on a flag: `--target`
    /// itself landed at one minor, but each name in the vocabulary became
    /// requestable at its own, and asking about the flag would answer the wrong
    /// question. An `infc` that parses `--target` but predates a name would
    /// accept the flag and emit a module for the default runtime — a wrong
    /// artifact rather than a refusal — so the gate consults
    /// [`TargetName::abi_minor`] for the name actually being forwarded.
    ///
    /// [`TargetName::DEFAULT`] is never forwarded, so its minor is never the
    /// question in practice; it answers truthfully anyway.
    pub fn supports_target(self, target: TargetName) -> bool {
        self.supports_abi_minor(target.abi_minor())
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--adopt-external-specs` flag, which landed at ABI minor 4.
    ///
    /// The conservative reading matters here because a dropped flag leaves
    /// nothing to find afterwards. An `infc` that predates the flag cannot carry
    /// a library's obligations and cannot say it did not, and the difference is
    /// which theorems the `.v` states — a missing one looks exactly like a proof
    /// artifact that was never asked for the obligation. Refusing to build beats
    /// writing a proof artifact whose contents are not the ones the manifest
    /// asked for.
    pub fn supports_adopt_external_specs(self) -> bool {
        self.supports_abi_minor(4)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--host-imports` flag, which landed at ABI minor 8.
    ///
    /// Like `--adopt-external-specs`, a dropped flag leaves nothing to find
    /// afterwards; here not even the artifact differs. An `infc` that predates
    /// the flag accepts a program's host imports without asking any policy, and
    /// the artifact it writes is byte for byte the one a policed build would have
    /// written — so a build whose allowlist silently never ran is
    /// indistinguishable from one it admitted, except for a qualifier on a log
    /// line only a program with host imports prints. That is why an unhonorable
    /// allowlist refuses the build rather than degrading it to an unpoliced one.
    pub fn supports_host_import_allowlist(self) -> bool {
        self.supports_abi_minor(8)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--bounds-checks` flag, which landed at ABI minor 9.
    ///
    /// A dropped forward here errs on the side of safety — the build keeps
    /// every guard the project asked to omit — but still ships a module other
    /// than the one the manifest describes, so an unhonorable request refuses
    /// the build rather than degrading it.
    pub fn supports_bounds_checks(self) -> bool {
        self.supports_abi_minor(9)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--max-memory-pages` flag, which landed at ABI minor 10.
    ///
    /// Separate from [`Self::supports_memory_layout`] because the flag landed
    /// seven minors after the other two memory flags: a project that sets only
    /// `pages` or `stack-size` must keep building against a minor-3 `infc`, and
    /// folding the maximum into that predicate would raise its floor to 10.
    /// A dropped forward would build a fixed memory where the manifest asked for
    /// a growable one, which nothing reports until something tries to grow it,
    /// so an unhonorable request refuses the build rather than degrading it.
    pub fn supports_max_memory_pages(self) -> bool {
        self.supports_abi_minor(10)
    }

    /// Whether the resolved `infc` is known to support the additive
    /// `--import-memory` flag, which landed at ABI minor 11.
    ///
    /// Separate from [`Self::supports_memory_layout`] and
    /// [`Self::supports_max_memory_pages`] because each flag names its own
    /// minor: a project that sets only the numbers must keep building against
    /// the `infc` those need. A dropped forward would build a module that
    /// defines its own memory. An embedder that resolves imports by name still
    /// instantiates it against a host that supplies `env.memory`, and the
    /// module then computes on a different memory than its host — nothing
    /// fails, and nothing the host writes reaches the program — so an
    /// unhonorable request refuses the build rather than degrading it.
    pub fn supports_import_memory(self) -> bool {
        self.supports_abi_minor(11)
    }

    /// Whether the resolved `infc` is known to have the additive feature
    /// introduced at `minor`: either it is the same build (`commit_matched`, the
    /// strongest signal) or it advertises at least that minor within the
    /// supported major. An unknown/old ABI is treated as unsupported.
    ///
    /// One predicate per flag is deliberate rather than a single "minimum minor"
    /// accessor: each capability names the minor its flag landed at exactly once,
    /// so a caller cannot accidentally gate a newer flag on an older floor.
    fn supports_abi_minor(self, minor: u32) -> bool {
        if self.commit_matched {
            return true;
        }
        matches!(self.abi, Some((major, advertised)) if major == COMPILER_ABI_MAJOR && advertised >= minor)
    }
}

/// Appends `--target <name>` to `cmd` when the project named a non-default
/// target, after confirming the resolved `infc` can build for it, and echoes the
/// target to stdout.
///
/// Every path that spawns `infc` on behalf of a project routes through here, for
/// the reason [`forward_wasm_features`] exists once: a project must produce an
/// artifact for the same runtime whether it was built, run, or built from a bare
/// source path.
///
/// [`TargetName::DEFAULT`] is deliberately not forwarded. `infc` resolves an
/// absent flag to the same name, so the flag would change nothing about the
/// artifact — and forwarding it would put a minor-5 floor under every project
/// that never asked for a target, refusing to build against an `infc` the
/// project needs nothing from.
///
/// The gate is on the *name*, not on the flag: see
/// [`CompilerCompat::supports_target`].
///
/// The refusal ends with the target's own
/// [`TargetName::unforwarded_consequence`]. Without it the message is version
/// arithmetic and reads as pedantry — the obvious response to "your compiler is
/// too old for this name" is to drop the name, which is the one thing the gate
/// exists to prevent, and what dropping it costs differs per target and is
/// inferable from nothing else in the sentence.
///
/// `manifest_path` names the file the remediation tells the user to edit, which
/// matters as soon as a walk was involved: single-file mode may have found a
/// manifest several directories up. `None` can only accompany the default target
/// — a target can only have been requested by some manifest — and the fallback
/// keeps the message well-formed regardless.
///
/// # Errors
///
/// Returns a remediation-bearing error when a non-default target was named and
/// the resolved `infc` predates it. The flag is never emitted blind.
pub(crate) fn forward_target(
    cmd: &mut Command,
    compat: CompilerCompat,
    target: TargetName,
    manifest_path: Option<&Path>,
) -> Result<()> {
    if target == TargetName::DEFAULT {
        return Ok(());
    }
    if !compat.supports_target(target) {
        let manifest = manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        );
        let minor = target.abi_minor();
        let consequence = target
            .unforwarded_consequence()
            .map_or_else(String::new, |clause| format!(" {clause}"));
        bail!(
            "the resolved infc cannot build for the `{}` target (requires infc \
             ABI ≥ {COMPILER_ABI_MAJOR}.{minor}); update the toolchain or remove \
             `[build] target` from {manifest}.{consequence}",
            target.as_str()
        );
    }
    println!("target: {}", target.as_str());
    cmd.arg("--target").arg(target.as_str());
    Ok(())
}

/// Appends `--wasm-features <list>` to `cmd` when `features` is non-empty, after
/// confirming the resolved `infc` can honor the request, and echoes the resolved
/// set to stdout.
///
/// Every path that spawns `infc` on behalf of a project routes through here:
/// project `build`/`run`, and both single-file paths. The remediation message and
/// the echo format are user-visible contract text, so they exist once.
///
/// The empty check lives inside rather than at the call sites so no caller can
/// emit a bare `--wasm-features ""`, which the flag's comma-splitting would read
/// as a single empty feature name and reject.
///
/// `manifest_path` names the file the remediation tells the user to edit, which
/// matters as soon as a walk was involved: single-file mode may have found a
/// manifest several directories up. `None` can only accompany an empty request —
/// a feature can only have been requested by some manifest — and the fallback
/// keeps the message well-formed regardless.
///
/// # Errors
///
/// Returns a remediation-bearing error when `features` is non-empty and the
/// resolved `infc` predates the flag. The flag is never emitted blind.
pub(crate) fn forward_wasm_features(
    cmd: &mut Command,
    compat: CompilerCompat,
    features: &[WasmFeatureName],
    manifest_path: Option<&Path>,
) -> Result<()> {
    if features.is_empty() {
        return Ok(());
    }
    if !compat.supports_wasm_features() {
        let manifest = manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        );
        bail!(
            "the resolved infc does not support `--wasm-features` (requires \
             infc ABI ≥ 1.2); update the toolchain or remove `[build] \
             wasm-features` from {manifest}."
        );
    }
    let list = render_feature_list(features);
    println!("wasm-features: {list}");
    cmd.arg("--wasm-features").arg(list);
    Ok(())
}

/// Appends `--bounds-checks <policy>` to `cmd` when the project chose a policy
/// other than the default, after confirming the resolved `infc` can honor it,
/// and echoes the policy to stdout.
///
/// Every path that spawns `infc` on behalf of a project routes through here, for
/// the reason [`forward_wasm_features`] exists once: a project must get the same
/// guards whether it was built, run, or built from a bare source path.
///
/// [`BoundsChecks::DEFAULT`] is deliberately not forwarded, for the reason
/// [`forward_target`] gives: `infc` resolves an absent flag to the same policy,
/// and forwarding it would put a minor-9 floor under every project that never
/// chose one.
///
/// `manifest_path` names the file the remediation tells the user to edit; `None`
/// can only accompany the default policy, which is never forwarded.
///
/// # Errors
///
/// Returns a remediation-bearing error when a non-default policy was chosen and
/// the resolved `infc` predates the flag. The flag is never emitted blind.
pub(crate) fn forward_bounds_checks(
    cmd: &mut Command,
    compat: CompilerCompat,
    policy: BoundsChecks,
    manifest_path: Option<&Path>,
) -> Result<()> {
    if policy == BoundsChecks::DEFAULT {
        return Ok(());
    }
    if !compat.supports_bounds_checks() {
        let manifest = manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        );
        bail!(
            "the resolved infc does not support `--bounds-checks` (requires infc ABI ≥ \
             {COMPILER_ABI_MAJOR}.9); update the toolchain or remove `[build] bounds-checks` \
             from {manifest}. Removing it builds a module that keeps every bounds guard the \
             project asked to omit."
        );
    }
    println!("bounds-checks: {}", policy.as_str());
    cmd.arg("--bounds-checks").arg(policy.as_str());
    Ok(())
}

/// Appends `--memory-pages` / `--max-memory-pages` / `--stack-size` /
/// `--import-memory` to `cmd` for the keys the project actually declared, after
/// confirming the resolved `infc` can honor them, and echoes the resolved layout
/// to stdout.
///
/// Every path that spawns `infc` on behalf of a project routes through here, for
/// the same reason [`forward_wasm_features`] exists once: a project must get the
/// same memory whether it was built, run, or built from a bare source path.
///
/// Only the declared keys are forwarded. Sending the resolved layout instead
/// would be simpler and wrong: a project with no `[memory]` table would forward
/// the defaults, which turns every build into a layout request and refuses to
/// build against an `infc` that the project never needed anything from. What is
/// forwarded is therefore the request, not its resolution — and since `infc`
/// fills an omitted flag from the same default, the layout it resolves is the one
/// echoed here. Each key is gated on the minor its own flag landed at, for the
/// same reason: `max-pages` asks for minor 10 and `import = true` for minor 11,
/// and a project that does not set them must not be held to those floors.
/// `import = false` is no request at all, so it forwards nothing and gates
/// nothing; `import = true` is forwarded as the bare `--import-memory`, after the
/// numeric flags.
///
/// The declared-nothing check lives inside rather than at the call sites so no
/// caller can reach the ABI gate on behalf of a project that asked for nothing.
///
/// `manifest_path` names the file the remediation tells the user to edit, which
/// matters as soon as a walk was involved: single-file mode may have found a
/// manifest several directories up. `None` can only accompany an empty request —
/// a memory can only have been requested by some manifest — and the fallback
/// keeps the message well-formed regardless.
///
/// # Errors
///
/// Returns the layout diagnostic when the declared keys do not describe a usable
/// memory, or a remediation-bearing error when they do and the resolved `infc`
/// predates a flag they need. No flag is ever emitted blind.
pub(crate) fn forward_memory_layout(
    cmd: &mut Command,
    compat: CompilerCompat,
    memory: &MemoryConfig,
    manifest_path: Option<&Path>,
) -> Result<()> {
    if memory.is_default() {
        return Ok(());
    }
    let layout = memory.resolved_layout()?;
    let manifest = || {
        manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        )
    };
    if (memory.pages.is_some() || memory.stack_size.is_some()) && !compat.supports_memory_layout()
    {
        bail!(
            "the resolved infc does not support `--memory-pages` / `--stack-size` \
             (requires infc ABI ≥ 1.3); update the toolchain or remove the \
             `[memory]` table from {}.",
            manifest()
        );
    }
    if memory.max_pages.is_some() && !compat.supports_max_memory_pages() {
        bail!(
            "the resolved infc does not support `--max-memory-pages` (requires infc \
             ABI ≥ 1.10); update the toolchain or remove `max-pages` from the \
             `[memory]` table of {}.",
            manifest()
        );
    }
    if memory.import && !compat.supports_import_memory() {
        bail!(
            "the resolved infc does not support `--import-memory` (requires infc \
             ABI ≥ 1.11); update the toolchain or remove `import` from the \
             `[memory]` table of {}.",
            manifest()
        );
    }
    println!("memory: {}", layout_echo(layout));
    if let Some(pages) = memory.pages {
        cmd.arg("--memory-pages").arg(pages.to_string());
    }
    if let Some(max_pages) = memory.max_pages {
        cmd.arg("--max-memory-pages").arg(max_pages.to_string());
    }
    if let Some(stack_size) = memory.stack_size {
        cmd.arg("--stack-size").arg(stack_size.to_string());
    }
    if memory.import {
        cmd.arg("--import-memory");
    }
    Ok(())
}

/// The layout [`forward_memory_layout`] echoes, after its `memory: ` prefix.
///
/// A defined memory reads `2 page(s), 32768-byte stack`, or `2 page(s)
/// growable to 8, 32768-byte stack`, and leaves a fixed memory's maximum
/// unsaid: only the module constructs that memory, and its maximum is its
/// size. An imported one states the maximum in both forms and closes with the
/// name it is imported under — `2 page(s), maximum 2, 32768-byte stack,
/// imported from env.memory` — because the host constructs it, and a host
/// memory with no maximum, or a larger one, does not match the import.
///
/// A `stack-size` the project set is stated as the stack: the compiler never
/// shrinks one. A default stack is stated as an upper bound, `default stack of
/// up to 65536 bytes`, because this runs before the program is compiled: the
/// layout holds no static data yet, and a default stack gives up whatever part
/// of itself the program's constant data needs when the memory has no other
/// room for it (`MemoryLayout::with_static_data`). One page with 16 bytes of
/// module constants has a 65520-byte stack, so printing `65536-byte stack`
/// there stated a stack the artifact does not have (#549).
fn layout_echo(layout: MemoryLayout) -> String {
    let (pages, max_pages) = (layout.pages(), layout.max_pages());
    let size = if layout.is_growable() {
        format!("{pages} page(s) growable to {max_pages}")
    } else if layout.is_imported() {
        format!("{pages} page(s), maximum {max_pages}")
    } else {
        format!("{pages} page(s)")
    };
    let stack_size = layout.stack_size();
    let stack = if layout.is_stack_requested() {
        format!("{stack_size}-byte stack")
    } else {
        format!("default stack of up to {stack_size} bytes")
    };
    if layout.is_imported() {
        let (module, field) = (MemoryImport::MODULE, MemoryImport::FIELD);
        format!("{size}, {stack}, imported from {module}.{field}")
    } else {
        format!("{size}, {stack}")
    }
}

/// Appends `--adopt-external-specs` to `cmd` when the project asked for it and
/// the command line being built asks `infc` for a proof artifact in a mode that
/// can carry one, after confirming the resolved `infc` can honor the request,
/// and echoes the decision to stdout.
///
/// The gate reads the two arguments `infs` itself forwards, which is the only
/// thing `infs` knows about the build: the flag goes on when `-v` or `--mode
/// proof` is on the command line, and never when `--mode compile` is. Those two
/// clauses are not redundant. `-v` alone leaves the mode to `infc`, which
/// resolves it to proof; an explicit `--mode compile -v` is a supported
/// spelling that writes a `.v` for the executable module, and `infc` refuses
/// `--adopt-external-specs` on it outright — so forwarding there would turn a
/// manifest key into a hard build failure for a command line the user is
/// entitled to run.
///
/// Withholding it is the right answer rather than a concession: a compile-mode
/// build strips the program's own specification functions and emits no
/// verification section, so there is nothing for a library's adopted
/// obligations to join. The request is echoed as *not applied* whenever a `.v`
/// is being written, because that is the build whose theorems the key asked to
/// change, and the link's own dropped-obligations warning on it ends by
/// prescribing the very key the project already set.
///
/// It deliberately keys on the wider signal than `[verification] output-dir`
/// does, and the difference is not an inconsistency. Forwarding `--out-dir`
/// under `-v`-alone would relocate `out/main.wasm` for every existing project —
/// a change to where artifacts land — which is why `resolve_out_dir` refuses to.
/// Forwarding this changes only which theorems the `.v` states, which is
/// precisely what the key asked for, and withholding it is invisible in the
/// output.
///
/// The mode test lives inside rather than at the call site so no caller can
/// forward a proof-only flag onto a compile-mode command line: a project that
/// sets the key must still be able to run a plain `infs build`, and every
/// spelling of a compile-mode one.
///
/// # Errors
///
/// Returns a remediation-bearing error when the project asked for adoption on a
/// proof-artifact build and the resolved `infc` predates the flag. The flag is
/// never emitted blind.
pub(crate) fn forward_adopt_external_specs(
    cmd: &mut Command,
    compat: CompilerCompat,
    verification: &VerificationConfig,
    generate_v_output: bool,
    mode: Option<BuildMode>,
    manifest_path: Option<&Path>,
) -> Result<()> {
    if !verification.adopt_external_specs {
        return Ok(());
    }
    if mode == Some(BuildMode::Compile) {
        if generate_v_output {
            println!("external-spec adoption: not applied to a compile-mode build");
        }
        return Ok(());
    }
    if !generate_v_output && mode != Some(BuildMode::Proof) {
        return Ok(());
    }
    if !compat.supports_adopt_external_specs() {
        let manifest = manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        );
        bail!(
            "the resolved infc does not support `--adopt-external-specs` \
             (requires infc ABI ≥ 1.4); update the toolchain or remove \
             `adopt-external-specs` from the `[verification]` table in {manifest}."
        );
    }
    println!("external-spec adoption: on");
    cmd.arg("--adopt-external-specs");
    Ok(())
}

/// Appends `--host-imports=<list>` to `cmd` when the project declares a
/// `[host-imports]` table, after confirming the resolved `infc` can honor it,
/// and echoes the allowlist to stdout.
///
/// Every path that spawns `infc` on behalf of a project routes through here, for
/// the reason [`forward_wasm_features`] exists once: a project's policy must be
/// the same whether it was built, run, or built from a bare source path.
///
/// `None` — no table — forwards nothing and prints nothing, which is the absent
/// policy `infc` applies to an omitted flag. A declared-empty table forwards
/// exactly `--host-imports=`, the policy that admits no host function; it is the
/// state a caller is most tempted to skip as "nothing to send", and skipping it
/// would turn the strictest policy into none.
///
/// The flag goes on the command line as *one* argument containing the `=`, where
/// every other value-carrying flag travels as two (`--wasm-features <list>`,
/// `--target <name>`, …): `infc` declares it with `require_equals`, so the empty
/// policy is spellable at all and a bare `--host-imports` cannot swallow the
/// source path, and it refuses the flag and its value as two entries. The pairs
/// are sorted by module and then by field and joined by `,` with no spaces, so
/// the argument, and the echo, are a property of the policy rather than of the
/// order the manifest listed it in.
///
/// The echo — `host-imports allowlist: env.clock_ms, fprime_core.command`, or
/// `… empty (no host function admitted)` for the empty policy — is what lets a
/// build log show that a policy was applied at all. `infc` then prints its own
/// `host imports:` line naming which imports that policy admitted, but only for
/// a program that binds one; the echo is printed for every build the policy
/// governs. The empty policy's echo says what it admits rather than printing
/// `none`, which reads as the absent state — the one `infc` reports as
/// `host imports (no allowlist):` — so the strictest policy there is would look,
/// in a log with no inventory line to correct it, like no policy at all.
///
/// `manifest_path` names the file the remediation tells the user to edit, as it
/// does for the other forwarders.
///
/// # Errors
///
/// Returns a remediation-bearing error when a table is declared and the resolved
/// `infc` predates the flag. The flag is never emitted blind, and never dropped.
pub(crate) fn forward_host_imports(
    cmd: &mut Command,
    compat: CompilerCompat,
    allowlist: Option<&HostImports>,
    manifest_path: Option<&Path>,
) -> Result<()> {
    let Some(allowlist) = allowlist else {
        return Ok(());
    };
    if !compat.supports_host_import_allowlist() {
        let manifest = manifest_path.map_or_else(
            || String::from(MANIFEST_FILE_NAME),
            |path| path.display().to_string(),
        );
        bail!(
            "the resolved infc does not support `--host-imports` (requires infc ABI ≥ \
             1.8); update the toolchain. Removing `[host-imports]` from {manifest} also \
             lets the build run, but with no host-import policy at all. The build is \
             refused rather than run without the flag: an older infc would admit every \
             host import the program binds, and nothing in the artifact would show that \
             the table was never applied."
        );
    }
    let pairs: Vec<String> = allowlist
        .admitted_pairs()
        .into_iter()
        .map(|(module, field)| format!("{module}.{field}"))
        .collect();
    let echoed = if pairs.is_empty() {
        String::from("empty (no host function admitted)")
    } else {
        pairs.join(", ")
    };
    println!("host-imports allowlist: {echoed}");
    cmd.arg(format!("--host-imports={}", pairs.join(",")));
    Ok(())
}

/// The pairing warning owed to a sibling-resolved `infc`, or `None` when
/// there is nothing to report.
///
/// Resolution tier 2 claims an adjacent `infc` is this `infs`'s pair on the
/// strength of adjacency alone. Nothing enforces that claim, so a stale
/// `infc` left behind in a build directory keeps winning silently. Comparing
/// the two build commits is what turns the tier's implicit claim into a
/// checked one.
///
/// Deliberately restricted to [`ResolutionSource::ExecutableSibling`]. For
/// `INFC_PATH`, `PATH`, and the managed toolchain a differing commit is the
/// normal state — a released `infc` is routinely built from a different
/// commit than the `infs` invoking it — so warning there would fire on every
/// build for every end user. Only adjacency asserts pairing, so only
/// adjacency can have that assertion falsified.
///
/// This detects *cross-commit* drift only. Two binaries built from the same
/// commit but different working-tree states report the same hash and are
/// indistinguishable here.
fn sibling_pairing_warning(
    source: ResolutionSource,
    local_commit: &str,
    remote_commit: Option<&str>,
) -> Option<String> {
    if source != ResolutionSource::ExecutableSibling {
        return None;
    }
    // Both build scripts stamp the literal "unknown" when git is unavailable,
    // so an infs built outside a checkout has no commit to compare against.
    // The infc side needs no such guard: `probe_flag` already maps "unknown"
    // and empty output to `None`.
    if local_commit == "unknown" {
        return None;
    }
    let remote = remote_commit?;
    if remote == local_commit {
        return None;
    }
    Some(format!(
        "warning: the infc beside infs is from a different build (infs \
         {local_commit}, infc {remote}); adjacent binaries are assumed to be \
         built together. Rebuild the workspace, or set INFC_PATH to pin the \
         compiler you want."
    ))
}

/// Runs the `infc` compatibility handshake and returns its capability.
///
/// Sequence:
/// 1. Query `infc --commit-hash`. If it equals `INFS_GIT_COMMIT`, short-circuit —
///    the two binaries were built from the same source tree and the ABI is
///    guaranteed compatible (`commit_matched = true`).
/// 2. Otherwise, when `source` is the sibling tier, report the build-pairing
///    mismatch ([`sibling_pairing_warning`]). An exact ABI match is silent and
///    the ABI rarely moves, so without this the common case of a stale
///    neighbour says nothing at all.
/// 3. Query `infc --abi-version` and compare against the major/minor constants
///    from `inference-compiler-interface`. Major mismatch is a hard error;
///    minor mismatch is a warning; exact match is silent.
///
/// Old binaries that do not understand the flags (non-zero exit, empty output,
/// or the literal `unknown`) are treated as graceful skips — we neither warn
/// nor error on them, and the returned `abi` is `None`. The resolver's
/// priority order remains the correctness guarantee; this handshake is a
/// safety net against residual drift, and it sees only *cross-commit* drift:
/// two binaries built from one commit with different working trees are
/// identical to it.
///
/// # Errors
///
/// Hard-errors only on a *major* ABI mismatch (with remediation).
pub(crate) fn probe_compiler_compatibility(
    infc_path: &Path,
    source: ResolutionSource,
) -> Result<CompilerCompat> {
    // --commit-hash / --abi-version print and exit 0 immediately; no timeout needed.
    let local_commit = env!("INFS_GIT_COMMIT");
    let remote_commit = probe_flag(infc_path, "--commit-hash");

    if let Some(hash) = &remote_commit
        && hash == local_commit
    {
        return Ok(CompilerCompat {
            commit_matched: true,
            abi: None,
        });
    }

    if let Some(warning) = sibling_pairing_warning(source, local_commit, remote_commit.as_deref()) {
        eprintln!("{warning}");
    }

    let Some(abi_raw) = probe_flag(infc_path, "--abi-version") else {
        return Ok(CompilerCompat {
            commit_matched: false,
            abi: None,
        });
    };

    let Some((infc_major, infc_minor)) = parse_abi_version(&abi_raw) else {
        return Ok(CompilerCompat {
            commit_matched: false,
            abi: None,
        });
    };

    let local_major = COMPILER_ABI_MAJOR;
    let local_minor = COMPILER_ABI_MINOR;

    if infc_major != local_major {
        bail!(
            "infs ABI {local_major}.{local_minor} but infc reported ABI \
             {infc_major}.{infc_minor}; rebuild the workspace or set \
             INFC_PATH to a matching binary."
        );
    }

    match infc_minor.cmp(&local_minor) {
        std::cmp::Ordering::Greater => {
            eprintln!(
                "warning: infc ABI {infc_major}.{infc_minor} is newer than \
                 infs ABI {local_major}.{local_minor}; infs may not \
                 recognize features emitted by infc."
            );
        }
        std::cmp::Ordering::Less => {
            eprintln!(
                "warning: infs ABI {local_major}.{local_minor} is newer \
                 than infc ABI {infc_major}.{infc_minor}; infs may request \
                 features infc does not provide."
            );
        }
        std::cmp::Ordering::Equal => {}
    }

    Ok(CompilerCompat {
        commit_matched: false,
        abi: Some((infc_major, infc_minor)),
    })
}

/// Spawn attempts for [`probe_flag`] when exec reports `ETXTBSY`. Five tries
/// with linear backoff (10–50 ms) comfortably outlast the sub-millisecond
/// fork/exec window that triggers the race.
const PROBE_BUSY_RETRIES: u32 = 5;

/// Runs `<infc_path> <flag>` with stdin/stderr suppressed and returns the
/// trimmed stdout on success. Returns `None` for any failure mode that an old
/// `infc` lacking the flag would produce: an unspawnable binary, non-zero exit,
/// empty stdout, or the literal `unknown`.
///
/// A freshly built `infc` can transiently fail to exec with `ETXTBSY` ("text
/// file busy") while another process still holds a writable handle to it across
/// that process's fork/exec window. The condition clears within milliseconds, so
/// the spawn is retried a few times rather than misread as a missing flag.
fn probe_flag(infc_path: &Path, flag: &str) -> Option<String> {
    let mut attempt = 0;
    let output = loop {
        match Command::new(infc_path)
            .arg(flag)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(output) => break output,
            Err(err)
                if err.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && attempt < PROBE_BUSY_RETRIES =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10 * u64::from(attempt)));
            }
            Err(_) => return None,
        }
    };
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() || value == "unknown" {
        return None;
    }
    Some(value)
}

/// Parses a `"<major>.<minor>"` string into `(major, minor)`. Returns `None`
/// on any parse failure — callers treat that as "skip the ABI check".
fn parse_abi_version(raw: &str) -> Option<(u32, u32)> {
    let (major, minor) = raw.split_once('.')?;
    let major: u32 = major.parse().ok()?;
    let minor: u32 = minor.parse().ok()?;
    Some((major, minor))
}

#[cfg(test)]
mod project_tests {
    use super::*;
    use crate::project::manifest::InferenceToml;

    /// `run_project_build` must fail with a remediation error before doing any
    /// compiler lookup when `src/main.inf` is absent. This is platform
    /// independent — it errors before spawning `infc`.
    #[test]
    fn run_project_build_errors_when_entry_missing() {
        let dir = assert_fs::TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        // Manifest present, but no src/main.inf.
        let ctx = ProjectContext {
            root: root.clone(),
            manifest: InferenceToml::new("demo"),
            entry_point: root.join("src").join("main.inf"),
        };

        let err = run_project_build(&ctx, false, None, None, &[], false).unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("Missing entry point") && msg.contains("main.inf"),
            "expected missing-entry remediation, got: {msg}"
        );
    }

    /// A *directory* named `main.inf` must not satisfy the entry-point guard:
    /// `is_file` rejects it with the same remediation rather than letting `infc`
    /// fail opaquely on a directory argument.
    #[test]
    fn run_project_build_errors_when_entry_is_a_directory() {
        let dir = assert_fs::TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        // Create src/main.inf as a directory, not a file.
        let entry = root.join("src").join("main.inf");
        std::fs::create_dir_all(&entry).unwrap();
        let ctx = ProjectContext {
            root: root.clone(),
            manifest: InferenceToml::new("demo"),
            entry_point: entry,
        };

        let err = run_project_build(&ctx, false, None, None, &[], false).unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("Missing entry point") && msg.contains("main.inf"),
            "a directory at the entry-point path must be rejected, got: {msg}"
        );
    }

    /// `CompilerCompat::supports_out_dir` is the `--out-dir` capability
    /// predicate: commit match OR same-major ABI minor ≥ 1. Unknown/old ABIs are
    /// unsupported. Pure logic — no subprocess needed.
    #[test]
    fn supports_out_dir_capability_matrix() {
        // Commit match alone is sufficient (ABI not even probed).
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_out_dir()
        );

        // Same major, minor >= 1 → supported.
        assert!(
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, 1)),
            }
            .supports_out_dir()
        );
        assert!(
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, 5)),
            }
            .supports_out_dir()
        );

        // Same major, minor 0 → not supported (the flag landed at minor 1).
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, 0)),
            }
            .supports_out_dir()
        );

        // Different major → not supported even at minor >= 1.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 9)),
            }
            .supports_out_dir()
        );

        // Unknown ABI → not supported.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: None,
            }
            .supports_out_dir()
        );
    }

    /// `CompilerCompat::supports_wasm_features` is the same predicate one minor
    /// later: commit match OR same-major ABI minor ≥ 2. In particular a minor-1
    /// `infc` — which supports `--out-dir` — must NOT be sent `--wasm-features`.
    #[test]
    fn supports_wasm_features_capability_matrix() {
        // Commit match alone is sufficient (ABI not even probed).
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_wasm_features(),
            "a same-build infc supports every flag this infs knows"
        );

        // Same major, minor >= 2 → supported.
        for minor in [2, 7] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_wasm_features(),
                "minor {minor} must support --wasm-features"
            );
        }

        // The flag landed at minor 2, so 0 and 1 are both unsupported. Minor 1 is
        // the interesting one: the two capabilities must not be conflated.
        for minor in [0, 1] {
            let compat = CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, minor)),
            };
            assert!(
                !compat.supports_wasm_features(),
                "minor {minor} predates --wasm-features"
            );
        }
        assert!(
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, 1)),
            }
            .supports_out_dir(),
            "minor 1 still supports --out-dir; only the newer flag is gated out"
        );

        // Different major → not supported even at a high minor.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 9)),
            }
            .supports_wasm_features(),
            "a foreign major is incompatible regardless of its minor"
        );

        // Unknown ABI → not supported.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: None,
            }
            .supports_wasm_features(),
            "an infc that cannot report its ABI must not be sent the flag"
        );
    }

    /// The arguments accumulated on `cmd`, as owned strings.
    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    /// `--bounds-checks` landed at minor 9: a minor-8 `infc` — the newest before
    /// it — must not be sent the flag, and a same-build one always may.
    #[test]
    fn supports_bounds_checks_capability_matrix() {
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_bounds_checks()
        );
        for minor in [9, 12] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_bounds_checks(),
                "minor {minor} must support --bounds-checks"
            );
        }
        for minor in [0, 8] {
            assert!(
                !CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_bounds_checks(),
                "minor {minor} predates --bounds-checks"
            );
        }
    }

    /// The default policy is never forwarded, so a project that never chose
    /// one asks nothing of an older `infc`.
    #[test]
    fn forward_bounds_checks_appends_nothing_for_the_default_policy() {
        let mut cmd = Command::new("infc");
        let predates_the_flag = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 8)),
        };
        forward_bounds_checks(&mut cmd, predates_the_flag, BoundsChecks::All, None)
            .expect("the default policy asks nothing of the compiler");
        assert!(args_of(&cmd).is_empty());
    }

    #[test]
    fn forward_bounds_checks_appends_the_chosen_policy() {
        let mut cmd = Command::new("infc");
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        forward_bounds_checks(&mut cmd, same_build, BoundsChecks::OmitProven, None)
            .expect("a same-build infc supports the flag");
        assert_eq!(args_of(&cmd), ["--bounds-checks", "omit-proven"]);
    }

    /// The gate refuses rather than drops the flag, names both remediations and
    /// the manifest to edit, and says what removing the key would build.
    #[test]
    fn forward_bounds_checks_refuses_an_infc_that_predates_the_flag() {
        let mut cmd = Command::new("infc");
        let minor_eight = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 8)),
        };
        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        let err = forward_bounds_checks(
            &mut cmd,
            minor_eight,
            BoundsChecks::OmitProven,
            Some(&manifest),
        )
        .expect_err("ABI minor 8 predates --bounds-checks");
        let msg = err.to_string();
        assert!(
            msg.contains("--bounds-checks") && msg.contains("1.9"),
            "{msg}"
        );
        assert!(
            msg.contains("update the toolchain") && msg.contains("[build] bounds-checks"),
            "{msg}"
        );
        assert!(msg.contains(&manifest.display().to_string()), "{msg}");
        assert!(msg.contains("keeps every bounds guard"), "{msg}");
        assert!(args_of(&cmd).is_empty(), "nothing is forwarded blind");
    }

    /// An empty request appends nothing — and specifically not a bare
    /// `--wasm-features ""`, which the flag's comma-splitting would read as a
    /// single empty feature name and reject. The guard is inside the forwarder so
    /// no call site can get this wrong; an old `infc` is irrelevant when nothing
    /// is being requested of it.
    #[test]
    fn forward_wasm_features_appends_nothing_for_an_empty_request() {
        let mut cmd = Command::new("infc");
        let predates_the_flag = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 0)),
        };
        forward_wasm_features(&mut cmd, predates_the_flag, &[], None)
            .expect("an empty request asks nothing of the compiler");
        assert!(
            args_of(&cmd).is_empty(),
            "an empty request must not put a flag on the command"
        );
    }

    #[test]
    fn forward_wasm_features_appends_the_canonical_rendering() {
        let mut cmd = Command::new("infc");
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        forward_wasm_features(&mut cmd, same_build, &[WasmFeatureName::BulkMemory], None)
            .expect("a same-build infc supports the flag");
        assert_eq!(args_of(&cmd), ["--wasm-features", "bulk-memory"]);
    }

    /// The gate refuses rather than forwards, and leaves the command untouched so
    /// a caller that mishandled the error could not still spawn with the flag.
    #[test]
    fn forward_wasm_features_refuses_an_infc_that_predates_the_flag() {
        let mut cmd = Command::new("infc");
        let minor_one = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 1)),
        };
        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        let err = forward_wasm_features(
            &mut cmd,
            minor_one,
            &[WasmFeatureName::BulkMemory],
            Some(&manifest),
        )
        .expect_err("ABI minor 1 predates --wasm-features");
        let msg = err.to_string();
        assert!(
            msg.contains("--wasm-features") && msg.contains("1.2"),
            "the error must name the flag and the required ABI, got: {msg}"
        );
        assert!(
            msg.contains("update the toolchain") && msg.contains("[build] wasm-features"),
            "the error must offer both remediations, got: {msg}"
        );
        assert!(
            msg.contains(&manifest.display().to_string()),
            "the error must name which manifest to edit — single-file mode may \
             have found one several directories up; got: {msg}"
        );
        assert!(
            args_of(&cmd).is_empty(),
            "a refused request must leave no flag on the command"
        );
    }

    // Memory layout forwarding ---

    #[test]
    fn supports_memory_layout_capability_matrix() {
        // Commit match alone is sufficient (ABI not even probed).
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_memory_layout(),
            "a same-build infc supports every flag this infs knows"
        );

        // Same major, minor >= 3 → supported.
        for minor in [3, 9] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_memory_layout(),
                "minor {minor} must support the memory flags"
            );
        }

        // The flags landed at minor 3, so 0..=2 are unsupported. Minor 2 is the
        // interesting one: the capabilities must not be conflated.
        for minor in [0, 1, 2] {
            assert!(
                !CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_memory_layout(),
                "minor {minor} predates the memory flags"
            );
        }
        let minor_two = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 2)),
        };
        assert!(
            minor_two.supports_wasm_features() && minor_two.supports_out_dir(),
            "minor 2 still supports the older flags; only the newer pair is gated out"
        );

        // Different major → not supported even at a high minor.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 9)),
            }
            .supports_memory_layout(),
            "a foreign major is incompatible regardless of its minor"
        );

        // Unknown ABI → not supported.
        assert!(
            !CompilerCompat {
                commit_matched: false,
                abi: None,
            }
            .supports_memory_layout(),
            "an infc that cannot report its ABI must not be sent the flags"
        );
    }

    /// A project that declared no `[memory]` table forwards nothing, and so never
    /// reaches the ABI gate. This is what keeps every existing project buildable
    /// against an older `infc`: without it, adding the table to the schema would
    /// have turned every build into a layout request.
    #[test]
    fn forward_memory_layout_appends_nothing_when_nothing_was_declared() {
        let mut cmd = Command::new("infc");
        let predates_the_flags = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 0)),
        };
        forward_memory_layout(&mut cmd, predates_the_flags, &MemoryConfig::default(), None)
            .expect("an undeclared memory asks nothing of the compiler");
        assert!(
            args_of(&cmd).is_empty(),
            "an undeclared memory must not put a flag on the command"
        );
    }

    /// Only the declared keys are forwarded. Sending the resolved layout would
    /// send both flags always, which is the same mistake as forwarding defaults
    /// for a project that declared nothing — one step smaller.
    #[test]
    fn forward_memory_layout_appends_only_the_declared_keys() {
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };

        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            same_build,
            &MemoryConfig {
                pages: Some(4),
                max_pages: None,
                stack_size: None,
                import: false,
            },
            None,
        )
        .expect("a same-build infc supports the flags");
        assert_eq!(args_of(&cmd), ["--memory-pages", "4"]);

        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            same_build,
            &MemoryConfig {
                pages: None,
                max_pages: None,
                stack_size: Some(32_768),
                import: false,
            },
            None,
        )
        .expect("a same-build infc supports the flags");
        assert_eq!(args_of(&cmd), ["--stack-size", "32768"]);

        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            same_build,
            &MemoryConfig {
                pages: Some(2),
                max_pages: None,
                stack_size: Some(32_768),
                import: false,
            },
            None,
        )
        .expect("a same-build infc supports the flags");
        assert_eq!(
            args_of(&cmd),
            ["--memory-pages", "2", "--stack-size", "32768"]
        );
    }

    /// The gate refuses rather than forwards, and leaves the command untouched so
    /// a caller that mishandled the error could not still spawn with the flags.
    #[test]
    fn forward_memory_layout_refuses_an_infc_that_predates_the_flags() {
        let mut cmd = Command::new("infc");
        let minor_two = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 2)),
        };
        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        let err = forward_memory_layout(
            &mut cmd,
            minor_two,
            &MemoryConfig {
                pages: Some(2),
                max_pages: None,
                stack_size: None,
                import: false,
            },
            Some(&manifest),
        )
        .expect_err("ABI minor 2 predates the memory flags");
        let msg = err.to_string();
        assert!(
            msg.contains("--memory-pages") && msg.contains("--stack-size") && msg.contains("1.3"),
            "the error must name both flags and the required ABI, got: {msg}"
        );
        assert!(
            msg.contains("update the toolchain") && msg.contains("[memory]"),
            "the error must offer both remediations, got: {msg}"
        );
        assert!(
            msg.contains(&manifest.display().to_string()),
            "the error must name which manifest to edit — single-file mode may \
             have found one several directories up; got: {msg}"
        );
        assert!(
            args_of(&cmd).is_empty(),
            "a refused request must leave no flag on the command"
        );
    }

    /// A project that asked for adoption on a command line `infc` would not
    /// resolve to a proof build forwards nothing, and never reaches the ABI
    /// gate.
    ///
    /// This is what keeps `infs build` and `infs run` usable on a project that
    /// set the key: `infc` refuses the flag outright on a compile-mode command
    /// line, so forwarding it unconditionally would make the key break every
    /// non-proof build of the project that declared it.
    ///
    /// `--mode compile -v` is the cell that makes the two clauses of the gate
    /// separately load-bearing. It *is* a proof-artifact request — `infs` puts
    /// `-v` on the command line — and it is still not a proof build, so a gate
    /// that read only `generate_v_output` would hand `infc` a flag it rejects
    /// and turn a manifest key into a failed build.
    #[test]
    fn forward_adopt_external_specs_appends_nothing_without_a_proof_request() {
        let asked = VerificationConfig {
            adopt_external_specs: true,
            ..VerificationConfig::default()
        };

        // An infc that supports the flag: what withholds it is the mode this
        // command line resolves to, not the toolchain.
        let supports = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        for (generate_v_output, mode) in [
            (false, None),
            (false, Some(BuildMode::Compile)),
            (true, Some(BuildMode::Compile)),
        ] {
            let mut cmd = Command::new("infc");
            forward_adopt_external_specs(&mut cmd, supports, &asked, generate_v_output, mode, None)
                .expect("a build that resolves to compile mode asks nothing of the compiler");
            assert!(
                args_of(&cmd).is_empty(),
                "a compile-mode command line must not carry a proof-only flag                  (generate_v_output = {generate_v_output}, mode = {mode:?})"
            );
        }

        // And the gate is never reached, so an infc that predates the flag is
        // not consulted and cannot refuse the build.
        let predates_the_flag = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 3)),
        };
        for (generate_v_output, mode) in [
            (false, None),
            (false, Some(BuildMode::Compile)),
            (true, Some(BuildMode::Compile)),
        ] {
            let mut cmd = Command::new("infc");
            forward_adopt_external_specs(
                &mut cmd,
                predates_the_flag,
                &asked,
                generate_v_output,
                mode,
                None,
            )
            .expect("an unforwarded request asks nothing of the compiler");
            assert!(args_of(&cmd).is_empty());
        }
    }

    /// A project that did not ask forwards nothing even on a proof build, and
    /// so never reaches the ABI gate either.
    #[test]
    fn forward_adopt_external_specs_appends_nothing_when_the_project_did_not_ask() {
        let mut cmd = Command::new("infc");
        let supports = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        forward_adopt_external_specs(
            &mut cmd,
            supports,
            &VerificationConfig::default(),
            true,
            Some(BuildMode::Proof),
            None,
        )
        .expect("a project that asked for nothing asks nothing of the compiler");
        assert!(
            args_of(&cmd).is_empty(),
            "adoption is opt-in; the default must put no flag on the command"
        );

        // And the ABI gate is never reached, so a project that asked for
        // nothing still builds against an infc that predates the flag.
        let mut cmd = Command::new("infc");
        let predates_the_flag = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 3)),
        };
        forward_adopt_external_specs(
            &mut cmd,
            predates_the_flag,
            &VerificationConfig::default(),
            true,
            Some(BuildMode::Proof),
            None,
        )
        .expect("an unforwarded request must not consult the toolchain");
        assert!(args_of(&cmd).is_empty());
    }

    /// Both spellings of a proof-artifact request forward the flag, and so does
    /// a same-build `infc` whose ABI was never probed.
    ///
    /// `-v` alone counts deliberately: such a build writes a `.v` whose theorems
    /// are exactly what the key asked to change, and withholding the flag there
    /// would leave the manifest silently unhonored.
    #[test]
    fn forward_adopt_external_specs_appends_on_every_proof_artifact_request() {
        let asked = VerificationConfig {
            adopt_external_specs: true,
            ..VerificationConfig::default()
        };
        let supports = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 4)),
        };

        let mut cmd = Command::new("infc");
        forward_adopt_external_specs(&mut cmd, supports, &asked, true, None, None)
            .expect("ABI minor 4 supports the flag");
        assert_eq!(args_of(&cmd), ["--adopt-external-specs"]);

        let mut cmd = Command::new("infc");
        forward_adopt_external_specs(
            &mut cmd,
            supports,
            &asked,
            false,
            Some(BuildMode::Proof),
            None,
        )
        .expect("ABI minor 4 supports the flag");
        assert_eq!(args_of(&cmd), ["--adopt-external-specs"]);

        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        let mut cmd = Command::new("infc");
        forward_adopt_external_specs(&mut cmd, same_build, &asked, true, None, None)
            .expect("a same-build infc supports the flag");
        assert_eq!(args_of(&cmd), ["--adopt-external-specs"]);
    }

    /// The gate refuses rather than forwards, and leaves the command untouched so
    /// a caller that mishandled the error could not still spawn with the flag.
    ///
    /// Refusing is the whole point: an `infc` that predates the flag would write
    /// a `.v` missing the theorems the manifest asked for, and nothing in the
    /// artifact would say a request had been dropped.
    #[test]
    fn forward_adopt_external_specs_refuses_an_infc_that_predates_the_flag() {
        let mut cmd = Command::new("infc");
        let minor_three = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 3)),
        };
        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        let err = forward_adopt_external_specs(
            &mut cmd,
            minor_three,
            &VerificationConfig {
                adopt_external_specs: true,
                ..VerificationConfig::default()
            },
            true,
            None,
            Some(&manifest),
        )
        .expect_err("ABI minor 3 predates --adopt-external-specs");
        let msg = err.to_string();
        assert!(
            msg.contains("--adopt-external-specs") && msg.contains("1.4"),
            "the error must name the flag and the required ABI, got: {msg}"
        );
        assert!(
            msg.contains("update the toolchain") && msg.contains("adopt-external-specs")
                && msg.contains("[verification]"),
            "the error must offer both remediations, got: {msg}"
        );
        assert!(
            msg.contains(&manifest.display().to_string()),
            "the error must name which manifest to edit, got: {msg}"
        );
        assert!(
            args_of(&cmd).is_empty(),
            "a refused request must leave no flag on the command"
        );
    }

    /// An unusable memory is refused before the ABI gate, so a user with an old
    /// toolchain and a bad value is told about the value — which they must fix
    /// either way — rather than being sent to upgrade first.
    #[test]
    fn forward_memory_layout_reports_a_bad_value_ahead_of_the_abi_gate() {
        let mut cmd = Command::new("infc");
        let minor_two = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 2)),
        };
        let err = forward_memory_layout(
            &mut cmd,
            minor_two,
            &MemoryConfig {
                pages: Some(0),
                max_pages: None,
                stack_size: None,
                import: false,
            },
            None,
        )
        .expect_err("a zero-page memory is unusable");
        let msg = err.to_string();
        assert!(
            msg.contains("at least one 64 KiB page"),
            "the value must be diagnosed, not the toolchain, got: {msg}"
        );
        assert!(args_of(&cmd).is_empty());
    }

    /// `--max-memory-pages` landed at minor 10, so a minor-9 `infc` — which has
    /// the other two memory flags and every older one — must not be sent it.
    #[test]
    fn supports_max_memory_pages_capability_matrix() {
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_max_memory_pages(),
            "a same-build infc supports every flag this infs knows"
        );
        for minor in [10, 12] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_max_memory_pages(),
                "minor {minor} must support --max-memory-pages"
            );
        }
        let minor_nine = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 9)),
        };
        assert!(
            !minor_nine.supports_max_memory_pages(),
            "minor 9 predates --max-memory-pages"
        );
        assert!(
            minor_nine.supports_memory_layout() && minor_nine.supports_bounds_checks(),
            "minor 9 still supports the older flags; only the newer one is gated out"
        );
        for compat in [
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 10)),
            },
            CompilerCompat {
                commit_matched: false,
                abi: None,
            },
        ] {
            assert!(
                !compat.supports_max_memory_pages(),
                "a foreign major or an unknown ABI must not be sent the flag"
            );
        }
    }

    /// A declared maximum is forwarded between the other two flags, and alone
    /// when it is the only key declared.
    #[test]
    fn forward_memory_layout_forwards_a_declared_maximum() {
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };

        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            same_build,
            &MemoryConfig {
                pages: Some(2),
                max_pages: Some(8),
                stack_size: Some(32_768),
                import: false,
            },
            None,
        )
        .expect("a same-build infc supports the flags");
        assert_eq!(
            args_of(&cmd),
            [
                "--memory-pages",
                "2",
                "--max-memory-pages",
                "8",
                "--stack-size",
                "32768"
            ]
        );

        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            same_build,
            &MemoryConfig {
                pages: None,
                max_pages: Some(8),
                stack_size: None,
                import: false,
            },
            None,
        )
        .expect("a same-build infc supports the flags");
        assert_eq!(args_of(&cmd), ["--max-memory-pages", "8"]);
    }

    /// Each key is gated on its own flag's minor. A minor-9 `infc` builds a
    /// project that sets only `pages`, and refuses one that also sets
    /// `max-pages` — naming the maximum and minor 10, not the older pair — with
    /// the command left untouched. A maximum alone is refused at minor 3 for
    /// minor 10 as well, not sent to the older floor.
    #[test]
    fn forward_memory_layout_gates_the_maximum_on_its_own_minor() {
        let minor_nine = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 9)),
        };
        let mut cmd = Command::new("infc");
        forward_memory_layout(
            &mut cmd,
            minor_nine,
            &MemoryConfig {
                pages: Some(4),
                max_pages: None,
                stack_size: None,
                import: false,
            },
            None,
        )
        .expect("a project without a maximum needs only minor 3");
        assert_eq!(args_of(&cmd), ["--memory-pages", "4"]);

        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        for (minor, memory) in [
            (
                9,
                MemoryConfig {
                    pages: Some(4),
                    max_pages: Some(8),
                    stack_size: None,
                    import: false,
                },
            ),
            (
                3,
                MemoryConfig {
                    pages: None,
                    max_pages: Some(8),
                    stack_size: None,
                    import: false,
                },
            ),
        ] {
            let compat = CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, minor)),
            };
            let mut cmd = Command::new("infc");
            let err = forward_memory_layout(&mut cmd, compat, &memory, Some(&manifest))
                .expect_err("the maximum needs minor 10");
            let msg = err.to_string();
            assert!(
                msg.contains("--max-memory-pages") && msg.contains("1.10"),
                "minor {minor}: the error must name the flag and its ABI, got: {msg}"
            );
            assert!(
                msg.contains("max-pages") && msg.contains(&manifest.display().to_string()),
                "minor {minor}: the error must name the key and the manifest, got: {msg}"
            );
            assert!(
                args_of(&cmd).is_empty(),
                "minor {minor}: a refused request must leave no flag on the command"
            );
        }
    }

    /// `--import-memory` landed at minor 11, so a minor-10 `infc` — which has
    /// `--max-memory-pages` and every older flag — must not be sent it, and a
    /// same-build one always may.
    #[test]
    fn supports_import_memory_capability_matrix() {
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_import_memory(),
            "a same-build infc supports every flag this infs knows"
        );
        for minor in [11, 12] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_import_memory(),
                "minor {minor} must support --import-memory"
            );
        }
        let minor_ten = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 10)),
        };
        assert!(
            !minor_ten.supports_import_memory(),
            "minor 10 predates --import-memory"
        );
        assert!(
            minor_ten.supports_max_memory_pages() && minor_ten.supports_memory_layout(),
            "minor 10 still supports the older memory flags; only the newer one is gated out"
        );
        for compat in [
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 11)),
            },
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR - 1, 99)),
            },
            CompilerCompat {
                commit_matched: false,
                abi: None,
            },
        ] {
            assert!(
                !compat.supports_import_memory(),
                "a foreign major or an unknown ABI must not be sent the flag: {compat:?}"
            );
        }
    }

    /// `import = true` is forwarded as the bare `--import-memory`, exactly once
    /// and after every numeric flag, beside any combination of them and alone;
    /// `import = false` forwards nothing for itself, whatever else is declared.
    ///
    /// The import-only row is the one whose numbers are all unset: a forward
    /// that keyed on the numbers, or a declared-nothing check that ignored the
    /// import, sends nothing for it, and `infc` defines the memory.
    #[test]
    fn forward_memory_layout_forwards_an_import_last_and_only_when_asked() {
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        let memory = |pages, max_pages, stack_size, import| MemoryConfig {
            pages,
            max_pages,
            stack_size,
            import,
        };
        let rows: [(MemoryConfig, &[&str]); 6] = [
            (memory(None, None, None, true), &["--import-memory"]),
            (
                memory(Some(2), None, None, true),
                &["--memory-pages", "2", "--import-memory"],
            ),
            (
                memory(None, Some(8), None, true),
                &["--max-memory-pages", "8", "--import-memory"],
            ),
            (
                memory(Some(2), Some(8), Some(32_768), true),
                &[
                    "--memory-pages",
                    "2",
                    "--max-memory-pages",
                    "8",
                    "--stack-size",
                    "32768",
                    "--import-memory",
                ],
            ),
            (
                memory(Some(2), None, Some(32_768), false),
                &["--memory-pages", "2", "--stack-size", "32768"],
            ),
            (
                memory(Some(2), Some(8), Some(32_768), false),
                &[
                    "--memory-pages",
                    "2",
                    "--max-memory-pages",
                    "8",
                    "--stack-size",
                    "32768",
                ],
            ),
        ];
        for (memory, expected) in rows {
            let mut cmd = Command::new("infc");
            forward_memory_layout(&mut cmd, same_build, &memory, None)
                .expect("a same-build infc supports the flags");
            let args = args_of(&cmd);
            assert_eq!(args, expected, "{memory:?}");
            let forwarded = args.iter().filter(|arg| *arg == "--import-memory").count();
            assert_eq!(
                forwarded,
                usize::from(memory.import),
                "{memory:?}: {args:?}"
            );
        }
    }

    /// The import is gated on its own minor. A minor-10 `infc` builds a project
    /// that sets every number and no import, and refuses one that also sets
    /// `import = true` — naming the flag, minor 11, the key and the manifest,
    /// not an older floor — with the command left untouched. An import alone is
    /// refused at minor 3 for minor 11 as well, not sent to the older floor its
    /// absent numbers would ask for.
    #[test]
    fn forward_memory_layout_gates_the_import_on_its_own_minor() {
        let minor_ten = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 10)),
        };
        let numbers = MemoryConfig {
            pages: Some(2),
            max_pages: Some(8),
            stack_size: Some(32_768),
            import: false,
        };
        let mut cmd = Command::new("infc");
        forward_memory_layout(&mut cmd, minor_ten, &numbers, None)
            .expect("a project that imports no memory needs only minor 10");
        assert!(
            !args_of(&cmd).contains(&"--import-memory".to_string()),
            "{:?}",
            args_of(&cmd)
        );

        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        let imported = |pages| MemoryConfig {
            pages,
            max_pages: None,
            stack_size: None,
            import: true,
        };
        for (minor, memory) in [
            (10, imported(Some(2))),
            (10, imported(None)),
            (3, imported(None)),
            (
                10,
                MemoryConfig {
                    import: true,
                    ..numbers
                },
            ),
        ] {
            let compat = CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, minor)),
            };
            let mut cmd = Command::new("infc");
            let err = forward_memory_layout(&mut cmd, compat, &memory, Some(&manifest))
                .expect_err("the import needs minor 11");
            let msg = err.to_string();
            assert!(
                msg.contains("`--import-memory`") && msg.contains("ABI ≥ 1.11"),
                "minor {minor}, {memory:?}: the error must name the flag and its ABI, got: {msg}"
            );
            assert!(
                msg.contains("update the toolchain")
                    && msg.contains("remove `import` from the `[memory]` table")
                    && msg.contains(&manifest.display().to_string()),
                "minor {minor}, {memory:?}: the error must offer both remediations and name \
                 the manifest, got: {msg}"
            );
            assert!(
                !msg.contains("1.3)") && !msg.contains("1.10)"),
                "minor {minor}, {memory:?}: the import must not be sent to an older floor, \
                 got: {msg}"
            );
            assert!(
                args_of(&cmd).is_empty(),
                "minor {minor}, {memory:?}: a refused request must leave no flag on the command"
            );
        }

        let minor_eleven = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 11)),
        };
        let mut cmd = Command::new("infc");
        forward_memory_layout(&mut cmd, minor_eleven, &imported(Some(2)), Some(&manifest))
            .expect("minor 11 supports --import-memory");
        assert_eq!(args_of(&cmd), ["--memory-pages", "2", "--import-memory"]);
    }

    /// An unusable memory is reported ahead of the import's gate too, so a user
    /// whose `infc` predates the flag and whose table is wrong anyway is told
    /// about the value first: a zero size at minor 2, and a maximum below the
    /// size at minor 10.
    #[test]
    fn forward_memory_layout_reports_a_bad_value_ahead_of_the_import_gate() {
        for (minor, memory, diagnosis) in [
            (
                2,
                MemoryConfig {
                    pages: Some(0),
                    max_pages: None,
                    stack_size: None,
                    import: true,
                },
                "at least one 64 KiB page",
            ),
            (
                10,
                MemoryConfig {
                    pages: Some(4),
                    max_pages: Some(2),
                    stack_size: None,
                    import: true,
                },
                "is below its size",
            ),
        ] {
            let compat = CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR, minor)),
            };
            let mut cmd = Command::new("infc");
            let err = forward_memory_layout(&mut cmd, compat, &memory, None)
                .expect_err("the layout is unusable");
            let msg = err.to_string();
            assert!(
                msg.contains(diagnosis) && !msg.contains("--import-memory"),
                "{memory:?}: the value must be diagnosed, not the toolchain, got: {msg}"
            );
            assert_eq!(args_of(&cmd), Vec::<String>::new(), "{memory:?}");
        }
    }

    /// The echo after `memory: ` in each of its four forms. A defined memory
    /// keeps the form it had before an import was possible, so every existing
    /// project's build log reads as it did; an imported one states its maximum
    /// even when fixed, since the host builds that memory and has to match it,
    /// and closes with the name it is imported under.
    #[test]
    fn the_layout_echo_states_an_imported_memorys_maximum_and_name() {
        let resolved = |pages, max_pages, stack_size, import| {
            MemoryConfig {
                pages,
                max_pages,
                stack_size,
                import,
            }
            .resolved_layout()
            .expect("a usable layout")
        };
        for (layout, echo) in [
            (
                resolved(Some(2), None, Some(32_768), false),
                "2 page(s), 32768-byte stack",
            ),
            (
                resolved(Some(2), Some(8), Some(32_768), false),
                "2 page(s) growable to 8, 32768-byte stack",
            ),
            (
                resolved(Some(2), None, Some(32_768), true),
                "2 page(s), maximum 2, 32768-byte stack, imported from env.memory",
            ),
            (
                resolved(Some(2), Some(8), Some(32_768), true),
                "2 page(s) growable to 8, 32768-byte stack, imported from env.memory",
            ),
            (
                resolved(Some(2), Some(2), Some(32_768), true),
                "2 page(s), maximum 2, 32768-byte stack, imported from env.memory",
            ),
            (
                resolved(None, None, None, true),
                "1 page(s), maximum 1, default stack of up to 65536 bytes, imported from \
                 env.memory",
            ),
            (
                MemoryLayout::default(),
                "1 page(s), default stack of up to 65536 bytes",
            ),
        ] {
            assert_eq!(layout_echo(layout), echo, "{layout:?}");
        }
    }

    /// The echo is printed before the program is compiled, so it cannot know
    /// how much of a default stack the program's constant data will take. One
    /// page with 16 bytes of module constants leaves a 65520-byte stack, and
    /// the line must not state 65536 as the stack (#549): a default stack is
    /// given as an upper bound, which the placed layout's stack stays within.
    /// A stack the project set is never shrunk, so it is stated exactly.
    #[test]
    fn the_layout_echo_gives_a_default_stack_as_an_upper_bound() {
        let default_stack = MemoryConfig {
            pages: Some(1),
            max_pages: None,
            stack_size: None,
            import: false,
        }
        .resolved_layout()
        .expect("a usable layout");
        let echo = layout_echo(default_stack);
        assert_eq!(echo, "1 page(s), default stack of up to 65536 bytes");
        let placed = default_stack
            .with_static_data(16)
            .expect("16 bytes of constants fit one page");
        assert_eq!(placed.stack_size(), 65_520, "the stack the artifact has");
        assert!(
            !echo.contains("65536-byte stack"),
            "the line must not state a stack the artifact does not have: {echo}"
        );

        let requested = MemoryConfig {
            pages: Some(2),
            max_pages: None,
            stack_size: Some(65_536),
            import: false,
        }
        .resolved_layout()
        .expect("a usable layout");
        assert_eq!(layout_echo(requested), "2 page(s), 65536-byte stack");
        assert_eq!(
            requested
                .with_static_data(16)
                .expect("the data fits the second page")
                .stack_size(),
            65_536,
            "a requested stack is never shrunk"
        );
    }

    // Host-import allowlist forwarding ---

    /// The allowlist landed at minor 8, so a minor-7 `infc` — which has every
    /// other flag this `infs` forwards — must not be sent it.
    #[test]
    fn supports_host_import_allowlist_capability_matrix() {
        assert!(
            CompilerCompat {
                commit_matched: true,
                abi: None,
            }
            .supports_host_import_allowlist(),
            "a same-build infc supports every flag this infs knows"
        );
        for minor in [8, 12] {
            assert!(
                CompilerCompat {
                    commit_matched: false,
                    abi: Some((COMPILER_ABI_MAJOR, minor)),
                }
                .supports_host_import_allowlist(),
                "minor {minor} must support --host-imports"
            );
        }
        let minor_seven = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 7)),
        };
        assert!(
            !minor_seven.supports_host_import_allowlist(),
            "minor 7 predates --host-imports"
        );
        assert!(
            minor_seven.supports_adopt_external_specs() && minor_seven.supports_memory_layout(),
            "minor 7 still supports the older flags; only the newer one is gated out"
        );
        for compat in [
            CompilerCompat {
                commit_matched: false,
                abi: Some((COMPILER_ABI_MAJOR + 1, 9)),
            },
            CompilerCompat {
                commit_matched: false,
                abi: None,
            },
        ] {
            assert!(
                !compat.supports_host_import_allowlist(),
                "a foreign major or an unknown ABI must not be sent the flag: {compat:?}"
            );
        }
    }

    fn host_imports(entries: &[(&str, &[&str])]) -> HostImports {
        HostImports {
            modules: entries
                .iter()
                .map(|(module, fields)| {
                    (
                        (*module).to_string(),
                        fields.iter().map(|field| (*field).to_string()).collect(),
                    )
                })
                .collect(),
        }
    }

    /// No table is no policy: nothing is forwarded, and an `infc` that predates
    /// the flag is irrelevant because nothing is asked of it.
    #[test]
    fn forward_host_imports_appends_nothing_without_a_table() {
        let mut cmd = Command::new("infc");
        let predates_the_flag = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 7)),
        };
        forward_host_imports(&mut cmd, predates_the_flag, None, None)
            .expect("no table asks nothing of the compiler");
        assert!(
            args_of(&cmd).is_empty(),
            "no table must put no flag on the command"
        );
    }

    /// A declared-empty table is forwarded as the flag with nothing after the
    /// `=`, which is the policy that admits nothing — not skipped as "nothing to
    /// send", which would be no policy at all.
    #[test]
    fn forward_host_imports_forwards_the_empty_policy_as_a_bare_equals() {
        let mut cmd = Command::new("infc");
        let minor_eight = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 8)),
        };
        forward_host_imports(&mut cmd, minor_eight, Some(&HostImports::default()), None)
            .expect("a minor-8 infc supports the flag");
        assert_eq!(args_of(&cmd), ["--host-imports="]);
    }

    /// The pairs are forwarded as one argument, sorted by module and then field,
    /// joined by `,` with no spaces — whatever order the table listed them in.
    #[test]
    fn forward_host_imports_forwards_one_sorted_token() {
        let mut cmd = Command::new("infc");
        let same_build = CompilerCompat {
            commit_matched: true,
            abi: None,
        };
        let table = host_imports(&[
            ("fprime_core", &["telemetry", "command"]),
            ("env", &["clock_ms"]),
        ]);
        forward_host_imports(&mut cmd, same_build, Some(&table), None)
            .expect("a same-build infc supports the flag");
        assert_eq!(
            args_of(&cmd),
            ["--host-imports=env.clock_ms,fprime_core.command,fprime_core.telemetry"]
        );
    }

    /// The gate refuses rather than forwards — or drops — and leaves the command
    /// untouched, for the declared-empty table as much as for a listed one: the
    /// empty policy is the one a degraded build would lose most.
    #[test]
    fn forward_host_imports_refuses_an_infc_that_predates_the_flag() {
        let minor_seven = CompilerCompat {
            commit_matched: false,
            abi: Some((COMPILER_ABI_MAJOR, 7)),
        };
        let manifest = Path::new("/projects/demo").join(MANIFEST_FILE_NAME);
        for table in [
            HostImports::default(),
            host_imports(&[("env", &["clock_ms"])]),
        ] {
            let mut cmd = Command::new("infc");
            let err = forward_host_imports(&mut cmd, minor_seven, Some(&table), Some(&manifest))
                .expect_err("ABI minor 7 predates --host-imports");
            let msg = err.to_string();
            assert_eq!(
                msg,
                format!(
                    "the resolved infc does not support `--host-imports` (requires infc ABI \
                     ≥ 1.8); update the toolchain. Removing `[host-imports]` from {} also \
                     lets the build run, but with no host-import policy at all. The build is \
                     refused rather than run without the flag: an older infc would admit \
                     every host import the program binds, and nothing in the artifact would \
                     show that the table was never applied.",
                    manifest.display()
                ),
                "the refusal must name the flag, the ABI, the remedy, the manifest, what \
                 removing the table costs, and what dropping the flag would cost"
            );
            assert!(
                args_of(&cmd).is_empty(),
                "a refused request must leave no flag on the command"
            );
        }
    }

    /// The entry point is resolved as `<root>/src/main.inf` using path joins,
    /// so the resolved path always ends in the platform-correct components.
    #[test]
    fn entry_point_resolves_to_src_main_inf() {
        let dir = assert_fs::TempDir::new().unwrap();
        InferenceToml::new("demo")
            .write_to_file(
                &dir.path()
                    .join(crate::project::manifest::MANIFEST_FILE_NAME),
            )
            .unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("main.inf"), "pub fn main() -> i32 { return 0; }\n").unwrap();

        let ctx = crate::project::discover_and_load(dir.path()).unwrap();
        assert_eq!(ctx.entry_point, ctx.root.join("src").join("main.inf"));
        assert!(ctx.entry_point.exists());
    }

    const LOCAL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const REMOTE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn sibling_from_a_different_build_warns_and_names_both_hashes() {
        let warning =
            sibling_pairing_warning(ResolutionSource::ExecutableSibling, LOCAL, Some(REMOTE))
                .expect("a differing sibling commit must warn");
        assert!(
            warning.contains(LOCAL) && warning.contains(REMOTE),
            "the warning must name both builds so the drift is diagnosable: {warning}"
        );
        assert!(
            warning.contains("INFC_PATH"),
            "the warning must name the pinning escape hatch: {warning}"
        );
    }

    #[test]
    fn sibling_from_the_same_build_is_silent() {
        assert_eq!(
            sibling_pairing_warning(ResolutionSource::ExecutableSibling, LOCAL, Some(LOCAL)),
            None
        );
    }

    #[test]
    fn sibling_that_reports_no_commit_is_silent() {
        // `probe_flag` maps an old infc's empty output and its literal
        // "unknown" to `None`, so this is the shape those reach us in.
        assert_eq!(
            sibling_pairing_warning(ResolutionSource::ExecutableSibling, LOCAL, None),
            None
        );
    }

    #[test]
    fn sibling_is_silent_when_infs_itself_has_no_commit() {
        // An `infs` built outside a git checkout is stamped "unknown" and has
        // nothing to compare, so every sibling would otherwise look stale.
        assert_eq!(
            sibling_pairing_warning(ResolutionSource::ExecutableSibling, "unknown", Some(REMOTE)),
            None
        );
    }

    #[test]
    fn non_sibling_tiers_never_warn_about_a_differing_commit() {
        // The anti-noise guarantee. A released `infc` is routinely built from
        // a different commit than the `infs` invoking it, so warning on these
        // tiers would fire on every build for every end user. Covers all
        // three: only adjacency claims the two binaries are a pair.
        for source in [
            ResolutionSource::InfcPathEnv,
            ResolutionSource::SystemPath,
            ResolutionSource::ManagedToolchain,
        ] {
            assert_eq!(
                sibling_pairing_warning(source, LOCAL, Some(REMOTE)),
                None,
                "{} must not warn about a differing commit",
                source.label()
            );
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use assert_fs::prelude::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// The resolution tier the ABI-handshake tests report.
    ///
    /// Any tier but the sibling one keeps [`sibling_pairing_warning`] silent,
    /// so these tests observe the ABI handshake alone. The sibling tier's own
    /// behaviour is covered separately, against the pure function.
    const ABI_PROBE_SOURCE: ResolutionSource = ResolutionSource::InfcPathEnv;

    /// Writes an executable `infc` stub that prints fixed strings for
    /// `--commit-hash` and `--abi-version`. The stub exits 0 by default but
    /// can be configured to exit 1 instead.
    fn write_stub(
        dir: &assert_fs::TempDir,
        commit_stdout: &str,
        abi_stdout: &str,
        exit_nonzero: bool,
    ) -> PathBuf {
        let stub = dir.child("infc");
        let exit_code = i32::from(exit_nonzero);
        let script = format!(
            "#!/bin/sh\n\
             case \"$1\" in\n\
               --commit-hash)\n\
                 printf '%s\\n' \"{commit_stdout}\"\n\
                 exit {exit_code}\n\
                 ;;\n\
               --abi-version)\n\
                 printf '%s\\n' \"{abi_stdout}\"\n\
                 exit {exit_code}\n\
                 ;;\n\
               *)\n\
                 exit 0\n\
                 ;;\n\
             esac\n",
        );
        stub.write_str(&script).unwrap();
        let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(stub.path(), perms).unwrap();
        stub.path().to_path_buf()
    }

    #[test]
    fn abi_major_mismatch_is_hard_error() {
        let dir = assert_fs::TempDir::new().unwrap();
        let stub = write_stub(&dir, "nottherightcommit", "2.0", false);
        let err = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("ABI") && msg.contains("rebuild"),
            "expected remediation message, got: {msg}"
        );
    }

    #[test]
    fn abi_minor_difference_warns_only() {
        let dir = assert_fs::TempDir::new().unwrap();
        // Exercise the "infc minor newer than infs" path. A hardcoded literal
        // goes quietly vacuous the first time the local minor overtakes it —
        // both arms warn and return Ok, so the test would keep passing while
        // exercising the opposite branch — so the stub's minor is derived from
        // the live constant and is newer by construction.
        let abi = format!("{COMPILER_ABI_MAJOR}.{}", COMPILER_ABI_MINOR + 1);
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(result.is_ok(), "minor mismatch should not hard-error");
    }

    #[test]
    fn abi_minor_infs_newer_than_infc_warns_only() {
        let dir = assert_fs::TempDir::new().unwrap();
        // Reverse branch: infs newer than infc. This path only became reachable
        // once COMPILER_ABI_MINOR was bumped above 0. A stub reporting the same
        // major but minor "0" (one below the local minor of 1) exercises the
        // Less arm — it must warn, not hard-error. Constructed against the live
        // major constant so it stays valid across future major bumps.
        let abi = format!("{COMPILER_ABI_MAJOR}.0");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(
            result.is_ok(),
            "infs-newer-than-infc minor mismatch must warn, not hard-error; got: {:?}",
            result.err().map(|e| e.to_string()),
        );
    }

    #[test]
    fn exact_abi_match_with_differing_commit_is_silent_ok() {
        let dir = assert_fs::TempDir::new().unwrap();
        // Commit hashes differ (so the short-circuit in step 1 does NOT fire),
        // forcing the ABI comparison to run. The stub reports EXACTLY the local
        // major.minor, so the comparison resolves to `Ordering::Equal` — the
        // arm that neither warns nor errors. Constructed from the live
        // constants so it tracks future bumps. This is the only direct test of
        // the equal-minor branch; the warn-only tests cover Greater and Less.
        let abi = format!("{COMPILER_ABI_MAJOR}.{COMPILER_ABI_MINOR}");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(
            result.is_ok(),
            "exact ABI match (differing commit) must be a silent Ok via the Equal arm; got: {:?}",
            result.err().map(|e| e.to_string()),
        );
    }

    #[test]
    fn matching_commit_hash_skips_abi_check() {
        let dir = assert_fs::TempDir::new().unwrap();
        // ABI "9.9" would trigger a major mismatch if the ABI check ran.
        // A matching commit hash must short-circuit before that.
        let stub = write_stub(&dir, env!("INFS_GIT_COMMIT"), "9.9", false);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(
            result.is_ok(),
            "matching commit hash must short-circuit ABI check, got: {:?}",
            result.err().map(|e| e.to_string()),
        );
    }

    #[test]
    fn sibling_tier_keeps_the_commit_match_short_circuit() {
        // The pairing warning is inserted on the commit-mismatch path only.
        // A sibling built from this very commit must still short-circuit
        // before the ABI probe, so the "9.9" major mismatch stays unreached.
        let dir = assert_fs::TempDir::new().unwrap();
        let stub = write_stub(&dir, env!("INFS_GIT_COMMIT"), "9.9", false);
        let compat =
            probe_compiler_compatibility(&stub, ResolutionSource::ExecutableSibling).unwrap();
        assert!(compat.commit_matched);
        assert_eq!(compat.abi, None);
    }

    #[test]
    fn sibling_tier_with_differing_commit_still_reports_abi() {
        // The warning is advisory: it must not disturb the returned
        // capability, which the flag gates depend on.
        let dir = assert_fs::TempDir::new().unwrap();
        let abi = format!("{COMPILER_ABI_MAJOR}.{COMPILER_ABI_MINOR}");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let compat =
            probe_compiler_compatibility(&stub, ResolutionSource::ExecutableSibling).unwrap();
        assert!(!compat.commit_matched);
        assert_eq!(compat.abi, Some((COMPILER_ABI_MAJOR, COMPILER_ABI_MINOR)));
    }

    #[test]
    fn unknown_commit_and_unknown_abi_is_silent() {
        let dir = assert_fs::TempDir::new().unwrap();
        let stub = write_stub(&dir, "unknown", "unknown", false);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(result.is_ok(), "unknown outputs must be graceful");
    }

    #[test]
    fn old_infc_returns_nonzero_for_flags_is_graceful() {
        let dir = assert_fs::TempDir::new().unwrap();
        let stub = write_stub(&dir, "anything", "anything", true);
        let result = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE);
        assert!(
            result.is_ok(),
            "non-zero exit from flag probes must be graceful"
        );
    }

    #[test]
    fn probe_capability_commit_match_sets_commit_matched() {
        let dir = assert_fs::TempDir::new().unwrap();
        // ABI "9.9" would major-mismatch if probed; commit match must short-circuit.
        let stub = write_stub(&dir, env!("INFS_GIT_COMMIT"), "9.9", false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert!(
            compat.commit_matched,
            "matching commit must set commit_matched"
        );
        assert_eq!(
            compat.abi, None,
            "commit match short-circuits the ABI probe"
        );
        assert!(compat.supports_out_dir());
    }

    #[test]
    fn probe_capability_minor_1_supports_out_dir() {
        let dir = assert_fs::TempDir::new().unwrap();
        let abi = format!("{COMPILER_ABI_MAJOR}.1");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert!(!compat.commit_matched);
        assert_eq!(compat.abi, Some((COMPILER_ABI_MAJOR, 1)));
        assert!(
            compat.supports_out_dir(),
            "ABI minor 1 with matching major must support --out-dir"
        );
    }

    #[test]
    fn probe_capability_minor_0_rejects_out_dir() {
        let dir = assert_fs::TempDir::new().unwrap();
        let abi = format!("{COMPILER_ABI_MAJOR}.0");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert_eq!(compat.abi, Some((COMPILER_ABI_MAJOR, 0)));
        assert!(
            !compat.supports_out_dir(),
            "ABI minor 0 must not advertise --out-dir support"
        );
    }

    #[test]
    fn probe_capability_minor_2_supports_wasm_features() {
        let dir = assert_fs::TempDir::new().unwrap();
        let abi = format!("{COMPILER_ABI_MAJOR}.2");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert!(!compat.commit_matched);
        assert_eq!(compat.abi, Some((COMPILER_ABI_MAJOR, 2)));
        assert!(
            compat.supports_wasm_features(),
            "ABI minor 2 with matching major must support --wasm-features"
        );
    }

    #[test]
    fn probe_capability_minor_1_rejects_wasm_features() {
        // The pairing that motivates a per-flag predicate: minor 1 supports
        // `--out-dir` but predates `--wasm-features`.
        let dir = assert_fs::TempDir::new().unwrap();
        let abi = format!("{COMPILER_ABI_MAJOR}.1");
        let stub = write_stub(&dir, "nottherightcommit", &abi, false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert!(compat.supports_out_dir());
        assert!(
            !compat.supports_wasm_features(),
            "ABI minor 1 must not advertise --wasm-features support"
        );
    }

    #[test]
    fn probe_capability_unknown_abi_rejects_out_dir() {
        let dir = assert_fs::TempDir::new().unwrap();
        let stub = write_stub(&dir, "unknown", "unknown", false);
        let compat = probe_compiler_compatibility(&stub, ABI_PROBE_SOURCE).unwrap();
        assert!(!compat.commit_matched);
        assert_eq!(compat.abi, None);
        assert!(
            !compat.supports_out_dir(),
            "an old/unknown infc must not be sent --out-dir"
        );
    }

    // The end-to-end out-dir capability gate (old infc + out_dir → hard error)
    // is covered by the `cli_integration` test using INFC_PATH in a subprocess,
    // which avoids mutating this process's environment (the resolver reads
    // INFC_PATH globally).

    #[test]
    fn parse_abi_version_accepts_valid() {
        assert_eq!(parse_abi_version("1.0"), Some((1, 0)));
        assert_eq!(parse_abi_version("2.7"), Some((2, 7)));
    }

    #[test]
    fn parse_abi_version_rejects_garbage() {
        assert_eq!(parse_abi_version(""), None);
        assert_eq!(parse_abi_version("1"), None);
        assert_eq!(parse_abi_version("1.x"), None);
        assert_eq!(parse_abi_version("x.1"), None);
        assert_eq!(parse_abi_version("1.0.0"), None);
    }
}
