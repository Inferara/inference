#![warn(clippy::pedantic)]

//! Integration tests for the infs unified CLI toolchain.
//!
//! These tests exercise the `infs` binary in a realistic environment by spawning
//! the compiled executable and validating its behavior through stdout, stderr,
//! and exit codes.
//!
//! ## Test Strategy
//!
//! The test suite verifies:
//!
//! ### Phase 1: Build Command
//!
//! 1. **Error handling**: File existence, no panics on error paths
//! 2. **Build command**: Full compilation, `-v` flag for Rocq output
//! 3. **Output generation**: WASM and Rocq file creation
//! 4. **Version and help**: CLI metadata display
//! 5. **Headless mode**: Display info without TUI
//! 6. **Compatibility**: Byte-identical output compared to `infc`
//!
//! ### Phase 2: Toolchain Management
//!
//! 7. **Install command**: Help display, error handling without network
//! 8. **Uninstall command**: Help display, nonexistent version handling, refusal
//!    of a version that is not a plain file name
//! 9. **List command**: Success on empty state, appropriate messaging
//! 10. **Default command**: Help display, argument validation, error handling,
//!     refusal of a version that is not a plain file name
//! 11. **Doctor command**: Health checks execution, output verification
//! 12. **Self update command**: Help display, subcommand validation, error handling
//!
//! ### Phase 3: Project Scaffolding
//!
//! 13. **New command**: Project creation, validation, directory structure
//! 14. **Init command**: In-place initialization, manifest generation
//!
//! ### Phase 4-5: Verify Command
//!
//! 15. **Verify command**: Help display, path validation, coqc availability check
//!
//! ### Phase 6: Run Command
//!
//! 16. **Run command**: Help display, path validation, wasmtime availability check,
//!     and `spacewasm` builds under the in-process `SpaceWasm` interpreter
//!
//! ## Test Infrastructure
//!
//! - Uses `assert_cmd` for spawning and asserting on command execution
//! - Uses `assert_fs` for temporary filesystem operations
//! - Uses `predicates` for flexible output matching
//! - Test data located in `tests/test_data/` at workspace root
//!
//! ## Running Tests
//!
//! ```bash
//! cargo test -p infs
//! ```
//!
//! Tests run in parallel and use temporary directories to avoid interference.

use assert_cmd::prelude::*;
use assert_fs::prelude::*;
use predicates::prelude::*;
use std::process::Command;

/// Resolves the path to a test fixture file in the `tests/fixtures/` directory.
///
/// ## Path Resolution
///
/// ```text
/// env!("CARGO_MANIFEST_DIR")  // apps/infs/
///   .join("tests")
///   .join("fixtures")
///   .join(name)
/// ```
fn fixture_file(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// Resolves the path to a test data file (alias for `fixture_file`).
fn example_file(name: &str) -> std::path::PathBuf {
    fixture_file(name)
}

/// Resolves the path to a codegen test data file (alias for `fixture_file`).
///
/// These files are simpler examples that successfully compile through all phases.
fn codegen_test_file(name: &str) -> std::path::PathBuf {
    fixture_file(name)
}

/// Returns a PATH that excludes wasmtime and coqc but preserves essential
/// system directories and runtime DLLs needed for the process to run.
///
/// On Windows, setting PATH="" prevents the process from finding essential DLLs
/// (like MinGW runtime when compiled with GNU toolchain), causing `STATUS_DLL_NOT_FOUND`.
/// This function uses `which` to find the exact directories containing the tools
/// and excludes only those, preserving all other paths.
///
/// On non-Windows platforms, we can safely use an empty PATH since there are no
/// DLL loading issues.
fn path_without_tools() -> String {
    // On non-Windows, empty PATH is safe and ensures tools aren't found
    #[cfg(not(windows))]
    {
        String::new()
    }

    // On Windows, we must preserve system directories and MinGW runtime DLLs
    #[cfg(windows)]
    {
        use std::path::PathBuf;

        let current_path = std::env::var("PATH").unwrap_or_default();

        // Find directories containing the tools we want to exclude
        let tool_dirs: Vec<PathBuf> = ["wasmtime", "coqc"]
            .iter()
            .filter_map(|tool| {
                which::which(tool)
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            })
            .collect();

        current_path
            .split(';')
            .filter(|dir| {
                let dir_path = std::path::Path::new(dir);
                // Keep directories that don't contain any of the tools
                !tool_dirs.iter().any(|tool_dir| dir_path == tool_dir)
            })
            .collect::<Vec<_>>()
            .join(";")
    }
}

// Error Path Tests

/// Verifies that the build command fails gracefully when the input file doesn't exist.
///
/// **Expected behavior**: Exit with non-zero code and print "Path not found" to stderr.
#[test]
fn build_fails_when_file_missing() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("build").arg("this-file-does-not-exist.inf");

    cmd.assert().failure().stderr(
        predicate::str::contains("Path not found").or(predicate::str::contains("path not found")),
    );
}

/// Verifies that `infs build` with no phase flags defaults to full compilation.
///
/// **Expected behavior**: Exit with code 0 and produce a `.wasm` file in `out/`.
/// This is equivalent to `infs build file.inf --codegen -o`.
#[test]
fn build_no_flags_produces_wasm() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"));

    let wasm_output = temp.child("out").child("trivial.wasm");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
}

/// Verifies that `infs build -v` (no explicit phase flags) defaults to full compilation
/// and produces both `.wasm` and `.v` output files.
///
/// **Expected behavior**: Exit with code 0, produce `out/trivial.wasm` and `out/trivial.v`.
#[test]
fn build_v_flag_alone_produces_both_outputs() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    let wasm_output = temp.child("out").child("trivial.wasm");
    let v_output = temp.child("out").child("trivial.v");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
    assert!(
        v_output.path().exists(),
        "Expected V file at: {:?}",
        v_output.path()
    );
}

// Success Path Tests

/// Verifies that the full pipeline with Rocq output works correctly.
///
/// **Expected behavior**: The compilation succeeds and produces both .wasm and .v files.
#[test]
fn build_full_pipeline_with_v_output() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated at:"));

    let wasm_output = temp.child("out").child("trivial.wasm");
    let v_output = temp.child("out").child("trivial.v");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
    assert!(
        v_output.path().exists(),
        "Expected V file at: {:?}",
        v_output.path()
    );
}

// Version and Help Tests

/// Verifies that the `--version` flag displays the correct version information.
///
/// **Expected behavior**: Exit with code 0 and print the version string to stdout.
#[test]
fn version_flag_shows_version() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("--version");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

/// Verifies that the `--help` flag displays usage information.
///
/// **Expected behavior**: Exit with code 0 and print help text including available commands.
#[test]
fn help_shows_available_commands() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("build"))
        .stdout(predicate::str::contains("version"))
        .stdout(predicate::str::contains("--headless"));
}

/// `infs build --help` documents the external-lib-dir flag, including the
/// relative-directory semantics: a relative `-L` always means what it meant at
/// the shell, in project mode as much as in single-file mode. That sentence is
/// the user-visible contract behind the invocation-directory anchoring in
/// `run_project_build`, so it is pinned here — rendering the help is also the
/// only invocation that materializes the flag's help text at all.
///
/// clap re-wraps help text to the terminal width, so the assertions run against
/// a whitespace-normalized copy of the output rather than the raw bytes.
#[test]
fn build_help_documents_the_external_lib_dir_flag() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("build").arg("--help");

    let assert = cmd.assert().success();
    let normalized = stdout_of(&assert)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for expected in [
        "--wasm-lib-dir",
        "-L",
        "Directory to search for external `.wasm` modules",
        "A relative dir always means what it meant at the shell",
    ] {
        assert!(
            normalized.contains(expected),
            "`infs build --help` must document {expected:?}; normalized output was:\n{normalized}"
        );
    }
}

// Headless Mode Tests

/// Verifies that headless mode without a command shows informational output.
///
/// **Expected behavior**: Exit with code 0 and display guidance about available commands.
#[test]
fn headless_mode_without_command_shows_info() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("--headless");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("infs"))
        .stdout(predicate::str::contains("--help").or(predicate::str::contains("build")));
}

/// Verifies that the TUI is skipped when `INFS_NO_TUI` environment variable is set.
///
/// **Test setup**: Sets `INFS_NO_TUI=1` environment variable and runs infs without subcommand.
/// This is the dedicated way to disable the interactive TUI in non-interactive environments.
///
/// **Expected behavior**: Exit with code 0 and display informational output (same as headless mode).
/// The TUI should NOT be launched because the headless detection recognizes the `INFS_NO_TUI` setting.
#[test]
fn tui_detects_infs_no_tui_environment() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFS_NO_TUI", "1");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("infs"))
        .stdout(predicate::str::contains("--help").or(predicate::str::contains("build")));
}

// infc Resolution Tests

/// Environment variable that pins the `infc` binary these tests spawn,
/// overriding the probe.
///
/// Deliberately distinct from `INFC_PATH`, which the gated tests set on the
/// *child* `infs` process. Honouring an ambient `INFC_PATH` here would let a
/// developer's installed compiler stand in for the one built from this working
/// tree, and the byte-identity comparison would then be against the wrong
/// binary.
///
/// An empty value counts as unset and falls through to the probe. A workflow
/// renders a falsy `${{ }}` expression as an empty-but-set variable, so a
/// conditional pin that does not fire must not abort the suite.
const INFC_OVERRIDE_ENV: &str = "INFERENCE_TEST_INFC";

/// Derives the cargo profile directory that holds uplifted package binaries
/// from the path of the running test executable.
///
/// Cargo uplifts each package's binaries into `<profile-dir>` itself and runs
/// an integration test from one of two places below it, depending on its
/// version:
///
/// - `<profile-dir>/deps/<test>`, the layout through cargo 1.99;
/// - `<profile-dir>/build/<package>/<hash>/out/<test>`, the per-unit layout
///   cargo 1.100 builds into.
///
/// Dropping the file name and whichever of those tails is present names the
/// directory a sibling package's binary was written to. A directory that ends
/// in neither is taken to be the profile directory itself. Deriving it from the
/// running executable keeps this run's profile and target triple, so it holds
/// equally for `target/<profile>`, for `target/<triple>/<profile>` under
/// `--target`, for a redirected `CARGO_TARGET_DIR`, and for the private target
/// directory a coverage run builds into.
fn cargo_profile_dir(test_exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let exe_dir = test_exe.parent()?;
    let named = |dir: &std::path::Path, name: &str| dir.file_name() == Some(std::ffi::OsStr::new(name));

    if named(exe_dir, "deps") {
        return exe_dir.parent().map(std::path::Path::to_path_buf);
    }
    if named(exe_dir, "out")
        && let Some(build_dir) = exe_dir.ancestors().nth(3)
        && named(build_dir, "build")
        && let Some(profile_dir) = build_dir.parent()
    {
        return Some(profile_dir.to_path_buf());
    }
    Some(exe_dir.to_path_buf())
}

/// The `infc` location probed for a test executable at `test_exe`, when
/// [`INFC_OVERRIDE_ENV`] is unset.
///
/// Resolution is derived from the running test binary instead of from a fixed
/// workspace path because only the running binary carries this run's profile
/// and target triple. A fixed `target/debug` path either names the same
/// directory, and is then dead weight, or names a different one, and then
/// holds a binary from another profile or target that a `--release` or
/// `--target` run would silently compare against instead of skipping.
///
/// `None` when `test_exe` has no directory component, so a degenerate path
/// cannot turn into a bare `infc` probed against the working directory.
fn infc_candidate_for(test_exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let profile_dir = cargo_profile_dir(test_exe)?;
    Some(profile_dir.join(format!("infc{}", std::env::consts::EXE_SUFFIX)))
}

/// [`infc_candidate_for`] applied to the running test executable.
///
/// The environment read lives here rather than in the derivation so that the
/// derivation stays a pure function of a path, exercisable against the layouts
/// this host cannot produce.
fn infc_candidate() -> Option<std::path::PathBuf> {
    let test_exe = std::env::current_exe().ok()?;
    infc_candidate_for(&test_exe)
}

/// Resolves the `infc` binary the end-to-end tests spawn, or `None` when the
/// probed location holds no file.
///
/// # Panics
///
/// When [`INFC_OVERRIDE_ENV`] names something other than an existing file. A
/// set-but-wrong override is a configuration mistake; probing past it would
/// bury that mistake under a skipped test, and accepting a directory would
/// defer it to an opaque spawn failure in every gated test.
fn infc_binary() -> Option<std::path::PathBuf> {
    if let Some(pinned) = std::env::var_os(INFC_OVERRIDE_ENV).filter(|value| !value.is_empty()) {
        let pinned = std::path::PathBuf::from(pinned);
        assert!(
            pinned.is_file(),
            "{INFC_OVERRIDE_ENV} is set to `{}`, but no file exists there",
            pinned.display()
        );
        return Some(pinned);
    }

    infc_candidate().filter(|candidate| candidate.is_file())
}

/// Renders the probed `infc` locations as an indented one-per-line list for the
/// diagnostics that both the CI abort and the local skip notice print.
fn probed_infc_paths() -> String {
    match infc_candidate() {
        Some(candidate) => format!("  {}", candidate.display()),
        None => "  (none: the running test executable has no directory)".to_owned(),
    }
}

/// True when `CI` carries a value that claims an automated run.
fn is_ci() -> bool {
    std::env::var_os("CI").is_some_and(|value| ci_value_is_meaningful(&value))
}

/// The value predicate behind [`is_ci`]: a shell that exports `CI=` or `CI=0`
/// has not opted into automated-run behavior.
///
/// A test that writes an environment variable races every concurrent read of
/// the environment in the process, so no test in this file writes `CI`; the
/// predicate is exercised directly instead.
fn ci_value_is_meaningful(value: &std::ffi::OsStr) -> bool {
    !value.is_empty() && value != "0"
}

/// Resolves `infc` for a test that spawns the real compiler, or reports it as
/// unavailable.
///
/// Locally a missing `infc` skips the caller, because `cargo test -p infs` on
/// its own never builds it. Under CI the run aborts instead: every workflow leg
/// builds the compiler with this run's profile and target before invoking the
/// suite, so a missing binary there means resolution is broken — and cargo
/// captures the skip notice, so the skip would otherwise be indistinguishable
/// from a pass.
///
/// # Panics
///
/// When no `infc` resolves during a CI run.
fn require_infc() -> Option<std::path::PathBuf> {
    if let Some(infc_path) = infc_binary() {
        return Some(infc_path);
    }

    let probed = probed_infc_paths();
    assert!(
        !is_ci(),
        "infc binary not found; a CI run must not silently skip the tests that spawn \
         the real compiler.\nProbed:\n{probed}\nBuild it with `cargo build -p inference-cli` \
         using this run's profile and target, or point {INFC_OVERRIDE_ENV} at an existing \
         binary (unset CI or set CI=0 to restore the local skip)."
    );
    eprintln!(
        "Skipping test: infc binary not found.\nProbed:\n{probed}\n\
         Build with `cargo build -p inference-cli` first."
    );
    None
}

/// Reports whether `dir`, already made read-only, actually refuses this process
/// a write, by trying to create a file in it.
///
/// It does not for a process that bypasses permission checks, such as root in a
/// container image. There the permission-denied error the caller sets out to
/// provoke cannot happen, so the caller is skipped. Under CI the run aborts
/// instead, as in [`require_infc`]: every CI leg runs unprivileged, and cargo
/// captures the skip notice, so a skip there would read as a pass.
///
/// # Panics
///
/// When `dir` is still writable during a CI run.
#[cfg(unix)]
fn read_only_dir_refuses_writes(dir: &std::path::Path) -> bool {
    let probe = dir.join(".write_probe");
    if std::fs::File::create(&probe).is_err() {
        return true;
    }
    std::fs::remove_file(&probe).expect("Failed to remove the write probe");

    assert!(
        !is_ci(),
        "{} is read-only but this process can still write to it, so it bypasses \
         permission checks; a CI run must not silently skip the permission-denied \
         tests (unset CI or set CI=0 to restore the local skip).",
        dir.display()
    );
    eprintln!(
        "Skipping test: this process can write to a read-only directory (running as \
         root?), so the permission-denied path cannot be provoked."
    );
    false
}

/// Builds a path from its segments so the expectations below carry no
/// platform-specific separator.
fn joined(segments: &[&str]) -> std::path::PathBuf {
    segments.iter().collect()
}

/// The profile directory is the test executable's own directory with cargo's
/// `deps` component dropped, which is where cargo uplifts package binaries.
#[test]
fn profile_dir_drops_a_deps_component() {
    assert_eq!(
        cargo_profile_dir(&joined(&[
            "target",
            "debug",
            "deps",
            "cli_integration-1a2b3c"
        ])),
        Some(joined(&["target", "debug"]))
    );
}

/// Only a component named exactly `deps` is dropped; any other parent is the
/// profile directory itself.
#[test]
fn profile_dir_keeps_a_parent_that_is_not_named_deps() {
    assert_eq!(
        cargo_profile_dir(&joined(&["target", "debug", "dependencies", "harness"])),
        Some(joined(&["target", "debug", "dependencies"]))
    );
}

/// A cross-compiled run nests the profile under the target triple; the derived
/// directory must keep that segment instead of assuming `target/debug`.
#[test]
fn profile_dir_resolves_the_target_triple_layout() {
    assert_eq!(
        cargo_profile_dir(&joined(&[
            "target",
            "x86_64-pc-windows-gnu",
            "debug",
            "deps",
            "cli_integration-1a2b3c.exe"
        ])),
        Some(joined(&["target", "x86_64-pc-windows-gnu", "debug"]))
    );
}

/// Cargo 1.100 runs a test from its own unit directory,
/// `build/<package>/<hash>/out`; the profile directory is four levels up, not
/// the executable's parent.
#[test]
fn profile_dir_drops_a_per_unit_build_directory() {
    assert_eq!(
        cargo_profile_dir(&joined(&[
            "target",
            "debug",
            "build",
            "infs",
            "2c5d0df001421627",
            "out",
            "cli_integration-2c5d0df001421627"
        ])),
        Some(joined(&["target", "debug"]))
    );
}

/// The per-unit layout keeps the target triple and the release profile of a
/// cross-compiled run, as the `deps` layout does.
#[test]
fn profile_dir_resolves_the_per_unit_layout_under_a_target_triple() {
    assert_eq!(
        cargo_profile_dir(&joined(&[
            "target",
            "x86_64-pc-windows-gnu",
            "release",
            "build",
            "infs",
            "2c5d0df001421627",
            "out",
            "cli_integration-2c5d0df001421627.exe"
        ])),
        Some(joined(&["target", "x86_64-pc-windows-gnu", "release"]))
    );
}

/// Only the whole `build/<package>/<hash>/out` tail is dropped: an `out`
/// directory that is not three levels under a `build` directory, and a path too
/// short to hold the tail, are profile directories themselves.
#[test]
fn profile_dir_keeps_an_out_directory_outside_the_per_unit_layout() {
    for segments in [
        &["target", "debug", "out", "harness"][..],
        &["target", "debug", "builds", "infs", "2c5d", "out", "harness"],
        &["target", "debug", "build", "infs", "out", "harness"],
        &["build", "out", "harness"],
        &["out", "harness"],
    ] {
        let test_exe = joined(segments);
        assert_eq!(
            cargo_profile_dir(&test_exe),
            test_exe.parent().map(std::path::Path::to_path_buf),
            "{segments:?}"
        );
    }
}

/// The probe resolves `infc` beside the uplifted binaries under the per-unit
/// layout, which is where the Linux leg of CI failed to find it.
#[test]
fn infc_candidate_leaves_the_per_unit_build_directory() {
    let test_exe = joined(&[
        "target",
        "debug",
        "build",
        "infs",
        "2c5d0df001421627",
        "out",
        "cli_integration-2c5d0df001421627",
    ]);
    let expected =
        joined(&["target", "debug"]).join(format!("infc{}", std::env::consts::EXE_SUFFIX));

    assert_eq!(infc_candidate_for(&test_exe), Some(expected));
}

/// The probe follows the test binary into its own profile directory, keeping
/// the target triple and the release profile of a cross-compiled run. Driving
/// it with the exact layout of the Windows leg fails the moment anyone
/// reintroduces a fixed `target/debug` candidate, which is what left that leg
/// comparing against a stale host compiler.
#[test]
fn infc_candidate_follows_the_test_binary_into_its_profile_directory() {
    let test_exe = joined(&[
        "target",
        "x86_64-pc-windows-gnu",
        "release",
        "deps",
        "cli_integration-1a2b3c.exe",
    ]);
    let expected = joined(&["target", "x86_64-pc-windows-gnu", "release"])
        .join(format!("infc{}", std::env::consts::EXE_SUFFIX));

    assert_eq!(infc_candidate_for(&test_exe), Some(expected));
}

/// A test executable path with no directory component yields no candidate, so
/// the unresolvable case reaches the skip-or-abort gate instead of probing a
/// bare `infc` against the working directory.
#[test]
fn infc_candidate_is_absent_without_a_directory_component() {
    assert_eq!(infc_candidate_for(&joined(&[])), None);
}

/// CI is claimed only by a meaningful `CI` value, so a shell that exports
/// `CI=0` or `CI=` keeps the local skip behavior. An unset `CI` is absent by
/// construction, since [`is_ci`] reaches the predicate only through
/// `Option::is_some_and`.
#[test]
fn ci_predicate_accepts_only_a_meaningful_value() {
    assert!(ci_value_is_meaningful(std::ffi::OsStr::new("true")));
    assert!(ci_value_is_meaningful(std::ffi::OsStr::new("1")));
    assert!(!ci_value_is_meaningful(std::ffi::OsStr::new("0")));
    assert!(!ci_value_is_meaningful(std::ffi::OsStr::new("")));
}

// Byte-Identical Output Tests

/// Verifies that `infs build` produces byte-identical WASM output as `infc`.
///
/// This test ensures backward compatibility and correctness by comparing
/// the output from both CLI tools when compiling the same source file.
#[test]
fn build_produces_identical_wasm_as_infc() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp_new = assert_fs::TempDir::new().unwrap();
    let temp_legacy = assert_fs::TempDir::new().unwrap();

    let src = codegen_test_file("trivial.inf");

    let dest_new = temp_new.child("trivial.inf");
    std::fs::copy(&src, dest_new.path()).unwrap();

    let dest_legacy = temp_legacy.child("trivial.inf");
    std::fs::copy(&src, dest_legacy.path()).unwrap();

    let mut cmd_new = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd_new
        .env("INFC_PATH", &infc_path)
        .current_dir(temp_new.path())
        .arg("build")
        .arg(dest_new.path());

    cmd_new.assert().success();

    let mut cmd_legacy = Command::new(&infc_path);
    cmd_legacy
        .current_dir(temp_legacy.path())
        .arg(dest_legacy.path());

    cmd_legacy.assert().success();

    let wasm_new = temp_new.child("out").child("trivial.wasm");
    let wasm_legacy = temp_legacy.child("out").child("trivial.wasm");

    assert!(wasm_new.path().exists(), "infs did not produce WASM output");
    assert!(
        wasm_legacy.path().exists(),
        "infc did not produce WASM output"
    );

    let new_bytes = std::fs::read(wasm_new.path()).expect("Failed to read infs WASM");
    let legacy_bytes = std::fs::read(wasm_legacy.path()).expect("Failed to read infc WASM");

    assert_eq!(
        new_bytes, legacy_bytes,
        "WASM output from infs and infc should be byte-identical"
    );
}

// Project-mode Build Tests

/// Source used as `src/main.inf` for project-mode tests. Must define a `main`
/// entry point so it compiles cleanly and (for the run tests later) is
/// invokable.
const PROJECT_MAIN_SRC: &str = "pub fn main() -> i32 {\n    return 0;\n}\n";

/// Scaffolds a minimal project under `dir`: an `Inference.toml` manifest and a
/// `src/main.inf` with the given source. Returns nothing; `dir` is mutated in
/// place. Paths are built with `join` so they are platform-correct.
fn scaffold_project(dir: &assert_fs::TempDir, name: &str, main_src: &str) {
    let manifest =
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ninfc_version = \"0.1.0\"\n");
    dir.child("Inference.toml").write_str(&manifest).unwrap();
    dir.child("src")
        .child("main.inf")
        .write_str(main_src)
        .unwrap();
}

/// Project mode: `infs build` (no path) invoked from the project root discovers
/// the manifest and writes `<root>/out/main.wasm`.
#[test]
fn project_build_from_root_produces_wasm() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success();

    let wasm = temp.child("out").child("main.wasm");
    assert!(
        wasm.path().exists(),
        "expected project build to produce {:?}",
        wasm.path()
    );
}

/// Project mode: `infs build` invoked from a nested subdirectory still walks up
/// to the manifest and lands `out/` at the project root, not the subdir.
#[test]
fn project_build_from_subdir_lands_out_at_root() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    // Invoke from <root>/src (a directory that exists below the manifest).
    let subdir = temp.child("src");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(subdir.path())
        .arg("build");

    cmd.assert().success();

    // out/ must be at the root, regardless of the invocation CWD.
    let wasm_at_root = temp.child("out").child("main.wasm");
    assert!(
        wasm_at_root.path().exists(),
        "out/main.wasm should land at the project root: {:?}",
        wasm_at_root.path()
    );
    // And NOT under the subdirectory we invoked from.
    let wasm_in_subdir = subdir.child("out").child("main.wasm");
    assert!(
        !wasm_in_subdir.path().exists(),
        "out/ must not land in the invocation subdir: {:?}",
        wasm_in_subdir.path()
    );
}

/// Project mode with no `Inference.toml` anywhere up the tree must fail with a
/// clear, remediation-style message naming the manifest file.
#[test]
fn project_build_without_manifest_errors() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Inference.toml"));
}

/// Project mode whose manifest exists but `src/main.inf` is missing must fail
/// with a remediation message naming the expected entry point.
#[test]
fn project_build_missing_entry_point_errors() {
    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("Inference.toml")
        .write_str("[package]\nname = \"demo\"\nversion = \"0.1.0\"\ninfc_version = \"0.1.0\"\n")
        .unwrap();
    // No src/main.inf created.

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("entry point").and(predicate::str::contains("main.inf")));
}

// Project-mode Multi-file Build Tests (#63)

/// The stale `infs`-side warning that predated multi-file support: it claimed
/// project mode compiled only `src/main.inf`. `infc` now compiles the whole
/// import-reachable closure, so this text must never appear again. Every
/// multi-file test asserts its absence.
const STALE_PENDING_WARNING_FRAGMENT: &str = "multi-file support is pending";

/// Writes an extra source file at `relative` (a slash-separated path under
/// `src/`, e.g. `"lib/util.inf"`), creating intermediate directories. The path
/// is split on `/` and rejoined with `Path::join` so the on-disk layout is
/// platform-correct.
fn write_src_file(dir: &assert_fs::TempDir, relative: &str, src: &str) {
    let mut path = dir.child("src").path().to_path_buf();
    for segment in relative.split('/') {
        path = path.join(segment);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, src).unwrap();
}

/// A valid multi-file project (`src/main.inf` importing `src/lib/util.inf`)
/// builds successfully: exit 0 and a `<root>/out/main.wasm` artifact. The
/// imported file is part of the build — `infc` follows the import closure — so
/// no unreachable-file warning and no stale "pending" text appears.
#[test]
fn project_build_multi_file_succeeds() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(
        &temp,
        "demo",
        "use lib::util;\n\npub fn main() -> i32 {\n    return util::add(1, 2);\n}\n",
    );
    write_src_file(
        &temp,
        "lib/util.inf",
        "pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stderr(predicate::str::contains(STALE_PENDING_WARNING_FRAGMENT).not())
        .stderr(predicate::str::contains("not imported by any reachable file").not());

    let wasm = temp.child("out").child("main.wasm");
    assert!(
        wasm.path().exists(),
        "multi-file build must produce {:?}",
        wasm.path()
    );
}

/// A genuinely-unreachable extra `src/**/*.inf` file surfaces the compiler's
/// unreachable-file warning (passed through `infc`'s inherited stderr), names
/// the file, and still builds successfully — and the stale "pending" text is
/// absent. This is the contradiction the old `infs`-side warning created: the
/// build now lies neither about what is compiled nor double-warns.
#[test]
fn project_build_unreachable_file_warns_without_stale_text() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    // Not imported by main.inf -> genuinely unreachable.
    write_src_file(
        &temp,
        "lib/orphan.inf",
        "pub fn orphan() -> i32 {\n    return 9;\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stderr(predicate::str::contains("orphan.inf"))
        .stderr(predicate::str::contains(
            "not imported by any reachable file",
        ))
        .stderr(predicate::str::contains(STALE_PENDING_WARNING_FRAGMENT).not());

    let wasm = temp.child("out").child("main.wasm");
    assert!(wasm.path().exists(), "build should still succeed");
}

/// A `use` of a file that does not exist fails with a non-zero exit and the
/// compiler's missing-import-file error, which names the expected path and (for
/// a near-miss sibling) offers a "did you mean" suggestion. The suggestion is
/// produced by `infc` and reaches the user through inherited stderr.
#[test]
fn project_build_missing_import_errors_with_suggestion() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    // `utill` is a one-character typo of the sibling `util`.
    scaffold_project(
        &temp,
        "demo",
        "use lib::utill;\n\npub fn main() -> i32 {\n    return 0;\n}\n",
    );
    write_src_file(
        &temp,
        "lib/util.inf",
        "pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("imported file not found")
            .and(predicate::str::contains("did you mean `util`")),
    );

    assert!(
        !temp.child("out").child("main.wasm").path().exists(),
        "a missing import must abort before any WASM is written"
    );
}

/// `infs build -v` on a valid multi-file project produces both the `.wasm` and
/// the `.v` proof output — confirming the proof flow is wired through `infs` for
/// multi-file projects, not just single files.
#[test]
fn project_build_multi_file_v_flag_produces_proof_output() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(
        &temp,
        "demo",
        "use lib::util;\n\npub fn main() -> i32 {\n    return util::add(1, 2);\n}\n",
    );
    write_src_file(
        &temp,
        "lib/util.inf",
        "pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "multi-file `-v` build must produce out/main.wasm"
    );
    assert!(
        temp.child("out").child("main.v").path().exists(),
        "multi-file `-v` build must produce out/main.v"
    );
}

/// Single-file `infs build file.inf` must behave exactly as before the
/// project-mode addition (regression guard for the optional-path change).
#[test]
fn single_file_build_still_works() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"));

    let wasm = temp.child("out").child("trivial.wasm");
    assert!(wasm.path().exists());
}

/// Single-file `infs build -v` forwards `-v` to `infc` and inherits its stderr,
/// so a module name the `.v` cannot use reaches the user in `infc`'s own words,
/// with `infc`'s exit code and no artifact. Project mode always compiles
/// `src/main.inf`, and `main` is not a reserved name, so this is the `infs` path
/// that can meet the rejection.
#[test]
fn build_v_flag_surfaces_a_reserved_module_name() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let dest = temp.child("host.inf");
    dest.write_str("pub fn main() -> i32 { return 0; }").unwrap();
    for artifact in ["host.wasm", "host.v"] {
        temp.child("out").child(artifact).write_str("stale").unwrap();
    }

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "error: the output module name 'host' is already declared by 'Wasm.host'",
        ))
        .stderr(predicate::str::contains("'host.inf' -> 'host_module.inf'"));

    for artifact in ["host.wasm", "host.v"] {
        assert!(
            !temp.child("out").child(artifact).path().exists(),
            "a rejected build must not leave the stale out/{artifact} behind"
        );
    }
}

/// A source file whose stem is not UTF-8 reaches `infc` unchanged: with `-v`
/// it is refused in `infc`'s words, clearing what an earlier build left at the
/// `module` fallback, and without it the `.wasm` still lands at
/// `out/module.wasm`. Linux-only: the raw bytes below are a Unix spelling.
/// macOS's APFS refuses such a name; NTFS admits ill-formed UTF-16, so the
/// refusal is reachable on Windows too, but `OsStrExt::from_bytes` is
/// Unix-only.
#[cfg(target_os = "linux")]
#[test]
fn build_forwards_a_non_utf8_stem_to_infc() {
    use std::os::unix::ffi::OsStrExt;

    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let dest = temp.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9.inf"));
    std::fs::write(&dest, "pub fn main() -> i32 { return 0; }").unwrap();
    for artifact in ["module.wasm", "module.v"] {
        temp.child("out").child(artifact).write_str("stale").unwrap();
    }

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(&dest)
        .arg("-v");
    cmd.assert().failure().code(1).stderr(predicate::str::contains(
        "error: the source file name \"caf\\xE9.inf\" is not valid UTF-8",
    ));
    for artifact in ["module.wasm", "module.v"] {
        assert!(
            !temp.child("out").child(artifact).path().exists(),
            "a refused build must not leave the stale out/{artifact} behind"
        );
    }

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(&dest);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"));
    assert!(temp.child("out").child("module.wasm").path().exists());
}

/// Four-tier byte comparison: project-mode WASM must be byte-identical to what
/// single-file `infc` produces for the same source. The control is critical —
/// `infc src/main.inf` is run with CWD = project root so the `main` stem (and
/// therefore the WASM name section) matches; comparing against a differently
/// named source would diverge in the name section even with identical codegen.
#[test]
fn project_build_wasm_byte_identical_to_infc() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp_project = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp_project, "demo", PROJECT_MAIN_SRC);

    // Project-mode build.
    let mut cmd_project = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd_project
        .env("INFC_PATH", &infc_path)
        .current_dir(temp_project.path())
        .arg("build");
    cmd_project.assert().success();

    // Reference: infc compiling src/main.inf with CWD = the project root, so
    // the source stem ("main") and out/ location match the project build.
    let temp_ref = assert_fs::TempDir::new().unwrap();
    temp_ref
        .child("src")
        .child("main.inf")
        .write_str(PROJECT_MAIN_SRC)
        .unwrap();

    let mut cmd_ref = Command::new(&infc_path);
    cmd_ref
        .current_dir(temp_ref.path())
        .arg(std::path::Path::new("src").join("main.inf"));
    cmd_ref.assert().success();

    let project_wasm = temp_project.child("out").child("main.wasm");
    let ref_wasm = temp_ref.child("out").child("main.wasm");
    assert!(
        project_wasm.path().exists(),
        "project build produced no WASM"
    );
    assert!(ref_wasm.path().exists(), "reference infc produced no WASM");

    let project_bytes = std::fs::read(project_wasm.path()).unwrap();
    let ref_bytes = std::fs::read(ref_wasm.path()).unwrap();
    assert_eq!(
        project_bytes, ref_bytes,
        "project-mode WASM must be byte-identical to single-file infc output"
    );
}

// Project-mode Run Tests

/// A `main` returning a nonzero constant, used to assert wasmtime surfaces the
/// return value (printed to stdout by `--invoke`).
const PROJECT_MAIN_NONZERO_SRC: &str = "pub fn main() -> i32 {\n    return 42;\n}\n";

/// `main.inf` that fails to compile (undefined identifier), used to assert a
/// compile error propagates as a non-zero exit before wasmtime is invoked.
const PROJECT_MAIN_BROKEN_SRC: &str = "pub fn main() -> i32 {\n    return nope;\n}\n";

/// Both `infc` and `wasmtime` are required to execute a `wasm32` project
/// end-to-end; a `spacewasm` build runs in process and needs `infc` alone.
/// Returns the `infc` path when both are present; otherwise defers to
/// [`require_wasmtime`] and [`require_infc`], which skip locally and abort
/// under CI.
fn require_infc_and_wasmtime() -> Option<std::path::PathBuf> {
    if !require_wasmtime() {
        return None;
    }
    require_infc()
}

/// Project `run` from the project root: builds `<root>/out/main.wasm` and
/// invokes `main`, which returns 0 → exit 0.
#[test]
fn project_run_from_root_invokes_main() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");

    cmd.assert().success();

    // The build must have landed the WASM at the project root.
    let wasm = temp.child("out").child("main.wasm");
    assert!(
        wasm.path().exists(),
        "project run should have produced {:?}",
        wasm.path()
    );
}

/// Project `run` surfaces `main`'s return value: wasmtime `--invoke` prints the
/// returned i32 to stdout. A `main` returning 42 prints `42` with exit 0.
#[test]
fn project_run_prints_main_return_value() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_NONZERO_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("42"));
}

/// A `main` that declares a parameter, returning it plus one so the printed
/// value names the argument `main` received, beside a two-parameter export.
const MAIN_WITH_A_PARAMETER_SRC: &str = "pub fn main(x: i32) -> i32 {\n    return x + 1;\n}\n\n\
     pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n";

/// `main` is an ordinary entry point under wasmtime: single-file `run` hands it
/// the trailing arguments exactly as it hands them to any other export, and the
/// printed value is computed from them. The rows cover one argument, a negative
/// one passed after `--`, the explicit `--entry-point main`, and a named entry
/// point with two arguments beside them.
///
/// Fails if `main` is special-cased again: an appended `0 0` in place of the
/// arguments makes the first three rows print `1`, and a `main` handed nothing
/// fails in wasmtime for want of an argument.
#[test]
fn single_file_run_hands_main_its_trailing_arguments() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("main.inf")
        .write_str(MAIN_WITH_A_PARAMETER_SRC)
        .unwrap();

    let rows: [(&[&str], &str, &str); 4] = [
        (&["41"], "main", "42"),
        (&["--", "-5"], "main", "-4"),
        (&["--entry-point", "main", "9"], "main", "10"),
        (&["--entry-point", "add", "2", "40"], "add", "42"),
    ];
    for (args, entry_point, value) in rows {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run")
            .arg("main.inf")
            .args(args);
        let assert = cmd.assert().success();
        let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
        let tail: Vec<&str> = stdout.lines().rev().take(2).collect();
        let announcement = format!("Invoking '{entry_point}' with wasmtime...");
        assert_eq!(
            tail,
            [value, announcement.as_str()],
            "`infs run main.inf {}` must invoke `{entry_point}` and print {value} last, \
             got stdout: {stdout}",
            args.join(" ")
        );
    }
}

/// A `main` taking an array, which it receives as the address of its elements.
const MAIN_WITH_AN_ARRAY_PARAMETER_SRC: &str =
    "pub fn main(a: [i32; 2]) -> i32 {\n    return a[0] + a[1];\n}\n";

/// A `main` returning an array, which code generation lowers to a function
/// taking the address to write the array to and returning nothing.
const MAIN_RETURNING_AN_ARRAY_SRC: &str =
    "pub fn main() -> [i32; 4] {\n    return [1, 2, 3, 4];\n}\n";

/// A `main` returning a struct, lowered like [`MAIN_RETURNING_AN_ARRAY_SRC`].
const MAIN_RETURNING_A_STRUCT_SRC: &str = "struct Point {\n    x: i32;\n    y: i32;\n}\n\n\
     pub fn main() -> Point {\n    return Point { x: 1, y: 2 };\n}\n";

/// Project mode passes `main` no arguments, so every `main` that takes one is
/// refused before wasmtime is invoked, rather than running on an invented value
/// or failing inside wasmtime in its own words: one declaring an `i32` or an
/// array parameter, and one returning an array or a struct, whose only
/// parameter is the hidden result address. The refusal names what `main`
/// takes and the single-file command that passes it, and nothing is announced.
///
/// Fails if project mode hands `main` arguments of its own again: `0 0` ran
/// every row, the first printing `1` for `x = 0`, the second reading the array
/// at address 0, and the last two writing their result there. Fails too if the
/// refusal stops reading the compiled parameters, which is the only way the
/// last two rows take one.
#[test]
fn project_run_passes_main_no_arguments() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let refusal = format!(
        "Error: `main` takes 1 argument (i32), and project mode passes none. Run the entry file \
         with its arguments after the path: `infs run {} <i32>`.",
        joined(&["src", "main.inf"]).display()
    );
    let rows = [
        ("an i32 parameter", MAIN_WITH_A_PARAMETER_SRC),
        ("an array parameter", MAIN_WITH_AN_ARRAY_PARAMETER_SRC),
        ("an array result", MAIN_RETURNING_AN_ARRAY_SRC),
        ("a struct result", MAIN_RETURNING_A_STRUCT_SRC),
    ];
    for (shape, source) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project(&temp, "demo", source);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        let output = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(
            output.status.code(),
            Some(1),
            "a `main` with {shape} must be refused, got stdout: {stdout}"
        );
        assert_eq!(
            stderr.lines().last(),
            Some(refusal.as_str()),
            "a `main` with {shape} must be refused naming what it takes, got stderr: {stderr}"
        );
        assert!(
            !stdout.contains("Invoking"),
            "a `main` with {shape} must not reach wasmtime, got stdout: {stdout}"
        );
    }
}

/// A `main` returning an array or a struct takes the address to write its
/// result to as its one parameter, which single-file `run` leaves to the
/// command line like any other argument. The rows tell that parameter apart
/// from surplus: with no argument wasmtime has none to bind and fails, an
/// in-bounds address runs to completion, and `-1` (the last byte of the 32-bit
/// address space) fails because the first store through it traps. Each
/// prints no value, since the function returns nothing: the announcement is
/// the last line on stdout.
///
/// Fails, one row each, if `main` given nothing is handed `0 0` again (the
/// first row runs), if its trailing arguments are dropped (the in-bounds row
/// fails), or if anything is put ahead of them, which leaves `-1` as surplus
/// (the last row runs).
#[test]
fn single_file_run_hands_a_compound_returning_main_its_result_address() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let rows: [(&[&str], bool); 3] = [(&[], false), (&["1024"], true), (&["--", "-1"], false)];
    for (shape, source) in [
        ("an array", MAIN_RETURNING_AN_ARRAY_SRC),
        ("a struct", MAIN_RETURNING_A_STRUCT_SRC),
    ] {
        temp.child("main.inf").write_str(source).unwrap();
        for (args, runs) in rows {
            let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
            cmd.env("INFC_PATH", &infc_path)
                .current_dir(temp.path())
                .arg("run")
                .arg("main.inf")
                .args(args);
            let output = cmd.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            assert_eq!(
                output.status.success(),
                runs,
                "`infs run main.inf {}` on a `main` returning {shape} must {}, got stdout: \
                 {stdout}\nstderr: {}",
                args.join(" "),
                if runs { "succeed" } else { "fail" },
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                stdout.lines().last(),
                Some("Invoking 'main' with wasmtime..."),
                "a `main` returning {shape} must print no value, got stdout: {stdout}"
            );
        }
    }
}

/// Project `run` invoked from a nested subdir still builds at the root and runs
/// `<root>/out/main.wasm`.
#[test]
fn project_run_from_subdir_runs_root_wasm() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let subdir = temp.child("src");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(subdir.path())
        .arg("run");

    cmd.assert().success();

    let wasm_at_root = temp.child("out").child("main.wasm");
    assert!(
        wasm_at_root.path().exists(),
        "out/main.wasm should land at the project root: {:?}",
        wasm_at_root.path()
    );
}

/// `infs run` with no manifest anywhere up the tree fails with the remediation
/// error naming `Inference.toml`.
///
/// Project discovery runs before the wasmtime probe, so this error is reachable
/// whether or not wasmtime is installed; the gate below only keeps the rest of the
/// suite's environment assumptions uniform.
#[test]
fn project_run_without_manifest_errors() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("run");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Inference.toml"));
}

/// A project whose manifest exists but `src/main.inf` is missing fails with the
/// entry-point remediation error.
#[test]
fn project_run_missing_entry_point_errors() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("Inference.toml")
        .write_str("[package]\nname = \"demo\"\nversion = \"0.1.0\"\ninfc_version = \"0.1.0\"\n")
        .unwrap();
    // No src/main.inf created.

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("run");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("entry point").and(predicate::str::contains("main.inf")));
}

/// `--entry-point` with a non-`main` value in project mode is rejected with
/// guidance to use single-file mode. This is an argument-validation error, so
/// it fires before the wasmtime check and needs no external tools.
#[test]
fn project_run_rejects_non_main_entry_point() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("run")
        .arg("--entry-point")
        .arg("helper");

    cmd.assert().failure().stderr(
        predicate::str::contains("Project mode always invokes `main`")
            .and(predicate::str::contains("infs run path/to/file.inf")),
    );
}

/// `--entry-point main` (the explicit default) in project mode is allowed — it
/// must not be treated as a custom entry point. Full run, so gated on tools.
#[test]
fn project_run_allows_explicit_main_entry_point() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg("--entry-point")
        .arg("main");

    cmd.assert().success();
}

/// Project mode is structurally arg-free: the first bare token on the command
/// line binds to the positional `path`, which selects *single-file* mode. So
/// `infs run -- ignored-arg` is not "project mode with trailing args"
/// — it is single-file mode with `path = ignored-arg`, which does not exist.
/// This pins the parsing contract that makes the in-code trailing-args warning
/// unreachable through the CLI (the warning is retained as a defensive guard).
#[test]
fn project_run_token_selects_single_file_mode() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("run")
        .arg("--")
        .arg("ignored-arg");

    // Single-file mode: the token is treated as the source path, which is
    // missing -> "Path not found", proving it never entered project mode.
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Path not found: ignored-arg"));
}

/// A compile error in `main.inf` propagates as a non-zero exit, and wasmtime is
/// never invoked (no "Invoking 'main'" line on stdout).
#[test]
fn project_run_propagates_compile_error() {
    if !require_wasmtime() {
        return;
    }

    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_BROKEN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");

    cmd.assert()
        .failure()
        .stdout(predicate::str::contains("Invoking 'main'").not());
}

// Project-mode Manifest Semantics Tests

/// Scaffolds a project whose `Inference.toml` embeds the given `[build]` /
/// `[verification]` body (appended after `[package]`). `manifest_extra` is raw
/// TOML, e.g. `"[build]\nmode = \"proof\"\n"`.
fn scaffold_project_with_manifest(
    dir: &assert_fs::TempDir,
    name: &str,
    main_src: &str,
    manifest_extra: &str,
) {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ninfc_version = \"0.1.0\"\n\n{manifest_extra}"
    );
    dir.child("Inference.toml").write_str(&manifest).unwrap();
    dir.child("src")
        .child("main.inf")
        .write_str(main_src)
        .unwrap();
}

/// Default-manifest (compile) build writes `<root>/out/main.wasm` and creates
/// NO `proofs/` directory — the `proofs/` manifest default must never be
/// forwarded as `--out-dir` in compile mode.
#[test]
fn project_build_default_manifest_no_proofs_dir() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "compile build must write out/main.wasm"
    );
    assert!(
        !temp.child("proofs").path().exists(),
        "compile build must NOT create proofs/ (no --out-dir forwarded)"
    );
    assert!(
        !temp.child("out").child("main.v").path().exists(),
        "compile build must not emit a .v"
    );
}

/// Manifest `[build] mode = "proof"` (default output-dir) produces BOTH the
/// `.wasm` and `.v` under `<root>/proofs/` (the default output-dir is honored
/// in proof mode and `--out-dir` moves both artifacts).
#[test]
fn project_build_manifest_proof_writes_under_proofs() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    assert!(
        temp.child("proofs").child("main.wasm").path().exists(),
        "proof build: .wasm must land under proofs/"
    );
    assert!(
        temp.child("proofs").child("main.v").path().exists(),
        "proof build: .v must land under proofs/"
    );
    // And NOT in out/ (the default location for compile mode).
    assert!(
        !temp.child("out").child("main.wasm").path().exists(),
        "proof build must not also write out/main.wasm"
    );
}

/// Manifest `[verification] output-dir = "artifacts"` in proof mode redirects
/// BOTH artifacts under `<root>/artifacts/`.
#[test]
fn project_build_proof_honors_custom_output_dir() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n\n[verification]\noutput-dir = \"artifacts\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    assert!(
        temp.child("artifacts").child("main.wasm").path().exists(),
        "custom output-dir: .wasm must land under artifacts/"
    );
    assert!(
        temp.child("artifacts").child("main.v").path().exists(),
        "custom output-dir: .v must land under artifacts/"
    );
    assert!(
        !temp.child("proofs").path().exists(),
        "custom output-dir must not also create the default proofs/"
    );
}

/// CLI `--mode compile` overrides a manifest `mode = "proof"` AND ignores
/// `output-dir`: the build writes only `out/main.wasm`, no proofs/, no .v.
#[test]
fn project_build_cli_compile_overrides_manifest_proof() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n\n[verification]\noutput-dir = \"artifacts\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("--mode")
        .arg("compile");
    cmd.assert().success();

    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "CLI compile override must write out/main.wasm"
    );
    assert!(
        !temp.child("proofs").path().exists() && !temp.child("artifacts").path().exists(),
        "CLI compile override must ignore output-dir entirely"
    );
    assert!(
        !temp.child("out").child("main.v").path().exists(),
        "CLI compile override must not emit a .v"
    );
}

/// CLI `--mode proof` on a DEFAULT (compile) manifest uses the default
/// `output-dir` (`proofs/`): both artifacts land under `<root>/proofs/`.
#[test]
fn project_build_cli_proof_on_default_manifest_uses_proofs() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("--mode")
        .arg("proof");
    cmd.assert().success();

    assert!(
        temp.child("proofs").child("main.wasm").path().exists()
            && temp.child("proofs").child("main.v").path().exists(),
        "CLI --mode proof must honor the default output-dir (proofs/)"
    );
}

/// `-v` alone on a default (compile) manifest is NOT treated as effective-proof
/// by `infs`: it forwards only `-v`, no `--out-dir`. `infc` derives proof
/// internally and writes BOTH artifacts to `out/` (output-dir is not consulted
/// — the `-v` ⇄ proof implication belongs to `infc::normalize_args`).
#[test]
fn project_build_v_alone_writes_both_to_out_not_proofs() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");
    cmd.assert().success();

    assert!(
        temp.child("out").child("main.wasm").path().exists()
            && temp.child("out").child("main.v").path().exists(),
        "`-v` alone must write both .wasm and .v to out/ (infc's implication)"
    );
    assert!(
        !temp.child("proofs").path().exists(),
        "`-v` alone must NOT trigger output-dir forwarding"
    );
}

/// Project `run` always builds in compile mode regardless of `[build] mode =
/// "proof"`: it executes fine, the wasm is in `out/`, and no `proofs/` dir is
/// created (proof-mode wasm would carry non-executable custom opcodes).
#[test]
fn project_run_forces_compile_ignoring_manifest_proof() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    cmd.assert().success();

    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "project run must build an executable in out/ even with manifest proof mode"
    );
    assert!(
        !temp.child("proofs").path().exists(),
        "project run must ignore [build] mode/output-dir (no proofs/)"
    );
}

/// `infs new` scaffolds a manifest with an explicit `[build] mode = "compile"`.
/// The full parse+validate round-trip through `from_toml` is unit-tested in
/// `scaffold.rs`; here we assert the user-facing CLI emits the load-bearing
/// field, and that a subsequent project `build` from the scaffold succeeds
/// (proving the loader accepts it end-to-end).
#[test]
fn scaffolded_project_manifest_has_compile_mode() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();

    let mut new_cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    new_cmd
        .current_dir(temp.path())
        .arg("new")
        .arg("demo")
        .arg("--no-git");
    new_cmd.assert().success();

    let project = temp.child("demo");
    let manifest_path = project.child("Inference.toml");
    assert!(
        manifest_path.path().exists(),
        "new must scaffold a manifest"
    );

    let content = std::fs::read_to_string(manifest_path.path()).unwrap();
    assert!(
        content.contains("[build]") && content.contains("mode = \"compile\""),
        "scaffolded manifest must carry an explicit [build] mode = compile"
    );

    // End-to-end: the scaffolded project must build (the loader accepts it).
    let mut build_cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    build_cmd
        .env("INFC_PATH", &infc_path)
        .current_dir(project.path())
        .arg("build");
    build_cmd.assert().success();
    assert!(project.child("out").child("main.wasm").path().exists());
}

/// Old-infc out-dir gate: a stub `infc` reporting ABI `1.0` (no `--out-dir`)
/// paired with a manifest that needs `output-dir` (proof mode) must hard-error
/// with remediation mentioning the required ABI — never emit the flag blind.
///
/// Unix-only: relies on an executable shell stub. The stub cannot actually
/// compile, but the gate fires *before* the spawn, so the hard error is
/// reached deterministically.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_output_dir_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n",
    );

    // Stub infc: reports a non-matching commit and ABI "1.0" (minor 0 → no
    // --out-dir support), exits 0 for the probes.
    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.0\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("--out-dir")
            .and(predicate::str::contains("ABI"))
            .and(predicate::str::contains("output-dir")),
    );
}

// Project-mode `[build] wasm-features` Tests
//
// These pin the observable end of the opt-in: the manifest key must change the
// instruction set of the emitted artifact, be visible in the build log, reach the
// post-build optimizer's feature flags, and be refused rather than forwarded to
// an `infc` that cannot honor it.

/// `src/main.inf` whose struct local forces a stack frame. The frame's zero-fill
/// lowers to `memory.fill` when bulk memory is enabled and to an explicit store
/// sequence when it is not, which makes the instruction-level choice directly
/// observable in the artifact bytes.
const PROJECT_MAIN_STRUCT_SRC: &str = "struct P {\n    x: i32;\n    y: i32;\n}\n\n\
     pub fn main() -> i32 {\n    let p: P = P { x: 1, y: 2 };\n    return p.x + p.y;\n}\n";

/// Validates `bytes` at the pure WebAssembly 1.0 level.
///
/// `WasmFeatures::WASM1` is the MVP plus mutable globals, which is exactly
/// Inference's baseline (every module that allocates a frame exports a mutable
/// `__stack_pointer`). Crucially it excludes `BULK_MEMORY`, so this failing while
/// [`wasm_is_valid`] succeeds *is* the proof that an artifact uses bulk memory —
/// a module valid under `… | BULK_MEMORY` but not under `WASM1` must use
/// something from that proposal.
///
/// Deciding the question with the validator rather than by matching operator
/// names means these tests cannot drift from the compiler's notion of the
/// proposal the way a hand-copied opcode list would.
fn wasm_is_valid_at_wasm_1_0(bytes: &[u8]) -> bool {
    inf_wasmparser::Validator::new_with_features(inf_wasmparser::WasmFeatures::WASM1)
        .validate_all(bytes)
        .is_ok()
}

/// Asserts `bytes` is a valid module that uses bulk memory.
///
/// Stated as the conjunction that pins it exactly: valid under the bulk-inclusive
/// envelope, invalid without it.
fn assert_artifact_uses_bulk_memory(bytes: &[u8], context: &str) {
    assert!(
        wasm_is_valid(bytes),
        "{context}: the artifact must validate under the bulk-inclusive envelope"
    );
    assert!(
        !wasm_is_valid_at_wasm_1_0(bytes),
        "{context}: the artifact validates at pure WebAssembly 1.0, so it does \
         NOT use bulk memory — the feature request did not reach codegen"
    );
}

/// Asserts `bytes` is a valid module that stays within WebAssembly 1.0.
fn assert_artifact_is_wasm_1_0(bytes: &[u8], context: &str) {
    assert!(
        wasm_is_valid_at_wasm_1_0(bytes),
        "{context}: the artifact must validate at pure WebAssembly 1.0"
    );
}

/// The echo line `infs` prints for a resolved non-empty feature set.
const WASM_FEATURES_ECHO: &str = "wasm-features: bulk-memory";

/// Asserts the feature echo appears exactly once in `stdout`, as a complete line,
/// and that the superseded bare `features:` wording appears nowhere.
///
/// A `contains` assertion cannot pin the wording here: `"wasm-features:
/// bulk-memory"` *contains* `"features: bulk-memory"`, so a substring match is
/// satisfied by either spelling and would silently accept a rename in either
/// direction. Whole-line equality fixes exactly one spelling — a regression to the
/// bare wording yields zero matches and fails — and counting pins that one build
/// echoes once. The explicit negative additionally catches a second echo being
/// added alongside the first rather than replacing it.
fn assert_echoes_features_once(stdout: &str) {
    let matches = stdout
        .lines()
        .filter(|line| line.trim() == WASM_FEATURES_ECHO)
        .count();
    assert_eq!(
        matches, 1,
        "expected exactly one `{WASM_FEATURES_ECHO}` line, found {matches} in:\n{stdout}"
    );
    assert!(
        !stdout
            .lines()
            .any(|line| line.trim_start().starts_with("features:")),
        "no line may use the superseded bare `features:` wording, got:\n{stdout}"
    );
}

/// The stdout of a successful `infs` invocation, as a string.
fn stdout_of(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&assert.get_output().stdout).into_owned()
}

/// Reads `<root>/out/main.wasm`, asserting it exists.
fn read_project_artifact(temp: &assert_fs::TempDir) -> Vec<u8> {
    let path = temp.child("out").child("main.wasm");
    assert!(
        path.path().exists(),
        "the build must have produced out/main.wasm"
    );
    std::fs::read(path.path()).expect("read out/main.wasm")
}

/// The baseline this feature is measured against: with no `wasm-features` key the
/// artifact is pure WebAssembly 1.0 (no bulk operator) and nothing is echoed.
#[test]
fn project_build_without_wasm_features_emits_no_bulk_memory() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_STRUCT_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("features:").not());

    assert_artifact_is_wasm_1_0(
        &read_project_artifact(&temp),
        "a build with no wasm-features key",
    );
}

/// `[build] wasm-features = ["bulk-memory"]` reaches `infc` and changes the
/// emitted instruction set, and the resolved set is echoed once to stdout.
#[test]
fn project_build_with_bulk_memory_emits_a_bulk_operator() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_features_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_uses_bulk_memory(&read_project_artifact(&temp), "an opted-in project build");
}

/// The same opted-in project with `[build.wasm-opt]`: the pre-optimization scan
/// sees the bulk operator codegen now emits, so the optimizer invocation carries
/// `--enable-bulk-memory`. Without it Binaryen would refuse to parse the input.
#[test]
fn wasm_opt_enables_bulk_memory_for_a_feature_opted_project() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n\n[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let invocations = optimizer_invocations(log.path());
    assert_eq!(
        invocations.len(),
        1,
        "wasm-opt must be spawned exactly once, got: {invocations:?}"
    );
    let args = &invocations[0];
    assert_eq!(args.len(), 7, "unexpected argument count: {args:?}");
    assert_eq!(args[0], "-Oz");
    assert_eq!(args[1], "--mvp-features");
    assert_eq!(args[2], "--enable-mutable-globals");
    assert_eq!(
        args[3], "--enable-bulk-memory",
        "the input carries bulk memory, so Binaryen must be told to parse it"
    );
    assert_eq!(file_name_of(&args[4]), Some("main.wasm"));
    assert_eq!(args[5], "-o");
    assert_eq!(file_name_of(&args[6]), Some("main.wasm.opt"));
}

/// Old-infc wasm-features gate: a stub `infc` reporting ABI `1.1` — new enough
/// for `--out-dir`, too old for `--wasm-features` — paired with a manifest that
/// requests a feature must hard-error naming the required ABI and both
/// remediations. It must never forward the flag blind, and must not claim what
/// the older `infc` would emit instead (nothing in the ABI reveals that).
///
/// Unix-only: relies on an executable shell stub. The stub cannot compile
/// anything, but the gate fires before the spawn, so the error is deterministic.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_wasm_features_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.1\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("--wasm-features")
            .and(predicate::str::contains("1.2"))
            .and(predicate::str::contains("update the toolchain"))
            .and(predicate::str::contains("[build] wasm-features")),
    );
}

/// Single-file mode honors the enclosing project's `wasm-features`: building
/// `src/main.inf` by path must not silently emit a module at a different
/// instruction level than `infs build` does for the same project.
#[test]
fn single_file_build_honors_enclosing_manifest_wasm_features() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(std::path::Path::new("src").join("main.inf"));
    assert_echoes_features_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_uses_bulk_memory(
        &read_project_artifact(&temp),
        "a single-file build inside an opted-in project",
    );
}

/// A source outside any project takes the defaults: no manifest walk result, no
/// feature request, no error, and a plain WebAssembly 1.0 artifact.
#[test]
fn single_file_build_outside_a_project_defaults_to_wasm_1_0() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let source = temp.child("standalone.inf");
    source.write_str(PROJECT_MAIN_STRUCT_SRC).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("standalone.inf");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("features:").not());

    let bytes = std::fs::read(temp.child("out").child("standalone.wasm").path())
        .expect("read out/standalone.wasm");
    assert_artifact_is_wasm_1_0(&bytes, "a manifest-free single-file build");
}

/// Mode-independence, the invariant that keeps proof artifacts meaningful: a
/// proof-mode build with `wasm-features` emits the same instruction set a
/// compile-mode build would, and the Rocq translation describes it. A `.v` that
/// disagreed with the shipped `.wasm` would be worthless as a proof artifact, so
/// no code path may gate the feature on the build mode.
///
/// Proof mode also forwards `--out-dir`, so both artifacts land under `proofs/`.
#[test]
fn proof_build_with_bulk_memory_agrees_between_the_wasm_and_the_v() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nmode = \"proof\"\nwasm-features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_features_once(&stdout_of(&cmd.assert().success()));

    let wasm = std::fs::read(temp.child("proofs").child("main.wasm").path())
        .expect("proof mode must write proofs/main.wasm");
    assert_artifact_uses_bulk_memory(
        &wasm,
        "a proof-mode build (the feature must not be gated on mode)",
    );

    let translation = std::fs::read_to_string(temp.child("proofs").child("main.v").path())
        .expect("proof mode must write proofs/main.v");
    assert!(
        translation.contains("BI_memory_fill"),
        "the Rocq translation must describe the operator the .wasm carries"
    );
}

/// Project-mode `infs run` shares the project-build path, so the manifest's
/// `wasm-features` governs the artifact it executes too. The bulk-bearing module
/// must also still execute: `main` returns `1 + 2`. (Single-file `run` is covered
/// separately — it reaches `infc` by a different route.)
#[test]
fn project_run_honors_wasm_features_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_features_once(&stdout);
    assert!(
        stdout.contains('3'),
        "wasmtime must print main's return value (1 + 2), got:\n{stdout}"
    );

    assert_artifact_uses_bulk_memory(
        &read_project_artifact(&temp),
        "the artifact project-mode `run` executed",
    );
}

/// The wire spelling, against an `infc` reached through the ABI branch.
///
/// Every real-`infc` test here takes the `commit_matched` short-circuit, because
/// `infs` and `infc` are built from the same tree in dev and CI — so none of them
/// exercises the `minor >= 2` positive branch, and none observes what actually
/// lands on the command line. This stub reports a mismatched commit and ABI 1.2,
/// forcing that branch, and logs its argv so the flag and its value can be
/// checked as adjacent argv entries (a single `--wasm-features=…` token or a
/// space-split value would both fail this).
///
/// The stub cannot compile, so no artifact appears; with no `[build.wasm-opt]`
/// table the post-build step is a no-op and the build still succeeds.
#[cfg(unix)]
#[test]
fn wasm_features_reaches_infc_as_two_adjacent_argv_entries() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );
    let argv_log = temp.child("argv.log");

    let stub = temp.child("infc_stub");
    stub.write_str(&format!(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '{}.2\\n'; exit 0 ;;\n\
           *) printf '%s\\n' \"$@\" >> '{}'; exit 0 ;;\n\
         esac\n",
        inference_compiler_interface::COMPILER_ABI_MAJOR,
        argv_log.path().display()
    ))
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_features_once(&stdout_of(&cmd.assert().success()));

    let logged = std::fs::read_to_string(argv_log.path()).expect("the stub must log its argv");
    let argv: Vec<&str> = logged.lines().collect();
    let flag_positions: Vec<usize> = argv
        .iter()
        .enumerate()
        .filter(|(_, arg)| **arg == "--wasm-features")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(
        flag_positions.len(),
        1,
        "`--wasm-features` must be forwarded exactly once, got argv: {argv:?}"
    );
    assert_eq!(
        argv.get(flag_positions[0] + 1),
        Some(&"bulk-memory"),
        "the flag's value must be the next argv entry, got argv: {argv:?}"
    );
}

/// The ABI gate on the single-file `build` route. After the shared forwarder
/// extraction there is one gate, but each route into it is pinned separately —
/// a route that forgot to probe would fail here and nowhere else.
#[cfg(unix)]
#[test]
fn single_file_build_old_infc_with_wasm_features_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.1\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build")
        .arg(std::path::Path::new("src").join("main.inf"));

    cmd.assert().failure().stderr(
        predicate::str::contains("--wasm-features")
            .and(predicate::str::contains("1.2"))
            .and(predicate::str::contains("Inference.toml")),
    );
}

/// Single-file `run` honors the enclosing manifest's `wasm-features` too.
///
/// This is the invocation that would otherwise reopen the hole: `infs run
/// src/main.inf` compiles through a different `infc` invocation than `infs build`
/// does and overwrites the same `out/main.wasm`, so a version of this path that
/// ignored the key would leave the project's shipped artifact at whichever
/// instruction level the last command happened to use.
#[test]
fn single_file_run_honors_enclosing_manifest_wasm_features() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_features_once(&stdout);
    assert!(
        stdout.contains('3'),
        "wasmtime must print main's return value (1 + 2), got:\n{stdout}"
    );

    assert_artifact_uses_bulk_memory(
        &read_project_artifact(&temp),
        "the artifact single-file `run` executed",
    );
}

/// The ABI gate covers single-file `run` as well: a stub `infc` reporting 1.1 is
/// refused rather than handed a flag it cannot honor. Unix-only (executable stub);
/// wasmtime is never reached because the gate fires during compilation.
#[cfg(unix)]
#[test]
fn single_file_run_old_infc_with_wasm_features_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n",
    );

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.1\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("--wasm-features").and(predicate::str::contains("1.2")));
}

/// Real-binary end-to-end: a genuine Binaryen `wasm-opt` accepts and optimizes a
/// bulk-bearing artifact.
///
/// The fake-optimizer test proves the flag is *passed*; only a real Binaryen
/// proves it is *sufficient*. Binaryen hard-rejects `0xFC` bulk opcodes unless
/// told to parse them, so without `--enable-bulk-memory` this fails at the
/// optimizer rather than in any assertion. The result must still validate, and
/// must still use bulk memory — `wasm-opt` is not permitted to quietly lower it
/// away into something the re-validation envelope would also accept.
#[test]
fn wasm_opt_real_binary_optimizes_a_bulk_bearing_artifact() {
    let Some(infc_path) = require_infc() else {
        return;
    };
    if !require_wasm_opt() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_STRUCT_SRC,
        "[build]\nwasm-features = [\"bulk-memory\"]\n\n[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("wasm-opt -Oz: main.wasm"));

    assert_artifact_uses_bulk_memory(
        &read_project_artifact(&temp),
        "the real-Binaryen optimized artifact",
    );
}

/// A manifest key no table knows is a build error naming the offending key —
/// previously-ignored junk is now surfaced rather than silently doing nothing.
#[test]
fn project_build_rejects_an_unknown_manifest_key() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nwasm_features = [\"bulk-memory\"]\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("wasm_features").and(predicate::str::contains("wasm-features")),
    );
}

// `[wasm-dependencies]` and `-L` Forwarding Tests
//
// `infc` resolves `use { … } from <module>` from `--wasm-dep`, `-L` and
// `INFERENCE_WASM_LIB_PATH` alone, so a route that forwards none of them cannot
// link an external at all — and in proof mode cannot emit its `.v`. All four
// compilation routes are covered here (project `build`, project `run`,
// single-file `build`, single-file `run`), because a project is only as runnable
// as its least-equipped route: `infs build src/main.inf` linking where `infs run
// src/main.inf` does not is the shape of the bug these pin against, and the two
// commands overwrite the same artifact. Each route is pinned at both ends: the
// wire spelling it puts on the command line, and the end-to-end link through a
// real `infc` with no environment variable in play.

/// `src/main.inf` that binds an external: the declaration, the `use` that binds
/// it to the logical module `arith`, and a `main` whose value only the linked
/// function can produce. Unlinkable unless the dependency reaches `infc`.
const PROJECT_MAIN_EXTERN_SRC: &str = "external fn sum(a: i32, b: i32) -> i32;\n\
     use { sum } from arith;\n\n\
     pub fn main() -> i32 {\n    return sum(40, 2);\n}\n";

/// The library [`PROJECT_MAIN_EXTERN_SRC`] binds against, compiled on its own
/// and vendored into the dependent project as `libs/arith.wasm`.
const ARITH_LIB_SRC: &str = "pub fn sum(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n";

/// The manifest table declaring that dependency. The declared path is written in
/// the manifest's own platform-independent spelling; `infs` resolves it against
/// the project root before forwarding it.
const ARITH_DEPENDENCY_TABLE: &str =
    "[wasm-dependencies]\narith = { path = \"libs/arith.wasm\" }\n";

/// Writes an executable `infc` stub named `infc_stub` under `dir` that reports a
/// mismatched commit and the current ABI, and appends the argv of every
/// non-probe invocation — everything but the `--commit-hash` and `--abi-version`
/// handshake calls, one entry per line — to `log`. Returns the stub's path.
///
/// The mismatched commit is what makes the stub useful: every real-`infc` test
/// here takes the `commit_matched` short-circuit, so none of them observes what
/// actually lands on the command line. The stub cannot compile, so no artifact
/// appears; with no `[build.wasm-opt]` table the post-build step is a no-op and a
/// `build` through it still succeeds.
///
/// The handshake calls leave no trace in `log`; a test that needs to *count*
/// them reaches for [`write_infc_stub`] with a probe log instead.
///
/// Unix-only: relies on an executable shell script.
#[cfg(unix)]
fn write_argv_logging_infc_stub(
    dir: &assert_fs::TempDir,
    log: &std::path::Path,
) -> std::path::PathBuf {
    write_infc_stub(dir, "infc_stub", log, None)
}

/// The general form of [`write_argv_logging_infc_stub`]: an `infc` stub written
/// under `dir` as `name`, logging non-probe argv to `argv_log` and — when
/// `probe_log` is given — one line per handshake probe to that second file.
///
/// `name` exists because a stub bakes in one log path: two commands whose argv
/// must be compared need two stubs side by side in one project directory, and
/// the fixed name would have the second overwrite the first.
///
/// `probe_log` is what makes the handshake observable at all. The probe arms
/// answer and exit without touching `argv_log`, and a mismatched-commit stub
/// prints nothing a caller could see, so an invocation that probes is otherwise
/// indistinguishable from one that does not — and the rule that single-file
/// `run` probes *only* to gate a feature request would be unpinnable.
///
/// Unix-only: relies on an executable shell script.
#[cfg(unix)]
fn write_infc_stub(
    dir: &assert_fs::TempDir,
    name: &str,
    argv_log: &std::path::Path,
    probe_log: Option<&std::path::Path>,
) -> std::path::PathBuf {
    write_infc_stub_reporting(
        dir,
        name,
        argv_log,
        probe_log,
        "nope",
        inference_compiler_interface::COMPILER_ABI_MINOR,
    )
}

/// [`write_infc_stub`] with the handshake answers supplied: `--commit-hash`
/// prints `commit` and `--abi-version` prints the current major with
/// `abi_minor`.
///
/// Both are parameters because an ABI gate has two ways to be cleared, and a
/// test of one must be able to hold the other shut: a stub reporting a minor
/// below the gate *and* the commit `infs` was built from is the only arrangement
/// in which a forwarded flag proves the commit-match short-circuit fired.
///
/// Unix-only: relies on an executable shell script.
#[cfg(unix)]
fn write_infc_stub_reporting(
    dir: &assert_fs::TempDir,
    name: &str,
    argv_log: &std::path::Path,
    probe_log: Option<&std::path::Path>,
    commit: &str,
    abi_minor: u32,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let record_probe = probe_log.map_or_else(String::new, |log| {
        format!("printf '%s\\n' \"$1\" >> '{}'; ", log.display())
    });

    let stub = dir.child(name);
    stub.write_str(&format!(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) {record_probe}printf '{commit}\\n'; exit 0 ;;\n\
           --abi-version) {record_probe}printf '{}.{abi_minor}\\n'; exit 0 ;;\n\
           *) printf '%s\\n' \"$@\" >> '{}'; exit 0 ;;\n\
         esac\n",
        inference_compiler_interface::COMPILER_ABI_MAJOR,
        argv_log.display()
    ))
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();
    stub.path().to_path_buf()
}

/// The argv entry immediately following each occurrence of `flag`, in order of
/// appearance.
///
/// Adjacency is the property under test, and this expresses it exactly: a fused
/// `--flag=value` token never matches `flag` and yields no entry at all, while a
/// value split across entries leaves only its first word here — an expectation on
/// the result fails for either spelling. A flag in final position (its value
/// dropped) yields `None` rather than vanishing.
#[cfg(unix)]
fn argv_values_after<'a>(argv: &[&'a str], flag: &str) -> Vec<Option<&'a str>> {
    argv.iter()
        .enumerate()
        .filter(|(_, entry)| **entry == flag)
        .map(|(index, _)| argv.get(index + 1).copied())
        .collect()
}

/// The raw newline-separated argv a stub logged.
///
/// Returned as one owned `String` rather than the split entries because the
/// entries borrow from it: a caller keeps this alive and splits it in place, so
/// the `&str` slices it feeds to [`argv_values_after`] outlive the call.
#[cfg(unix)]
fn logged_argv(log: &std::path::Path) -> String {
    std::fs::read_to_string(log).expect("the stub must log its argv")
}

/// The handshake probes a stub recorded, one flag per entry.
///
/// An absent file is the zero-probe outcome, not a missing log: the stub creates
/// it on its first append, so a command that never probed leaves no file at all.
/// Deliberately not [`logged_argv`]'s `expect`, which would report that outcome
/// as a broken fixture rather than as the result under test.
#[cfg(unix)]
fn logged_probes(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Compiles [`ARITH_LIB_SRC`] with the real `infc` in a temp directory of its own
/// and returns the emitted module bytes.
///
/// The dependency is a genuine compiler artifact rather than a checked-in blob:
/// what these tests link must be what `infc` emits today, or a change to the
/// module shape would leave them linking a stale fixture.
fn build_arith_library(infc_path: &std::path::Path) -> Vec<u8> {
    build_library(infc_path, "arith", ARITH_LIB_SRC)
}

/// Compiles `source` on its own with the real `infc` and returns the `.wasm`
/// bytes, for vendoring into a dependent project as a `[wasm-dependencies]`
/// entry.
fn build_library(infc_path: &std::path::Path, name: &str, source: &str) -> Vec<u8> {
    let lib = assert_fs::TempDir::new().unwrap();
    let entry = format!("{name}.inf");
    lib.child(&entry).write_str(source).unwrap();

    let mut cmd = Command::new(infc_path);
    cmd.current_dir(lib.path()).arg(&entry);
    cmd.assert().success();

    std::fs::read(lib.child("out").child(format!("{name}.wasm")).path())
        .unwrap_or_else(|e| panic!("infc must produce out/{name}.wasm for the library: {e}"))
}

/// Scaffolds a project that binds the `arith` external: the manifest declares the
/// dependency, `src/main.inf` binds `sum`, and `libs/arith.wasm` holds `library`.
fn scaffold_project_with_arith_dependency(dir: &assert_fs::TempDir, library: &[u8]) {
    scaffold_project_with_manifest(dir, "demo", PROJECT_MAIN_EXTERN_SRC, ARITH_DEPENDENCY_TABLE);
    dir.child("libs")
        .child("arith.wasm")
        .write_binary(library)
        .unwrap();
}

/// The wire spelling of external-module forwarding on the project `build` route.
///
/// Three properties at once, none of them observable through a real `infc`: both
/// spellings of the lib-dir flag reach `infc` as `--wasm-lib-dir` plus an
/// adjacent value, in the order given; the manifest dependency is forwarded
/// exactly once; and its value is the declared path resolved against the project
/// *root*, absolute — the resolution the manifest promises, independent of any
/// working directory.
#[cfg(unix)]
#[test]
fn project_build_forwards_lib_dirs_and_manifest_dep_to_infc() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        ARITH_DEPENDENCY_TABLE,
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    // Two real directories, passed through the two spellings of the same flag.
    let first = temp.child("vendor-a");
    first.create_dir_all().unwrap();
    let second = temp.child("vendor-b");
    second.create_dir_all().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build")
        .arg("-L")
        .arg(first.path())
        .arg("--wasm-lib-dir")
        .arg(second.path());
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![
            Some(first.path().to_str().unwrap()),
            Some(second.path().to_str().unwrap()),
        ],
        "both lib-dir spellings must reach infc as `--wasm-lib-dir`, in the \
         order given, got argv: {argv:?}"
    );

    let expected_dep = format!(
        "arith={}",
        temp.path()
            .canonicalize()
            .unwrap()
            .join("libs")
            .join("arith.wasm")
            .display()
    );
    assert_eq!(
        argv_values_after(&argv, "--wasm-dep"),
        vec![Some(expected_dep.as_str())],
        "the manifest dependency must be forwarded exactly once, as \
         `<name>=<path resolved against the project root>`, got argv: {argv:?}"
    );
}

/// A *relative* lib dir keeps the meaning it had at the shell.
///
/// The project route spawns `infc` with its working directory set to the project
/// root, so a lib dir forwarded verbatim would be re-read against the root rather
/// than against the directory the user typed it in. Here `-L ../libs` is passed
/// from `<root>/src`, where it names `<root>/libs`; re-anchored to the root it
/// would name `<root>/../libs` — outside the project, and a same-named `.wasm`
/// sitting there would link silently in place of the intended one. The absolute
/// dir alongside it pins the other half: joining must leave it untouched.
///
/// The expectation is built from the *canonicalized* subdirectory because
/// `std::env::current_dir()` in the child reports the symlink-resolved path,
/// which on macOS differs from the temp path this test holds.
#[cfg(unix)]
#[test]
fn project_build_anchors_a_relative_lib_dir_to_the_invocation_directory() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        ARITH_DEPENDENCY_TABLE,
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    // `<root>/libs` is what `../libs` names from `<root>/src`; the root-anchored
    // reading, `<root>/../libs`, is the temp directory's parent.
    temp.child("libs").create_dir_all().unwrap();
    let absolute = temp.child("vendor");
    absolute.create_dir_all().unwrap();

    let invocation_dir = temp.child("src");
    let relative = std::path::Path::new("..").join("libs");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(invocation_dir.path())
        .arg("build")
        .arg("-L")
        .arg(&relative)
        .arg("-L")
        .arg(absolute.path());
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let anchored = invocation_dir
        .path()
        .canonicalize()
        .unwrap()
        .join(&relative)
        .display()
        .to_string();
    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![
            Some(anchored.as_str()),
            Some(absolute.path().to_str().unwrap()),
        ],
        "a relative lib dir must reach infc anchored at the invocation \
         directory (`{anchored}`), and an absolute one unchanged, got argv: \
         {argv:?}"
    );
}

/// Every declared dependency is forwarded, not just the first, and in the
/// manifest resolution's name order — so two manifests differing only in the
/// order they list the same dependencies produce the same `infc` invocation.
/// Declared here in reverse of the expected order, which a straight iteration
/// over the declarations would preserve.
#[cfg(unix)]
#[test]
fn project_build_forwards_every_manifest_dependency_in_name_order() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        "[wasm-dependencies]\n\
         zeta = { path = \"libs/zeta.wasm\" }\n\
         alpha = { path = \"libs/alpha.wasm\" }\n",
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let root = temp.path().canonicalize().unwrap();
    let alpha = format!("alpha={}", root.join("libs").join("alpha.wasm").display());
    let zeta = format!("zeta={}", root.join("libs").join("zeta.wasm").display());
    assert_eq!(
        argv_values_after(&argv, "--wasm-dep"),
        vec![Some(alpha.as_str()), Some(zeta.as_str())],
        "every declaration must be forwarded, in name order, got argv: {argv:?}"
    );
}

/// Neutrality: a project that declares no dependency and passes no lib dir gets
/// neither flag on the command line. The forwarding is inert for the projects
/// that do not bind externals, which is nearly all of them.
#[cfg(unix)]
#[test]
fn project_build_without_dependencies_forwards_no_external_flags() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert!(
        argv_values_after(&argv, "--wasm-dep").is_empty()
            && argv_values_after(&argv, "--wasm-lib-dir").is_empty(),
        "a project with no externals must get neither flag, got argv: {argv:?}"
    );
}

/// The same wire spelling on the project `run` route, driven by the manifest
/// alone: a route that dropped the declaration would leave every project binding
/// `use { … } from <module>` unrunnable, whatever the invocation passed.
///
/// This invocation passes no `-L`, so none is forwarded — the assertion below
/// pins that the manifest path emits the dependency flag *without* dragging an
/// empty lib-dir flag onto the command line. The `-L` route itself is pinned
/// separately by
/// [`project_run_forwards_a_lib_dir_anchored_to_the_invocation_directory`].
///
/// wasmtime is checked before the build, hence the gate. The stub compiles
/// nothing, so `out/main.wasm` never appears and the command fails *after* the
/// build step — that exact failure is what proves the build ran at all.
#[cfg(unix)]
#[test]
fn project_run_forwards_manifest_dep_to_infc() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        ARITH_DEPENDENCY_TABLE,
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run");
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let expected_dep = format!(
        "arith={}",
        temp.path()
            .canonicalize()
            .unwrap()
            .join("libs")
            .join("arith.wasm")
            .display()
    );
    assert_eq!(
        argv_values_after(&argv, "--wasm-dep"),
        vec![Some(expected_dep.as_str())],
        "project `run` must forward the manifest dependency, got argv: {argv:?}"
    );
    assert!(
        argv_values_after(&argv, "--wasm-lib-dir").is_empty(),
        "no `-L` was passed on this invocation, so none may be forwarded, got \
         argv: {argv:?}"
    );
}

/// The project `run` route forwards its own `-L`, anchored to the invocation
/// directory exactly as project `build` does.
///
/// Project `run` re-anchors `infc` to the project root, so a lib dir forwarded
/// verbatim would be re-read from there rather than from the directory the user
/// typed it in. `-L ../libs` is passed from `<root>/src`, where it names
/// `<root>/libs`; left verbatim it would name `<root>/../libs` — outside the
/// project, where a same-named `.wasm` would link silently in place of the
/// intended one. The absolute dir alongside it pins the other half: joining must
/// leave it untouched.
///
/// Two failures are caught: a `run` that never grew the flag (clap rejects `-L`
/// and nothing is logged), and a `run` that grew it but still hands the shared
/// project helper an empty slice (the flag never reaches the wire). The
/// expectation is built from the *canonicalized* subdirectory because
/// `std::env::current_dir()` in the child reports the symlink-resolved path,
/// which on macOS differs from the temp path this test holds.
#[cfg(unix)]
#[test]
fn project_run_forwards_a_lib_dir_anchored_to_the_invocation_directory() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    temp.child("libs").create_dir_all().unwrap();
    let absolute = temp.child("vendor");
    absolute.create_dir_all().unwrap();

    let invocation_dir = temp.child("src");
    let relative = std::path::Path::new("..").join("libs");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(invocation_dir.path())
        .arg("run")
        .arg("-L")
        .arg(&relative)
        .arg("-L")
        .arg(absolute.path());
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let anchored = invocation_dir
        .path()
        .canonicalize()
        .unwrap()
        .join(&relative)
        .display()
        .to_string();
    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![
            Some(anchored.as_str()),
            Some(absolute.path().to_str().unwrap()),
        ],
        "project `run` must forward a relative lib dir anchored at the \
         invocation directory (`{anchored}`), and an absolute one unchanged, \
         got argv: {argv:?}"
    );
}

/// The end-to-end acceptance: a project whose sources bind an external links in
/// proof mode and emits both artifacts, with no environment workaround.
///
/// `INFERENCE_WASM_LIB_PATH` is explicitly removed — it is `infc`'s last-resort
/// search tier and the very workaround this replaces, so an inherited value would
/// let a passing run prove nothing about the manifest. The `.v` is the load-bearing
/// half: external resolution runs before code generation, so a proof build that
/// cannot resolve produces no translation at all.
#[test]
fn project_proof_build_links_a_manifest_dependency_without_env() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let library = build_arith_library(&infc_path);
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_arith_dependency(&temp, &library);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("INFERENCE_WASM_LIB_PATH")
        .current_dir(temp.path())
        .arg("build")
        .arg("--mode")
        .arg("proof");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Linked 1 external module"));

    let wasm = std::fs::read(temp.child("proofs").child("main.wasm").path())
        .expect("a linked proof build must write proofs/main.wasm");
    assert!(!wasm.is_empty(), "the linked .wasm must not be empty");

    let translation = std::fs::read_to_string(temp.child("proofs").child("main.v").path())
        .expect("a linked proof build must write proofs/main.v");
    assert!(!translation.is_empty(), "the linked .v must not be empty");
}

/// The linked external actually executes: project `run` on the same project
/// prints `sum(40, 2)`. Resolution reaching `infc` is necessary but not
/// sufficient — this pins that what `run` executes is a module with the
/// dependency's code merged in, not one left with an unresolved import.
#[test]
fn project_run_executes_a_linked_manifest_dependency() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let library = build_arith_library(&infc_path);
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_arith_dependency(&temp, &library);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("INFERENCE_WASM_LIB_PATH")
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        stdout.contains("42"),
        "wasmtime must print the linked call's result (40 + 2), got:\n{stdout}"
    );
}

/// Two files of one project each declare `external fn scale` and bind it to a
/// *different* library. Executed end to end through the project front end.
///
/// The project route is the one seam where the merged arena is built from a real
/// source tree rather than assembled in a test, and the whole program is one
/// `infc` invocation — so both files' `scale` calls pass through a single
/// compilation with a single import table. Nothing before execution distinguishes
/// a per-file resolution from a program-wide one: the declarations agree on name
/// and signature, so either wiring type-checks, links and validates. Only the
/// value says which library ran. `libA` multiplies by 999 and `libB` by 7, and
/// `main` reports both at once as `1998 * 100 + 14`.
#[test]
fn project_run_resolves_a_same_named_extern_per_file() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let lib_a = build_library(
        &infc_path,
        "libA",
        "pub fn scale(a: i32) -> i32 {\n    return a * 999;\n}\n",
    );
    let lib_b = build_library(
        &infc_path,
        "libB",
        "pub fn scale(a: i32) -> i32 {\n    return a * 7;\n}\n",
    );

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        "use sib;\n\n\
         external fn scale(a: i32) -> i32;\n\
         use { scale } from libA;\n\n\
         pub fn main() -> i32 {\n    return scale(2) * 100 + sib::via_b(2);\n}\n",
        "[wasm-dependencies]\n\
         libA = { path = \"libs/libA.wasm\" }\n\
         libB = { path = \"libs/libB.wasm\" }\n",
    );
    temp.child("src")
        .child("sib.inf")
        .write_str(
            "external fn scale(a: i32) -> i32;\n\
             use { scale } from libB;\n\n\
             pub fn via_b(x: i32) -> i32 {\n    return scale(x);\n}\n",
        )
        .unwrap();
    temp.child("libs")
        .child("libA.wasm")
        .write_binary(&lib_a)
        .unwrap();
    temp.child("libs")
        .child("libB.wasm")
        .write_binary(&lib_b)
        .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("INFERENCE_WASM_LIB_PATH")
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        stdout.contains("199814"),
        "each file's `scale` must reach its own library (1998 via libA, 14 via libB); \
         201798 would mean both calls funnelled into libA, got:\n{stdout}"
    );
}

/// Scaffolds a throwaway project with a logging `infc` stub, runs `infs run`
/// with `args` from the project root, and returns the argv the stub recorded.
///
/// Each call gets its own temp directory and stub: the stub bakes in one log
/// path and appends to it, so two invocations sharing a stub would produce a log
/// no caller could attribute. The command is asserted to fail — the stub
/// compiles nothing, so the missing-artifact guard always fires — which is what
/// proves the spawn happened before the log is read.
#[cfg(unix)]
fn single_file_run_logged_argv(args: &[&str]) -> String {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .args(args);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    logged_argv(argv_log.path())
}

/// Single-file `run` forwards the enclosing manifest's dependency, as the
/// project routes do.
///
/// This is the route the bug lived on: `infs build src/main.inf` resolved the
/// manifest's `[wasm-dependencies]` and `infs run src/main.inf` did not, so a
/// project binding `use { … } from <module>` could be built but not run — and
/// because the two commands write the same `out/main.wasm`, running one file of
/// such a project first destroyed the linked artifact and then failed to
/// re-link it.
///
/// The value must be absolute and appear exactly once: the manifest resolves its
/// declarations against the project root, and single-file mode spawns `infc`
/// without setting a working directory, so a path left relative to the root
/// would be re-read against whatever directory the user happened to invoke from.
///
/// wasmtime is checked before compilation, hence the gate. The expectation is
/// built from the *canonicalized* root because the child reports its working
/// directory symlink-resolved, which on macOS differs from the temp path held
/// here.
#[cfg(unix)]
#[test]
fn single_file_run_forwards_manifest_dep_to_infc() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        ARITH_DEPENDENCY_TABLE,
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let expected_dep = format!(
        "arith={}",
        temp.path()
            .canonicalize()
            .unwrap()
            .join("libs")
            .join("arith.wasm")
            .display()
    );
    assert_eq!(
        argv_values_after(&argv, "--wasm-dep"),
        vec![Some(expected_dep.as_str())],
        "single-file `run` must forward the enclosing manifest's dependency \
         exactly once, as `<name>=<path resolved against the project root>`, \
         got argv: {argv:?}"
    );
    assert!(
        argv_values_after(&argv, "--wasm-lib-dir").is_empty(),
        "no `-L` was passed on this invocation, so none may be forwarded, got \
         argv: {argv:?}"
    );
}

/// Every declared dependency reaches `infc`, not just the first, and in the
/// manifest resolution's name order — so two manifests differing only in the
/// order they list the same dependencies produce the same invocation, and so
/// single-file `run` agrees with the project routes on that order. Declared here
/// in reverse of the expected order, which a straight iteration over the
/// declarations would preserve.
#[cfg(unix)]
#[test]
fn single_file_run_forwards_every_manifest_dependency_in_name_order() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        "[wasm-dependencies]\n\
         zeta = { path = \"libs/zeta.wasm\" }\n\
         alpha = { path = \"libs/alpha.wasm\" }\n",
    );
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    let root = temp.path().canonicalize().unwrap();
    let alpha = format!("alpha={}", root.join("libs").join("alpha.wasm").display());
    let zeta = format!("zeta={}", root.join("libs").join("zeta.wasm").display());
    assert_eq!(
        argv_values_after(&argv, "--wasm-dep"),
        vec![Some(alpha.as_str()), Some(zeta.as_str())],
        "every declaration must be forwarded, in name order, got argv: {argv:?}"
    );
}

/// A relative `-L` reaches `infc` **verbatim** on the single-file route — the
/// deliberate mirror image of the project route's anchoring.
///
/// Single-file mode never sets the child's working directory, so `infc` inherits
/// the invocation directory and a relative dir already resolves against the one
/// the user typed it in. Anchoring it here would be a double correction: `-L
/// ../libs` passed from `<root>/src` would be rewritten to an absolute path that
/// happens to name the same directory today, and to the *wrong* directory the
/// moment anchoring and inheritance disagree.
///
/// This is the guard against "fixing" the asymmetry by copying the project
/// route's `cwd.join`: adding one turns the first logged value into an absolute
/// path and fails this assertion. The absolute dir alongside it pins that
/// verbatim forwarding is not doing anything to well-formed input either.
#[cfg(unix)]
#[test]
fn single_file_run_forwards_a_relative_lib_dir_verbatim() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    temp.child("libs").create_dir_all().unwrap();
    let absolute = temp.child("vendor");
    absolute.create_dir_all().unwrap();

    let invocation_dir = temp.child("src");
    let relative = std::path::Path::new("..").join("libs");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(invocation_dir.path())
        .arg("run")
        .arg("main.inf")
        .arg("-L")
        .arg(&relative)
        .arg("-L")
        .arg(absolute.path());
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();

    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![
            Some(relative.to_str().unwrap()),
            Some(absolute.path().to_str().unwrap()),
        ],
        "single-file `run` must forward every lib dir exactly as typed — `infc` \
         inherits the invocation directory here, so anchoring would be a second \
         correction, got argv: {argv:?}"
    );
}

/// Runs one single-file command (`build` or `run`) over `source` with `-L
/// lib_dir` from `project`'s root, through a stub of its own, and returns the
/// argv it put on the wire.
///
/// The stub is named and logged per command so two commands can be compared
/// against one project: a stub bakes in one log path and the log carries one
/// entry per line with no invocation boundary, so a shared one could not be
/// attributed to either command.
///
/// The expected outcome differs by command and is asserted here, because
/// reaching it is what proves the spawn happened before the log is read: the
/// stub compiles nothing, so `run` always fails at its missing-artifact guard,
/// while `build` — which asks for no artifact of its own, and finds no
/// `[build.wasm-opt]` table to post-process — succeeds.
#[cfg(unix)]
fn single_file_command_argv(
    project: &assert_fs::TempDir,
    command: &str,
    source: &std::path::Path,
    lib_dir: &std::path::Path,
) -> String {
    let log = project.child(format!("{command}-argv.log"));
    let stub = write_infc_stub(project, &format!("infc_stub_{command}"), log.path(), None);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(project.path())
        .arg(command)
        .arg(source)
        .arg("-L")
        .arg(lib_dir);

    let assert = cmd.assert();
    if command == "run" {
        assert
            .failure()
            .stderr(predicate::str::contains("WASM file not found"));
    } else {
        assert.success();
    }

    logged_argv(log.path())
}

/// Asserts that single-file `build`'s line carries all four forwarding families
/// the wire-order comparison below is about, each with its value — the lib dir,
/// the manifest dependency and the feature request each followed by it, and the
/// host-import policy fused into its one `--host-imports=` entry.
///
/// Asserted before the comparison, so two empty blocks could never agree
/// vacuously. `lib_dir` is the `-L` the invocation passed and `project` the root
/// whose `libs/arith.wasm` the dependency resolves to.
#[cfg(unix)]
fn assert_build_carries_every_forwarded_family(
    build_argv: &[&str],
    lib_dir: &std::path::Path,
    project: &std::path::Path,
) {
    let build_external = &build_argv[1..];
    let expected_dep = format!(
        "arith={}",
        project
            .canonicalize()
            .unwrap()
            .join("libs")
            .join("arith.wasm")
            .display()
    );
    assert_eq!(
        argv_values_after(build_external, "--wasm-lib-dir"),
        vec![Some(lib_dir.to_str().unwrap())],
        "`build` must carry the lib dir, got argv: {build_argv:?}"
    );
    assert_eq!(
        argv_values_after(build_external, "--wasm-dep"),
        vec![Some(expected_dep.as_str())],
        "`build` must carry the manifest dependency, got argv: {build_argv:?}"
    );
    assert_eq!(
        argv_values_after(build_external, "--wasm-features"),
        vec![Some("bulk-memory")],
        "`build` must carry the manifest feature request, got argv: {build_argv:?}"
    );
    let host_import_entries: Vec<&str> = build_external
        .iter()
        .copied()
        .filter(|entry| entry.starts_with("--host-imports"))
        .collect();
    assert_eq!(
        host_import_entries,
        [HOST_IMPORTS_TOKEN],
        "`build` must carry the host-import policy as one entry, got argv: {build_argv:?}"
    );
}

/// The wire order single-file `run` presents matches single-file `build`,
/// compared against `build`'s *observed* command line rather than a transcribed
/// copy of it: `<source> [phase flags] [--wasm-lib-dir …]* [--wasm-dep …]*
/// [--wasm-features …] [--host-imports=…]`.
///
/// Order is not semantically load-bearing to `infc`'s parser, but "the two
/// single-file commands present one project to `infc` identically" is the whole
/// claim this change makes, and only a positional assertion can hold it: a
/// forwarding block appended after the feature block would satisfy every
/// presence check above while quietly diverging from `build`.
///
/// Both commands are driven here because the divergence has two ends. The two
/// forwarding blocks are near-identical in `build` and in the shared project
/// helper, so a refactor that swaps them in one place — dependencies before lib
/// dirs — is entirely plausible; against a transcribed expectation only the
/// command that was actually spawned would notice, leaving the two single-file
/// routes silently disagreeing about the project they write the same
/// `out/main.wasm` for.
///
/// The manifest declares a feature request, a dependency and a `[host-imports]`
/// table and the invocation adds a lib dir, so all four blocks are on the line
/// at once — the only arrangement in which their relative order is observable.
///
/// The phase flags are the one legitimate difference and are factored out
/// explicitly: `run` compiles through `--parse --codegen -o` because it then
/// executes the artifact, while `build` carries only the `-v`/`--mode` the
/// invocation asked for — none here. Everything after that prefix must match
/// entry for entry.
#[cfg(unix)]
#[test]
fn single_file_run_wire_order_matches_single_file_build() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_EXTERN_SRC,
        &format!(
            "[build]\nwasm-features = [\"bulk-memory\"]\n\n{ARITH_DEPENDENCY_TABLE}\n\
             {HOST_IMPORTS_TABLE}"
        ),
    );

    let vendor = temp.child("vendor");
    vendor.create_dir_all().unwrap();
    let source = std::path::Path::new("src").join("main.inf");

    let build_logged = single_file_command_argv(&temp, "build", &source, vendor.path());
    let build_argv: Vec<&str> = build_logged.lines().collect();
    let run_logged = single_file_command_argv(&temp, "run", &source, vendor.path());
    let run_argv: Vec<&str> = run_logged.lines().collect();

    assert_eq!(
        run_argv.first().copied(),
        source.to_str(),
        "the source path must lead the `run` invocation, got argv: {run_argv:?}"
    );
    assert_eq!(
        run_argv.get(1..4),
        Some(["--parse", "--codegen", "-o"].as_slice()),
        "the compilation flags must follow the source path unchanged, got \
         argv: {run_argv:?}"
    );
    assert_eq!(
        build_argv.first().copied(),
        source.to_str(),
        "the source path must lead the `build` invocation too, got argv: \
         {build_argv:?}"
    );
    assert!(
        !build_argv
            .iter()
            .any(|entry| ["--parse", "--codegen", "-o", "-v", "--mode"].contains(entry)),
        "this invocation passed neither `-v` nor `--mode`, so `build` must \
         carry no phase flag at all — the whole difference between the two \
         command lines is `run`'s `--parse --codegen -o`, got argv: \
         {build_argv:?}"
    );

    let build_external = &build_argv[1..];
    let run_external = &run_argv[4..];

    assert_build_carries_every_forwarded_family(&build_argv, vendor.path(), temp.path());
    assert_eq!(
        run_external, build_external,
        "past the phase flags the two single-file commands must present one \
         project identically — same flags, same order, same values.\n  \
         build: {build_argv:?}\n  run:   {run_argv:?}"
    );

    let position = |flag: &str| {
        run_argv
            .iter()
            .position(|entry| *entry == flag)
            .unwrap_or_else(|| panic!("`{flag}` must be on the wire, got argv: {run_argv:?}"))
    };
    let (lib_dir, dep, features, host_imports) = (
        position("--wasm-lib-dir"),
        position("--wasm-dep"),
        position("--wasm-features"),
        position(HOST_IMPORTS_TOKEN),
    );
    assert!(
        lib_dir < dep && dep < features && features < host_imports,
        "the blocks must appear in the documented order (lib dirs, then \
         dependencies, then features, then the host-import policy), got argv: \
         {run_argv:?}"
    );
}

/// Scaffolds a throwaway project whose manifest carries `manifest_extra`, runs
/// `infs run <src/main.inf>` through a stub that records the compile
/// invocation's argv *and* every handshake probe, and returns both logs.
///
/// Each call gets its own temp directory and stub, for the reason
/// [`single_file_run_logged_argv`] documents. The command is asserted to fail —
/// the stub compiles nothing, so the missing-artifact guard always fires — which
/// is what proves the spawn happened before the logs are read.
#[cfg(unix)]
fn single_file_run_argv_and_probes(manifest_extra: &str) -> (String, Vec<String>) {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_EXTERN_SRC, manifest_extra);
    let argv_log = temp.child("argv.log");
    let probe_log = temp.child("probe.log");
    let stub = write_infc_stub(&temp, "infc_stub", argv_log.path(), Some(probe_log.path()));

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    (
        logged_argv(argv_log.path()),
        logged_probes(probe_log.path()),
    )
}

/// Single-file `run` runs the `infc` compatibility handshake **only** to gate a
/// feature request: a project that requests none is compiled with no probe at
/// all.
///
/// The handshake is not free of consequence. It prints ABI-drift warnings, and
/// on a major mismatch it hard-errors — so probing unconditionally would break
/// `infs run f.inf` against an `infc` that compiles it perfectly well, and would
/// attach compatibility noise to invocations that ask the compiler for nothing
/// beyond what it has always accepted. The gate is a single `if` around the
/// probe, exactly the kind of guard a later change hoists out to reuse the
/// result for some new capability-gated flag; nothing else in the suite would
/// notice, because the probe answers and exits without touching the argv log.
///
/// This project *does* declare a dependency, so the forwarding still happens —
/// which pins the other half of the rule: `--wasm-dep` (like `--wasm-lib-dir`)
/// arrived with external-module support itself rather than at a distinguishable
/// ABI minor, so it is not capability-gated and must not drag a probe in with
/// it. The dependency's presence on the wire is asserted first, so a run that
/// spawned nothing at all could not pass as a run that merely did not probe.
#[cfg(unix)]
#[test]
fn single_file_run_without_a_feature_request_performs_no_handshake() {
    if !require_wasmtime() {
        return;
    }

    let (logged, probes) = single_file_run_argv_and_probes(ARITH_DEPENDENCY_TABLE);
    let argv: Vec<&str> = logged.lines().collect();

    assert_eq!(
        argv_values_after(&argv, "--wasm-dep").len(),
        1,
        "the manifest dependency must still reach infc — an ungated flag needs \
         no probe, got argv: {argv:?}"
    );
    assert!(
        argv_values_after(&argv, "--wasm-features").is_empty(),
        "a manifest with no `[build] wasm-features` must request none, got \
         argv: {argv:?}"
    );
    assert!(
        !argv.iter().any(|entry| entry.starts_with("--host-imports")),
        "a manifest with no `[host-imports]` table must forward no policy, got \
         argv: {argv:?}"
    );
    assert!(
        probes.is_empty(),
        "single-file `run` must not run the compatibility handshake when there \
         is no feature request to gate, got probes: {probes:?}"
    );
}

/// The other side of that gate: the same project *with* `[build] wasm-features`
/// is probed before the request is forwarded.
///
/// The request is the one thing single-file `run` cannot forward blind — an
/// `infc` predating `--wasm-features` must be refused with remediation rather
/// than handed a flag it will reject opaquely — so the probe is a precondition
/// of the flag, and this pins that it actually runs rather than the flag being
/// emitted unchecked.
///
/// Both probe flags are expected because the stub reports a *mismatched* commit:
/// the matching-commit short-circuit would answer compatibility after
/// `--commit-hash` alone, so the second call is the stub's doing, and asserting
/// the pair keeps the sequence itself visible.
///
/// A `[host-imports]` table is gated the same way, on its presence rather than
/// its content, so both of its forwarded shapes are rows here. The
/// declared-empty table is the one that matters: a probe keyed on there being
/// any pair to send would skip it, and hand the strictest policy to a compiler
/// that could not honor it — or leave it off the command line altogether.
#[cfg(unix)]
#[test]
fn single_file_run_with_a_feature_request_performs_the_handshake() {
    if !require_wasmtime() {
        return;
    }

    let (logged, probes) = single_file_run_argv_and_probes(&format!(
        "[build]\nwasm-features = [\"bulk-memory\"]\n\n{ARITH_DEPENDENCY_TABLE}"
    ));
    let argv: Vec<&str> = logged.lines().collect();

    assert_eq!(
        argv_values_after(&argv, "--wasm-features"),
        vec![Some("bulk-memory")],
        "the manifest request must reach infc, got argv: {argv:?}"
    );
    assert_eq!(
        probes,
        ["--commit-hash", "--abi-version"],
        "a feature request must be gated on the handshake, which a \
         mismatched-commit stub answers in two calls, got probes: {probes:?}"
    );

    for (table, token) in [
        ("[host-imports]\n", "--host-imports="),
        (
            "[host-imports]\nenv = [\"clock_ms\"]\n",
            "--host-imports=env.clock_ms",
        ),
    ] {
        let (logged, probes) = single_file_run_argv_and_probes(table);
        let argv: Vec<&str> = logged.lines().collect();
        assert!(
            argv.contains(&token),
            "the `[host-imports]` policy must reach infc as `{token}`, got argv: {argv:?}"
        );
        assert_eq!(
            probes,
            ["--commit-hash", "--abi-version"],
            "a `[host-imports]` table must be gated on the handshake, got probes: {probes:?}"
        );
    }
}

/// Neutrality inside a project: a manifest with no `[wasm-dependencies]` table
/// and an invocation with no `-L` put neither flag on the command line.
///
/// The forwarding is inert for the projects that bind no externals, which is
/// nearly all of them — an implementation that emitted a bare or empty flag for
/// the absent table would break every one of them at once.
#[cfg(unix)]
#[test]
fn single_file_run_without_dependencies_forwards_no_external_flags() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert!(
        argv_values_after(&argv, "--wasm-dep").is_empty()
            && argv_values_after(&argv, "--wasm-lib-dir").is_empty(),
        "a project with no externals must get neither flag, got argv: {argv:?}"
    );
}

/// Neutrality outside a project: a loose source file with no `Inference.toml` in
/// any ancestor compiles through the same argv it always did.
///
/// Single-file `run` is the one command that works with no project at all, so
/// the manifest lookup must stay a no-op there rather than becoming a
/// precondition. The failure asserted is the missing-artifact guard — reaching
/// it proves the compiler was spawned, so an implementation that treated the
/// absent manifest as an error would surface as a different message here, not as
/// a silently empty argv.
#[cfg(unix)]
#[test]
fn single_file_run_outside_a_project_forwards_no_external_flags() {
    if !require_wasmtime() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("standalone.inf")
        .write_str(PROJECT_MAIN_SRC)
        .unwrap();
    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("run")
        .arg("standalone.inf");
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM file not found"));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert_eq!(
        argv,
        ["standalone.inf", "--parse", "--codegen", "-o"],
        "a manifest-free single-file run must present the argv it always did"
    );
}

/// The ordering contract, observed on the wire through the real binary's clap
/// configuration rather than a stand-in parser.
///
/// `run` collects trailing var-args for the invoked function, so an option is
/// only an option until the first bare token that is not the source path. That
/// is the property letting a program take arguments that look like `infs` flags,
/// and it is pinned as a contrast: the same `-L libs` reaches the compiler
/// before that boundary and the program after it. A future flag rearrangement
/// cannot silently move an argument across it.
#[cfg(unix)]
#[test]
fn a_trailing_argument_swallows_a_later_lib_dir_flag_on_the_wire() {
    if !require_wasmtime() {
        return;
    }

    let source = std::path::Path::new("src").join("main.inf");
    let source = source.to_str().unwrap();

    let after_path = single_file_run_logged_argv(&[source, "-L", "libs"]);
    let argv: Vec<&str> = after_path.lines().collect();
    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![Some("libs")],
        "a lib dir after the source path but before any bare token is the \
         compiler's, got argv: {argv:?}"
    );

    let before_path = single_file_run_logged_argv(&["-L", "libs", source]);
    let argv: Vec<&str> = before_path.lines().collect();
    assert_eq!(
        argv_values_after(&argv, "--wasm-lib-dir"),
        vec![Some("libs")],
        "a lib dir before the source path binds the same way, got argv: {argv:?}"
    );

    let after_bare_token = single_file_run_logged_argv(&[source, "ignored", "-L", "libs"]);
    let argv: Vec<&str> = after_bare_token.lines().collect();
    assert!(
        argv_values_after(&argv, "--wasm-lib-dir").is_empty(),
        "a lib dir after a bare trailing token belongs to the invoked function \
         and must never reach the compiler, got argv: {argv:?}"
    );
}

/// The issue's acceptance criterion: a project that binds an external is
/// *runnable* through single-file `run`, with no environment workaround.
///
/// Forwarding reaching `infc` is necessary but not sufficient — this pins that
/// what wasmtime executes is a module with the dependency's code merged in
/// rather than one left with an unresolved import, by asserting the value only
/// the linked function can produce.
///
/// `INFERENCE_WASM_LIB_PATH` is explicitly removed from the child environment:
/// it is `infc`'s last-resort search tier and the exact workaround this
/// replaces, so an inherited value would let a passing run prove nothing about
/// the manifest.
#[test]
fn single_file_run_executes_a_linked_manifest_dependency() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let library = build_arith_library(&infc_path);
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_arith_dependency(&temp, &library);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("INFERENCE_WASM_LIB_PATH")
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        stdout.contains("Linked 1 external module"),
        "the manifest dependency must be linked, not merely forwarded, got:\n{stdout}"
    );
    assert!(
        stdout.contains("42"),
        "wasmtime must print the linked call's result (40 + 2), got:\n{stdout}"
    );
}

/// The `-L` half of acceptance, end to end and manifest-free: a loose source
/// file binding an external links against a directory named on the command line.
///
/// The lib dir is *relative*, which is the point: verbatim forwarding is only
/// correct if `infc` reads it against the same directory the user typed it in.
/// A run that anchored or rewrote it would resolve the module somewhere else and
/// fail here, so this is the behavioral counterpart to the argv-level verbatim
/// assertion — it proves the forwarding is right, not merely literal.
///
/// `INFERENCE_WASM_LIB_PATH` is removed for the same reason as above: with it in
/// play, resolution could succeed through `infc`'s last-resort tier no matter
/// what `-L` carried.
#[test]
fn single_file_run_links_through_an_explicit_lib_dir() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let library = build_arith_library(&infc_path);
    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("main.inf")
        .write_str(PROJECT_MAIN_EXTERN_SRC)
        .unwrap();
    temp.child("libs")
        .child("arith.wasm")
        .write_binary(&library)
        .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env_remove("INFERENCE_WASM_LIB_PATH")
        .current_dir(temp.path())
        .arg("run")
        .arg("main.inf")
        .arg("-L")
        .arg("libs");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        stdout.contains("Linked 1 external module"),
        "the lib dir must resolve the external, got:\n{stdout}"
    );
    assert!(
        stdout.contains("42"),
        "wasmtime must print the linked call's result (40 + 2), got:\n{stdout}"
    );
}

/// `infs run --help` documents the external-lib-dir flag, its relative-directory
/// semantics, and the ordering contract that is unique to this command.
///
/// Rendering the help is the only invocation that materializes the flag's help
/// text, so it is the only place the documented contract can be pinned. The
/// ordering sentence matters more here than on `build`: `run` collects trailing
/// var-args, so a user who writes `infs run f.inf 1 -L libs` gets no diagnostic
/// at all — the flag simply becomes a program argument — and the help text is
/// the only warning they will ever see.
///
/// clap re-wraps help text to the terminal width, so the assertions run against
/// a whitespace-normalized copy of the output rather than the raw bytes.
#[test]
fn run_help_documents_the_external_lib_dir_flag() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("run").arg("--help");

    let assert = cmd.assert().success();
    let normalized = stdout_of(&assert)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for expected in [
        "--wasm-lib-dir",
        "-L",
        "Directory to search for external `.wasm` modules",
        "A relative dir always means what it meant at the shell",
        "Must appear before the first bare trailing token",
    ] {
        assert!(
            normalized.contains(expected),
            "`infs run --help` must document {expected:?}; normalized output was:\n{normalized}"
        );
    }
}

// Phase 2: Toolchain Management Command Tests

// Install Command Tests

/// Verifies that `infs install --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show version argument and usage.
#[test]
fn install_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("install").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Install"))
        .stdout(predicate::str::contains("VERSION"));
}

/// Verifies that `infs install` shows a helpful error when network is unavailable.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory to avoid affecting the system.
///
/// **Expected behavior**: Exit with non-zero code and print an error message
/// (not panic) when the manifest cannot be fetched.
#[test]
fn install_without_network_shows_error() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path())
        .arg("install")
        .arg("0.0.0-nonexistent");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Error").or(predicate::str::contains("error")));
}

// Uninstall Command Tests

/// Verifies that `infs uninstall --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show version argument.
#[test]
fn uninstall_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("uninstall").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Uninstall"))
        .stdout(predicate::str::contains("VERSION"));
}

/// Verifies that uninstalling a nonexistent version shows a helpful message.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory with no toolchains installed.
///
/// **Expected behavior**: Exit with non-zero code and indicate the version is not installed.
#[test]
fn uninstall_nonexistent_shows_message() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path())
        .arg("uninstall")
        .arg("0.0.0-nonexistent");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("not installed"));
}

// Version arguments that are not plain file names
//
// `infs uninstall` and `infs default` join their version to `toolchains/`.
// These run them with versions that name some other directory, against a
// toolchain home laid out so that, before the fix, each of those directories
// existed and `infs uninstall` removed it.

/// A toolchain home at `<temp>/home` beside a sentinel file `<temp>/sentinel`,
/// with `0.1.0` installed and set as the default and a directory
/// `toolchains/a/b`. Returns the home.
fn home_beside_a_sentinel(temp: &assert_fs::TempDir) -> std::path::PathBuf {
    let home = temp.path().join("home");
    let installed = home.join("toolchains").join("0.1.0");
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::write(installed.join("infc"), b"fake infc").unwrap();
    let nested = home.join("toolchains").join("a").join("b");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("keep"), b"keep").unwrap();
    std::fs::write(home.join("default"), "0.1.0").unwrap();
    std::fs::write(temp.path().join("sentinel"), b"sentinel").unwrap();
    home
}

/// `infs` run from `temp` with the toolchain home at `home` and `HOME` at
/// `temp`, so that not even a regression that ignored `INFERENCE_HOME` could
/// reach the real home directory.
fn infs_beside_a_sentinel(temp: &std::path::Path, home: &std::path::Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home)
        .env("HOME", temp)
        .current_dir(temp);
    cmd
}

/// Versions that name a directory other than one entry of `toolchains/` in
/// the layout [`home_beside_a_sentinel`] builds in `temp`, for a command run
/// from `temp`.
fn versions_naming_other_directories(temp: &std::path::Path) -> Vec<String> {
    let mut versions: Vec<String> = [
        // `toolchains/` itself.
        "",
        ".",
        // The home, and its parent.
        "..",
        "../..",
        // A directory below an entry, with either separator.
        "a/b",
        "a\\b",
        // `0.1.0` on Windows, which drops a trailing `.`.
        "0.1.0.",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    // An absolute path replaces `toolchains/` when joined to it.
    versions.push(temp.to_string_lossy().into_owned());
    #[cfg(windows)]
    {
        // So does a path with a drive and no root: `<drive>:home`, read from
        // the current directory on that drive, names the home.
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = temp.components().next() else {
            panic!("{} has no drive prefix", temp.display());
        };
        let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
            panic!("{} is not on a drive", temp.display());
        };
        versions.push(format!("{}:home", char::from(drive)));
    }
    versions
}

/// Requires that the layout [`home_beside_a_sentinel`] built in `temp` is
/// exactly as it was built: the home, its parent and the sentinel survive,
/// nothing is added, and `0.1.0` is still installed and the default.
fn assert_home_and_sentinel_untouched(
    temp: &std::path::Path,
    home: &std::path::Path,
    command: &str,
) {
    assert!(temp.is_dir(), "{command} must leave the home's parent");
    assert_eq!(
        std::fs::read(temp.join("sentinel")).ok().as_deref(),
        Some(&b"sentinel"[..]),
        "{command} must leave the sentinel beside the home"
    );
    assert!(home.is_dir(), "{command} must leave the home");
    assert_eq!(
        sorted_names(temp),
        ["home", "sentinel"],
        "{command} must write nothing beside the home"
    );
    assert_eq!(
        sorted_names(home),
        ["default", "toolchains"],
        "{command} must write nothing in the home"
    );
    assert_eq!(
        sorted_names(&home.join("toolchains")),
        ["0.1.0", "a"],
        "{command} must leave every toolchain"
    );
    assert!(
        home.join("toolchains").join("0.1.0").join("infc").is_file(),
        "{command} must leave 0.1.0 installed"
    );
    assert!(
        home.join("toolchains")
            .join("a")
            .join("b")
            .join("keep")
            .is_file(),
        "{command} must leave toolchains/a/b"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("default")).ok().as_deref(),
        Some("0.1.0"),
        "{command} must leave 0.1.0 the default"
    );
}

/// `infs uninstall` refuses a version that is not a plain file name, naming
/// it, before it touches the toolchain home.
///
/// Before the fix it removed the directory `toolchains/<version>` named: `..`
/// removed the whole toolchain home, `../..` its parent (with the default
/// home, the user's home directory), `''` every toolchain, and an absolute
/// path whatever it names.
#[test]
fn uninstall_refuses_a_version_that_is_not_a_plain_file_name() {
    let temp = assert_fs::TempDir::new().unwrap();
    let home = home_beside_a_sentinel(&temp);

    for version in versions_naming_other_directories(temp.path()) {
        let mut cmd = infs_beside_a_sentinel(temp.path(), &home);
        cmd.arg("uninstall").arg(&version);

        cmd.assert()
            .failure()
            .stderr(predicate::str::contains(format!(
                "invalid value '{version}' for '<VERSION>': not a plain file name"
            )));
        assert_home_and_sentinel_untouched(
            temp.path(),
            &home,
            &format!("infs uninstall {version:?}"),
        );
    }
}

/// `infs uninstall` still removes the toolchain a plain version names, and
/// nothing else.
#[test]
fn uninstall_removes_only_the_named_toolchain() {
    let temp = assert_fs::TempDir::new().unwrap();
    let home = home_beside_a_sentinel(&temp);
    std::fs::create_dir_all(home.join("toolchains").join("0.2.0")).unwrap();

    let mut cmd = infs_beside_a_sentinel(temp.path(), &home);
    cmd.arg("uninstall").arg("0.2.0");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains(
            "Toolchain 0.2.0 uninstalled successfully.",
        ));
    assert_home_and_sentinel_untouched(temp.path(), &home, "infs uninstall 0.2.0");
}

// List Command Tests

/// Verifies that `infs list` runs successfully even with no toolchains installed.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory with no toolchains.
///
/// **Expected behavior**: Exit with code 0 (not a failure state).
#[test]
fn list_runs_successfully() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("list");

    cmd.assert().success();
}

/// Verifies that `infs list` shows appropriate message when no toolchains are installed.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory with no toolchains.
///
/// **Expected behavior**: Exit with code 0 and display "No toolchains installed".
#[test]
fn list_shows_no_toolchains_message() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("list");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("No toolchains installed"));
}

// Versions Command Tests

/// Verifies that `infs versions --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show stable and json flags.
#[test]
fn versions_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("versions").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("List available"))
        .stdout(predicate::str::contains("--stable"))
        .stdout(predicate::str::contains("--json"));
}

/// Verifies that `infs versions` shows an error when no network is available.
///
/// **Test setup**: Uses a non-existent distribution server (`INFS_DIST_SERVER`) and
/// isolated `INFERENCE_HOME` to ensure no cached manifest is used.
///
/// **Expected behavior**: Exit with non-zero code and display a network error.
#[test]
fn versions_without_network_shows_error() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFS_DIST_SERVER", "http://localhost:1")
        .env("INFERENCE_HOME", temp.path())
        .arg("versions")
        .arg("--headless");

    cmd.assert().failure().stderr(
        predicate::str::contains("Failed")
            .or(predicate::str::contains("error"))
            .or(predicate::str::contains("Error")),
    );
}

/// Verifies that `infs versions --stable` flag is accepted.
///
/// **Test setup**: Uses a non-existent distribution server and isolated `INFERENCE_HOME`.
///
/// **Expected behavior**: The flag is parsed correctly (failure is from network, not flag parsing).
#[test]
fn versions_stable_flag_is_accepted() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFS_DIST_SERVER", "http://localhost:1")
        .env("INFERENCE_HOME", temp.path())
        .arg("versions")
        .arg("--stable")
        .arg("--headless");

    // Should fail due to network, not argument parsing
    cmd.assert().failure();
}

/// Verifies that `infs versions --json` flag is accepted.
///
/// **Test setup**: Uses a non-existent distribution server and isolated `INFERENCE_HOME`.
///
/// **Expected behavior**: The flag is parsed correctly (failure is from network, not flag parsing).
#[test]
fn versions_json_flag_is_accepted() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFS_DIST_SERVER", "http://localhost:1")
        .env("INFERENCE_HOME", temp.path())
        .arg("versions")
        .arg("--json")
        .arg("--headless");

    // Should fail due to network, not argument parsing
    cmd.assert().failure();
}

// Default Command Tests

/// Verifies that `infs default --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show version argument.
#[test]
fn default_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("default").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Set the default"))
        .stdout(predicate::str::contains("VERSION"));
}

/// Verifies that `infs default` requires a version argument.
///
/// **Expected behavior**: Exit with non-zero code when no version is provided.
#[test]
fn default_requires_version_argument() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("default");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("VERSION").or(predicate::str::contains("required")));
}

/// Verifies that setting a nonexistent version as default shows a helpful error.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory with no toolchains.
///
/// **Expected behavior**: Exit with non-zero code and indicate version is not installed
/// or does not exist (depending on whether the version exists in the release manifest).
#[test]
fn default_nonexistent_version_shows_error() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path())
        .arg("default")
        .arg("0.0.0-nonexistent");

    cmd.assert().failure().stderr(
        predicate::str::contains("not installed").or(predicate::str::contains("does not exist")),
    );
}

/// `infs default` refuses a version that is not a plain file name, naming it,
/// before it touches the toolchain home or fetches the release manifest.
///
/// Before the fix `infs default ..` found `toolchains/..` installed, wrote
/// `..` to the `default` file, and only then failed to find an `infc` to link.
#[test]
fn default_refuses_a_version_that_is_not_a_plain_file_name() {
    let temp = assert_fs::TempDir::new().unwrap();
    let home = home_beside_a_sentinel(&temp);

    for version in versions_naming_other_directories(temp.path()) {
        let mut cmd = infs_beside_a_sentinel(temp.path(), &home);
        cmd.env("INFS_DIST_SERVER", "http://localhost:1")
            .arg("default")
            .arg(&version);

        cmd.assert()
            .failure()
            .stderr(predicate::str::contains(format!(
                "invalid value '{version}' for '<VERSION>': not a plain file name"
            )));
        assert_home_and_sentinel_untouched(
            temp.path(),
            &home,
            &format!("infs default {version:?}"),
        );
    }
}

// Doctor Command Tests

/// Verifies that `infs doctor` runs successfully even with no toolchains installed.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory.
///
/// **Expected behavior**: Exit with code 0 (doctor reports issues but doesn't fail).
#[test]
fn doctor_runs_successfully() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("doctor");

    cmd.assert().success();
}

/// Verifies that `infs doctor` shows platform check in output.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory.
///
/// **Expected behavior**: Output contains "Platform" check.
#[test]
fn doctor_shows_platform_check() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("doctor");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Platform"));
}

/// Verifies that `infs doctor` shows multiple health checks.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory.
///
/// **Expected behavior**: Output contains multiple check sections (Platform, Toolchain, etc.).
#[test]
fn doctor_shows_all_checks() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("doctor");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Platform"))
        .stdout(predicate::str::contains("Toolchain directory"))
        .stdout(predicate::str::contains("Default toolchain"))
        .stdout(predicate::str::contains("infc"))
        .stdout(predicate::str::contains("inference-lsp"));
}

/// Verifies that `infs doctor` output respects the VS Code extension's line contract.
///
/// The VS Code extension at `editors/vscode/src/toolchain/doctor.ts:32` parses check
/// lines with the regex `/^\s+\[(OK|WARN|FAIL)]\s+(.+?):\s+(.*)/`. Any change to
/// the line shape breaks the extension's doctor rendering. This test locks the
/// format in place so drift is caught in CI before it reaches editors/vscode.
///
/// **Test setup**: Runs `infs doctor` with an isolated `INFERENCE_HOME` so the
/// user's real toolchain state does not influence the output, and with
/// `INFC_PATH` removed so resolver priorities behave deterministically.
#[test]
fn doctor_output_respects_vscode_check_line_contract() {
    let check_pattern = regex::Regex::new(r"^\s+\[(OK|WARN|FAIL)]\s+(.+?):\s+(.*)").unwrap();

    let temp = assert_fs::TempDir::new().unwrap();
    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", temp.path())
        .env_remove("INFC_PATH")
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);

    let check_lines: Vec<_> = stdout
        .lines()
        .filter(|l| l.trim_start().starts_with('['))
        .collect();

    assert!(
        !check_lines.is_empty(),
        "doctor produced zero check lines. Output was:\n{stdout}"
    );

    for line in &check_lines {
        assert!(
            check_pattern.is_match(line),
            "line violates VS Code contract (editors/vscode/src/toolchain/doctor.ts): {line:?}"
        );
    }
}

/// Regression test for the PATH-conflict block in `infs doctor`.
///
/// The baseline `doctor_output_respects_vscode_check_line_contract` test
/// does not trigger the conflict branch — with a pristine `INFERENCE_HOME`,
/// `detect_path_conflicts` returns empty. This test builds a layout where
/// `INFERENCE_HOME/bin/infc` exists *and* a differently-located `infc` is
/// visible on `PATH`, so `detect_path_conflicts` reports a mismatch and
/// the `[WARN] PATH conflict: …` header is actually emitted. Then the same
/// VS Code regex must still match every bracketed line.
///
/// Gated on `unix` because the stub invocation relies on a `#!/bin/sh`
/// shebang with chmod +x — Windows would need a distinct stub builder.
#[cfg(unix)]
#[test]
#[serial_test::serial]
fn doctor_output_respects_vscode_contract_on_path_conflict() {
    use std::os::unix::fs::PermissionsExt;

    let check_pattern = regex::Regex::new(r"^\s+\[(OK|WARN|FAIL)]\s+(.+?):\s+(.*)").unwrap();

    // Build a managed toolchain layout: INFERENCE_HOME/bin/infc must exist
    // so `detect_path_conflicts` considers the expected location "real".
    let home = assert_fs::TempDir::new().unwrap();
    let bin_dir = home.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let managed_infc = bin_dir.join("infc");
    std::fs::write(&managed_infc, b"#!/bin/sh\nexit 0\n").unwrap();
    let mut perms = std::fs::metadata(&managed_infc).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&managed_infc, perms).unwrap();

    // Build a separate PATH dir with its own infc stub; pointing PATH here
    // makes `which::which` resolve to a path that differs from `managed_infc`.
    let stub_dir = assert_fs::TempDir::new().unwrap();
    let stub_infc = stub_dir.path().join("infc");
    std::fs::write(&stub_infc, b"#!/bin/sh\nexit 0\n").unwrap();
    let mut perms = std::fs::metadata(&stub_infc).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&stub_infc, perms).unwrap();

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", home.path())
        .env("PATH", stub_dir.path())
        .env_remove("INFC_PATH")
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);

    let check_lines: Vec<_> = stdout
        .lines()
        .filter(|l| l.trim_start().starts_with('['))
        .collect();

    assert!(
        check_lines.iter().any(|l| l.contains("PATH conflict:")),
        "expected a `[WARN] PATH conflict: …` line. Output was:\n{stdout}"
    );

    for line in &check_lines {
        assert!(
            check_pattern.is_match(line),
            "line violates VS Code contract (editors/vscode/src/toolchain/doctor.ts): {line:?}"
        );
    }
}

/// Verifies that `infs doctor` shows the checking message.
///
/// **Expected behavior**: Output contains the initial "Checking" message.
#[test]
fn doctor_shows_checking_message() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("doctor");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Checking Inference toolchain"));
}

// Self Update Command Tests

/// Verifies that `infs self --help` displays the available subcommands.
///
/// **Expected behavior**: Exit with code 0 and show the update subcommand.
#[test]
fn self_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("self").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("update").or(predicate::str::contains("Update")));
}

/// Verifies that `infs self update --help` displays usage information.
///
/// **Expected behavior**: Exit with code 0 and show help text.
#[test]
fn self_update_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("self").arg("update").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Update").or(predicate::str::contains("update")));
}

/// Verifies that `infs self update` shows a helpful error when network is unavailable.
///
/// **Test setup**: Uses an isolated `INFERENCE_HOME` directory and points to an invalid
/// distribution server via `INFS_DIST_SERVER` environment variable.
///
/// **Expected behavior**: Exit with non-zero code and print an error message
/// (not panic) when the manifest cannot be fetched.
#[test]
fn self_update_without_network_shows_error() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path())
        .env("INFS_DIST_SERVER", "http://invalid-test-server.localhost")
        .arg("self")
        .arg("update");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Error").or(predicate::str::contains("error")));
}

/// Verifies that `INFS_DIST_SERVER` environment variable is used for manifest fetching.
///
/// **Test setup**: Sets `INFS_DIST_SERVER` to an invalid test server URL and runs install.
/// The cache TTL is set to 0 to force a network fetch.
///
/// **Expected behavior**: Exit with non-zero code and the error message should contain
/// the custom server URL, proving the environment variable was used.
#[test]
fn install_uses_custom_dist_server() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path())
        .env("INFS_DIST_SERVER", "http://invalid-test-server.localhost")
        .arg("install");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("invalid-test-server"));
}

// Hostile distribution server
//
// These run `infs install` against a stub distribution server that serves a
// release manifest and an archive at a matching checksum, as a compromised or
// spoofed server could. Each isolates `INFERENCE_HOME` and the user's home
// directory inside the test's temporary directory and requires that nothing
// is written outside `INFERENCE_HOME`.

/// Spawns a throwaway HTTP/1.1 server on `127.0.0.1:0` that answers a `GET` of
/// each path in `routes` with its body, and any other path with `404`, then
/// returns its base URL. `routes` receives the base URL first, so a body such
/// as a release manifest can link back to the server.
fn spawn_dist_server_stub(routes: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> String {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub listener");
    let base = format!("http://{}", listener.local_addr().expect("stub local addr"));
    let routes = routes(&base);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while let Ok(1) = stream.read(&mut byte) {
                request.push(byte[0]);
                if request.ends_with(b"\r\n\r\n") || request.len() > 8192 {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&request);
            let path = request.split_whitespace().nth(1).unwrap_or_default();
            let (status, body) = routes
                .iter()
                .find(|(route, _)| route == path)
                .map_or(("404 Not Found", &[][..]), |(_, body)| {
                    ("200 OK", body.as_slice())
                });
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if stream.write_all(header.as_bytes()).is_err() {
                continue;
            }
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    });
    base
}

/// The file name of the host's `infc` release archive, as `infs install`
/// matches it against the platform it detects.
fn host_infc_archive_name() -> String {
    format!("infc-{}-x64.tar.gz", std::env::consts::OS)
}

/// A release manifest whose one stable version is `version`, holding the
/// archive `<base>/<file>` with checksum `sha256`.
fn one_version_manifest(base: &str, version: &str, file: &str, sha256: &str) -> Vec<u8> {
    serde_json::json!([{
        "version": version,
        "stable": true,
        "files": [{ "url": format!("{base}/{file}"), "sha256": sha256 }],
    }])
    .to_string()
    .into_bytes()
}

/// `infs install` (latest) wired to the stub at `base`, with the toolchain home
/// at `home` and the user's home directory at `<temp>/user-home`, so that not
/// even a regression that completes the install can reach a real shell
/// profile.
fn stub_install_cmd(temp: &assert_fs::TempDir, home: &std::path::Path, base: &str) -> Command {
    let user_home = temp.path().join("user-home");
    std::fs::create_dir_all(&user_home).expect("create the user's home");
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home)
        .env("INFS_DIST_SERVER", base)
        .env("HOME", &user_home)
        .env("USERPROFILE", &user_home)
        .env_remove("SHELL")
        .arg("install");
    cmd
}

/// The names in `dir`, sorted.
fn sorted_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read directory")
        .map(|entry| {
            entry
                .expect("read directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// `infs install` refuses a release manifest whose version would put the
/// toolchain outside `toolchains/`, and writes nothing outside
/// `INFERENCE_HOME`.
///
/// The stub serves a well-formed archive at a matching checksum, so before
/// the fix the install went through: it extracted `infc` to
/// `<home>/toolchains/../../escaped`, beside the home, and made that the
/// default toolchain.
#[test]
fn install_refuses_a_manifest_version_that_leaves_toolchains() {
    let temp = assert_fs::TempDir::new().unwrap();
    let home = temp.path().join("home");
    let archive_name = host_infc_archive_name();
    let tarball = build_tarball(&[("infc", b"fake infc")]);
    let sha = sha256_hex(&tarball);
    let base = spawn_dist_server_stub(|base| {
        vec![
            (
                "/releases.json".to_string(),
                one_version_manifest(base, "../../escaped", &archive_name, &sha),
            ),
            (format!("/{archive_name}"), tarball),
        ]
    });

    stub_install_cmd(&temp, &home, &base)
        .assert()
        .failure()
        .stderr(predicate::str::contains("Refusing the release manifest from"))
        .stderr(predicate::str::contains(
            "version \"../../escaped\" is not a plain file name",
        ));

    assert_eq!(
        sorted_names(temp.path()),
        ["home", "user-home"],
        "nothing may be written beside the toolchain home"
    );
    assert!(
        sorted_names(&home.join("toolchains")).is_empty(),
        "no toolchain may be installed"
    );
}

/// `infs install` refuses an archive holding a symbolic link with a member
/// written through it, and writes nothing outside `INFERENCE_HOME`, nor a
/// partial toolchain under `toolchains/`.
///
/// Before the fix the link was created and `planted` landed in `outside/`.
#[test]
fn install_refuses_an_archive_holding_a_symlink() {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tar::{Builder, EntryType, Header};

    let temp = assert_fs::TempDir::new().unwrap();
    let home = temp.path().join("home");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // A toolchain already installed keeps a regression that completes this
    // install from configuring PATH, which on Windows writes the registry.
    std::fs::create_dir_all(home.join("toolchains").join("0.0.0")).unwrap();

    let mut tarball = Vec::new();
    {
        let mut builder = Builder::new(GzEncoder::new(&mut tarball, Compression::default()));
        let mut header = Header::new_gnu();
        header.set_size(9);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "infc", b"fake infc".as_slice())
            .expect("append infc");
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        builder
            .append_link(&mut header, "escape", &outside)
            .expect("append the symlink");
        let mut header = Header::new_gnu();
        header.set_size(7);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "escape/planted", b"planted".as_slice())
            .expect("append the member written through the symlink");
        builder
            .into_inner()
            .expect("finish tar")
            .finish()
            .expect("finish gzip");
    }
    let archive_name = host_infc_archive_name();
    let sha = sha256_hex(&tarball);
    let base = spawn_dist_server_stub(|base| {
        vec![
            (
                "/releases.json".to_string(),
                one_version_manifest(base, "0.0.1", &archive_name, &sha),
            ),
            (format!("/{archive_name}"), tarball),
        ]
    });

    stub_install_cmd(&temp, &home, &base)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Refusing to extract `escape`: it is a symbolic link",
        ));

    assert!(
        sorted_names(&outside).is_empty(),
        "nothing may be written through the link"
    );
    assert_eq!(
        sorted_names(&home.join("toolchains")),
        ["0.0.0"],
        "a refused archive must leave no partial toolchain"
    );
    assert_eq!(
        sorted_names(temp.path()),
        ["home", "outside", "user-home"],
        "nothing may be written beside the toolchain home"
    );
}

/// Verifies that `infs self` without a subcommand shows an error.
///
/// **Expected behavior**: Exit with non-zero code when no subcommand is provided.
#[test]
fn self_requires_subcommand() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("self");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("subcommand").or(predicate::str::contains("required")));
}

// Phase 3: Project Scaffolding Command Tests

// New Command Tests

/// Verifies that `infs new --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show NAME argument, --no-git flag, and path option.
#[test]
fn new_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("new").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("NAME"))
        .stdout(predicate::str::contains("--no-git"))
        .stdout(predicate::str::contains("PATH").or(predicate::str::contains("path")));
}

/// Verifies that `infs new` requires a name argument.
///
/// **Expected behavior**: Exit with non-zero code when no name is provided.
#[test]
fn new_requires_name_argument() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("new");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("NAME").or(predicate::str::contains("required")));
}

/// Verifies that `infs new` creates the complete project structure.
///
/// **Test setup**: Uses a temporary directory and --no-git to avoid git dependency.
///
/// **Expected behavior**: Creates Inference.toml, src/main.inf, .gitignore, tests/, and proofs/.
#[test]
fn new_creates_project_structure() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("myproject")
        .arg("--no-git");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Created project"));

    let project_dir = temp.child("myproject");
    assert!(
        project_dir.path().exists(),
        "Project directory should exist"
    );
    assert!(
        project_dir.child("Inference.toml").path().exists(),
        "Inference.toml should exist"
    );
    assert!(
        project_dir.child("src").child("main.inf").path().exists(),
        "src/main.inf should exist"
    );
    // With --no-git, .gitignore should NOT be created
    assert!(
        !project_dir.child(".gitignore").path().exists(),
        ".gitignore should NOT exist with --no-git"
    );
    assert!(
        project_dir.child("tests").path().exists(),
        "tests/ directory should exist"
    );
    assert!(
        project_dir.child("proofs").path().exists(),
        "proofs/ directory should exist"
    );
}

/// Verifies that `infs new` validates project names and rejects invalid ones.
///
/// **Test cases**:
/// - Names starting with numbers (e.g., "123invalid")
/// - Reserved keywords (e.g., "fn")
///
/// **Expected behavior**: Exit with non-zero code and display an error message.
#[test]
fn new_validates_project_name() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("123invalid")
        .arg("--no-git");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("start with"));

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("fn")
        .arg("--no-git");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("reserved"));
}

/// Verifies that `infs new` fails when the target directory already exists.
///
/// **Test setup**: Pre-creates a directory with the same name.
///
/// **Expected behavior**: Exit with non-zero code and indicate directory exists.
#[test]
fn new_fails_if_directory_exists() {
    let temp = assert_fs::TempDir::new().unwrap();
    let existing_dir = temp.child("existing_project");
    std::fs::create_dir_all(existing_dir.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("existing_project")
        .arg("--no-git");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
}

/// Verifies that `infs new` generates a valid Inference.toml manifest.
///
/// **Expected behavior**: The manifest contains the correct project name and version.
#[test]
fn new_generates_valid_manifest() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("test_manifest_project")
        .arg("--no-git");

    cmd.assert().success();

    let manifest_path = temp.child("test_manifest_project").child("Inference.toml");
    let manifest_content =
        std::fs::read_to_string(manifest_path.path()).expect("Failed to read Inference.toml");

    assert!(
        manifest_content.contains("name = \"test_manifest_project\""),
        "Manifest should contain project name"
    );
    assert!(
        manifest_content.contains("version = \"0.1.0\""),
        "Manifest should contain default version"
    );
}

/// Verifies that `infs new --no-git` skips git initialization.
///
/// **Expected behavior**: Project is created successfully without .git directory.
#[test]
fn new_with_no_git_flag() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("nogit_project")
        .arg("--no-git");

    cmd.assert().success();

    let project_dir = temp.child("nogit_project");
    assert!(
        project_dir.path().exists(),
        "Project directory should exist"
    );
    assert!(
        !project_dir.child(".git").path().exists(),
        ".git directory should not exist when --no-git is used"
    );
}

// Init Command Tests

/// Verifies that `infs init --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show the name option.
#[test]
fn init_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("init").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("NAME").or(predicate::str::contains("name")));
}

/// Verifies that `infs init` creates the manifest and source files.
///
/// **Test setup**: Uses a temporary directory.
///
/// **Expected behavior**: Creates Inference.toml and src/main.inf.
#[test]
fn init_creates_manifest() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("init")
        .arg("init_test_project");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Initialized"));

    assert!(
        temp.child("Inference.toml").path().exists(),
        "Inference.toml should exist"
    );
    assert!(
        temp.child("src").child("main.inf").path().exists(),
        "src/main.inf should exist"
    );
}

/// Verifies that `infs init` uses a custom name when provided.
///
/// **Expected behavior**: The manifest contains the specified project name.
#[test]
fn init_uses_custom_name() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("init")
        .arg("custom_name_project");

    cmd.assert().success();

    let manifest_content = std::fs::read_to_string(temp.child("Inference.toml").path())
        .expect("Failed to read Inference.toml");

    assert!(
        manifest_content.contains("name = \"custom_name_project\""),
        "Manifest should contain the custom project name"
    );
}

/// Verifies that `infs init` fails when Inference.toml already exists.
///
/// **Test setup**: Pre-creates an Inference.toml file.
///
/// **Expected behavior**: Exit with non-zero code and indicate manifest exists.
#[test]
fn init_fails_if_manifest_exists() {
    let temp = assert_fs::TempDir::new().unwrap();
    std::fs::write(
        temp.child("Inference.toml").path(),
        "[package]\nname = \"existing\"",
    )
    .expect("Failed to create existing manifest");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("init").arg("newproject");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
}

/// Verifies that `infs init` validates custom project names.
///
/// **Expected behavior**: Exit with non-zero code for reserved keywords.
#[test]
fn init_validates_custom_name() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("init").arg("fn");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("reserved"));
}

/// Verifies that `infs init` uses the directory name as default project name.
///
/// **Test setup**: Creates a directory with a specific name and runs init without arguments.
///
/// **Expected behavior**: The manifest contains the directory name as project name.
#[test]
fn init_uses_directory_name_as_default() {
    let temp = assert_fs::TempDir::new().unwrap();
    let project_dir = temp.child("my_default_name_project");
    std::fs::create_dir_all(project_dir.path()).expect("Failed to create project directory");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(project_dir.path()).arg("init");

    cmd.assert().success();

    let manifest_content = std::fs::read_to_string(project_dir.child("Inference.toml").path())
        .expect("Failed to read Inference.toml");

    assert!(
        manifest_content.contains("name = \"my_default_name_project\""),
        "Manifest should contain the directory name as project name"
    );
}

// File Permission and Error Handling Tests

/// Verifies that file permissions are handled correctly for created project files.
///
/// **Test setup**: Creates a project with git enabled and checks file permissions.
///
/// **Expected behavior**: All generated files should be readable.
#[test]
fn new_creates_files_with_correct_permissions() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("permission_test_project");
    // Note: not using --no-git so .gitignore will be created

    cmd.assert().success();

    let project_dir = temp.child("permission_test_project");

    // Verify all files are readable
    let manifest = project_dir.child("Inference.toml");
    assert!(
        std::fs::read_to_string(manifest.path()).is_ok(),
        "Inference.toml should be readable"
    );

    let main_inf = project_dir.child("src").child("main.inf");
    assert!(
        std::fs::read_to_string(main_inf.path()).is_ok(),
        "src/main.inf should be readable"
    );

    let gitignore = project_dir.child(".gitignore");
    assert!(
        std::fs::read_to_string(gitignore.path()).is_ok(),
        ".gitignore should be readable"
    );
}

/// Verifies that `infs new` handles permission denied errors gracefully.
///
/// **Test setup**: On Unix, creates a read-only directory where project creation should fail.
/// Uses an explicit path argument to create the project in the read-only directory.
///
/// **Expected behavior**: Exit with non-zero code and display a meaningful error message.
#[test]
#[cfg(unix)]
fn new_handles_permission_denied() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    let readonly_dir = temp.child("readonly_parent");
    std::fs::create_dir_all(readonly_dir.path()).expect("Failed to create directory");

    // Make the directory read-only (no write permission)
    let mut perms = std::fs::metadata(readonly_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o555);
    std::fs::set_permissions(readonly_dir.path(), perms).expect("Failed to set permissions");
    if !read_only_dir_refuses_writes(readonly_dir.path()) {
        return;
    }

    // Run from temp directory but try to create project in the read-only subdirectory
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("new")
        .arg("should_fail_project")
        .arg(readonly_dir.path())
        .arg("--no-git");

    cmd.assert().failure().stderr(
        predicate::str::contains("Failed")
            .or(predicate::str::contains("Permission denied"))
            .or(predicate::str::contains("permission")),
    );

    // Restore permissions for cleanup
    let mut perms = std::fs::metadata(readonly_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(readonly_dir.path(), perms).expect("Failed to restore permissions");
}

/// Verifies that `infs init` handles permission denied errors gracefully.
///
/// **Test setup**: On Unix, we test that init properly reports errors when it cannot
/// write files. We do this by making the target directory read-only after creation.
///
/// **Expected behavior**: Exit with non-zero code and display a meaningful error message.
#[test]
#[cfg(unix)]
fn init_handles_permission_denied() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    let work_dir = temp.child("work_dir");
    std::fs::create_dir_all(work_dir.path()).expect("Failed to create directory");

    // Create a read-only subdirectory that we'll try to init
    let readonly_dir = work_dir.child("readonly_init_dir");
    std::fs::create_dir_all(readonly_dir.path()).expect("Failed to create directory");

    // Make the directory read-only (no write permission) - execute bit needed to cd into it
    let mut perms = std::fs::metadata(readonly_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o555);
    std::fs::set_permissions(readonly_dir.path(), perms).expect("Failed to set permissions");
    if !read_only_dir_refuses_writes(readonly_dir.path()) {
        return;
    }

    // Run from work_dir but use -C or pass path to init in the readonly dir
    // Note: infs init takes name as positional arg, not path, so we need to cd into it
    // The issue is that cd into a read-only dir works, but writing fails
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(readonly_dir.path())
        .arg("init")
        .arg("should_fail");

    cmd.assert().failure().stderr(
        predicate::str::contains("Failed")
            .or(predicate::str::contains("Permission denied"))
            .or(predicate::str::contains("permission")),
    );

    // Restore permissions for cleanup
    let mut perms = std::fs::metadata(readonly_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(readonly_dir.path(), perms).expect("Failed to restore permissions");
}

// Run Command Tests

/// Verifies that `infs run --help` displays the available options.
///
/// **Expected behavior**: Exit with code 0 and show path argument and usage.
#[test]
fn run_help_shows_options() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("run").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("PATH").or(predicate::str::contains("path")))
        .stdout(predicate::str::contains("Run").or(predicate::str::contains("run")));
}

/// Verifies that `infs run` with no path enters project mode.
///
/// Before the path became optional, a missing path was a clap "PATH required"
/// usage error. Now an absent path selects project mode, so it must reach the
/// runtime pipeline instead of being rejected by the argument parser. From a
/// directory with no `Inference.toml`, the project pipeline fails — either at
/// the fail-fast wasmtime check (`wasmtime not found`) or at manifest discovery
/// (`Inference.toml`), depending on whether wasmtime is installed. The
/// regression guard is that it is *not* a clap usage error.
#[test]
fn run_without_path_enters_project_mode() {
    let temp = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("run");

    cmd.assert().failure().stderr(
        // Reached the runtime pipeline (one of these two), not clap's parser.
        predicate::str::contains("Inference.toml")
            .or(predicate::str::contains("wasmtime not found"))
            // And explicitly NOT a clap "required argument" usage error.
            .and(predicate::str::contains("required arguments").not()),
    );
}

/// Verifies that `infs run` fails when source file doesn't exist.
///
/// **Expected behavior**: Exit with non-zero code and print "Path not found".
#[test]
fn run_fails_when_file_missing() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("run").arg("this-file-does-not-exist.inf");

    cmd.assert().failure().stderr(
        predicate::str::contains("Path not found").or(predicate::str::contains("path not found")),
    );
}

/// Verifies that `infs run` shows a helpful error when wasmtime is not available.
///
/// **Test setup**: Uses PATH override to ensure wasmtime is not found.
///
/// **Expected behavior**: Exit with non-zero code and display installation instructions.
#[test]
fn run_shows_wasmtime_not_found_message() {
    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .env("PATH", path_without_tools())
        .arg("run")
        .arg(dest.path());

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("wasmtime not found"))
        .stderr(
            predicate::str::contains("wasmtime.dev")
                .or(predicate::str::contains("brew install wasmtime")),
        );
}

/// Verifies that `infs run` accepts trailing arguments for the WASM program.
///
/// **Expected behavior**: The help shows that arguments can be passed to the WASM program.
#[test]
fn run_accepts_trailing_args() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("run").arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("ARGS").or(predicate::str::contains("args")));
}

// Conditional Tests: Full Workflow (Require External Tools)

/// Helper function to check if wasmtime is available in PATH.
fn is_wasmtime_available() -> bool {
    std::process::Command::new("wasmtime")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Gate for the tests that execute a `wasm32` build, which `infs run` hands to
/// wasmtime: true when wasmtime is usable. A `spacewasm` build runs in process
/// and needs no gate.
///
/// Mirrors [`require_infc`]. A local run without wasmtime skips with a notice,
/// while CI aborts: every workflow leg installs wasmtime unconditionally before
/// invoking this suite, so a silent skip there would report unexecuted tests as
/// green.
///
/// # Panics
///
/// When wasmtime is missing during a CI run.
fn require_wasmtime() -> bool {
    if is_wasmtime_available() {
        return true;
    }

    assert!(
        !is_ci(),
        "wasmtime not found on PATH; a CI run must not silently skip the tests that \
         execute compiled WASM. Every workflow leg installs wasmtime before running \
         this suite, so its absence means the installation step failed \
         (unset CI or set CI=0 to restore the local skip)."
    );
    eprintln!("Skipping test: wasmtime not available");
    false
}

/// Verifies full `infs run` workflow with wasmtime.
///
/// **Prerequisites**: wasmtime must be installed and in PATH, and infc must be built.
///
/// **Test setup**: Compiles a trivial Inference program and runs it.
///
/// **Expected behavior**: Program compiles, runs with wasmtime, exits successfully.
#[test]
fn run_full_workflow_with_wasmtime() {
    if !require_wasmtime() {
        return;
    }

    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg(dest.path())
        .arg("--entry-point")
        .arg("hello_world");

    cmd.assert().success();
}

/// Returns the path to the syntax_`error.inf` test file.
fn syntax_error_file() -> std::path::PathBuf {
    fixture_file("syntax_error.inf")
}

/// **Expected behavior**: Exit with non-zero code, meaningful error message, NO PANIC.
#[test]
fn run_fails_gracefully_on_syntax_error() {
    let syntax_error_file = syntax_error_file();

    let Some(infc_path) = require_infc() else {
        return;
    };

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .arg("run")
        .arg(&syntax_error_file);

    cmd.assert().failure().stderr(
        predicate::str::contains("error")
            .or(predicate::str::contains("Error"))
            .or(predicate::str::contains("Syntax")),
    );
}

/// **Expected behavior**: Exit with non-zero code, meaningful error message, NO PANIC.
#[test]
fn build_fails_gracefully_on_syntax_error() {
    let syntax_error_file = syntax_error_file();

    let Some(infc_path) = require_infc() else {
        return;
    };

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .arg("build")
        .arg(&syntax_error_file);

    cmd.assert().failure().stderr(
        predicate::str::contains("error")
            .or(predicate::str::contains("Error"))
            .or(predicate::str::contains("Syntax")),
    );
}

// Helper Functions for QA Test Files

/// Returns the path to `empty.inf` test file.
fn empty_file() -> std::path::PathBuf {
    example_file("empty.inf")
}

/// Returns the path to `uzumaki.inf` test file.
#[allow(dead_code)]
fn uzumaki_file() -> std::path::PathBuf {
    example_file("uzumaki.inf")
}

/// Returns the path to `forall_test.inf` test file.
#[allow(dead_code)]
fn forall_test_file() -> std::path::PathBuf {
    example_file("forall_test.inf")
}

/// Returns the path to `exists_test.inf` test file.
#[allow(dead_code)]
fn exists_test_file() -> std::path::PathBuf {
    example_file("exists_test.inf")
}

/// Returns the path to `assume_test.inf` test file.
#[allow(dead_code)]
fn assume_test_file() -> std::path::PathBuf {
    example_file("assume_test.inf")
}

// QA Test Coverage: Migrated from docs/qa-test-suite.md

/// QA: TC-2.10 - Verify empty file is handled gracefully.
///
/// **Expected behavior**: Exit with code 0 or specific empty-file error, no crash/panic.
#[test]
fn build_handles_empty_file() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .arg("build")
        .arg(empty_file());

    // Empty file should either succeed or fail gracefully (no panic)
    let output = cmd.output().expect("Failed to execute command");

    // Check that stderr doesn't contain panic messages
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panic") && !stderr.contains("RUST_BACKTRACE"),
        "Empty file should not cause panic. Got: {stderr}"
    );
}

/// QA: TC-5.9c - Verify `infs init` does not overwrite existing .gitignore.
///
/// **Expected behavior**: Exit with code 0, .gitignore contains original content.
#[test]
fn init_preserves_existing_gitignore() {
    let temp = assert_fs::TempDir::new().unwrap();

    // Create .git directory to trigger git file creation
    std::fs::create_dir_all(temp.child(".git").path()).unwrap();

    // Create custom .gitignore with specific content
    let gitignore = temp.child(".gitignore");
    std::fs::write(gitignore.path(), "custom-ignore-pattern\n").unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("init").arg("test_project");

    cmd.assert().success();

    // Verify .gitignore still contains original content
    let content = std::fs::read_to_string(gitignore.path()).expect("Failed to read .gitignore");

    assert!(
        content.contains("custom-ignore-pattern"),
        ".gitignore should preserve existing content. Got: {content}"
    );
}

/// QA: TC-10.5 - Verify graceful handling of invalid `INFC_PATH`.
///
/// **Expected behavior**: Exit with non-zero code, clear error message.
#[test]
fn build_with_invalid_infc_path_shows_error() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", "/nonexistent/path/to/infc")
        .arg("build")
        .arg(example_file("example.inf"));

    cmd.assert().failure().stderr(
        predicate::str::contains("not found")
            .or(predicate::str::contains("No such file"))
            .or(predicate::str::contains("does not exist"))
            .or(predicate::str::contains("compiler not found")),
    );
}

/// QA: TC-12.3 - Verify recovery from corrupted toolchain metadata.
///
/// **Expected behavior**: No crash, warning about corrupted metadata.
#[test]
fn list_handles_corrupted_metadata() {
    let temp = assert_fs::TempDir::new().unwrap();

    // Create toolchain directory structure with corrupted metadata
    let toolchain_dir = temp.child("toolchains").child("0.1.0");
    std::fs::create_dir_all(toolchain_dir.path()).unwrap();

    // Create a corrupted .metadata.json file
    std::fs::write(
        toolchain_dir.child(".metadata.json").path(),
        "{ invalid json content",
    )
    .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", temp.path()).arg("list");

    // Should not panic, may show warning or skip corrupted entry
    let output = cmd.output().expect("Failed to execute command");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !stderr.contains("panic") && !stderr.contains("RUST_BACKTRACE"),
        "Corrupted metadata should not cause panic. Got: {stderr}"
    );
}

/// QA: TC-13.1 - Verify a project whose non-deterministic constructs (including
/// the uzumaki operator `@`) live in a `spec` builds in compile mode: the
/// proof-only spec is stripped and the executable `main` is compiled.
///
/// **Expected behavior**: Exit code 0, WASM binary generated.
#[test]
fn build_compiles_uzumaki_operator() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet.inf");
    let dest = temp.child("nondet.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"));

    let wasm_output = temp.child("out").child("nondet.wasm");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
}

/// QA: TC-13.6 - Verify a `-v` build of the TRANSLATABLE non-deterministic
/// feature set (a `forall` spec function with the uzumaki `@`, an `assume`
/// filter, and a nested `exists` block).
///
/// **Expected behavior**: Exit code 0, both WASM and Rocq outputs generated —
/// the spec lowers to the custom WASM opcodes and its `hassert` obligation is
/// emitted into the `.v` (the spec function is omitted from the module record).
#[test]
fn build_compiles_translatable_nondet_features() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet.inf");
    let dest = temp.child("nondet.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    let wasm_output = temp.child("out").child("nondet.wasm");
    let v_output = temp.child("out").child("nondet.v");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
    assert!(
        v_output.path().exists(),
        "Expected V file at: {:?}",
        v_output.path()
    );
}

/// QA: TC-13.7 - Verify a `-v` (proof-mode) build of a spec whose `unique`
/// block draws no value of its own is rejected: with nothing to single out it
/// claims no uniqueness, so codegen aborts with a fatal `P020` diagnostic. Pins
/// that `infs` propagates a fatal hassert diagnostic from `infc` to stderr with
/// a non-zero exit, and that no partial `.v` or `.wasm` artifact is left behind.
///
/// **Expected behavior**: Non-zero exit, stderr names the `P020` `unique`
/// rejection, and neither a `.v` nor a `.wasm` is written.
#[test]
fn build_v_rejects_a_unique_block_that_draws_nothing() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_unique.inf");
    let dest = temp.child("nondet_unique.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("P020").and(predicate::str::contains("unique")));

    // A fatal codegen error must leave no partial artifact behind.
    let v_output = temp.child("out").child("nondet_unique.v");
    let wasm_output = temp.child("out").child("nondet_unique.wasm");
    assert!(
        !v_output.path().exists(),
        "a rejected proof-mode build must write no V file, found: {:?}",
        v_output.path()
    );
    assert!(
        !wasm_output.path().exists(),
        "a rejected proof-mode build must write no WASM file, found: {:?}",
        wasm_output.path()
    );
}

/// Verify a `-v` (proof-mode) build gives a `unique` kind written on an `if`
/// arm exactly what the nested block gets: inside an `exists`-quantified
/// function, a universal claim in the reachability payload, on the arm. A
/// build that read the arm as a plain one would write a `.v` with the
/// uniqueness claim silently dropped.
///
/// **Expected behavior**: Exit 0; the `.v` carries a `Hall` inside the
/// `ValidExistsSpec` record's payload.
#[test]
fn build_v_states_a_unique_if_arm_in_the_reachability_payload() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_unique_arm.inf");
    let dest = temp.child("nondet_unique_arm.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("V generated"));

    let v = std::fs::read_to_string(temp.child("out").child("nondet_unique_arm.v").path())
        .expect("the build must write out/nondet_unique_arm.v");
    for needle in [
        "(Hall (Himpl (HA_and (HA_has_type (T_lvar 0) T_i32)",
        "(term_eq (T_lvar 0) (T_local 1%N))",
        "Theorem valid_exists_nondet_unique_arm__UniqueArm : ValidExistsSpec",
    ] {
        assert!(
            v.contains(needle),
            "the emitted .v must contain `{needle}`; got:\n{v}"
        );
    }
}

/// Asserts that a `-v` build was refused for applying a function declared inside
/// spec `spec` — the targeted `P005`, not the proof translation failing after
/// code generation reported success — and that it left no artifact in `out`.
fn assert_spec_local_refusal(
    outcome: assert_cmd::assert::Assert,
    out: &assert_fs::fixture::ChildPath,
    stem: &str,
    spec: &str,
) {
    let output = outcome.failure().get_output().clone();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("P005") && stderr.contains(&format!("inside spec `{spec}`")),
        "the build must be refused with the spec-local P005, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("WASM->V translation failed"),
        "the refusal must come from code generation, not the proof translation:\n{stderr}"
    );
    for extension in ["v", "wasm"] {
        let artifact = out.child(format!("{stem}.{extension}"));
        assert!(
            !artifact.path().exists(),
            "a refused proof-mode build must write no .{extension}, found: {}",
            artifact.path().display()
        );
    }
}

/// A `-v` build whose obligation applies a function declared in the same `spec`
/// block is refused before anything is written (#390).
///
/// The helper asserts something of its own, so it is not the vacuous helper
/// `P010` already refuses: it is a specification in its own right, and only
/// applying it is wrong. It used to pass analysis and code generation, print
/// "Codegen complete", and then fail the proof translation with an internal
/// "no defined function in the module carries" message, because a function
/// declared in a `spec` block is not part of the module the obligations are about.
#[test]
fn build_v_refuses_an_obligation_applying_a_spec_local_function() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let source = temp.child("spec_local.inf");
    source
        .write_str(
            "pub fn main() -> i32 {\n    return 0;\n}\n\nspec HelperSpec {\n    fn helper(n: i32) \
             -> i32 {\n        assert(n > 0);\n        return n;\n    }\n\n    fn property() \
             forall {\n        let a: i32 = @;\n        assert(helper(a) == a);\n    }\n}\n",
        )
        .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(source.path())
        .arg("-v");

    assert_spec_local_refusal(cmd.assert(), &temp.child("out"), "spec_local", "HelperSpec");
}

/// The same refusal for a spec in a non-entry file of a project: the spec's own
/// file is where its function is resolved, and the diagnostic names the spec as
/// written rather than by its file-folded key.
#[test]
fn project_build_v_refuses_a_sub_file_spec_applying_its_own_function() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(
        &temp,
        "demo",
        "use lib::arith::{add};\n\npub fn main() -> i32 {\n    return add(1, 2);\n}\n",
    );
    write_src_file(
        &temp,
        "lib/arith.inf",
        "pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n\nspec ArithChecks {\n    fn \
         seven() -> i32 {\n        let x: i32 = 7;\n        assert(x == 7);\n        return x;\n    \
         }\n\n    fn prop() forall {\n        assert(seven() == 7);\n    }\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");

    assert_spec_local_refusal(cmd.assert(), &temp.child("out"), "main", "ArithChecks");
}

/// The remedy the refusal names works: the same function moved out of the `spec`
/// block to its file's top level builds, and the obligation applies it.
#[test]
fn project_build_v_applies_a_function_moved_out_of_its_spec() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(
        &temp,
        "demo",
        "use lib::arith::{add};\n\npub fn main() -> i32 {\n    return add(1, 2);\n}\n",
    );
    write_src_file(
        &temp,
        "lib/arith.inf",
        "pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n\nfn seven() -> i32 {\n    \
         return 7;\n}\n\nspec ArithChecks {\n    fn prop() forall {\n        assert(seven() == \
         7);\n    }\n}\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");

    cmd.assert().success();
    let v = std::fs::read_to_string(temp.child("out").child("main.v").path())
        .expect("the build must write out/main.v");
    assert!(
        v.contains("T_app"),
        "the obligation must apply the moved function:\n{v}"
    );
}

/// QA: TC-13.8 - Verify the same `unique`-only fixture compiles in compile mode
/// (no `-v`): the proof-only spec is stripped and the executable `main` is
/// compiled, so the mode boundary — rejected under `-v`, accepted without it —
/// is pinned.
///
/// **Expected behavior**: Exit code 0, WASM binary generated.
#[test]
fn build_compiles_unique_block_without_v() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_unique.inf");
    let dest = temp.child("nondet_unique.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"));

    let wasm_output = temp.child("out").child("nondet_unique.wasm");
    assert!(
        wasm_output.path().exists(),
        "Expected WASM file at: {:?}",
        wasm_output.path()
    );
}

/// Verify a `-v` build of an `exists`-BODIED spec function succeeds end to end
/// and the emitted `.v` carries the reachability grammar: the obligation is
/// gathered into an `__ex_specs : list reachability_spec` partition consumed by
/// a `ValidExistsSpec` theorem (the reachability analog of the `_specs` /
/// `valid_` universal grammar), and the spec function is retained in the
/// module record.
///
/// **Expected behavior**: Exit code 0, both artifacts written, reachability
/// strings present in the `.v`.
#[test]
fn build_v_emits_reachability_for_exists_bodied_spec() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_exists_spec.inf");
    let dest = temp.child("nondet_exists_spec.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    let v_output = temp.child("out").child("nondet_exists_spec.v");
    assert!(
        temp.child("out")
            .child("nondet_exists_spec.wasm")
            .path()
            .exists(),
        "Expected WASM file at out/nondet_exists_spec.wasm"
    );
    let v = std::fs::read_to_string(v_output.path())
        .expect("an exists-bodied spec build must write out/nondet_exists_spec.v");
    for needle in [
        "Definition ex_witness : module_func :=",
        "Definition nondet_exists_spec__ExDemo__ex_specs : list reachability_spec :=",
        "Theorem valid_exists_nondet_exists_spec__ExDemo : ValidExistsSpec \
         nondet_exists_spec nondet_exists_spec__ExDemo__ex_specs.",
    ] {
        assert!(
            v.contains(needle),
            "the emitted .v must contain `{needle}`; got:\n{v}"
        );
    }
}

/// Verify a `-v` build of a `unique`-BODIED spec function succeeds — a unique
/// body is the top-level form, judged by running it — and the
/// emitted `.v` selects the `ValidUniqueSpec` theorem over a `__uq_specs`
/// partition.
///
/// **Expected behavior**: Exit code 0, both artifacts written, unique-kind
/// reachability strings present in the `.v`.
#[test]
fn build_v_emits_reachability_for_unique_bodied_spec() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_unique_spec.inf");
    let dest = temp.child("nondet_unique_spec.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    let v_output = temp.child("out").child("nondet_unique_spec.v");
    assert!(
        temp.child("out")
            .child("nondet_unique_spec.wasm")
            .path()
            .exists(),
        "Expected WASM file at out/nondet_unique_spec.wasm"
    );
    let v = std::fs::read_to_string(v_output.path())
        .expect("a unique-bodied spec build must write out/nondet_unique_spec.v");
    for needle in [
        "Definition uq_witness : module_func :=",
        "Definition nondet_unique_spec__UqDemo__uq_specs : list reachability_spec :=",
        "Theorem valid_unique_nondet_unique_spec__UqDemo : ValidUniqueSpec \
         nondet_unique_spec nondet_unique_spec__UqDemo__uq_specs.",
    ] {
        assert!(
            v.contains(needle),
            "the emitted .v must contain `{needle}`; got:\n{v}"
        );
    }
}

/// Verify a `-v` build of a spec with a nested `unique` BLOCK succeeds and
/// states the block as a claim inside the function's `ValidSpec` obligation: a
/// typed value under `HA_ex`, and under it a `Hall` over a typed rival that
/// must equal the value.
///
/// **Expected behavior**: Exit 0; `out/nondet_unique_block.{wasm,v}` exist and
/// the `.v` carries both halves of the claim under a `ValidSpec` theorem.
#[test]
fn build_v_states_a_unique_block_as_a_value_and_its_rivals() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_unique_block.inf");
    let dest = temp.child("nondet_unique_block.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("WASM generated"))
        .stdout(predicate::str::contains("V generated"));

    assert!(
        temp.child("out")
            .child("nondet_unique_block.wasm")
            .path()
            .exists(),
        "Expected WASM file at out/nondet_unique_block.wasm"
    );
    let v = std::fs::read_to_string(temp.child("out").child("nondet_unique_block.v").path())
        .expect("a build with a nested unique block must write out/nondet_unique_block.v");
    for needle in [
        "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32)",
        "(Hall (Himpl (HA_and (HA_has_type (T_lvar 0) T_i32)",
        "(term_eq (T_lvar 0) (T_lvar 1))",
        "Theorem valid_nondet_unique_block__UniqueBlock : ValidSpec nondet_unique_block \
         nondet_unique_block__UniqueBlock_specs.",
    ] {
        assert!(
            v.contains(needle),
            "the emitted .v must contain `{needle}`; got:\n{v}"
        );
    }
    assert!(
        !v.contains("ValidUniqueSpec"),
        "a nested unique block selects no reachability predicate; got:\n{v}"
    );
}

/// Verify a `-v` build of an `assume`-BODIED spec function is rejected with a
/// fatal P001. The stderr pin matches the diagnostic CODE and the offending
/// FUNCTION NAME only — never the message prose, which is free to improve —
/// and a fatal codegen error must leave no partial artifact behind.
///
/// **Expected behavior**: Non-zero exit, stderr names `P001` and
/// `assume_probe`, and neither a `.v` nor a `.wasm` is written.
#[test]
fn build_v_rejects_assume_bodied_spec_with_p001() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("nondet_assume_spec.inf");
    let dest = temp.child("nondet_assume_spec.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path())
        .arg("-v");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("P001").and(predicate::str::contains("assume_probe")));

    let v_output = temp.child("out").child("nondet_assume_spec.v");
    let wasm_output = temp.child("out").child("nondet_assume_spec.wasm");
    assert!(
        !v_output.path().exists(),
        "a rejected proof-mode build must write no V file, found: {:?}",
        v_output.path()
    );
    assert!(
        !wasm_output.path().exists(),
        "a rejected proof-mode build must write no WASM file, found: {:?}",
        wasm_output.path()
    );
}

/// QA: TC-1.6 - Verify graceful error on unknown subcommand.
///
/// **Expected behavior**: Exit code non-zero, error message indicates unknown subcommand.
#[test]
fn unknown_subcommand_shows_error() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.arg("unknown-command");

    cmd.assert().failure().stderr(
        predicate::str::contains("unrecognized")
            .or(predicate::str::contains("not found"))
            .or(predicate::str::contains("unknown")),
    );
}

/// QA: TC-1.9 - Verify --version flag and version subcommand produce consistent output.
///
/// **Expected behavior**: Both commands exit with code 0, both show same version.
#[test]
fn version_flag_and_subcommand_are_consistent() {
    let mut cmd_flag = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd_flag.arg("--version");

    let mut cmd_subcmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd_subcmd.arg("version");

    let flag_output = cmd_flag.output().expect("Failed to run --version");
    let subcmd_output = cmd_subcmd.output().expect("Failed to run version");

    assert!(flag_output.status.success(), "--version should succeed");
    assert!(
        subcmd_output.status.success(),
        "version subcommand should succeed"
    );

    let flag_stdout = String::from_utf8_lossy(&flag_output.stdout);
    let subcmd_stdout = String::from_utf8_lossy(&subcmd_output.stdout);

    // Both should contain the version number
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        flag_stdout.contains(version),
        "--version should contain {version}"
    );
    assert!(
        subcmd_stdout.contains(version),
        "version subcommand should contain {version}"
    );
}

/// QA: TC-12.1 - Verify error when output directory not writable.
///
/// **Expected behavior**: Exit code non-zero, error indicates permission denied.
#[test]
#[cfg(unix)]
fn build_fails_on_readonly_output_directory() {
    use std::os::unix::fs::PermissionsExt;

    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let src = codegen_test_file("trivial.inf");
    let dest = temp.child("trivial.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    // Create read-only output directory
    let out_dir = temp.child("out");
    std::fs::create_dir_all(out_dir.path()).unwrap();
    let mut perms = std::fs::metadata(out_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o555);
    std::fs::set_permissions(out_dir.path(), perms).expect("Failed to set permissions");
    if !read_only_dir_refuses_writes(out_dir.path()) {
        return;
    }

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert().failure().stderr(
        predicate::str::contains("permission")
            .or(predicate::str::contains("Permission"))
            .or(predicate::str::contains("denied"))
            .or(predicate::str::contains("Failed")),
    );

    // Restore permissions for cleanup
    let mut perms = std::fs::metadata(out_dir.path())
        .expect("Failed to get metadata")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(out_dir.path(), perms).expect("Failed to restore permissions");
}

/// QA: TC-11.4 - Verify correct path handling with subdirectories.
///
/// **Expected behavior**: Path resolved correctly, build succeeds.
#[test]
fn build_handles_nested_paths() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();

    // Create nested directory structure
    let nested_dir = temp.child("subdir").child("nested");
    std::fs::create_dir_all(nested_dir.path()).unwrap();

    let src = codegen_test_file("trivial.inf");
    let dest = nested_dir.child("test.inf");
    std::fs::copy(&src, dest.path()).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(dest.path());

    cmd.assert().success();
}

// Project-mode wasm-opt Post-Build Optimization Tests
//
// These exercise the optional `[build.wasm-opt]` post-build step end-to-end
// through the `infs` binary. Almost all are hermetic: a dependency-free fake
// `wasm-opt` (tests/fixtures/fake_wasm_opt.rs) is compiled once per test process
// and injected per-child via `WASM_OPT_PATH`, so they run on machines without
// Binaryen installed and never mutate global process state (no `serial_test`
// needed). The handful of real-binary end-to-end tests skip-gate on
// `require_wasm_opt`.

/// The invocation marker the fake `wasm-opt` writes before each logged call.
/// Kept in sync with `tests/fixtures/fake_wasm_opt.rs`.
const WASM_OPT_INVOCATION_MARKER: &str = "--- wasm-opt invocation ---";

/// `src/main.inf` that leaks a verification-only construct (a `forall` block
/// with an uzumaki `@`) into an ordinary function. Analysis rule A042 rejects a
/// non-deterministic block outside a `spec`, so the build fails before codegen —
/// wasm-opt is never reached, which is the guarantee the optimization step relies
/// on. (The post-build `0xfc` scan itself is unit-tested in `commands::wasm_opt`.)
const PROJECT_MAIN_NONDET_SRC: &str =
    "pub fn main() -> i32 {\n    forall {\n        let x: i32 = @;\n    }\n    return 0;\n}\n";

/// Compiles the dependency-free fake `wasm-opt` fixture once per test process
/// and returns the path to the built binary.
///
/// The binary stands in for a real Binaryen `wasm-opt`, letting the hermetic
/// optimization tests run anywhere `rustc` is available (which is everywhere
/// `cargo test` runs). The temp directory holding it is kept alive for the life
/// of the process via `OnceLock`, so the returned path stays valid across every
/// test. The `.exe` suffix is applied on Windows so the produced binary is
/// spawnable.
fn fake_wasm_opt_binary() -> std::path::PathBuf {
    static FAKE: std::sync::OnceLock<(assert_fs::TempDir, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    FAKE.get_or_init(|| {
        let dir = assert_fs::TempDir::new().unwrap();
        let source = fixture_file("fake_wasm_opt.rs");
        let binary = dir
            .path()
            .join(format!("wasm-opt{}", std::env::consts::EXE_SUFFIX));
        let status = Command::new("rustc")
            .arg("--edition")
            .arg("2024")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .expect("failed to spawn rustc to build the fake wasm-opt fixture");
        assert!(
            status.success(),
            "rustc failed to compile the fake wasm-opt fixture"
        );
        (dir, binary)
    })
    .1
    .clone()
}

/// Skip-gate for the real-binary end-to-end tests: returns `true` only when a
/// genuine Binaryen `wasm-opt` is on PATH.
///
/// Unlike [`require_infc`] and [`require_wasmtime`], this gate stays a soft
/// skip even under CI: no workflow installs Binaryen, so aborting here would
/// fail every run. The fake-binary tests cover the invocation contract; these
/// only add real-optimizer confirmation where Binaryen happens to be present.
fn require_wasm_opt() -> bool {
    if which::which("wasm-opt").is_ok() {
        true
    } else {
        eprintln!("Skipping test: wasm-opt (Binaryen) not found in PATH");
        false
    }
}

/// Parses the fake `wasm-opt` log into one argument vector per recorded
/// invocation. A missing log file — the optimizer was never spawned — yields an
/// empty list. The version probe is not logged, so a single optimization run
/// produces exactly one entry.
fn optimizer_invocations(log_path: &std::path::Path) -> Vec<Vec<String>> {
    let Ok(contents) = std::fs::read_to_string(log_path) else {
        return Vec::new();
    };
    contents
        .split(WASM_OPT_INVOCATION_MARKER)
        .map(str::trim)
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| chunk.lines().map(str::to_string).collect())
        .collect()
}

/// Validates `bytes` against the same feature envelope the linker and the
/// optimizer's re-validation enforce (`GC_TYPES | MUTABLE_GLOBAL |
/// BULK_MEMORY`), using the workspace `inf-wasmparser` fork.
fn wasm_is_valid(bytes: &[u8]) -> bool {
    let features = inf_wasmparser::WasmFeatures::GC_TYPES
        .union(inf_wasmparser::WasmFeatures::MUTABLE_GLOBAL)
        .union(inf_wasmparser::WasmFeatures::BULK_MEMORY);
    inf_wasmparser::Validator::new_with_features(features)
        .validate_all(bytes)
        .is_ok()
}

/// A project source whose arithmetic is guarded, so the compiler records it in
/// the `inference.checked` custom section.
///
/// Nothing in it is annotated: `+` traps on overflow unless it is written
/// `wrapping(...)`, so the guard comes from the language's own default and this
/// is what an ordinary project looks like.
const GUARDED_PROJECT_MAIN_SRC: &str = "pub fn twice(x: i32) -> i32 {\n    return x + x;\n}\n\n\
     pub fn main() -> i32 {\n    return twice(1);\n}\n";

/// The custom-section name recording which functions of a module trap on
/// arithmetic overflow, spelled out here rather than imported: this is the
/// black-box side of the marking, and taking the name from the code under test
/// would let a rename pass unnoticed.
const CHECKED_SECTION: &str = "inference.checked";

/// The payload of `inference.checked` in `wasm`, or `None` when the module
/// carries no such section.
fn overflow_guard_record(wasm: &[u8]) -> Option<Vec<u8>> {
    for payload in inf_wasmparser::Parser::new(0).parse_all(wasm) {
        let inf_wasmparser::Payload::CustomSection(reader) = payload.expect("the artifact parses")
        else {
            continue;
        };
        if reader.name() == CHECKED_SECTION {
            return Some(reader.data().to_vec());
        }
    }
    None
}

/// A guarded project built with `[build.wasm-opt]` ships an artifact whose
/// overflow-guard record has been rewritten into the opaque form.
///
/// The optimizer moves the functions the record's indices name while carrying
/// the unknown custom section through untouched, so an unrewritten record would
/// keep naming bodies that are no longer there — and the static-merge linker
/// reads that record out of every library it links. Marking it turns a silently
/// wrong list into an admission the linker can act on.
///
/// The fake `wasm-opt` copies its input to its output byte for byte, so
/// everything the artifact differs by is this rewrite: the assertion below pins
/// the size delta to exactly the payload the record shrank by.
#[test]
fn wasm_opt_marks_the_overflow_guard_record_as_opaque() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let unoptimized = {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project(&temp, "demo", GUARDED_PROJECT_MAIN_SRC);
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("build");
        cmd.assert().success();
        read_project_artifact(&temp)
    };
    let exact = overflow_guard_record(&unoptimized)
        .expect("a guarded program records its guarded functions");
    assert_eq!(
        exact.first().copied(),
        Some(1),
        "the compiler writes the exact form: {exact:?}"
    );
    assert!(
        exact.len() > 1,
        "the exact form carries a count and an index list: {exact:?}"
    );

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        GUARDED_PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("records overflow guards"))
        .stdout(predicate::str::contains("--no-wasm-opt"));

    let optimized = read_project_artifact(&temp);
    assert_eq!(
        overflow_guard_record(&optimized),
        Some(vec![2]),
        "the shipped record is the opaque form"
    );
    assert!(
        wasm_is_valid(&optimized),
        "the marked artifact must still be a valid module"
    );
    assert_eq!(
        optimized.len() + exact.len() - 1,
        unoptimized.len(),
        "the fake optimizer copies its input verbatim, so the only byte the marked artifact \
         differs by is the record it shrank"
    );
}

/// An optimized artifact that no longer fits the target's runtime is refused,
/// and the original stays where it was.
///
/// The compiler checked the module it wrote; these are different bytes. An
/// external `wasm-opt` is not pinned by anything in the manifest, and what it
/// does to control flow and to locals is a property of whichever Binaryen the
/// machine happens to have — so the check is asked again here, of the buffer
/// that is about to be renamed into place, after every rewrite this step
/// performs. A check placed beside the re-validation would be a statement about
/// bytes no build ships.
///
/// The fake optimizer supplies a module that is valid WebAssembly 1.0 and
/// outside the `SpaceWasm` envelope, which is the only way to reach this arm: the
/// compiler cannot produce one, which is precisely why the optimizer is where
/// one could arrive.
///
/// Fails if the re-check is dropped, or if a failure leaves the optimizer's
/// output on disk. It does *not* pin the placement relative to the guard-record
/// rewrite: that rewrite touches only an `inference.checked` section, this
/// fixture's module has none, and no module whose conformance verdict differs
/// across it exists — so the rationale for the ordering lives beside the call
/// rather than in an assertion that cannot fail.
#[test]
fn wasm_opt_output_outside_the_target_envelope_is_refused_and_leaves_the_original() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\ntarget = \"spacewasm\"\n\n[build.wasm-opt]\nlevel = \"s\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build")
        .arg("--no-wasm-opt");
    cmd.assert().success();
    let unoptimized = read_project_artifact(&temp);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_OVERSIZED_PARAMS", "1")
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().failure();
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();

    for fragment in [
        "SpaceWasm conformance failed",
        "main.wasm",
        "The original artifact is unchanged",
        "declares 256 parameter words",
        "at most 255",
        "--no-wasm-opt",
    ] {
        assert!(
            stderr.contains(fragment),
            "the refusal must carry `{fragment}`, got: {stderr}"
        );
    }

    assert_eq!(
        read_project_artifact(&temp),
        unoptimized,
        "a refused optimization must leave the artifact the compiler wrote"
    );
    assert!(
        !temp.child("out").child("main.wasm.opt").path().exists(),
        "the temp file must be cleaned up after a refusal"
    );
}

/// The same optimizer output at the default target is accepted, which is what
/// makes the refusal above a statement about the target rather than about the
/// module.
///
/// Without this pair a check that refused every optimized artifact would pass
/// the test above. The artifact is compared against an unoptimized build so the
/// control cannot be satisfied by an optimizer that never ran: "the build did
/// not fail" is also what a broken `WASM_OPT_PATH` or an unparsed
/// `[build.wasm-opt]` looks like, and this pair is meant to say that the
/// oversized module reached disk at a target that does not check for it.
///
/// Fails if the re-check starts running for a target that never asked for it,
/// or if the optimizer stops being reached at all.
#[test]
fn wasm_opt_output_outside_the_spacewasm_envelope_is_fine_at_the_default_target() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build")
        .arg("--no-wasm-opt");
    cmd.assert().success();
    let unoptimized = read_project_artifact(&temp);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_OVERSIZED_PARAMS", "1")
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();
    assert_ne!(
        read_project_artifact(&temp),
        unoptimized,
        "the fake optimizer's 256-parameter module must actually land, or this control is \
         about a build that never optimized"
    );
}

/// A project build that optimizes reports the budget of the module that ships,
/// not the one the compiler wrote.
///
/// `infc` prints its summary about the bytes it emitted, and those bytes are
/// then handed to an optimizer that reshapes control flow and coalesces
/// locals — both quantities that line reports. An integrator sizing
/// `MAX_CONTROL_FRAMES` off a build log reads the last such line, so the last
/// one has to describe the artifact on disk.
///
/// Fails if the re-check keeps its verdict and drops its measurement, leaving
/// the compiler's pre-optimization numbers as the only ones in the log.
#[test]
fn a_spacewasm_project_build_reports_the_budget_of_the_optimized_artifact() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\ntarget = \"spacewasm\"\n\n[build.wasm-opt]\nlevel = \"s\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();

    assert_eq!(
        stdout
            .matches("spacewasm: conformant with WebAssembly 1.0")
            .count(),
        2,
        "the compiler reports the module it wrote and this step reports the one that \
         ships: {stdout}"
    );
    let optimizer_line = stdout
        .lines()
        .position(|line| line.starts_with("wasm-opt -O"))
        .expect("the optimizer reports its size change");
    let last_summary = stdout
        .lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with("spacewasm: conformant"))
        .map(|(index, _)| index)
        .last()
        .expect("a summary line is on stdout");
    assert!(
        last_summary > optimizer_line,
        "the budget that describes the shipped artifact is the one printed after the \
         optimizer ran: {stdout}"
    );
}

/// An optimized artifact past the reference budget warns, and the warning is
/// about the optimized bytes.
///
/// The compiler warns about the module it wrote; this step has to warn about
/// the module that ships, because an optimizer can deepen control flow and the
/// integrator sizing `MAX_CONTROL_FRAMES` off the log reads the last word on
/// it. The fake optimizer's module is conformant and merely over budget, which
/// is what separates this from the refusal test above: the build succeeds and
/// the artifact is replaced.
///
/// The compiled program is far inside the budget, so the compiler's own pass
/// prints no warning — every warning in this log is therefore this step's.
///
/// Fails if the warning loop is dropped from the optimize path, if the re-check
/// reports the pre-optimization measurement, or if an over-budget artifact
/// starts failing the build.
#[test]
fn a_spacewasm_project_build_warns_about_the_optimized_artifact_s_budget() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\ntarget = \"spacewasm\"\n\n[build.wasm-opt]\nlevel = \"s\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_DEEP_NESTING", "1")
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();

    let warnings: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("warning: spacewasm: control nesting"))
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "the compiled program is inside the budget and the optimizer's module is not, so \
         exactly one pass owes a warning: {stderr}"
    );
    assert!(
        warnings[0].contains("control nesting 66 exceeds spacewasm_std's MAX_CONTROL_FRAMES \
                              of 64"),
        "the warning must report the optimized module's own depth — 65 blocks and the \
         function-body frame: {}",
        warnings[0]
    );

    let budgets: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("spacewasm: conformant"))
        .collect();
    assert_eq!(
        budgets.len(),
        2,
        "the compiler describes the module it wrote and this step describes the one that \
         ships: {stdout}"
    );
    assert!(
        !budgets[0].contains("MAX_CONTROL_FRAMES >= 66"),
        "the compiler's line must be about the pre-optimization module, or the second line \
         proves nothing: {}",
        budgets[0]
    );
    assert!(
        budgets[1].contains("MAX_CONTROL_FRAMES >= 66"),
        "the last budget in the log is the shipped artifact's: {}",
        budgets[1]
    );
}

/// `--no-wasm-opt` is the documented way to keep an exact record, so it must
/// leave one: without this pair the marking above could be a rewrite that
/// happens on every build.
#[test]
fn wasm_opt_disabled_keeps_the_exact_overflow_guard_record() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        GUARDED_PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build")
        .arg("--no-wasm-opt");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("records overflow guards").not());

    let record = overflow_guard_record(&read_project_artifact(&temp))
        .expect("an unoptimized guarded artifact keeps its record");
    assert_eq!(
        record.first().copied(),
        Some(1),
        "the exact form survives when the optimizer never ran: {record:?}"
    );
}

/// An unguarded project is not marked. The record states a fact about the input,
/// and an input that recorded nothing has nothing to admit — a marker appended
/// here would claim a guard the program never asked for, and refuse a link the
/// section exists to allow.
#[test]
fn wasm_opt_leaves_an_unguarded_artifact_unmarked() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("wasm-opt -Oz: main.wasm"))
        .stdout(predicate::str::contains("records overflow guards").not());

    assert_eq!(
        overflow_guard_record(&read_project_artifact(&temp)),
        None,
        "an artifact that recorded no guard is shipped without one"
    );
}

/// The file name of `raw`, as a `&str`, for asserting an argument path points at
/// the expected artifact regardless of the (absolute, platform-specific) parent.
fn file_name_of(raw: &str) -> Option<&str> {
    std::path::Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
}

/// With no `[build.wasm-opt]` table the optimizer is never spawned even when
/// `WASM_OPT_PATH` is set — the default pipeline is untouched — and the ordinary
/// `out/main.wasm` is still produced. Pins the default-off neutrality.
#[test]
fn wasm_opt_absent_table_never_invokes_optimizer() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "absent [build.wasm-opt] must never spawn wasm-opt"
    );
    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "the ordinary artifact must still be produced"
    );
}

/// An enabled `[build.wasm-opt] level = "z"` forwards exactly the expected
/// argument vector — the level flag, the two feature flags, the input, then
/// `-o` and the sibling temp target, in order — leaves the artifact in place,
/// and prints the one-line size summary.
#[test]
fn wasm_opt_enabled_forwards_exact_args_and_prints_summary() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("wasm-opt -Oz: main.wasm"))
        .stdout(predicate::str::contains(" -> "))
        .stdout(predicate::str::contains("bytes"));

    let invocations = optimizer_invocations(log.path());
    assert_eq!(
        invocations.len(),
        1,
        "wasm-opt must be spawned exactly once for optimization, got: {invocations:?}"
    );
    let args = &invocations[0];
    assert_eq!(args.len(), 6, "unexpected argument count: {args:?}");
    assert_eq!(args[0], "-Oz");
    assert_eq!(args[1], "--mvp-features");
    assert_eq!(args[2], "--enable-mutable-globals");
    assert_eq!(
        file_name_of(&args[3]),
        Some("main.wasm"),
        "input must be out/main.wasm, got: {}",
        args[3]
    );
    assert_eq!(args[4], "-o");
    assert_eq!(
        file_name_of(&args[5]),
        Some("main.wasm.opt"),
        "output must be the sibling temp file, got: {}",
        args[5]
    );

    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "the optimized artifact must remain at out/main.wasm"
    );
}

/// `[build.wasm-opt] enabled = false` keeps the optimizer off even though the
/// table is present.
#[test]
fn wasm_opt_enabled_false_skips_optimizer() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nenabled = false\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "`enabled = false` must not spawn wasm-opt"
    );
    assert!(temp.child("out").child("main.wasm").path().exists());
}

/// `infs build --no-wasm-opt` suppresses the step even when `[build.wasm-opt]`
/// is enabled, leaving the artifact exactly as infc emitted it.
#[test]
fn wasm_opt_no_wasm_opt_flag_skips_optimizer_on_build() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build")
        .arg("--no-wasm-opt");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "--no-wasm-opt must not spawn wasm-opt"
    );
    assert!(temp.child("out").child("main.wasm").path().exists());
}

/// A proof-mode manifest skips optimization silently: proof artifacts are a
/// different class (they carry the non-det opcodes wasm-opt cannot process), so
/// the optimizer is never spawned and the build still succeeds.
#[test]
fn wasm_opt_skipped_for_manifest_proof_mode() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\nmode = \"proof\"\n\n[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "a proof-mode manifest must skip wasm-opt"
    );
}

/// `infs build --mode proof` on a compile-mode manifest that enables the
/// optimizer skips optimization: the explicitly-owned proof signal wins and the
/// artifact is left unoptimized.
#[test]
fn wasm_opt_skipped_for_cli_proof_mode() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build")
        .arg("--mode")
        .arg("proof");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "`--mode proof` must skip wasm-opt"
    );
}

/// A plain `-v` build is treated conservatively as a verification workflow and
/// skips optimization, even on a compile-mode manifest that enables it. Both
/// `out/main.wasm` and `out/main.v` are still produced.
#[test]
fn wasm_opt_skipped_for_v_flag() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");

    cmd.assert().success();

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "a -v build must skip wasm-opt"
    );
    assert!(
        temp.child("out").child("main.wasm").path().exists()
            && temp.child("out").child("main.v").path().exists(),
        "-v must still write both out/main.wasm and out/main.v"
    );
}

/// A verification construct that leaks into an ordinary function is a hard error:
/// analysis rule A042 rejects the non-deterministic `forall` block outside a
/// `spec` before codegen runs, so the build fails naming the construct and
/// pointing at `spec`, no artifact is written, and the optimizer is never
/// spawned. This preserves the optimization step's precondition (a leaked
/// verification construct never reaches wasm-opt) at the earliest possible gate.
#[test]
fn wasm_opt_rejects_leaked_verification_construct() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONDET_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("'forall' block").and(predicate::str::contains("spec")));

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "analysis must reject before wasm-opt is spawned"
    );
    assert!(
        !temp.child("out").child("main.wasm").path().exists(),
        "no artifact is written when analysis rejects the program before codegen"
    );
}

/// A non-deterministic block in an *imported* module file (not just the entry
/// file) is rejected end-to-end through project-mode `infs build`: analysis rule
/// A042 fires on the `forall` in `src/lib.inf`, the rendered diagnostic names the
/// offending module by its file label (`lib`), and no artifact is written. This
/// pins that the whole import closure — not only `src/main.inf` — is held to the
/// rule.
#[test]
fn build_rejects_nondet_in_imported_module_file() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        "use lib;\n\npub fn main() -> i32 {\n    return lib::helper();\n}\n",
        "",
    );
    temp.child("src")
        .child("lib.inf")
        .write_str(
            "pub fn helper() -> i32 {\n    forall {\n        let x: i32 = 1;\n    }\n    return 7;\n}\n",
        )
        .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("A042")
            .and(predicate::str::contains("'forall' block"))
            .and(predicate::str::contains("lib")),
    );

    assert!(
        !temp.child("out").child("main.wasm").path().exists(),
        "no artifact must be written when analysis rejects the build"
    );
}

/// A `WASM_OPT_PATH` that does not name a file is a hard error naming the
/// environment variable — an explicit override is never silently discarded in
/// favor of a PATH search.
#[test]
fn wasm_opt_missing_binary_via_env_names_env_var() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let missing = temp.child("no-such-wasm-opt");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", missing.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("WASM_OPT_PATH"));
}

/// With no `WASM_OPT_PATH` override, a PATH containing no `wasm-opt`, and no
/// managed install, the missing-binary error leads with the infs-managed option
/// (`infs component add wasm-opt`) and still carries the Binaryen package hints.
/// `INFERENCE_HOME` is isolated to an empty directory so a managed `wasm-opt` on
/// the developer's real machine cannot resolve and mask the error. Unix-only: an
/// empty PATH is the portable way to guarantee the lookup fails, and infc is
/// still reached through `INFC_PATH`.
#[cfg(unix)]
#[test]
fn wasm_opt_missing_binary_via_path_hints_install() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("infs component add wasm-opt")
            .and(predicate::str::contains("brew install binaryen")),
    );
}

/// A nonzero `wasm-opt` exit is a hard error carrying its stderr, and the
/// original artifact is left intact — the optimizer writes to a sibling temp
/// file that is cleaned up on failure, so the in-place artifact never sees a
/// partial result.
#[test]
fn wasm_opt_nonzero_exit_fails_and_preserves_artifact() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_EXIT", "1")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("fake failure"));

    let artifact = temp.child("out").child("main.wasm");
    let bytes = std::fs::read(artifact.path()).expect("original artifact must remain readable");
    assert!(
        !bytes.is_empty() && wasm_is_valid(&bytes),
        "the unoptimized artifact must be left valid after a wasm-opt failure"
    );
    assert!(
        !temp.child("out").child("main.wasm.opt").path().exists(),
        "the temp file must be cleaned up after a failure"
    );
}

/// A `wasm-opt` older than the supported minimum is a hard error naming both the
/// found version and the required minimum.
#[test]
fn wasm_opt_version_too_old_errors() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_VERSION", "wasm-opt version 90 (version_90)")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("90").and(predicate::str::contains("116")));
}

/// An unparseable `--version` banner is a warning, not a blocker: the build
/// proceeds to optimization and succeeds. A possibly-fine binary must never be
/// rejected over an unrecognized version string.
#[test]
fn wasm_opt_unparseable_version_warns_and_succeeds() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_VERSION", "banana")
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success().stderr(predicate::str::contains(
        "could not parse a wasm-opt version",
    ));

    assert_eq!(
        optimizer_invocations(log.path()).len(),
        1,
        "the build must proceed to optimization despite the unparseable version"
    );
}

/// Optimized bytes that fail re-validation are a hard error; the original
/// `out/main.wasm` is left valid and the temp file is cleaned up. This guards
/// against a `wasm-opt` that emits something outside the executable subset.
#[test]
fn wasm_opt_garbage_output_fails_revalidation_and_preserves_artifact() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_GARBAGE", "1")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("failed re-validation"));

    let artifact = temp.child("out").child("main.wasm");
    let bytes = std::fs::read(artifact.path()).expect("original artifact must remain readable");
    assert!(
        wasm_is_valid(&bytes),
        "the original artifact must stay valid when the optimized output is rejected"
    );
    assert!(
        !temp.child("out").child("main.wasm.opt").path().exists(),
        "the temp file must be cleaned up after a re-validation failure"
    );
}

/// Optimized bytes carrying a verification construct are refused before they
/// land, and the original `out/main.wasm` is left exactly as `infc` wrote it.
///
/// The re-validation step cannot catch this one: the workspace validator
/// decodes the verification opcodes as ordinary operators, so the module the
/// fake optimizer writes validates. What refuses it is the scan of the bytes
/// about to land, which the build makes anyway to learn what they import. The
/// original is compared byte for byte against a `--no-wasm-opt` build of the
/// same project, since the refused module is valid too and a validity check
/// could not tell the two apart.
#[test]
fn wasm_opt_output_carrying_a_verification_construct_is_refused_and_leaves_the_original() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );

    let mut unoptimized = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    unoptimized
        .env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("--no-wasm-opt");
    unoptimized.assert().success();
    let original = read_project_artifact(&temp);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_VERIFICATION_CONSTRUCT", "1")
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().failure();
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();

    let expected = format!(
        "wasm-opt produced an artifact carrying the verification-only construct \
         `i32.uzumaki`, which the artifact it was given did not carry. The original {} is \
         unchanged; try `--no-wasm-opt`, or a different Binaryen version.",
        temp.path()
            .canonicalize()
            .unwrap()
            .join("out")
            .join("main.wasm")
            .display()
    );
    assert!(
        stderr.contains(&expected),
        "the refusal must read exactly:\n{expected}\ngot:\n{stderr}"
    );
    assert_eq!(
        read_project_artifact(&temp),
        original,
        "the refused output must leave the artifact infc wrote in place"
    );
    assert!(
        !temp.child("out").child("main.wasm.opt").path().exists(),
        "the temp file must be cleaned up after the refusal"
    );
}

/// Project `run` applies the same optimization `build` does — it runs exactly
/// what it ships — so an enabled table spawns the optimizer, and `main`'s return
/// value (42) still surfaces. Gated on wasmtime.
#[test]
fn wasm_opt_run_enabled_invokes_optimizer_and_runs() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("run");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("42"));

    assert_eq!(
        optimizer_invocations(log.path()).len(),
        1,
        "project run must apply the optimization it ships"
    );
}

/// `infs run --no-wasm-opt` executes the artifact exactly as infc emitted it:
/// the optimizer is skipped and `main` still runs. Gated on wasmtime.
#[test]
fn wasm_opt_run_no_wasm_opt_flag_skips_optimizer() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .env("FAKE_WASM_OPT_LOG", log.path())
        .current_dir(temp.path())
        .arg("run")
        .arg("--no-wasm-opt");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("42"));

    assert!(
        optimizer_invocations(log.path()).is_empty(),
        "--no-wasm-opt must skip optimization on run too"
    );
}

/// Real-binary end-to-end: an optimized artifact validates under the workspace
/// feature envelope and is no larger than the unoptimized one built from the
/// same source (`wasm-opt -Oz` at minimum drops the names section). Gated on a
/// real Binaryen `wasm-opt`.
#[test]
fn wasm_opt_real_binary_produces_valid_no_larger_artifact() {
    let Some(infc_path) = require_infc() else {
        return;
    };
    if !require_wasm_opt() {
        return;
    }

    let optimized = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &optimized,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let mut opt_cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    opt_cmd
        .env("INFC_PATH", &infc_path)
        .current_dir(optimized.path())
        .arg("build");
    opt_cmd.assert().success();

    let unoptimized = assert_fs::TempDir::new().unwrap();
    scaffold_project(&unoptimized, "demo", PROJECT_MAIN_NONZERO_SRC);
    let mut plain_cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    plain_cmd
        .env("INFC_PATH", &infc_path)
        .current_dir(unoptimized.path())
        .arg("build");
    plain_cmd.assert().success();

    let optimized_bytes = std::fs::read(optimized.child("out").child("main.wasm").path()).unwrap();
    let unoptimized_bytes =
        std::fs::read(unoptimized.child("out").child("main.wasm").path()).unwrap();

    assert!(
        wasm_is_valid(&optimized_bytes),
        "the optimized artifact must validate under the workspace feature set"
    );
    assert!(
        optimized_bytes.len() <= unoptimized_bytes.len(),
        "optimized ({}) must be no larger than unoptimized ({})",
        optimized_bytes.len(),
        unoptimized_bytes.len()
    );
}

/// Real-binary end-to-end: running an optimized project yields the same
/// observable result (`main` returns 42) as running the unoptimized one —
/// optimization preserves behavior. Gated on both a real `wasm-opt` and
/// wasmtime.
#[test]
fn wasm_opt_real_binary_run_matches_unoptimized() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };
    if !require_wasm_opt() {
        return;
    }

    let optimized = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &optimized,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let mut opt_run = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    opt_run
        .env("INFC_PATH", &infc_path)
        .current_dir(optimized.path())
        .arg("run");
    opt_run
        .assert()
        .success()
        .stdout(predicate::str::contains("42"));

    let unoptimized = assert_fs::TempDir::new().unwrap();
    scaffold_project(&unoptimized, "demo", PROJECT_MAIN_NONZERO_SRC);
    let mut plain_run = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    plain_run
        .env("INFC_PATH", &infc_path)
        .current_dir(unoptimized.path())
        .arg("run");
    plain_run
        .assert()
        .success()
        .stdout(predicate::str::contains("42"));
}

// `infs component` Tests
//
// These exercise the managed-component install path end to end without touching
// the network: a `TcpListener` stub serves an in-test Binaryen tarball, and each
// test isolates `INFERENCE_HOME` so nothing leaks into the real toolchain. The
// tarball's `bin/wasm-opt` payload reuses the compiled `fake_wasm_opt_binary()`
// fixture (a real, spawnable binary), so an install is byte-for-byte realistic.

/// The pinned Binaryen version, mirrored from `toolchain::binaryen::BINARYEN_PIN`
/// (an integration test cannot import the `infs` binary crate).
const BINARYEN_PIN: &str = "version_130";

/// Spawns a throwaway HTTP/1.1 server on `127.0.0.1:0` that answers every request
/// with `body`, and returns its base URL (`http://127.0.0.1:<port>`).
///
/// The download client (`reqwest`) issues a single `GET`; the stub drains the
/// request headers before responding so the client never sees a reset, then
/// closes the connection (`Connection: close`). The accept loop lives in a
/// detached thread for the life of the test process.
fn spawn_binaryen_stub(body: Vec<u8>) -> String {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub listener");
    let base = format!("http://{}", listener.local_addr().expect("stub local addr"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while let Ok(1) = stream.read(&mut byte) {
                request.push(byte[0]);
                if request.ends_with(b"\r\n\r\n") || request.len() > 8192 {
                    break;
                }
            }
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if stream.write_all(header.as_bytes()).is_err() {
                continue;
            }
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    base
}

/// Builds a gzip-compressed tar from `(archive_path, bytes)` entries, each with
/// mode `0o755`. Archive paths use `/` separators (the tar convention).
fn build_tarball(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tar::{Builder, Header};

    let mut buf = Vec::new();
    {
        let mut builder = Builder::new(GzEncoder::new(&mut buf, Compression::default()));
        for &(path, bytes) in entries {
            let mut header = Header::new_gnu();
            header.set_size(u64::try_from(bytes.len()).expect("entry size fits in u64"));
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, path, bytes)
                .expect("append tar entry");
        }
        builder
            .into_inner()
            .expect("finish tar")
            .finish()
            .expect("finish gzip");
    }
    buf
}

/// Builds a Binaryen release tarball matching the host platform's required
/// layout: `binaryen-<pin>/bin/wasm-opt[.exe]`, plus the `lib/libbinaryen.dylib`
/// sibling the installer requires on macOS.
fn build_host_binaryen_tarball() -> Vec<u8> {
    let wasm_opt = std::fs::read(fake_wasm_opt_binary()).expect("read compiled fake wasm-opt");
    let bin_path = format!(
        "binaryen-{BINARYEN_PIN}/bin/wasm-opt{}",
        std::env::consts::EXE_SUFFIX
    );

    #[cfg(target_os = "macos")]
    let dylib_path = format!("binaryen-{BINARYEN_PIN}/lib/libbinaryen.dylib");
    #[cfg(target_os = "macos")]
    let entries: Vec<(&str, &[u8])> = vec![
        (bin_path.as_str(), wasm_opt.as_slice()),
        (dylib_path.as_str(), b"fake libbinaryen dylib"),
    ];
    #[cfg(not(target_os = "macos"))]
    let entries: Vec<(&str, &[u8])> = vec![(bin_path.as_str(), wasm_opt.as_slice())];

    build_tarball(&entries)
}

/// The lowercase-hex SHA256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for b in hasher.finalize() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Whether `dir` contains an entry whose name starts with `prefix`. Returns
/// `false` when `dir` does not exist.
fn dir_has_prefixed_entry(dir: &std::path::Path, prefix: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with(prefix))
}

/// The install path of the managed `wasm-opt` under `home`.
fn managed_wasm_opt(home: &assert_fs::TempDir) -> assert_fs::fixture::ChildPath {
    home.child("tools")
        .child("binaryen")
        .child(BINARYEN_PIN)
        .child("bin")
        .child(format!("wasm-opt{}", std::env::consts::EXE_SUFFIX))
}

/// Builds an `infs component add wasm-opt` command wired to `home` and the stub.
fn component_add_cmd(home: &assert_fs::TempDir, base: &str, sha: &str) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .env("INFS_BINARYEN_BASE_URL", base)
        .env("INFS_BINARYEN_SHA256", sha)
        .args(["component", "add", "wasm-opt"]);
    cmd
}

/// Installs the managed component into `home` via a fresh stub, asserting success.
fn install_managed_component(home: &assert_fs::TempDir) {
    let tarball = build_host_binaryen_tarball();
    let sha = sha256_hex(&tarball);
    let base = spawn_binaryen_stub(tarball);
    component_add_cmd(home, &base, &sha).assert().success();
}

/// `component add wasm-opt` downloads from the stub, verifies the checksum,
/// installs an executable `wasm-opt`, and cleans up the archive and temp dir.
#[test]
fn component_add_downloads_verifies_and_installs() {
    let home = assert_fs::TempDir::new().unwrap();
    let tarball = build_host_binaryen_tarball();
    let sha = sha256_hex(&tarball);
    let base = spawn_binaryen_stub(tarball);

    component_add_cmd(&home, &base, &sha)
        .assert()
        .success()
        .stdout(predicate::str::contains("Installing component 'wasm-opt'"));

    let installed = managed_wasm_opt(&home);
    assert!(installed.path().exists(), "wasm-opt must be installed");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(installed.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "installed wasm-opt must be executable");
    }

    assert!(
        !dir_has_prefixed_entry(home.child("downloads").path(), "binaryen-"),
        "the downloaded archive must be cleaned up"
    );
    assert!(
        !dir_has_prefixed_entry(home.child("tools").child("binaryen").path(), ".tmp-"),
        "no per-process temp dir should remain"
    );
}

/// A second `add` with the base URL pointed at a dead port still succeeds — an
/// already-installed component short-circuits before any network access.
#[test]
fn component_add_is_idempotent_without_network() {
    let home = assert_fs::TempDir::new().unwrap();
    let tarball = build_host_binaryen_tarball();
    let sha = sha256_hex(&tarball);
    let base = spawn_binaryen_stub(tarball);

    component_add_cmd(&home, &base, &sha).assert().success();

    // Nothing listens on port 1; reaching the network here would fail.
    let mut second = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    second
        .env("INFERENCE_HOME", home.path())
        .env("INFS_BINARYEN_BASE_URL", "http://localhost:1")
        .env("INFS_BINARYEN_SHA256", &sha)
        .args(["component", "add", "wasm-opt"]);
    second
        .assert()
        .success()
        .stdout(predicate::str::contains("already installed"));
}

/// A checksum mismatch rejects the download, installs nothing, and deletes the
/// downloaded archive.
#[test]
fn component_add_rejects_checksum_mismatch_and_cleans_up() {
    let home = assert_fs::TempDir::new().unwrap();
    let tarball = build_host_binaryen_tarball();
    let base = spawn_binaryen_stub(tarball);
    let wrong_sha = "0".repeat(64);

    component_add_cmd(&home, &base, &wrong_sha)
        .assert()
        .failure()
        .stderr(predicate::str::contains("Checksum verification failed"));

    assert!(
        !home
            .child("tools")
            .child("binaryen")
            .child(BINARYEN_PIN)
            .path()
            .exists(),
        "a checksum mismatch must install nothing"
    );
    assert!(
        !dir_has_prefixed_entry(home.child("downloads").path(), "binaryen-"),
        "the rejected archive must be deleted"
    );
}

/// A directory present at the pinned path but missing the binary is a broken
/// install; `add` repairs it.
#[test]
fn component_add_repairs_broken_install() {
    let home = assert_fs::TempDir::new().unwrap();
    // Pre-seed a broken install: the version dir exists, but has no binary.
    home.child("tools")
        .child("binaryen")
        .child(BINARYEN_PIN)
        .child("bin")
        .create_dir_all()
        .unwrap();

    install_managed_component(&home);

    assert!(
        managed_wasm_opt(&home).path().exists(),
        "a broken install must be repaired"
    );
}

/// An unknown component name is rejected, naming the known components. No network
/// or platform work happens first.
#[test]
fn component_add_unknown_component_errors() {
    let home = assert_fs::TempDir::new().unwrap();
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .args(["component", "add", "wasm-optimizer"]);
    cmd.assert().failure().stderr(
        predicate::str::contains("Unknown component 'wasm-optimizer'")
            .and(predicate::str::contains("Known components: wasm-opt")),
    );
}

/// `component remove wasm-opt` deletes an installed component.
#[test]
fn component_remove_present_deletes_install() {
    let home = assert_fs::TempDir::new().unwrap();
    install_managed_component(&home);
    let dir = home.child("tools").child("binaryen").child(BINARYEN_PIN);
    assert!(dir.path().exists(), "precondition: component installed");

    let mut rm = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    rm.env("INFERENCE_HOME", home.path())
        .args(["component", "remove", "wasm-opt"]);
    rm.assert()
        .success()
        .stdout(predicate::str::contains("Removed component 'wasm-opt'"));

    assert!(!dir.path().exists(), "remove must delete the install dir");
}

/// Removing an absent component bails.
#[test]
fn component_remove_absent_bails() {
    let home = assert_fs::TempDir::new().unwrap();
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .args(["component", "remove", "wasm-opt"]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("not installed"));
}

/// Removing an unknown component name is rejected before touching the filesystem.
#[test]
fn component_remove_unknown_component_errors() {
    let home = assert_fs::TempDir::new().unwrap();
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .args(["component", "remove", "binaryen"]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Unknown component 'binaryen'"));
}

/// `component list` reports the not-installed state with the add hint.
#[test]
fn component_list_reports_not_installed() {
    let home = assert_fs::TempDir::new().unwrap();
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .args(["component", "list"]);
    cmd.assert().success().stdout(
        predicate::str::contains("wasm-opt")
            .and(predicate::str::contains("not installed"))
            .and(predicate::str::contains("infs component add wasm-opt")),
    );
}

/// `component list` reports the installed state with the version and path.
#[test]
fn component_list_reports_installed() {
    let home = assert_fs::TempDir::new().unwrap();
    install_managed_component(&home);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFERENCE_HOME", home.path())
        .args(["component", "list"]);
    cmd.assert().success().stdout(predicate::str::contains(
        "installed: Binaryen version_130 at",
    ));
}

/// macOS installs the `libbinaryen.dylib` sibling alongside the binary — the
/// dynamic `wasm-opt` there links against it at runtime.
#[cfg(target_os = "macos")]
#[test]
fn component_add_installs_dylib_sibling_on_macos() {
    let home = assert_fs::TempDir::new().unwrap();
    install_managed_component(&home);

    let install_root = home.child("tools").child("binaryen").child(BINARYEN_PIN);
    assert!(
        install_root.child("bin").child("wasm-opt").path().exists(),
        "the wasm-opt binary must be installed"
    );
    assert!(
        install_root
            .child("lib")
            .child("libbinaryen.dylib")
            .path()
            .exists(),
        "the libbinaryen.dylib sibling must be installed on macOS"
    );
}

/// An archive missing a required file surfaces a layout-drift error and installs
/// nothing.
#[test]
fn component_add_reports_layout_drift_on_missing_file() {
    let home = assert_fs::TempDir::new().unwrap();
    // The binary is under an unexpected name, so the required `bin/wasm-opt`
    // (required on every platform) is absent.
    let entry = format!("binaryen-{BINARYEN_PIN}/bin/not-wasm-opt");
    let tarball = build_tarball(&[(entry.as_str(), b"not the binary")]);
    let sha = sha256_hex(&tarball);
    let base = spawn_binaryen_stub(tarball);

    component_add_cmd(&home, &base, &sha)
        .assert()
        .failure()
        .stderr(predicate::str::contains("missing the expected file"));

    assert!(
        !home
            .child("tools")
            .child("binaryen")
            .child(BINARYEN_PIN)
            .path()
            .exists(),
        "a layout-drift failure must install nothing"
    );
}

// Managed-tier resolution, auto-install, and doctor Tests
//
// These exercise the three-tier `wasm-opt` resolver (WASM_OPT_PATH -> PATH ->
// managed), the manifest `auto-install` build-time provisioning, and the
// `infs doctor` check. They are unix-gated: an empty PATH is the portable way to
// force the PATH lookup to miss, and infc is still reached via `INFC_PATH`. Each
// isolates `INFERENCE_HOME` so nothing leaks into (or resolves from) the
// developer's real toolchain.

/// Seeds a managed `wasm-opt` under `home` by copying the compiled fake into the
/// pinned Binaryen layout (`tools/binaryen/<pin>/bin/wasm-opt`) and making it
/// executable, so the resolver's managed tier finds a runnable binary without a
/// network install. Returns the installed path.
#[cfg(unix)]
fn seed_managed_wasm_opt(home: &assert_fs::TempDir) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin_dir = home
        .child("tools")
        .child("binaryen")
        .child(BINARYEN_PIN)
        .child("bin");
    bin_dir.create_dir_all().unwrap();

    let managed = bin_dir.child(format!("wasm-opt{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(fake_wasm_opt_binary(), managed.path()).expect("copy fake wasm-opt into managed");
    let mut perms = std::fs::metadata(managed.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(managed.path(), perms).unwrap();
    managed.path().to_path_buf()
}

/// A `wasm-opt` on PATH takes precedence over a managed copy: with both present,
/// resolution reports the PATH tier (the `INFS_VERBOSE` trace names it), matching
/// the `infc` resolver's PATH-over-managed precedence.
#[cfg(unix)]
#[test]
fn wasm_opt_path_beats_managed() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();
    let managed = seed_managed_wasm_opt(&home);
    assert!(managed.exists(), "precondition: managed copy seeded");

    // The compiled fake's own directory becomes the sole PATH entry, so
    // `which::which("wasm-opt")` resolves to it.
    let path_dir = fake_wasm_opt_binary()
        .parent()
        .expect("fake wasm-opt has a parent dir")
        .to_path_buf();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("PATH", &path_dir)
        .env("INFS_VERBOSE", "1")
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stderr(predicate::str::contains("resolved wasm-opt via PATH:"));
}

/// The managed tier is the fallback when PATH has no `wasm-opt`: with an empty
/// PATH and no override, resolution uses the managed copy (the `INFS_VERBOSE`
/// trace names the tier) and the optimizer actually runs.
#[cfg(unix)]
#[test]
fn wasm_opt_managed_tier_used_when_path_empty() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();
    seed_managed_wasm_opt(&home);
    let log = temp.child("wasm-opt.log");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env("INFS_VERBOSE", "1")
        .env("FAKE_WASM_OPT_LOG", log.path())
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().success().stderr(predicate::str::contains(
        "resolved wasm-opt via managed tools:",
    ));

    assert_eq!(
        optimizer_invocations(log.path()).len(),
        1,
        "the managed wasm-opt must run the optimization"
    );
}

/// `auto-install = true` downloads the pinned Binaryen from the stub when no
/// `wasm-opt` resolves, then optimizes with it: the console announces the
/// auto-install, the managed binary lands under `INFERENCE_HOME`, and the size
/// summary confirms the optimizer ran.
#[cfg(unix)]
#[test]
fn wasm_opt_auto_install_downloads_then_optimizes() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nauto-install = true\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();
    let log = temp.child("wasm-opt.log");

    let tarball = build_host_binaryen_tarball();
    let sha = sha256_hex(&tarball);
    let base = spawn_binaryen_stub(tarball);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("INFS_BINARYEN_BASE_URL", &base)
        .env("INFS_BINARYEN_SHA256", &sha)
        .env("FAKE_WASM_OPT_LOG", log.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains(
            "[build.wasm-opt] auto-install is enabled.",
        ))
        .stdout(predicate::str::contains("wasm-opt -Oz: main.wasm"));

    assert!(
        managed_wasm_opt(&home).path().exists(),
        "auto-install must leave the managed wasm-opt installed"
    );
    assert_eq!(
        optimizer_invocations(log.path()).len(),
        1,
        "the freshly installed wasm-opt must run the optimization"
    );
}

/// `auto-install = false` (the default) with no resolvable `wasm-opt` is a hard
/// error whose remediation leads with the managed component command *before* the
/// `brew` package hint — the managed path is the recommended first option.
#[cfg(unix)]
#[test]
fn wasm_opt_auto_install_false_errors_with_component_hint_before_brew() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nauto-install = false\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build")
        .output()
        .expect("infs build should run");

    assert!(
        !output.status.success(),
        "a missing wasm-opt with auto-install off must fail"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let component_at = stderr
        .find("infs component add wasm-opt")
        .expect("the managed component hint must be present");
    let brew_at = stderr
        .find("brew install binaryen")
        .expect("the brew hint must be present");
    assert!(
        component_at < brew_at,
        "the managed component hint must precede the brew hint; stderr:\n{stderr}"
    );
}

/// An offline `auto-install = true` build surfaces the auto-install failure with
/// remediation context rather than a bare network error: the download against a
/// dead port fails, and the error names the retry / manual-install path.
#[cfg(unix)]
#[test]
fn wasm_opt_auto_install_offline_reports_context() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build.wasm-opt]\nauto-install = true\nlevel = \"z\"\n",
    );
    let home = assert_fs::TempDir::new().unwrap();
    let sha = "0".repeat(64);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("INFERENCE_HOME", home.path())
        .env("INFS_BINARYEN_BASE_URL", "http://localhost:1")
        .env("INFS_BINARYEN_SHA256", &sha)
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Failed to auto-install"));
}

/// `infs doctor` reports a `wasm-opt` that resolves nowhere as an OK optional
/// line — a project that does not use `[build.wasm-opt]` is never alarmed, and
/// the line still names the component command for users who do want it.
#[cfg(unix)]
#[test]
fn doctor_reports_missing_wasm_opt_as_optional_ok() {
    let home = assert_fs::TempDir::new().unwrap();

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[OK] wasm-opt: Not installed (optional"),
        "doctor must report a never-installed wasm-opt as optional OK; stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("infs component add wasm-opt"),
        "the optional OK line must name the component command; stdout:\n{stdout}"
    );
}

/// `infs doctor` warns when a managed Binaryen directory exists but its binary
/// is missing (a broken/interrupted install), pointing at the component command
/// to repair it.
#[cfg(unix)]
#[test]
fn doctor_warns_on_broken_managed_wasm_opt() {
    let home = assert_fs::TempDir::new().unwrap();
    // A managed version dir without the binary — a broken/interrupted install.
    home.child("tools")
        .child("binaryen")
        .child(BINARYEN_PIN)
        .child("bin")
        .create_dir_all()
        .unwrap();

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[WARN] wasm-opt:") && stdout.contains("infs component add wasm-opt"),
        "a broken managed install must warn with the repair hint; stdout:\n{stdout}"
    );
}

/// `infs doctor` reports an invalid `WASM_OPT_PATH` as a WARN naming the
/// environment variable, rather than silently ignoring the user's override.
#[cfg(unix)]
#[test]
fn doctor_warns_on_invalid_wasm_opt_path() {
    let home = assert_fs::TempDir::new().unwrap();
    let bogus = home.child("not-a-wasm-opt");

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", home.path())
        .env("WASM_OPT_PATH", bogus.path())
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[WARN] wasm-opt:") && stdout.contains("WASM_OPT_PATH"),
        "an invalid WASM_OPT_PATH must warn naming the env var; stdout:\n{stdout}"
    );
}

/// `infs doctor` reports a healthy managed `wasm-opt` as OK, naming the managed
/// tier and the Binaryen version its `--version` reports.
#[cfg(unix)]
#[test]
fn doctor_reports_managed_wasm_opt_as_ok() {
    let home = assert_fs::TempDir::new().unwrap();
    seed_managed_wasm_opt(&home);

    let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .arg("doctor")
        .env("INFERENCE_HOME", home.path())
        .env("PATH", "")
        .env_remove("WASM_OPT_PATH")
        .output()
        .expect("doctor should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[OK] wasm-opt: Found at") && stdout.contains("source: managed tools"),
        "a healthy managed wasm-opt must be OK naming the managed tier; stdout:\n{stdout}"
    );
}

// ---------------------------------------------------------------------------
// [memory] forwarding
//
// The manifest table reaches `infc` as flags, and it must reach it identically
// from every route that spawns the compiler: a project built, a project run, a
// source file built by path, and a source file run by path. A project that
// declares nothing must forward nothing, which is what keeps the table's
// existence from gating every build on a newer compiler.
// ---------------------------------------------------------------------------

/// A project source that allocates an array frame, so the emitted module carries
/// both a memory section and a `__stack_pointer` global to assert on.
const PROJECT_MAIN_ARRAY_SRC: &str = "pub fn main() -> i32 {\n    \
     let arr: [i32; 4] = [1, 2, 3, 4];\n    return arr[0];\n}\n";

/// A `[memory]` table declaring both keys.
const MEMORY_TABLE: &str = "[memory]\npages = 2\nstack-size = 32768\n";

/// The `memory:` line `forward_memory_layout` echoes for [`MEMORY_TABLE`].
const MEMORY_ECHO: &str = "memory: 2 page(s), 32768-byte stack";

/// Asserts the resolved layout is echoed exactly once, as its own whole line.
///
/// Whole-line equality rather than `contains`, so a future echo that merely
/// embeds this text cannot satisfy it, and a count so a second forwarding site
/// added to one route shows up as a duplicate rather than passing silently.
fn assert_echoes_memory_once(stdout: &str) {
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.trim() == MEMORY_ECHO)
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "the resolved layout must be echoed exactly once, got stdout:\n{stdout}"
    );
}

/// Asserts `wasm` declares two fixed pages and starts its stack pointer at 32768.
fn assert_artifact_carries_the_declared_layout(wasm: &[u8]) {
    let wat = wasmprinter::print_bytes(wasm).expect("the artifact must be printable");
    assert!(
        wat.contains("(memory (;0;) 2 2)"),
        "the artifact must declare the manifest's 2 fixed pages:\n{wat}"
    );
    assert!(
        wat.contains("(global (;0;) (mut i32) i32.const 32768)"),
        "the artifact's stack pointer must start at the manifest's stack size:\n{wat}"
    );
}

/// The baseline this feature is measured against: with no `[memory]` table the
/// artifact keeps the single all-stack page, and nothing is echoed.
#[test]
fn project_build_without_a_memory_table_keeps_the_default_layout() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_ARRAY_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        !stdout.contains("memory:"),
        "a project that declared no memory must echo nothing, got:\n{stdout}"
    );

    let wat = wasmprinter::print_bytes(&read_project_artifact(&temp))
        .expect("the artifact must be printable");
    assert!(
        wat.contains("(memory (;0;) 1 1)") && wat.contains("i32.const 65536"),
        "the default artifact must keep one all-stack page:\n{wat}"
    );
}

/// The declared table reaches the artifact through a project build.
#[test]
fn project_build_honors_the_memory_table() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_memory_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_carries_the_declared_layout(&read_project_artifact(&temp));
}

/// Single-file `build` by path honors the enclosing project's table, so one
/// project cannot emit two different memories depending on how it was invoked.
#[test]
fn single_file_build_honors_the_enclosing_memory_table() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("src/main.inf");
    assert_echoes_memory_once(&stdout_of(&cmd.assert().success()));

    let artifact = temp.child("out").child("main.wasm");
    assert!(
        artifact.path().exists(),
        "single-file build must write out/main.wasm"
    );
    assert_artifact_carries_the_declared_layout(&std::fs::read(artifact.path()).unwrap());
}

/// A source outside any project declares nothing, so the default layout stands
/// and no handshake-gated flag is sent.
#[test]
fn single_file_build_outside_a_project_keeps_the_default_layout() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    let source = temp.child("solo.inf");
    source.write_str(PROJECT_MAIN_ARRAY_SRC).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("solo.inf");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        !stdout.contains("memory:"),
        "a manifest-free source must echo nothing, got:\n{stdout}"
    );
}

/// `infs run` in project mode honors the table and still executes: a configured
/// memory must not merely reach the artifact but leave it runnable.
#[test]
fn project_run_honors_the_memory_table_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_memory_once(&stdout);
    assert!(
        stdout.contains('1'),
        "main returns arr[0] == 1, got stdout:\n{stdout}"
    );

    assert_artifact_carries_the_declared_layout(&read_project_artifact(&temp));
}

/// Single-file `run` by path honors the enclosing table — the fourth and last
/// route, and the one whose compiler handshake is otherwise skipped.
#[test]
fn single_file_run_honors_the_enclosing_memory_table() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg("src/main.inf");
    assert_echoes_memory_once(&stdout_of(&cmd.assert().success()));

    let artifact = temp.child("out").child("main.wasm");
    assert_artifact_carries_the_declared_layout(&std::fs::read(artifact.path()).unwrap());
}

/// The wire spelling: each declared key reaches `infc` as its own argv entry
/// immediately followed by its value, and each appears exactly once.
///
/// A fused `--memory-pages=2` would satisfy a `contains` check and be accepted by
/// clap, so this is not merely belt and braces — it pins the shape `infc`'s
/// argument list is asserted against elsewhere.
#[cfg(unix)]
#[test]
fn memory_table_reaches_infc_as_adjacent_argv_entries() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_memory_once(&stdout_of(&cmd.assert().success()));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert_eq!(
        argv_values_after(&argv, "--memory-pages"),
        [Some("2")],
        "`--memory-pages` must be forwarded once with its value adjacent, got argv: {argv:?}"
    );
    assert_eq!(
        argv_values_after(&argv, "--stack-size"),
        [Some("32768")],
        "`--stack-size` must be forwarded once with its value adjacent, got argv: {argv:?}"
    );
}

/// Only the declared key is forwarded. Sending the resolved layout would put both
/// flags on every request, which is the same defect as forwarding defaults for a
/// project that declared nothing.
#[cfg(unix)]
#[test]
fn an_undeclared_memory_key_is_not_forwarded() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_ARRAY_SRC,
        "[memory]\nstack-size = 32768\n",
    );

    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert_eq!(
        argv_values_after(&argv, "--stack-size"),
        [Some("32768")],
        "the declared key must be forwarded, got argv: {argv:?}"
    );
    assert!(
        argv_values_after(&argv, "--memory-pages").is_empty(),
        "an undeclared key must not be forwarded, got argv: {argv:?}"
    );
}

/// A project that declared no `[memory]` table forwards neither flag, which is
/// what lets it keep building against an `infc` that predates them.
#[cfg(unix)]
#[test]
fn a_project_without_a_memory_table_forwards_no_memory_flag() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_ARRAY_SRC);

    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert!(
        argv_values_after(&argv, "--memory-pages").is_empty()
            && argv_values_after(&argv, "--stack-size").is_empty(),
        "an undeclared memory must put no flag on the command, got argv: {argv:?}"
    );
}

/// An `infc` one minor short of the flags is refused with remediation rather
/// than sent a flag its argument parser would reject with a message naming a
/// flag the user never typed.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_a_memory_table_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.2\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("--memory-pages")
            .and(predicate::str::contains("--stack-size"))
            .and(predicate::str::contains("1.3"))
            .and(predicate::str::contains("update the toolchain"))
            .and(predicate::str::contains("[memory]")),
    );
}

/// The same gate on the single-file `build` route, which finds its manifest by
/// walking up rather than by discovery.
#[cfg(unix)]
#[test]
fn single_file_build_old_infc_with_a_memory_table_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, MEMORY_TABLE);

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.2\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build")
        .arg("src/main.inf");

    cmd.assert().failure().stderr(
        predicate::str::contains("--memory-pages")
            .and(predicate::str::contains("1.3"))
            .and(predicate::str::contains("Inference.toml")),
    );
}

/// An unusable table is rejected when the manifest loads, before the compiler is
/// even located — the same verdict `infc` would reach, reported against the
/// manifest spelling the user actually wrote.
#[test]
fn project_build_rejects_an_unusable_memory_table() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_ARRAY_SRC,
        "[memory]\nstack-size = 131072\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("build");

    cmd.assert()
        .failure()
        .stderr(
            predicate::str::contains("`[memory] stack-size`").and(predicate::str::contains(
                "does not fit in the linear memory",
            )),
        );
}

/// An unknown key in the table is a build error, not a setting that silently
/// does nothing.
#[test]
fn project_build_rejects_an_unknown_memory_key() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_ARRAY_SRC,
        "[memory]\nstack_size = 32768\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("unknown field")
            .and(predicate::str::contains("stack_size"))
            .and(predicate::str::contains("stack-size")),
    );
}

// ---------------------------------------------------------------------------
// Module-scope constants and the static footprint
//
// A project's array constants are bytes of the data segment above the stack.
// With no `[memory]` table the default stack makes room for them; with a
// `stack-size` that leaves none, the build stops at A058 naming the manifest
// key that fixes it.
// ---------------------------------------------------------------------------

/// A project whose `main` reads an array constant.
const PROJECT_CONSTS_SRC: &str = "const SQUARES: [i32; 4] = [0, 1, 4, 9];\n\n\
     pub fn main() -> i32 {\n    return SQUARES[3] + SQUARES[2];\n}\n";

/// A project with constant tables builds in the default page without any
/// `[memory]` table: the stack gives up the 16 bytes the table needs and the
/// segment lands at its top.
#[test]
fn project_build_places_module_constants_above_the_default_stack() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_CONSTS_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();

    let wat = wasmprinter::print_bytes(read_project_artifact(&temp))
        .expect("the artifact must be printable");
    assert!(
        wat.contains("(memory (;0;) 1 1)")
            && wat.contains("(global (;0;) (mut i32) i32.const 65520)"),
        "the default page keeps the stack, less the data's room:\n{wat}"
    );
    assert!(
        wat.contains("(data (;0;) (i32.const 65520)"),
        "the constant's bytes sit at the top of the stack:\n{wat}"
    );
}

/// A `stack-size` that fills the page leaves the constant data no room: the
/// build is refused by A058, which names the `[memory]` key that fixes it, and
/// following that advice builds.
#[test]
fn project_build_refuses_constant_data_beside_a_full_page_stack() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_CONSTS_SRC,
        "[memory]\nstack-size = 65536\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().failure();
    let output = assert.get_output();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains("the program's constant data does not fit in linear memory"),
        "got:\n{text}"
    );
    assert!(text.contains("16 bytes for `SQUARES`"), "got:\n{text}");
    assert!(
        text.contains("`pages = 2` under `[memory]`"),
        "got:\n{text}"
    );

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_CONSTS_SRC,
        "[memory]\nstack-size = 65536\npages = 2\n",
    );
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert().success();
}

/// The running module reads the constant: wasmtime prints `main`'s result,
/// which only a correctly placed and initialized segment produces.
#[test]
fn project_run_reads_a_module_constant() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_CONSTS_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("13"));
}

// [memory] max-pages forwarding
//
// The maximum travels the route the other two keys do, but it is gated on its
// own ABI minor and it changes the echo, so the routes that differ in code —
// project build and single-file run — are exercised with it, beside the wire
// spelling, the gate, and the target that refuses a growable memory.

/// A `[memory]` table declaring a maximum above the size.
const GROWABLE_MEMORY_TABLE: &str = "[memory]\npages = 2\nmax-pages = 8\nstack-size = 32768\n";

/// The `memory:` line `forward_memory_layout` echoes for [`GROWABLE_MEMORY_TABLE`].
const GROWABLE_MEMORY_ECHO: &str = "memory: 2 page(s) growable to 8, 32768-byte stack";

/// Asserts the growable layout is echoed exactly once, as its own whole line.
fn assert_echoes_growable_memory_once(stdout: &str) {
    let lines = stdout
        .lines()
        .filter(|line| line.trim() == GROWABLE_MEMORY_ECHO)
        .count();
    assert_eq!(
        lines, 1,
        "the resolved layout must be echoed exactly once, got stdout:\n{stdout}"
    );
}

/// Asserts `wasm` declares two pages growable to eight, with its stack pointer
/// at 32768.
fn assert_artifact_carries_the_declared_maximum(wasm: &[u8]) {
    let wat = wasmprinter::print_bytes(wasm).expect("the artifact must be printable");
    assert!(
        wat.contains("(memory (;0;) 2 8)"),
        "the artifact must declare 2 pages growable to 8:\n{wat}"
    );
    assert!(
        wat.contains("(global (;0;) (mut i32) i32.const 32768)"),
        "the artifact's stack pointer must start at the manifest's stack size:\n{wat}"
    );
}

#[test]
fn project_build_honors_a_declared_maximum() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, GROWABLE_MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_growable_memory_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_carries_the_declared_maximum(&read_project_artifact(&temp));
}

/// Single-file `run` honors the maximum and still executes: a growable memory
/// is one wasmtime instantiates like any other.
#[test]
fn single_file_run_honors_a_declared_maximum_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, GROWABLE_MEMORY_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg("src/main.inf");
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_growable_memory_once(&stdout);
    assert!(
        stdout.contains('1'),
        "main returns arr[0] == 1, got stdout:\n{stdout}"
    );

    let artifact = temp.child("out").child("main.wasm");
    assert_artifact_carries_the_declared_maximum(&std::fs::read(artifact.path()).unwrap());
}

/// The maximum reaches `infc` as its own argv entry with its value adjacent,
/// exactly once, beside the other two keys.
#[cfg(unix)]
#[test]
fn a_declared_maximum_reaches_infc_as_adjacent_argv_entries() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, GROWABLE_MEMORY_TABLE);

    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_growable_memory_once(&stdout_of(&cmd.assert().success()));

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert_eq!(
        argv_values_after(&argv, "--max-memory-pages"),
        [Some("8")],
        "`--max-memory-pages` must be forwarded once with its value adjacent, got argv: {argv:?}"
    );
    assert_eq!(argv_values_after(&argv, "--memory-pages"), [Some("2")]);
    assert_eq!(argv_values_after(&argv, "--stack-size"), [Some("32768")]);
}

/// An `infc` one minor short of the maximum is refused with remediation naming
/// the maximum, even though it supports the other two memory flags.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_a_declared_maximum_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, GROWABLE_MEMORY_TABLE);

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.9\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("--max-memory-pages")
            .and(predicate::str::contains("1.10"))
            .and(predicate::str::contains("update the toolchain"))
            .and(predicate::str::contains("max-pages")),
    );
}

/// A growable memory in a `spacewasm` project is refused by the compiler, whose
/// message names the target and the key to change.
#[test]
fn project_build_refuses_a_growable_memory_at_spacewasm() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_ARRAY_SRC,
        "[build]\ntarget = \"spacewasm\"\n\n[memory]\nmax-pages = 4\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("The `spacewasm` target does not support a growable linear memory")
            .and(predicate::str::contains("[memory] max-pages")),
    );
}

// [memory] import
//
// `import = true` makes the module import its memory from the host as
// `env.memory` instead of defining it. The key reaches `infc` as the bare
// `--import-memory`, gated on its own ABI minor and echoed with the name the
// memory is imported under; the artifact carries the import and no memory of
// its own; and `infs run`, whose wasmtime supplies no memory, preloads a module
// exporting one at the import's limits and removes it once wasmtime exits. The
// targets and the proof contract that cannot take an imported memory refuse it.

/// A `[memory]` table importing two fixed pages with a 32 KiB stack.
const IMPORTED_MEMORY_TABLE: &str = "[memory]\npages = 2\nstack-size = 32768\nimport = true\n";

/// The `memory:` line `forward_memory_layout` echoes for [`IMPORTED_MEMORY_TABLE`].
const IMPORTED_MEMORY_ECHO: &str =
    "memory: 2 page(s), maximum 2, 32768-byte stack, imported from env.memory";

/// A `[memory]` table importing one page growable to four.
const GROWABLE_IMPORTED_MEMORY_TABLE: &str = "[memory]\npages = 1\nmax-pages = 4\nimport = true\n";

/// The `memory:` line echoed for [`GROWABLE_IMPORTED_MEMORY_TABLE`].
const GROWABLE_IMPORTED_MEMORY_ECHO: &str =
    "memory: 1 page(s) growable to 4, default stack of up to 65536 bytes, imported from env.memory";

/// A `[memory]` table that asks for the import and nothing else: every number
/// is the default, so only the import makes it a request at all.
const IMPORT_ONLY_MEMORY_TABLE: &str = "[memory]\nimport = true\n";

/// The `memory:` line echoed for [`IMPORT_ONLY_MEMORY_TABLE`].
const IMPORT_ONLY_MEMORY_ECHO: &str =
    "memory: 1 page(s), maximum 1, default stack of up to 65536 bytes, imported from env.memory";

/// A `main` that allocates an array frame and reads a module constant, so the
/// value it returns — `arr[2] + 3 * SQUARES[3]`, 57 — is computed from the
/// stack and from the data segment, both of which live in whatever memory the
/// module is instantiated against.
const PROJECT_FRAME_AND_CONSTANT_SRC: &str = "const SQUARES: [i32; 4] = [0, 1, 4, 9];\n\n\
     pub fn main() -> i32 {\n    let arr: [i32; 4] = [10, 20, 30, 40];\n    \
     return arr[2] + 3 * SQUARES[3];\n}\n";

/// What wasmtime prints for [`PROJECT_FRAME_AND_CONSTANT_SRC`]'s `main`.
const FRAME_AND_CONSTANT_RESULT: &str = "57";

/// A `main` that traps on an overflowed `+` after allocating its frame, and a
/// `div` that traps on a zero divisor, so a run under an imported memory can end
/// in a trap from either route: the analyzer accepts both, and wasmtime traps
/// only once the module has instantiated against the memory it was handed.
const PROJECT_TRAPPING_SRC: &str = "pub fn main() -> i32 {\n    \
     let arr: [i32; 4] = [1, 2, 3, 4];\n    let big: i32 = 2147483647;\n    \
     return big + arr[0];\n}\n\n\
     pub fn div(a: i32, b: i32) -> i32 {\n    return a / b;\n}\n";

/// Asserts `echo` is printed exactly once, as its own whole line.
fn assert_echoes_once(stdout: &str, echo: &str) {
    let lines = stdout.lines().filter(|line| line.trim() == echo).count();
    assert_eq!(
        lines, 1,
        "`{echo}` must be echoed exactly once, got stdout:\n{stdout}"
    );
}

/// A memory import as `(module, field, minimum, maximum)`.
type ImportedMemory = (String, String, u64, Option<u64>);

/// The memories `wasm` imports and how many it defines.
///
/// Counted from the bytes rather than read off the printed text because the
/// failure a count catches prints innocuously: a memory defined beside the
/// import is memory 1, which multi-memory validation and execution both accept.
fn memories_of(wasm: &[u8]) -> (Vec<ImportedMemory>, usize) {
    use inf_wasmparser::{Parser, Payload, TypeRef};

    let mut imported = Vec::new();
    let mut defined = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.expect("the artifact parses") {
            Payload::ImportSection(reader) => {
                for import in reader {
                    let import = import.expect("an import");
                    if let TypeRef::Memory(ty) = import.ty {
                        imported.push((
                            import.module.to_string(),
                            import.name.to_string(),
                            ty.initial,
                            ty.maximum,
                        ));
                    }
                }
            }
            Payload::MemorySection(reader) => defined += reader.count(),
            _ => {}
        }
    }
    (
        imported,
        defined.try_into().expect("a memory count fits a usize"),
    )
}

/// Asserts `wasm` validates, imports its one memory as `env.memory` at exactly
/// `minimum` and `maximum` pages ahead of any other import, defines no memory,
/// re-exports the imported one as `memory`, and starts its stack pointer at
/// `stack_pointer`.
fn assert_artifact_imports_its_memory(wasm: &[u8], minimum: u64, maximum: u64, stack_pointer: u32) {
    assert!(
        inf_wasmparser::Validator::new().validate_all(wasm).is_ok(),
        "the artifact must validate"
    );
    assert_eq!(
        memories_of(wasm),
        (
            vec![(
                "env".to_string(),
                "memory".to_string(),
                minimum,
                Some(maximum)
            )],
            0
        ),
        "the artifact must import exactly one memory and define none"
    );
    let wat = wasmprinter::print_bytes(wasm).expect("the artifact must be printable");
    let first_import = wat
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("(import "));
    let expected = format!("(import \"env\" \"memory\" (memory (;0;) {minimum} {maximum}))");
    assert_eq!(
        first_import,
        Some(expected.as_str()),
        "the memory must be the artifact's first import:\n{wat}"
    );
    assert!(
        !wat.lines()
            .any(|line| line.trim_start().starts_with("(memory")),
        "the artifact must define no memory of its own:\n{wat}"
    );
    assert!(
        wat.contains("(export \"memory\" (memory 0))"),
        "the imported memory must be re-exported as `memory`:\n{wat}"
    );
    assert!(
        wat.contains(&format!(
            "(global (;0;) (mut i32) i32.const {stack_pointer})"
        )),
        "the artifact's stack pointer must start at {stack_pointer}:\n{wat}"
    );
}

/// Asserts the module `infs run` wrote to supply the memory beside the
/// artifact in `out/` is gone, and nothing but the artifact is left there.
fn assert_no_memory_provider_is_left(temp: &assert_fs::TempDir) {
    assert_eq!(
        sorted_names(temp.child("out").path()),
        ["main.wasm"],
        "the memory provider must be removed once wasmtime exits"
    );
}

/// The paths of every file under `dir` whose extension is `extension`.
fn files_with_extension(dir: &std::path::Path, extension: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension() == Some(std::ffi::OsStr::new(extension)) {
                found.push(path);
            }
        }
    }
    found
}

/// A project build imports the memory its table asks to import, at the
/// table's limits — fixed, growable, and the defaults of a table holding the
/// import alone — and echoes it once with its maximum and the name it is
/// imported under.
///
/// The import-only row is the one a forward keyed on the numbers misses: with
/// every number at its default the table would read as declaring nothing, no
/// flag would be sent, and the artifact would define its memory.
#[test]
fn project_build_imports_the_memory_when_declared() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let rows = [
        (IMPORTED_MEMORY_TABLE, IMPORTED_MEMORY_ECHO, (2, 2), 32_768),
        (
            "[memory]\npages = 2\nmax-pages = 8\nstack-size = 32768\nimport = true\n",
            "memory: 2 page(s) growable to 8, 32768-byte stack, imported from env.memory",
            (2, 8),
            32_768,
        ),
        (
            IMPORT_ONLY_MEMORY_TABLE,
            IMPORT_ONLY_MEMORY_ECHO,
            (1, 1),
            65_536,
        ),
    ];
    for (table, echo, (minimum, maximum), stack_pointer) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, table);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("build");
        assert_echoes_once(&stdout_of(&cmd.assert().success()), echo);

        assert_artifact_imports_its_memory(
            &read_project_artifact(&temp),
            minimum,
            maximum,
            stack_pointer,
        );
    }
}

/// Single-file `run` by path builds with the enclosing table's import and
/// executes the artifact: wasmtime instantiates it against the memory `infs
/// run` preloads, and a `main` computing from its frame and a module constant
/// returns its value. The provider is gone afterwards.
///
/// This is the route whose compiler handshake is skipped unless the manifest
/// asks for something, so the import-only row also pins that a table holding
/// only `import = true` counts as asking.
#[test]
fn single_file_run_supplies_the_imported_memory_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    for (table, echo, (minimum, maximum), stack_pointer) in [
        (IMPORTED_MEMORY_TABLE, IMPORTED_MEMORY_ECHO, (2, 2), 32_768),
        (
            IMPORT_ONLY_MEMORY_TABLE,
            IMPORT_ONLY_MEMORY_ECHO,
            (1, 1),
            65_520,
        ),
    ] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_FRAME_AND_CONSTANT_SRC, table);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run")
            .arg(joined(&["src", "main.inf"]));
        let stdout = stdout_of(&cmd.assert().success());
        assert_echoes_once(&stdout, echo);
        assert_eq!(
            stdout.lines().last(),
            Some(FRAME_AND_CONSTANT_RESULT),
            "`main` must run to completion against the supplied memory, got stdout:\n{stdout}"
        );

        let artifact = std::fs::read(temp.child("out").child("main.wasm").path()).unwrap();
        assert_artifact_imports_its_memory(&artifact, minimum, maximum, stack_pointer);
        assert_no_memory_provider_is_left(&temp);
    }
}

/// Project `run` supplies the imported memory too, fixed and growable: the
/// provider's maximum is the import's, which wasmtime requires of a memory
/// supplied to an import that declares one.
#[test]
fn project_run_supplies_the_imported_memory_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    for (table, echo, (minimum, maximum), stack_pointer) in [
        (IMPORTED_MEMORY_TABLE, IMPORTED_MEMORY_ECHO, (2, 2), 32_768),
        (
            GROWABLE_IMPORTED_MEMORY_TABLE,
            GROWABLE_IMPORTED_MEMORY_ECHO,
            (1, 4),
            65_520,
        ),
    ] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_FRAME_AND_CONSTANT_SRC, table);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        let stdout = stdout_of(&cmd.assert().success());
        assert_echoes_once(&stdout, echo);
        assert_eq!(
            stdout.lines().last(),
            Some(FRAME_AND_CONSTANT_RESULT),
            "`main` must run to completion against the supplied memory, got stdout:\n{stdout}"
        );

        assert_artifact_imports_its_memory(
            &read_project_artifact(&temp),
            minimum,
            maximum,
            stack_pointer,
        );
        assert_no_memory_provider_is_left(&temp);
    }
}

/// A run that traps still removes the provider: wasmtime's failure ends the
/// run, and the trap itself is the proof the module instantiated against the
/// supplied memory, since nothing executes before instantiation does. Project
/// mode traps in `main`, and single-file mode in an export handed a zero
/// divisor.
#[test]
fn a_trapping_run_still_removes_the_supplied_memory() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let entry = joined(&["src", "main.inf"]);
    let rows: [(Vec<&str>, &str); 2] = [
        (vec!["run"], "wasm `unreachable` instruction executed"),
        (
            vec![
                "run",
                entry.to_str().unwrap(),
                "--entry-point",
                "div",
                "7",
                "0",
            ],
            "integer divide by zero",
        ),
    ];
    for (args, trap) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_TRAPPING_SRC, IMPORTED_MEMORY_TABLE);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .args(&args);
        let output = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            !output.status.success(),
            "`infs {}` must fail with the trap, got stdout:\n{stdout}",
            args.join(" ")
        );
        assert!(
            stderr.contains(trap),
            "`infs {}` must end in wasmtime's trap, not a failed instantiation, got:\n{stderr}",
            args.join(" ")
        );
        assert!(
            !stderr.contains("unknown import") && !stderr.contains("incompatible import type"),
            "the supplied memory must satisfy the import, got:\n{stderr}"
        );
        assert_no_memory_provider_is_left(&temp);
    }
}

/// The wire spelling: `import = true` reaches `infc` as the bare
/// `--import-memory`, one argv entry with no value, exactly once and right
/// after the numeric flags, from every route that builds a project — `build`
/// and single-file `build`, and, where wasmtime lets them reach the build,
/// `run` and single-file `run`. Beside it, a table holding the import alone
/// forwards nothing else, and `import = false` forwards nothing for itself
/// and echoes the defined form.
#[cfg(unix)]
#[test]
fn an_import_flag_reaches_infc_as_its_own_argv_entry() {
    let entry = joined(&["src", "main.inf"]);
    let entry = entry.to_str().unwrap();
    let mut routes = vec![vec!["build"], vec!["build", entry]];
    if is_wasmtime_available() {
        routes.extend([vec!["run"], vec!["run", entry]]);
    }
    let growable = "[memory]\npages = 2\nmax-pages = 8\nstack-size = 32768\nimport = true\n";
    let rows: [(&str, &str, &[&str]); 3] = [
        (
            growable,
            "memory: 2 page(s) growable to 8, 32768-byte stack, imported from env.memory",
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
            IMPORT_ONLY_MEMORY_TABLE,
            IMPORT_ONLY_MEMORY_ECHO,
            &["--import-memory"],
        ),
        (
            "[memory]\npages = 2\nstack-size = 32768\nimport = false\n",
            MEMORY_ECHO,
            &["--memory-pages", "2", "--stack-size", "32768"],
        ),
    ];
    for (table, echo, forwarded) in rows {
        for args in &routes {
            let temp = assert_fs::TempDir::new().unwrap();
            scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, table);
            let argv_log = temp.child("argv.log");
            let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

            let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
            cmd.env("INFC_PATH", &stub)
                .current_dir(temp.path())
                .args(args);
            let output = cmd.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            if args[0] == "build" {
                assert!(
                    output.status.success(),
                    "`infs {}`: {stderr}",
                    args.join(" ")
                );
            } else {
                assert!(
                    stderr.contains("Compilation succeeded but WASM file not found at:"),
                    "`infs {}` must reach the build and find no artifact, got:\n{stderr}",
                    args.join(" ")
                );
            }
            assert_echoes_once(&stdout, echo);

            let logged = logged_argv(argv_log.path());
            let argv: Vec<&str> = logged.lines().collect();
            let memory_flags: Vec<&str> = argv
                .iter()
                .enumerate()
                .filter(|(index, entry)| {
                    entry.starts_with("--memory-pages")
                        || entry.starts_with("--max-memory-pages")
                        || entry.starts_with("--stack-size")
                        || entry.starts_with("--import-memory")
                        || index
                            .checked_sub(1)
                            .and_then(|previous| argv.get(previous))
                            .is_some_and(|previous| {
                                ["--memory-pages", "--max-memory-pages", "--stack-size"]
                                    .contains(previous)
                            })
                })
                .map(|(_, entry)| *entry)
                .collect();
            assert_eq!(
                memory_flags,
                forwarded,
                "`infs {}` with\n{table}must forward the memory flags in this order, got argv: \
                 {argv:?}",
                args.join(" ")
            );
        }
    }
}

/// An `infc` one minor short of the import is refused with remediation naming
/// the flag, minor 11 and the key, and is never asked to compile — on the
/// project route and the single-file one. The same `infc` still builds a project
/// that sets only the numbers, maximum included: the import is gated on its own
/// minor and raises no other key's floor.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_an_imported_memory_hard_errors() {
    let entry = joined(&["src", "main.inf"]);
    for args in [vec!["build"], vec!["build", entry.to_str().unwrap()]] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            PROJECT_MAIN_ARRAY_SRC,
            IMPORTED_MEMORY_TABLE,
        );
        let argv_log = temp.child("argv.log");
        let stub = write_infc_stub_reporting(&temp, "infc_stub", argv_log.path(), None, "nope", 10);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &stub)
            .current_dir(temp.path())
            .args(&args);
        let assert = cmd.assert().failure();
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        for fragment in [
            "the resolved infc does not support `--import-memory` (requires infc ABI ≥ 1.11)",
            "update the toolchain",
            "remove `import` from the `[memory]` table of",
            "Inference.toml",
        ] {
            assert!(
                stderr.contains(fragment),
                "`infs {}` must carry `{fragment}`, got:\n{stderr}",
                args.join(" ")
            );
        }
        assert!(
            !argv_log.path().exists(),
            "`infs {}` must refuse before asking the old infc to compile",
            args.join(" ")
        );
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_ARRAY_SRC,
        "[memory]\npages = 2\nmax-pages = 8\n",
    );
    let argv_log = temp.child("argv.log");
    let stub = write_infc_stub_reporting(&temp, "infc_stub", argv_log.path(), None, "nope", 10);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    let assert = cmd.assert().success();
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(!stderr.contains("--import-memory"), "got:\n{stderr}");
    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert_eq!(argv_values_after(&argv, "--max-memory-pages"), [Some("8")]);
    assert!(
        !argv.contains(&"--import-memory"),
        "a project that imports no memory must not be sent the flag, got argv: {argv:?}"
    );
}

/// The targets whose runtime cannot supply a memory refuse a project that
/// imports one, in code generation's words, before any artifact is written:
/// `spacewasm`, whose refusal points at the issue tracking it, through `build`
/// and through `run`, which builds first; and `stellar`, whose contracts define
/// their memory.
#[test]
fn an_imported_memory_is_refused_at_spacewasm_and_stellar() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let rows: [(&str, &str, &[&str], &str); 3] = [
        (
            SPACEWASM_BUILD_TABLE,
            PROJECT_MAIN_SRC,
            &["build"],
            "The `spacewasm` target does not support an imported linear memory yet.",
        ),
        (
            SPACEWASM_BUILD_TABLE,
            PROJECT_MAIN_SRC,
            &["run"],
            "The `spacewasm` target does not support an imported linear memory yet.",
        ),
        (
            STELLAR_BUILD_TABLE,
            PROJECT_CONTRACT_SRC,
            &["build"],
            "The `stellar` target does not support an imported linear memory.",
        ),
    ];
    for (build_table, source, args, refusal) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            source,
            &format!("{build_table}\n{IMPORT_ONLY_MEMORY_TABLE}"),
        );

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .args(args);
        let assert = cmd.assert().failure();
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(
            stderr.contains(refusal)
                && stderr.contains("remove `[memory] import` / `--import-memory`"),
            "`infs {}` under\n{build_table}must be refused with:\n{refusal}\ngot:\n{stderr}",
            args.join(" ")
        );
        if build_table == SPACEWASM_BUILD_TABLE {
            assert!(stderr.contains("issue #547"), "got:\n{stderr}");
        }
        assert!(
            !temp.child("out").child("main.wasm").path().exists(),
            "a refused build must write no artifact"
        );
    }
}

/// A proof artifact cannot be built for a module that imports its memory, so
/// every way a project build asks `infc` for one is refused with the proof
/// contract's reason, before a `.wasm` or a `.v` is written: `-v`, `--mode
/// proof`, a manifest whose `[build] mode` is `"proof"`, and `-v` on the
/// single-file route. The refusal's own advice then builds: `--mode compile`
/// overrides the manifest's mode, and the module imports its memory.
#[test]
fn a_proof_request_for_an_imported_memory_is_refused() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let entry = joined(&["src", "main.inf"]);
    let proof_mode = format!("[build]\nmode = \"proof\"\n\n{IMPORTED_MEMORY_TABLE}");
    let rows: [(&str, Vec<&str>); 4] = [
        (IMPORTED_MEMORY_TABLE, vec!["build", "-v"]),
        (IMPORTED_MEMORY_TABLE, vec!["build", "--mode", "proof"]),
        (proof_mode.as_str(), vec!["build"]),
        (
            IMPORTED_MEMORY_TABLE,
            vec!["build", entry.to_str().unwrap(), "-v"],
        ),
    ];
    for (manifest, args) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, manifest);

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .args(&args);
        let assert = cmd.assert().failure();
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(
            stderr.contains(
                "Error: An imported linear memory is outside the proof contract. The contract \
                 instantiates a module on its own, with an empty import list, so a module \
                 importing `env.memory` cannot be instantiated"
            ),
            "`infs {}` under\n{manifest}must be refused with the proof contract's reason, \
             got:\n{stderr}",
            args.join(" ")
        );
        for extension in ["wasm", "v"] {
            let written = files_with_extension(temp.path(), extension);
            assert!(
                written.is_empty(),
                "`infs {}` must write no .{extension}, wrote: {written:?}",
                args.join(" ")
            );
        }
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, &proof_mode);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .args(["build", "--mode", "compile"]);
    assert_echoes_once(&stdout_of(&cmd.assert().success()), IMPORTED_MEMORY_ECHO);
    assert_artifact_imports_its_memory(&read_project_artifact(&temp), 2, 2, 32_768);
    assert_eq!(
        files_with_extension(temp.path(), "v"),
        Vec::<std::path::PathBuf>::new()
    );
}

/// `src/main.inf` binding and calling `env.clock_ms`, the F´ reference clock,
/// at its reference signature.
const PROJECT_MAIN_CLOCK_SRC: &str = "external fn clock_ms() -> i64;\n\
     use { clock_ms } from host::env;\n\n\
     pub fn main() -> i32 {\n    let now: i64 = clock_ms();\n    return 0;\n}\n";

/// A `wasm32` project that imports its memory and binds only a reference host
/// is told to switch to the target that provides the host, and to remove the
/// `[memory]` keys that target refuses — `import = true` always, and
/// `max-pages` when the memory is growable — from project mode and from a file
/// inside the project alike. The artifact the refusal was asked about really
/// imports its memory beside the host function, and wasmtime never ran it.
///
/// Following the advice runs the program: the edited manifest builds for
/// `spacewasm` and the interpreter executes it.
///
/// Fails if the runner's refusal of the memory import closes the remedy —
/// which tells every import-mode program that its reference hosts do not
/// match — or if the remedy leaves a key the target then refuses.
#[test]
fn infs_run_tells_an_imported_memory_project_to_remove_the_memory_keys() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let entry = joined(&["src", "main.inf"]);
    let rows = [
        (
            GROWABLE_IMPORTED_MEMORY_TABLE,
            "`[memory] max-pages` and `[memory] import = true`",
            (1, 4),
        ),
        (IMPORT_ONLY_MEMORY_TABLE, "`[memory] import = true`", (1, 1)),
    ];
    for (table, removed, (minimum, maximum)) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_CLOCK_SRC, table);
        let remedy = format!(
            "`env.clock_ms` is an F Prime reference host, which `infs run` provides to a \
             `spacewasm` build: set `target = \"spacewasm\"` under `[build]` in Inference.toml, \
             remove {removed}, which that target refuses, and run it again to execute the \
             program under the SpaceWasm interpreter."
        );
        for args in [vec!["run"], vec!["run", entry.to_str().unwrap()]] {
            let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
            cmd.env("INFC_PATH", &infc_path)
                .current_dir(temp.path())
                .args(&args);
            let assert = cmd.assert().code(1);
            let stdout = stdout_of(&assert);
            let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
            assert!(
                stderr.contains(
                    "imports 1 function that its embedder must supply.\n  \
                                 env.clock_ms\n"
                ),
                "`infs {}` must list the host function alone, got:\n{stderr}",
                args.join(" ")
            );
            assert!(
                stderr.contains(&remedy),
                "`infs {}` under\n{table}must read:\n{remedy}\ngot:\n{stderr}",
                args.join(" ")
            );
            assert!(
                !stdout.contains("Invoking 'main'"),
                "wasmtime must never be invoked on the refused artifact, got:\n{stdout}"
            );

            let artifact = read_project_artifact(&temp);
            let (memories, defined) = memories_of(&artifact);
            assert_eq!(
                (memories, defined),
                (
                    vec![(
                        "env".to_string(),
                        "memory".to_string(),
                        minimum,
                        Some(maximum)
                    )],
                    0
                ),
                "the refusal must have been asked about an artifact importing its memory"
            );
            assert_no_memory_provider_is_left(&temp);
        }

        temp.child("Inference.toml")
            .write_str(
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\ninfc_version = \"0.1.0\"\n\n\
                 [build]\ntarget = \"spacewasm\"\n",
            )
            .unwrap();
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        cmd.assert().success();
    }
}

/// The manifest `[build.wasm-opt]` and an imported memory of two pages
/// growable to eight with a 32 KiB stack: the first row's manifest in the
/// discard test below, and the one its landing twin builds under.
const OPTIMIZED_IMPORTED_MEMORY_MANIFEST: &str = "[build.wasm-opt]\nlevel = \"s\"\n\n\
     [memory]\npages = 2\nmax-pages = 8\nstack-size = 32768\nimport = true\n";

/// Optimized bytes whose memory import is not the compiler's are refused
/// before they land, naming both imports, and the original `out/main.wasm` is
/// left exactly as `infc` wrote it: an import whose limits changed, one added
/// to an artifact that defines its memory, and one removed from an artifact
/// that imports it — the last at the one-page default, which is named in the
/// singular.
///
/// The original is compared byte for byte against a `--no-wasm-opt` build of
/// the same project, since the refused module is valid too. `infs run` builds
/// before it runs, so it is refused by the same step, before wasmtime is
/// invoked and before any memory is supplied, and it too leaves the original
/// in place.
///
/// Fails if the landing check lets a changed memory import through — which
/// would ship a module whose contract with its host is not the layout the
/// build echoed — or names either import wrongly.
#[test]
fn wasm_opt_output_that_changes_the_memory_import_is_discarded() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let two_to_eight = "`env.memory` with a minimum of 2 pages and a maximum of 8";
    let three_to_five = "`env.memory` with a minimum of 3 pages and a maximum of 5";
    let rows: [(String, &str, &str, &str, Vec<ImportedMemory>); 3] = [
        (
            OPTIMIZED_IMPORTED_MEMORY_MANIFEST.to_string(),
            "FAKE_WASM_OPT_MEMORY_IMPORT",
            three_to_five,
            two_to_eight,
            vec![("env".to_string(), "memory".to_string(), 2, Some(8))],
        ),
        (
            "[build.wasm-opt]\nlevel = \"s\"\n".to_string(),
            "FAKE_WASM_OPT_MEMORY_IMPORT",
            three_to_five,
            "no memory",
            Vec::new(),
        ),
        (
            format!("[build.wasm-opt]\nlevel = \"s\"\n\n{IMPORT_ONLY_MEMORY_TABLE}"),
            "FAKE_WASM_OPT_NO_IMPORTS",
            "no memory",
            "`env.memory` with a minimum of 1 page and a maximum of 1",
            vec![("env".to_string(), "memory".to_string(), 1, Some(1))],
        ),
    ];
    for (manifest, role, landed, compiled, original_memory) in rows {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_ARRAY_SRC, &manifest);
        let infs = |args: &[&str]| {
            let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
            cmd.env("INFC_PATH", &infc_path)
                .env("WASM_OPT_PATH", fake_wasm_opt_binary())
                .env(role, "1")
                .current_dir(temp.path())
                .args(args);
            cmd
        };

        infs(&["build", "--no-wasm-opt"]).assert().success();
        let original = read_project_artifact(&temp);
        assert_eq!(
            memories_of(&original).0,
            original_memory,
            "{role} under\n{manifest}"
        );

        let expected = format!(
            "`[build.wasm-opt]` produced an artifact that imports {landed}, where the artifact \
             it was given imports {compiled}. The optimizer may not change the memory import, \
             so the optimized output is discarded and {} is left as the compiler wrote it; try \
             `--no-wasm-opt`, or a different Binaryen version.",
            temp.path()
                .canonicalize()
                .unwrap()
                .join("out")
                .join("main.wasm")
                .display()
        );
        for args in [&["build"][..], &["run"][..]] {
            let assert = infs(args).assert().code(1);
            let stdout = stdout_of(&assert);
            let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
            assert!(
                stderr.contains(&expected),
                "`infs {}` with {role} under\n{manifest}must read:\n{expected}\ngot:\n{stderr}",
                args.join(" ")
            );
            assert!(
                !stdout.lines().any(|line| line.starts_with("wasm-opt")),
                "a refused optimization must report no size, got:\n{stdout}"
            );
            assert!(
                !stdout.contains("Invoking"),
                "wasmtime must never be invoked on a refused build, got:\n{stdout}"
            );
            assert_eq!(
                read_project_artifact(&temp),
                original,
                "`infs {}` must leave the artifact infc wrote in place",
                args.join(" ")
            );
            assert_eq!(
                sorted_names(temp.child("out").path()),
                ["main.wasm"],
                "`infs {}` must leave neither the optimizer's temp file nor a memory provider",
                args.join(" ")
            );
        }
    }
}

/// Optimized bytes that keep the compiler's memory import land, and `infs run`
/// supplies that memory and executes them: the landing check compares the
/// import, it does not refuse every optimized artifact that has one. The fake
/// optimizer copies its input, so the landed import is the compiler's exactly.
#[test]
fn wasm_opt_output_that_keeps_the_memory_import_lands_and_runs() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_FRAME_AND_CONSTANT_SRC,
        OPTIMIZED_IMPORTED_MEMORY_MANIFEST,
    );
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("wasm-opt -Os: main.wasm ")),
        "the optimized output must have landed, got stdout:\n{stdout}"
    );
    assert_eq!(
        stdout.lines().last(),
        Some(FRAME_AND_CONSTANT_RESULT),
        "`main` must run against the supplied memory, got stdout:\n{stdout}"
    );
    assert_eq!(
        memories_of(&read_project_artifact(&temp)),
        (
            vec![("env".to_string(), "memory".to_string(), 2, Some(8))],
            0
        ),
        "the landed artifact must keep the compiler's import"
    );
    assert_no_memory_provider_is_left(&temp);
}

/// Real-binary end-to-end: Binaryen keeps the imported memory at the declared
/// limits and its constant data in place — it is never told the memory starts
/// zeroed — so the optimized artifact still imports `env.memory` and `infs run`
/// still executes it to the value the unoptimized one returns. Gated on a real
/// `wasm-opt` and wasmtime.
#[test]
fn wasm_opt_keeps_an_imported_memory_and_the_run_still_works() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };
    if !require_wasm_opt() {
        return;
    }

    for level in ["z", "3"] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            PROJECT_FRAME_AND_CONSTANT_SRC,
            &format!(
                "[build.wasm-opt]\nlevel = \"{level}\"\n\n\
                 [memory]\npages = 2\nmax-pages = 8\nstack-size = 32768\nimport = true\n"
            ),
        );

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        let stdout = stdout_of(&cmd.assert().success());
        assert!(
            stdout.contains(&format!("wasm-opt -O{level}: main.wasm")),
            "level {level}: the optimizer must have run and landed its output, got:\n{stdout}"
        );
        assert_eq!(
            stdout.lines().last(),
            Some(FRAME_AND_CONSTANT_RESULT),
            "level {level}: the optimized `main` must still compute its value, got:\n{stdout}"
        );

        let (memories, defined) = memories_of(&read_project_artifact(&temp));
        assert_eq!(
            (memories, defined),
            (
                vec![("env".to_string(), "memory".to_string(), 2, Some(8))],
                0
            ),
            "level {level}: the optimized artifact must keep the import at its limits"
        );
        assert_no_memory_provider_is_left(&temp);
    }
}

// Adoption of a linked library's proof obligations

/// A `[verification]` table that asks for adoption, for projects whose build
/// mode the test itself decides.
const ADOPTING_VERIFICATION: &str = "[verification]\nadopt-external-specs = true\n";

/// A project whose manifest asks for adoption forwards the request as soon as
/// the command line asks `infc` for a `.v`, even with a compile-mode manifest.
///
/// This is the deliberate divergence from `output-dir`, which is honored only
/// in effective-proof mode: relocating artifacts under `-v` alone would change
/// where every existing project's files land, while adopting under `-v` alone
/// changes only which theorems the `.v` states — which is exactly what the key
/// asked for. The echo is asserted rather than the `.v`, because what is under
/// test here is the forwarding decision, not the merge.
#[test]
fn a_v_only_project_build_forwards_adoption() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        &format!("[build]\nmode = \"compile\"\n\n{ADOPTING_VERIFICATION}"),
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on"));
}

/// An explicit `--mode compile -v` on an adopting project builds, and says the
/// request was not applied rather than forwarding a flag `infc` refuses.
///
/// `--mode compile -v` is a supported spelling that writes a `.v` for the
/// executable module, and a compile-mode build strips the program's own
/// specification functions and emits no verification section — so there is
/// nothing a library's obligations could join, and `infc` rejects
/// `--adopt-external-specs` outright. Forwarding it would turn a manifest key
/// into a build the user cannot run. The note is asserted alongside the exit
/// code because the link's own dropped-obligations warning on this build ends
/// by prescribing the key the project already set; without it the user is told
/// to do a thing they have done.
#[test]
fn a_compile_mode_project_build_with_a_v_does_not_forward_adoption() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_SRC, ADOPTING_VERIFICATION);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg("--mode")
        .arg("compile")
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on").not())
        .stdout(predicate::str::contains(
            "external-spec adoption: not applied to a compile-mode build",
        ));
    assert!(
        temp.child("out").child("main.v").path().exists(),
        "a compile-mode `-v` build must still write the .v it was asked for"
    );
}

/// A project that asks for adoption still builds without a proof artifact, and
/// the request is silently not forwarded.
///
/// `infc` refuses the flag on a compile-mode command line, so forwarding it
/// here would turn the manifest key into a project that cannot run a plain
/// `infs build` at all. The successful exit is therefore as much of the
/// assertion as the absent echo.
#[test]
fn a_plain_project_build_does_not_forward_adoption() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_SRC, ADOPTING_VERIFICATION);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on").not());
    assert!(
        temp.child("out").child("main.wasm").path().exists(),
        "a project that asked for adoption must still build an executable"
    );
}

/// `infs run` never forwards adoption: it forces a compile-mode build with no
/// proof artifact, so there is nothing for a library's obligations to join.
#[test]
fn infs_run_never_forwards_adoption() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_SRC, ADOPTING_VERIFICATION);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on").not());
}

/// A single-file build never reads `[verification]`, so a source path inside an
/// adopting project neither forwards the flag nor fails.
///
/// The table is project-mode only — both of its keys — and a single-file build
/// that needs adoption passes `infc --adopt-external-specs` directly.
#[test]
fn a_single_file_build_never_reads_the_verification_table() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_SRC, ADOPTING_VERIFICATION);
    let entry = temp.child("src").child("main.inf");

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(entry.path())
        .arg("-v");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on").not());
}

/// A proof-mode project that asks for adoption builds end to end against a real
/// `infc`, echoing the decision and writing both artifacts.
///
/// The whole chain is what is under test: the manifest key, the ABI gate, the
/// forwarded flag, and an `infc` that accepts it. A gate that forwarded to an
/// `infc` unable to honor the request would fail here at the spawn.
#[test]
fn infs_build_on_an_adopting_project_succeeds_end_to_end() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        &format!("[build]\nmode = \"proof\"\n\n{ADOPTING_VERIFICATION}"),
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("external-spec adoption: on"));

    assert!(
        temp.child("proofs").child("main.v").path().exists(),
        "a proof-mode project build must still write its .v"
    );
}

// The Stellar target ---

/// A contract method, which is what a Stellar project's entry file has instead
/// of a `main` that returns a status code.
const PROJECT_CONTRACT_SRC: &str = "pub fn add(a: u32, b: u32) -> u32 {\n    return a + b;\n}\n";

/// The `[build]` table of a project that names the Stellar target and nothing
/// else — no features, no `[memory]`, no optimizer. That combination is
/// deliberate: it is the manifest under which a forward gated on some *other*
/// setting would be dropped.
const STELLAR_BUILD_TABLE: &str = "[build]\ntarget = \"stellar\"\n";

/// The same table for any name, for the forwarding tests that run over the
/// whole vocabulary rather than over the one target their assertions started
/// with.
#[cfg(unix)]
fn build_table_naming(target: inference_compiler_interface::TargetName) -> String {
    format!("[build]\ntarget = \"{}\"\n", target.as_str())
}

/// The entry file a project for `target` would really have: a contract exposes
/// methods and has no `main`, and everything else has `main`.
///
/// An exhaustive match rather than a comparison against one name, so a name
/// added to the vocabulary is given a fixture rather than inheriting one that
/// would not build for it.
#[cfg(unix)]
fn entry_source_for(target: inference_compiler_interface::TargetName) -> &'static str {
    use inference_compiler_interface::TargetName;

    match target {
        TargetName::Stellar => PROJECT_CONTRACT_SRC,
        TargetName::Wasm32 | TargetName::SpaceWasm => PROJECT_MAIN_SRC,
    }
}

/// Every name that is forwarded to `infc` — the whole vocabulary less the
/// default, which is deliberately never forwarded.
///
/// Derived rather than listed, so a name added to the vocabulary is covered by
/// the forwarding tests below on the day it lands instead of on the day someone
/// remembers them.
#[cfg(unix)]
fn forwarded_targets() -> Vec<inference_compiler_interface::TargetName> {
    use inference_compiler_interface::TargetName;

    let targets: Vec<TargetName> = TargetName::ALL
        .into_iter()
        .filter(|target| *target != TargetName::DEFAULT)
        .collect();
    assert!(
        !targets.is_empty(),
        "the forwarding tests are loops over this list, so an empty one reports \
         `ok` while asserting nothing"
    );
    targets
}

/// A project naming a target must have that target reach `infc`, and must say so
/// on stdout.
///
/// The echo matters as much as the flag: the manifest is the only place a target
/// can be named, so the build log is the only place a user finds out which
/// runtime the artifact in `out/` was built for.
///
/// Run over every forwarded name rather than over one, because the forward is
/// target-generic and a name that reached it by a different route — a second
/// call site, say — would show up here as a missing flag for that name alone.
#[cfg(unix)]
#[test]
fn a_project_target_reaches_infc_and_is_echoed() {
    for target in forwarded_targets() {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            entry_source_for(target),
            &build_table_naming(target),
        );

        let argv_log = temp.child("argv.log");
        let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &stub)
            .current_dir(temp.path())
            .arg("build");
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(format!(
                "target: {}",
                target.as_str()
            )));

        let logged = logged_argv(argv_log.path());
        let argv: Vec<&str> = logged.lines().collect();
        assert_eq!(
            argv_values_after(&argv, "--target"),
            vec![Some(target.as_str())],
            "`--target` must be forwarded exactly once, with its value adjacent, \
             got argv: {argv:?}"
        );
    }
}

/// A project that names no target forwards no flag.
///
/// `infc` resolves an absent `--target` to the same default, so the flag would
/// change no byte — but forwarding it would put the target's ABI floor under
/// every project that never asked for one, refusing to build against an older
/// compiler the project needs nothing from.
#[cfg(unix)]
#[test]
fn a_project_naming_no_target_forwards_no_target_flag() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_SRC);

    let argv_log = temp.child("argv.log");
    let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("target:").not());

    let logged = logged_argv(argv_log.path());
    let argv: Vec<&str> = logged.lines().collect();
    assert!(
        !argv.contains(&"--target"),
        "a default-target project must not forward the flag, got argv: {argv:?}"
    );
}

/// Single-file `infs build` inside a project honors the project's target, for
/// the same reason it honors the project's features: one project must not
/// produce artifacts for two runtimes depending on how the build was invoked —
/// and this path overwrites the very artifact `infs build` produces.
#[cfg(unix)]
#[test]
fn single_file_build_forwards_the_enclosing_project_target() {
    for target in forwarded_targets() {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            entry_source_for(target),
            &build_table_naming(target),
        );

        let argv_log = temp.child("argv.log");
        let stub = write_argv_logging_infc_stub(&temp, argv_log.path());

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &stub)
            .current_dir(temp.path())
            .arg("build")
            .arg(joined(&["src", "main.inf"]));
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(format!(
                "target: {}",
                target.as_str()
            )));

        let logged = logged_argv(argv_log.path());
        let argv: Vec<&str> = logged.lines().collect();
        assert_eq!(
            argv_values_after(&argv, "--target"),
            vec![Some(target.as_str())],
            "the enclosing project's target must reach infc, got argv: {argv:?}"
        );
    }
}

/// An `infc` older than the target it is being asked for is refused with
/// remediation rather than handed the flag.
///
/// The gate is on the *name*, not on `--target` itself: a compiler that parses
/// the flag but predates this name would accept it and emit a module for the
/// default runtime, which is a wrong artifact rather than a refusal.
///
/// The floor is derived from each name's own entry minor, so the matrix survives
/// an ABI bump. The refusal must also carry that name's consequence clause: the
/// obvious response to "your compiler is too old for this name" is to drop the
/// name, and what dropping it costs is the only part of the message a user
/// cannot work out from the version arithmetic.
#[cfg(unix)]
#[test]
fn an_infc_predating_the_target_is_refused_with_the_abi_text() {
    use std::os::unix::fs::PermissionsExt;

    for target in forwarded_targets() {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            entry_source_for(target),
            &build_table_naming(target),
        );

        let minor = target.abi_minor() - 1;
        let stub = temp.child("infc_stub");
        stub.write_str(&format!(
            "#!/bin/sh\n\
             case \"$1\" in\n\
               --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
               --abi-version) printf '{}.{minor}\\n'; exit 0 ;;\n\
               *) exit 0 ;;\n\
             esac\n",
            inference_compiler_interface::COMPILER_ABI_MAJOR,
        ))
        .unwrap();
        let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(stub.path(), perms).unwrap();

        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", stub.path())
            .current_dir(temp.path())
            .arg("build");
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains(format!(
                "cannot build for the `{}` target",
                target.as_str()
            )))
            .stderr(predicate::str::contains("[build] target"))
            .stderr(predicate::str::contains(
                target
                    .unforwarded_consequence()
                    .expect("a forwarded name states what dropping it would cost"),
            ));
    }
}

/// `infs run` refuses a Stellar project rather than handing the contract to
/// wasmtime.
///
/// wasmtime would invoke the export and pass each argument as a decimal, which a
/// value-ABI wrapper decodes as a tagged word — a different value, reported as a
/// success. A wrong answer is not a missing feature, so this is a refusal.
///
/// Deliberately not guarded on wasmtime being installed: the refusal is decided
/// from the manifest, before the runtime is looked for, so a guard here would
/// skip the pin on exactly the machines where the ordering is observable.
#[test]
fn infs_run_refuses_a_stellar_project() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_CONTRACT_SRC, STELLAR_BUILD_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).arg("run");
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("cannot run a `stellar` build"))
        .stderr(predicate::str::contains("Soroban host"));

    assert!(
        !temp.child("out").path().exists(),
        "the refusal must precede the build, so nothing is compiled"
    );
}

/// The same refusal on the single-file path: the enclosing manifest decides the
/// target there too, so running a file inside a Stellar project would have the
/// same wrong outcome. Unguarded on wasmtime for the same reason as the project
/// pin above.
#[test]
fn infs_run_refuses_a_file_inside_a_stellar_project() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_CONTRACT_SRC, STELLAR_BUILD_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path())
        .arg("run")
        .arg(joined(&["src", "main.inf"]));
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("cannot run a `stellar` build"));
}

/// The refusal is decided before `wasmtime` is looked for, on both paths.
///
/// The bug this pins sent a user with no `wasmtime` to install one — with a
/// download page — for a build `wasmtime` can never invoke: they install it,
/// retry, and only then learn it is impossible. `PATH` is emptied so the probe
/// can only fail, which is the one condition under which the two messages are
/// distinguishable; with a runtime installed either ordering looks identical.
///
/// Unix-only because emptying `PATH` is only reliably harmless there: `infs` is
/// spawned by absolute path and needs no lookup, and everything the refusal
/// reads is on disk.
#[cfg(unix)]
#[test]
fn the_stellar_run_refusal_precedes_the_wasmtime_probe() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_CONTRACT_SRC, STELLAR_BUILD_TABLE);

    let assert_refused = |mut cmd: Command| {
        cmd.env("PATH", "").current_dir(temp.path());
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains("cannot run a `stellar` build"))
            .stderr(predicate::str::contains("wasmtime not found in PATH").not());
    };

    let mut project = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    project.arg("run");
    assert_refused(project);

    let mut single_file = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    single_file.arg("run").arg(joined(&["src", "main.inf"]));
    assert_refused(single_file);
}

/// `--fuel` does not change which refusal a Stellar build gets: the target is
/// refused before the flag is asked about, in project mode and for a file inside
/// the project alike, so the reader hears that the build cannot run here at all
/// rather than that the flag belongs to another target — a refusal whose remedy,
/// to name the `spacewasm` target, would be wrong advice for a contract.
///
/// Fails if the `--fuel` refusal is moved ahead of the target's.
#[test]
fn the_stellar_run_refusal_precedes_the_fuel_refusal() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_CONTRACT_SRC, STELLAR_BUILD_TABLE);
    let entry = joined(&["src", "main.inf"]);

    for args in [vec!["run", "--fuel", "5"], vec!["run", "--fuel", "5", entry.to_str().unwrap()]] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.current_dir(temp.path()).args(&args);
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains("cannot run a `stellar` build"))
            .stderr(predicate::str::contains("`--fuel` applies only to a `spacewasm` build").not());
    }
    assert!(
        !temp.child("out").path().exists(),
        "the refusal must precede the build, so nothing is compiled"
    );
}

/// The Stellar target and `[build.wasm-opt]` are individually valid and together
/// a manifest that fails to load, for every command.
///
/// Both commands are asserted because the refusal is a load-time one: a
/// build-time check would let `infs run` past it, and `run`'s own target refusal
/// would then hide the omission.
#[test]
fn a_stellar_project_declaring_the_optimizer_fails_to_load() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_CONTRACT_SRC,
        "[build]\ntarget = \"stellar\"\n\n[build.wasm-opt]\nlevel = \"z\"\n",
    );

    for command in ["build", "run"] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.current_dir(temp.path()).arg(command);
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains("`[build.wasm-opt]`"))
            .stderr(predicate::str::contains(
                "`[build] target = \"stellar\"`",
            ));
    }
}

/// A Stellar project builds end to end against the real compiler, and what lands
/// in `out/` is a contract: it carries the environment metadata a Soroban host
/// refuses a module without, and the contract spec `stellar contract invoke`
/// needs to type a caller's arguments.
///
/// This is the chain the stub tests cannot cover — manifest, forward, and an
/// `infc` that acts on the flag. A forward that reached a compiler which ignored
/// it would produce a perfectly valid module with none of this in it.
#[test]
fn infs_build_on_a_stellar_project_writes_a_contract() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_CONTRACT_SRC, STELLAR_BUILD_TABLE);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("target: stellar"))
        .stdout(predicate::str::contains("Stellar contract: add/2"));

    let wasm = std::fs::read(temp.child("out").child("main.wasm").path())
        .expect("the project build must write out/main.wasm");
    assert!(
        wasm.windows(17).any(|w| w == b"contractenvmetav0"),
        "the artifact must be a contract, not merely a module"
    );
    assert!(
        wasm.windows(14).any(|w| w == b"contractspecv0"),
        "the contract must describe its methods, or `stellar contract invoke` cannot type \
         the arguments a caller passes"
    );
}

// The SpaceWasm target ---

/// The `[build]` table of a project that names the `SpaceWasm` target and nothing
/// else.
const SPACEWASM_BUILD_TABLE: &str = "[build]\ntarget = \"spacewasm\"\n";

/// A `SpaceWasm` project builds end to end against the real compiler and lands the
/// module a default-target build of the same source lands — byte for byte.
///
/// This is the target's central claim reached through the whole toolchain:
/// manifest, forward, and an `infc` that acts on the flag. The two projects are
/// scaffolded separately so the only difference between them is the manifest
/// line under test.
///
/// Fails if the flag reaches an emitter, or if anything on the write path starts
/// branching on the target for this name.
#[test]
fn infs_build_on_a_spacewasm_project_writes_the_default_targets_module() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let named = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&named, "demo", PROJECT_MAIN_SRC, SPACEWASM_BUILD_TABLE);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(named.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("target: spacewasm"));

    let unnamed = assert_fs::TempDir::new().unwrap();
    scaffold_project(&unnamed, "demo", PROJECT_MAIN_SRC);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(unnamed.path())
        .arg("build");
    cmd.assert().success();

    let spacewasm = std::fs::read(named.child("out").child("main.wasm").path())
        .expect("the SpaceWasm project build must write out/main.wasm");
    let default = std::fs::read(unnamed.child("out").child("main.wasm").path())
        .expect("the default project build must write out/main.wasm");
    assert!(
        spacewasm.starts_with(b"\0asm"),
        "two stub files compare equal, so the identity is worth asserting only \
         over a real WebAssembly module"
    );
    assert_eq!(
        spacewasm, default,
        "a SpaceWasm project must ship the module a default-target project ships"
    );
}

/// A `SpaceWasm` project whose `main.inf` declares a function over the 255
/// parameter words the interpreter accepts fails its build at that
/// declaration, with analysis rule A055, before any module exists — and the
/// same source builds in a default-target project.
///
/// Fails if the manifest's target stops reaching `infc`'s analysis, or if the
/// refusal falls through to the post-link conformance check.
#[test]
fn infs_build_refuses_a_spacewasm_function_over_its_parameter_words() {
    let Some(infc_path) = require_infc() else {
        return;
    };
    let params = (0..256)
        .map(|index| format!("p{index}: u32"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("pub fn wide({params}) -> u32 {{\n    return p0;\n}}\n");

    let named = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&named, "demo", &source, SPACEWASM_BUILD_TABLE);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(named.path())
        .arg("build");
    let output = cmd.assert().failure().get_output().clone();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        stderr.contains("1:13: error[A055]: `wide` declares 256 parameter words"),
        "the build must stop at the declaration: {stderr}"
    );
    assert!(
        !stderr.contains("SpaceWasm conformance failed"),
        "analysis refuses the program before any module exists: {stderr}"
    );
    assert!(!named.child("out").child("main.wasm").path().exists());

    let unnamed = assert_fs::TempDir::new().unwrap();
    scaffold_project(&unnamed, "demo", &source);
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(unnamed.path())
        .arg("build");
    cmd.assert().success();
}

/// Runs `infs` in `dir` with `args` against the `infc` at `infc_path`, with
/// `wasmtime` — and the other tools the suite gates on — absent from PATH.
///
/// A `spacewasm` build runs in process under the interpreter, so every row
/// driven through this passes on a machine without `wasmtime` and shows the
/// route needs none: a build handed to `wasmtime` instead fails its probe.
fn infs_without_wasmtime(
    infc_path: &std::path::Path,
    dir: &std::path::Path,
    args: &[&str],
) -> std::process::Output {
    Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .env("INFC_PATH", infc_path)
        .env("PATH", path_without_tools())
        .current_dir(dir)
        .args(args)
        .output()
        .expect("infs must run")
}

/// The lines of one output stream, as text.
fn lines_of(stream: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stream)
        .lines()
        .map(str::to_string)
        .collect()
}

/// The line `infs run` prints before it calls `entry` under the interpreter,
/// with no `--fuel` budget.
fn interpreter_announcement(entry: &str) -> String {
    format!("Invoking '{entry}' with the SpaceWasm interpreter (spacewasm 0.7.1)...")
}

/// `infs run` builds a `SpaceWasm` project and executes it in process under the
/// `SpaceWasm` interpreter, with `wasmtime` absent from PATH: the announcement
/// names the interpreter, and `main`'s return value is the last line on stdout.
///
/// The returned `42` is the load-bearing assertion: a build that stopped after
/// compiling, or a call of the wrong export, would pass an exit-code-only
/// check. `wasmtime` is absent so the row also shows the route needs no
/// runtime on PATH.
///
/// Fails if a `spacewasm` build is handed to `wasmtime`, which fails its probe
/// here, or if the value or the announcement moves off the end of stdout.
#[test]
fn infs_run_executes_a_spacewasm_project() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        SPACEWASM_BUILD_TABLE,
    );

    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stdout = lines_of(&output.stdout);
    assert!(
        output.status.success(),
        "the project must run, got stdout: {stdout:?}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.iter().any(|line| line == "target: spacewasm"));
    assert_eq!(
        stdout[stdout.len() - 2..],
        [interpreter_announcement("main"), "42".to_string()],
        "the announcement and then the value must end stdout"
    );
}

/// The same execution on the single-file path, whose dispatch is a second
/// call site: the enclosing manifest decides the target there too.
///
/// Pinning only the project route would leave the single-file route free to
/// hand a file inside a `spacewasm` project to `wasmtime`, with nothing to
/// catch it; `wasmtime` is absent from PATH, so that regression fails here.
///
/// Fails if the single-file path stops reading the target off the enclosing
/// manifest, or routes it anywhere but the interpreter.
#[test]
fn infs_run_executes_a_file_inside_a_spacewasm_project() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        SPACEWASM_BUILD_TABLE,
    );

    let entry = joined(&["src", "main.inf"]);
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run", entry.to_str().unwrap()]);
    let stdout = lines_of(&output.stdout);
    assert!(
        output.status.success(),
        "the file must run, got stdout: {stdout:?}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.iter().any(|line| line == "target: spacewasm"));
    assert_eq!(
        stdout[stdout.len() - 2..],
        [interpreter_announcement("main"), "42".to_string()]
    );
}

/// `mode = "proof"` on a `SpaceWasm` project fails to load, for every command, and
/// the message names the build that does produce a proof.
///
/// Both commands are asserted because the refusal is a load-time one: a
/// build-time check would let `infs run` past it, and `run` builds in compile
/// mode regardless of `[build] mode`, so nothing downstream would catch it.
///
/// The remediation is asserted because the generic sentence — build for a target
/// that supports proof mode — reads at this target as "this program cannot be
/// proved", when the proof is one command away and describes these very bytes.
///
/// Fails if the pairing moves to build time, where `run` would slip past it, or
/// if the per-name remediation is dropped from the assembled message.
#[test]
fn a_spacewasm_project_in_proof_mode_fails_to_load_naming_the_wasm32_build() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\ntarget = \"spacewasm\"\nmode = \"proof\"\n",
    );

    for command in ["build", "run"] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.current_dir(temp.path()).arg(command);
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains(
                "`[build] target = \"spacewasm\"`",
            ))
            .stderr(predicate::str::contains(
                "Prove the program in a `wasm32` build",
            ));
    }

    assert!(
        !temp.child("out").path().exists(),
        "the refusal must precede the build, so nothing is compiled"
    );
}

/// A `wasm-features` request on a `SpaceWasm` project fails to load, for every
/// command: the interpreter implements no post-MVP proposal, so no entry in the
/// list can be honored.
///
/// Fails if the pairing moves to build time, or if `SpaceWasm` starts permitting
/// a post-MVP family.
#[test]
fn a_spacewasm_project_requesting_a_feature_fails_to_load() {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_SRC,
        "[build]\ntarget = \"spacewasm\"\nwasm-features = [\"bulk-memory\"]\n",
    );

    for command in ["build", "run"] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.current_dir(temp.path()).arg(command);
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains(
                "`[build] target = \"spacewasm\"`",
            ))
            .stderr(predicate::str::contains("`[build] wasm-features`"));
    }
}

/// The optimizer table is *not* refused for a `SpaceWasm` project, which is the
/// deliberate asymmetry with Stellar: what that refusal protects is a contract's
/// value-ABI wrappers and its `contractenvmetav0` section, and this target's
/// module has neither.
///
/// The manifest having loaded is asserted positively, through the `target:`
/// echo: `forward_target` prints it after the manifest is read and before `infc`
/// is spawned, so it is reached by a load and by nothing that precedes one. The
/// outcome of `infs build` is deliberately not asserted — completing it needs an
/// external `wasm-opt`, which is exactly the dependency the Stellar refusal
/// exists to avoid depending on.
///
/// `infs run` is followed to the end instead, against the fake `wasm-opt`, which
/// copies the module unchanged, and with `wasmtime` absent from PATH: it loads
/// the manifest, builds, optimizes and executes the project under the
/// interpreter, whose announcement and then `main`'s value end stdout.
///
/// The forbidden text is the pairing message's own invariant half, not the half
/// that names a target, because generalizing the arm to "any non-default target"
/// leaves the hard-coded `stellar` in its format argument: a predicate naming
/// `spacewasm` would not match the message that regression produces.
///
/// Fails the moment the optimizer arm stops being a name equality, if the
/// manifest stops loading for this pairing at all, or if `infs run` stops
/// executing such a project under the interpreter.
#[test]
fn a_spacewasm_project_declaring_the_optimizer_still_loads() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_NONZERO_SRC,
        "[build]\ntarget = \"spacewasm\"\n\n[build.wasm-opt]\nlevel = \"s\"\n",
    );
    let refusal = "cannot be combined with a `[build.wasm-opt]` table";

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .stdout(predicate::str::contains("target: spacewasm"))
        .stderr(predicate::str::contains(refusal).not());

    let run = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .env("INFC_PATH", &infc_path)
        .env("PATH", path_without_tools())
        .env("WASM_OPT_PATH", fake_wasm_opt_binary())
        .current_dir(temp.path())
        .arg("run")
        .output()
        .unwrap();
    let stdout = lines_of(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(
        run.status.success(),
        "the project must run, got stdout: {stdout:?}\nstderr: {stderr}"
    );
    assert!(!stderr.contains(refusal), "got stderr: {stderr}");
    assert!(stdout.iter().any(|line| line == "target: spacewasm"));
    assert_eq!(
        stdout[stdout.len() - 2..],
        [interpreter_announcement("main"), "42".to_string()],
        "the interpreter must run the optimized project, got stdout: {stdout:?}"
    );
}

// `infs run` on a `spacewasm` build: in process, under the SpaceWasm
// interpreter, with the F´ reference hosts and no `wasmtime`.

/// A program in the shape of an F´ component, binding four of the six F´
/// reference hosts at their reference signatures: it announces itself, sends a
/// command, downlinks one telemetry value and reads the clock twice.
///
/// It returns 42 only when every host answered as the reference hosts do — 0
/// from `command` and `telemetry` — and `telemetry` wrote its zero time into the
/// caller's `mut` buffer, which is passed by address: a buffer still holding its
/// seed returns 2, a clock running backwards 3.
const SPACEWASM_FPRIME_SRC: &str = "external fn message(text: [u8; 5], len: i32);\n\
     external fn command(opcode: i32, arg: i32) -> i32;\n\
     external fn telemetry(id: i32, mut time: [u8; 11], time_len: i32, value: [u8; 4], \
     value_len: i32) -> i32;\n\
     use { message, command, telemetry } from host::fprime_core;\n\
     external fn clock_ms() -> i64;\n\
     use { clock_ms } from host::env;\n\n\
     pub fn main() -> i32 {\n    \
     let started: i64 = clock_ms();\n    \
     let hello: [u8; 5] = [104, 101, 108, 108, 111];\n    \
     message(hello, 5);\n    \
     let status: i32 = command(42, 7);\n    \
     let mut time: [u8; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];\n    \
     let reading: [u8; 4] = [21, 0, 0, 0];\n    \
     let sent: i32 = telemetry(3, time, 11, reading, 4);\n    \
     if time[10] != 0 {\n        return 2;\n    }\n    \
     if clock_ms() < started {\n        return 3;\n    }\n    \
     return 42 + status + sent;\n}\n";

/// The lines the reference hosts log for [`SPACEWASM_FPRIME_SRC`], in call
/// order; `clock_ms` logs nothing.
const SPACEWASM_FPRIME_LOG: [&str; 3] = ["MESSAGE hello", "COMMAND 42 7", "TELEMETRY 3"];

/// The host-log lines among `stderr`'s, in order.
fn host_log_lines(stderr: &[u8]) -> Vec<String> {
    lines_of(stderr)
        .into_iter()
        .filter(|line| {
            ["MESSAGE ", "COMMAND ", "TELEMETRY ", "RSLEEP ", "PANIC "]
                .iter()
                .any(|verb| line.starts_with(verb))
        })
        .collect()
}

/// An F´ program runs against the reference hosts, in project mode and from
/// its file, with `wasmtime` absent: each host logs its call to stderr as it
/// is made, in call order, and `main`'s value ends stdout after the
/// announcement. With `--fuel` the announcement names the budget, and a budget
/// the program fits changes nothing else.
///
/// Fails if a host is not registered, answers other than the reference host,
/// logs out of order or to stdout, or leaves the caller's time buffer as it
/// was; or if `--fuel` stops reaching the announcement.
#[test]
fn infs_run_executes_an_fprime_program_against_the_reference_hosts() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", SPACEWASM_FPRIME_SRC, SPACEWASM_BUILD_TABLE);
    let entry = joined(&["src", "main.inf"]);
    let entry = entry.to_str().unwrap();

    let rows: [(&[&str], &str); 3] = [
        (&["run"], "(spacewasm 0.7.1)"),
        (&["run", entry], "(spacewasm 0.7.1)"),
        (&["run", "--fuel", "1000000"], "(spacewasm 0.7.1, fuel 1000000)"),
    ];
    for (args, version) in rows {
        let output = infs_without_wasmtime(&infc_path, temp.path(), args);
        let stdout = lines_of(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            output.status.success(),
            "`infs {}` must run, got stdout: {stdout:?}\nstderr: {stderr}",
            args.join(" ")
        );
        assert_eq!(
            stdout[stdout.len() - 2..],
            [
                format!("Invoking 'main' with the SpaceWasm interpreter {version}..."),
                "42".to_string()
            ],
            "`infs {}`",
            args.join(" ")
        );
        assert_eq!(
            host_log_lines(&output.stderr),
            SPACEWASM_FPRIME_LOG,
            "`infs {}` must log each host call once, in order, got stderr: {stderr}",
            args.join(" ")
        );
        assert!(
            !stdout.iter().any(|line| line.starts_with("MESSAGE")),
            "the host log goes to stderr, not stdout"
        );
    }
}

/// The `Running a SpaceWasm build` section of the book's Compilation Targets
/// chapter, from its heading to the next heading of the same level.
fn running_a_spacewasm_build_section() -> String {
    let chapter = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("book")
            .join("src")
            .join("compilation_targets.md"),
    )
    .expect("the book chapter must be readable");
    let mut lines = chapter
        .lines()
        .skip_while(|line| *line != "#### Running a SpaceWasm build");
    assert!(
        lines.next().is_some(),
        "the chapter must carry `#### Running a SpaceWasm build`"
    );
    lines
        .take_while(|line| !line.starts_with("#### "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The fenced code blocks of `section` whose opening fence names `language`,
/// in order, each line with its fence's indentation removed: a block inside a
/// list item is indented with the item.
fn fenced_blocks(section: &str, language: &str) -> Vec<Vec<String>> {
    let opening = format!("```{language}");
    let mut blocks = Vec::new();
    let mut lines = section.lines();
    while let Some(line) = lines.next() {
        if line.trim_start() != opening {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        blocks.push(
            lines
                .by_ref()
                .take_while(|line| line.trim_start() != "```")
                .map(|line| line.get(indent..).unwrap_or_default().to_string())
                .collect(),
        );
    }
    blocks
}

/// A transcript block as the book prints it: each `$ ` command and the lines
/// printed under it.
fn transcript(block: &[String]) -> Vec<(String, Vec<String>)> {
    let mut commands: Vec<(String, Vec<String>)> = Vec::new();
    for line in block {
        if let Some(command) = line.strip_prefix("$ ") {
            commands.push((command.to_string(), Vec::new()));
        } else {
            commands
                .last_mut()
                .expect("a transcript opens with a command")
                .1
                .push(line.clone());
        }
    }
    commands
}

/// `line` as the book spells it: `infc` prints a path with the platform's
/// separator, and the book's transcripts are written with `/`.
fn book_spelling(line: &str) -> String {
    if cfg!(windows) {
        line.replace('\\', "/")
    } else {
        line.to_string()
    }
}

/// Sets the book's project up as its `Running a SpaceWasm build` tells a
/// reader to: `infs new` with the name its bash block gives — without git,
/// which the run does not need — and the manifest's commented-out `target`
/// line under `[build]` replaced with `target = "spacewasm"`. Returns the
/// directory holding the project, which owns it, and the project.
fn scaffold_the_books_project(
    section: &str,
    prose: &str,
) -> (assert_fs::TempDir, std::path::PathBuf) {
    let [setup]: [Vec<String>; 1] = fenced_blocks(section, "bash")
        .try_into()
        .expect("the section sets its project up in one bash block");
    let name = setup[0]
        .strip_prefix("infs new ")
        .expect("the setup creates the project with `infs new`");
    assert_eq!(setup[1..], [format!("cd {name}")]);
    let temp = assert_fs::TempDir::new().unwrap();
    Command::new(assert_cmd::cargo::cargo_bin!("infs"))
        .current_dir(temp.path())
        .args(["new", name, "--no-git"])
        .assert()
        .success();
    let project = temp.path().join(name);

    let commented = "# target = \"wasm32\"";
    assert!(prose.contains(
        "by replacing the commented-out `# target = \"wasm32\"` line under `[build]` in its \
         `Inference.toml` with `target = \"spacewasm\"`"
    ));
    let manifest_path = project.join("Inference.toml");
    let manifest = std::fs::read_to_string(&manifest_path).expect("infs new writes a manifest");
    assert_eq!(
        manifest.lines().filter(|line| *line == commented).count(),
        1,
        "the template must carry the line the book tells a reader to replace, once"
    );
    assert_eq!(
        manifest
            .lines()
            .take_while(|line| *line != commented)
            .filter(|line| line.starts_with('['))
            .last(),
        Some("[build]"),
        "the line must sit under `[build]`"
    );
    std::fs::write(
        &manifest_path,
        manifest.replace(commented, "target = \"spacewasm\""),
    )
    .unwrap();
    (temp, project)
}

/// Runs each command of a book transcript in `project` and requires it to
/// print the lines the book shows under it: stdout for a run whose stderr goes
/// to `host.log`, which a later `cat host.log` shows, and stderr for a run
/// whose stdout goes to `/dev/null`. A run showing an `Error:` line must exit
/// with status 1, and any other with status 0.
fn replay_transcript(
    infc_path: &std::path::Path,
    project: &std::path::Path,
    commands: &[(String, Vec<String>)],
) {
    let mut logged: Option<Vec<String>> = None;
    for (command, shown) in commands {
        if command == "cat host.log" {
            assert_eq!(
                logged.take().as_ref(),
                Some(shown),
                "`cat host.log` shows the standard error of the run before it"
            );
            continue;
        }
        let (run, stdout_shown) = if let Some(run) = command.strip_suffix(" 2> host.log") {
            (run, true)
        } else if let Some(run) = command.strip_suffix(" > /dev/null") {
            (run, false)
        } else {
            panic!("the book runs `{command}`, which this row does not replay");
        };
        let args: Vec<&str> = run
            .strip_prefix("infs ")
            .expect("every transcript command is `infs`")
            .split(' ')
            .collect();
        let output = infs_without_wasmtime(infc_path, project, &args);
        let stdout: Vec<String> = lines_of(&output.stdout)
            .iter()
            .map(|line| book_spelling(line))
            .collect();
        let stderr = lines_of(&output.stderr);
        let printed = if stdout_shown { &stdout } else { &stderr };
        assert_eq!(
            printed, shown,
            "`{command}` must print what the book shows\nstdout: {stdout:?}\nstderr: {stderr:?}"
        );
        let failed = shown.iter().any(|line| line.starts_with("Error: "));
        assert_eq!(output.status.code(), Some(i32::from(failed)), "`{command}`");
        if stdout_shown {
            logged = Some(stderr);
        }
    }
    assert_eq!(logged, None, "every `2> host.log` is shown with `cat host.log`");
}

/// The first run of the book's `Running a SpaceWasm build` is replayed as the
/// book prints it. The setup, the program and every transcript are read out of
/// the chapter, and each command's output must be the lines printed under it:
/// the build log with its conformance figures, the `Invoking 'main' …` line
/// and `0` on stdout and the host lines on stderr, the `--fuel` run stopping
/// where the book says it stops, and the refusal of a `time_len` of 8.
///
/// Every figure is compared, the ones the code generator decides included —
/// the nesting and stack figures, and the budget that stops the program
/// between `command` and `telemetry` — so a change that moves one fails here,
/// and the transcript is re-run and pasted rather than left to drift from
/// what the toolchain prints. A run printing an `Error:` line must exit with
/// status 1, and any other with status 0, as the section says.
///
/// Fails if the template stops carrying the commented-out `target` line the
/// book tells a reader to replace, if the program stops compiling, or if any
/// line of any transcript differs from what `infs` prints.
#[test]
fn the_books_first_spacewasm_run_prints_what_the_book_shows() {
    let Some(infc_path) = require_infc() else {
        return;
    };
    let section = running_a_spacewasm_build_section();
    let prose = section.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_temp, project) = scaffold_the_books_project(&section, &prose);

    let [program]: [Vec<String>; 1] = fenced_blocks(&section, "inference")
        .try_into()
        .expect("the section's program is its one inference block");
    let program = program.join("\n") + "\n";
    let entry = project.join("src").join("main.inf");
    std::fs::write(&entry, &program).unwrap();

    let texts = fenced_blocks(&section, "text");
    let transcripts: Vec<_> = texts
        .iter()
        .filter(|block| block.first().is_some_and(|line| line.starts_with("$ ")))
        .map(|block| transcript(block))
        .collect();
    assert_eq!(transcripts.len(), 2, "the run, and the run under `--fuel`");
    assert!(
        transcripts
            .iter()
            .flatten()
            .any(|(command, _)| command.contains("--fuel")),
        "one transcript stops a run with `--fuel`"
    );
    for commands in &transcripts {
        replay_transcript(&infc_path, &project, commands);
    }

    let [refusal]: [Vec<String>; 1] = texts
        .iter()
        .filter(|block| block.first().is_some_and(|line| !line.starts_with("$ ")))
        .cloned()
        .collect::<Vec<_>>()
        .try_into()
        .expect("one block shows a refusal without its command");
    assert!(prose.contains("Passing 8 instead of 11 ends the run with:"));
    let downlink = "telemetry(3, time, 11, reading, 4)";
    assert_eq!(program.matches(downlink).count(), 1);
    std::fs::write(
        &entry,
        program.replace(downlink, "telemetry(3, time, 8, reading, 4)"),
    )
    .unwrap();
    let output = infs_without_wasmtime(&infc_path, &project, &["run"]);
    let stderr = lines_of(&output.stderr);
    assert!(
        stderr.ends_with(&refusal),
        "a `time_len` of 8 must end the run with the book's lines {refusal:?}, got: {stderr:?}"
    );
    assert_eq!(output.status.code(), Some(1));
}

/// A module of exports for the argument rows: an `i32` pair, an `i32` and an
/// `i64` echoed back, a function returning nothing, and two whose arithmetic
/// traps on the arguments a row passes.
const SPACEWASM_EXPORTS_SRC: &str = "pub fn main() -> i32 {\n    return 0;\n}\n\n\
     pub fn add(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n\n\
     pub fn echo(x: i32) -> i32 {\n    return x;\n}\n\n\
     pub fn wide(x: i64) -> i64 {\n    return x;\n}\n\n\
     pub fn nothing() {\n}\n\n\
     pub fn overflow(x: i32) -> i32 {\n    return x + 1;\n}\n\n\
     pub fn div(a: i32, b: i32) -> i32 {\n    return a / b;\n}\n";

/// A project of [`SPACEWASM_EXPORTS_SRC`] at the `spacewasm` target.
fn exports_project() -> assert_fs::TempDir {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", SPACEWASM_EXPORTS_SRC, SPACEWASM_BUILD_TABLE);
    temp
}

/// `infs run <file> <args>`, over the entry file of `project`.
fn run_entry_file(
    infc_path: &std::path::Path,
    project: &assert_fs::TempDir,
    args: &[&str],
) -> std::process::Output {
    let entry = joined(&["src", "main.inf"]);
    let mut command_line = vec!["run", entry.to_str().unwrap()];
    command_line.extend_from_slice(args);
    infs_without_wasmtime(infc_path, project.path(), &command_line)
}

/// Single-file arguments are read as the invoked export's parameters: an
/// `i32` or `i64` in its signed range or its unsigned one, taken as the bit
/// pattern, a negative one after `--`. The export's value ends stdout, and one
/// returning nothing prints nothing after the announcement.
///
/// Every expected value is one the regressions it guards cannot produce:
/// `4294967295` read as a signed number is refused, and read at the other
/// width prints `4294967295` rather than `-1`.
///
/// Fails if an argument is dropped, reordered or read at the wrong width, or
/// if a unit function prints a value.
#[test]
fn infs_run_reads_arguments_as_the_parameters_of_the_invoked_export() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let project = exports_project();
    let rows: [(&[&str], &str, Option<&str>); 7] = [
        (&["--entry-point", "add", "2", "40"], "add", Some("42")),
        (&["--entry-point", "add", "--", "-50", "8"], "add", Some("-42")),
        (&["--entry-point", "echo", "4294967295"], "echo", Some("-1")),
        (&["--entry-point", "echo", "2147483648"], "echo", Some("-2147483648")),
        (&["--entry-point", "wide", "18446744073709551615"], "wide", Some("-1")),
        (&["--entry-point", "wide", "4294967295"], "wide", Some("4294967295")),
        (&["--entry-point", "nothing"], "nothing", None),
    ];
    for (args, entry, value) in rows {
        let output = run_entry_file(&infc_path, &project, args);
        let stdout = lines_of(&output.stdout);
        assert!(
            output.status.success(),
            "`infs run src/main.inf {}` must succeed, got stdout: {stdout:?}\nstderr: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        let mut tail = vec![interpreter_announcement(entry)];
        tail.extend(value.map(str::to_string));
        assert_eq!(
            stdout[stdout.len() - tail.len()..],
            tail,
            "`infs run src/main.inf {}`",
            args.join(" ")
        );
    }
}

/// An argument the invoked export cannot take is refused before the call,
/// naming the export's parameters and what was written: a count that differs,
/// a value past both ranges of its width, text that is no number — with a
/// pointer at an option written after the first argument — and a name the
/// module exports no function under. Nothing is announced, since nothing runs.
///
/// Fails if a refusal reaches the interpreter, loses its wording, or stops
/// pointing a misplaced option back before the arguments.
#[test]
fn infs_run_refuses_arguments_the_invoked_export_cannot_take() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let project = exports_project();
    let artifact = joined(&["out", "main.wasm"]);
    let rows: [(&[&str], String); 5] = [
        (
            &["--entry-point", "add", "2", "40", "7"],
            "`add` takes 2 arguments (i32, i32), and 3 were given: 2 40 7.".to_string(),
        ),
        (
            &["--entry-point", "echo", "4294967296"],
            "argument 1 for `echo` is 4294967296, which does not fit an i32 (-2147483648 to \
             4294967295; a value above 2147483647 is taken as its unsigned bit pattern)."
                .to_string(),
        ),
        (
            &["--entry-point", "add", "2", "--fuel"],
            "argument 2 for `add` is `--fuel`, which is not a decimal integer; `add` takes (i32, \
             i32). Options go before the first argument: everything from `2` on is passed to \
             `add` unparsed, so move `--fuel` before it."
                .to_string(),
        ),
        (
            &["5"],
            "`main` takes no arguments, and 1 was given: 5.".to_string(),
        ),
        (
            &["--entry-point", "helper"],
            format!(
                "{} exports no function named `helper`. It exports: `main`, `add`, `echo`, \
                 `wide`, `nothing`, `overflow`, `div`. A function is exported when it is declared \
                 `pub` at the top level of the entry file.",
                artifact.display()
            ),
        ),
    ];
    for (args, refusal) in rows {
        let output = run_entry_file(&infc_path, &project, args);
        let stderr = lines_of(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "`infs run src/main.inf {}` must be refused",
            args.join(" ")
        );
        assert_eq!(
            stderr.last().map(String::as_str),
            Some(format!("Error: {refusal}").as_str()),
            "`infs run src/main.inf {}`",
            args.join(" ")
        );
        assert!(
            !lines_of(&output.stdout).iter().any(|line| line.starts_with("Invoking")),
            "a refused argument runs nothing"
        );
    }
}

/// A trap ends the run with exit status 1, its first line naming the export,
/// what went wrong and the interpreter's reason, and a second explaining it:
/// an overflowed `+`, which Inference checks with an `unreachable`, a division
/// by zero, and the one signed division a quotient cannot hold. The call began,
/// so it was announced.
///
/// Fails if a trap exits 0, loses its explanation, or is reported in the
/// interpreter's bare words.
#[test]
fn infs_run_reports_a_trap_with_its_reason_and_explanation() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let project = exports_project();
    let rows: [(&[&str], &str); 3] = [
        (
            &["--entry-point", "overflow", "2147483647"],
            "`overflow` trapped: a runtime check failed (Unreachable).\nInference compiles each \
             of its runtime checks to a WebAssembly `unreachable`, so the interpreter cannot say \
             which one failed: an arithmetic overflow (`+`, `-`, `*` or unary `-` outside \
             `wrapping(...)`), an array index out of bounds, `MIN / -1` at `i8` or `i16`, a \
             failed `assert`, or an out-of-range enum value passed to an exported function.",
        ),
        (
            &["--entry-point", "div", "7", "0"],
            "`div` trapped: division by zero (DivideByZero).\nA `/` or `%` was evaluated with a \
             divisor of 0.",
        ),
        (
            &["--entry-point", "div", "--", "-2147483648", "-1"],
            "`div` trapped: signed division overflow (IntegerOverflow).\nA signed `/` divided the \
             type's minimum by -1, a quotient an `i32` or `i64` cannot hold.",
        ),
    ];
    for (args, report) in rows {
        let output = run_entry_file(&infc_path, &project, args);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "a trap exits with status 1");
        assert!(
            stderr.ends_with(&format!("Error: {report}\n")),
            "`infs run src/main.inf {}` must end:\n{report}\ngot:\n{stderr}",
            args.join(" ")
        );
        assert!(
            lines_of(&output.stdout)
                .last()
                .is_some_and(|line| line.starts_with("Invoking '")),
            "the trapping call was announced and printed no value"
        );
    }
}

/// `panic` logs its `PANIC` line and stops the program, and the trap is
/// reported by what the host recorded rather than as a bare `Host` trap.
///
/// Fails if the host's detail stops reaching the report, or the `PANIC` line
/// stops preceding it.
#[test]
fn infs_run_reports_the_reference_panic_host_stopping_the_program() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        "external fn panic(text: [u8; 4], len: i32, line: i32);\n\
         use { panic } from host::fprime_core;\n\n\
         pub fn main() -> i32 {\n    let text: [u8; 4] = [98, 111, 111, 109];\n    \
         panic(text, 4, 17);\n    return 0;\n}\n",
        SPACEWASM_BUILD_TABLE,
    );
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stderr = lines_of(&output.stderr);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr[stderr.len() - 2..],
        [
            "PANIC boom:17".to_string(),
            "Error: `main` trapped: it called `fprime_core.panic`, which always stops the \
             program; its message is the PANIC line above (Host)."
                .to_string()
        ]
    );
}

/// A program counting to a million after one host call, for the fuel rows.
const SPACEWASM_SPIN_SRC: &str = "external fn message(text: [u8; 5], len: i32);\n\
     use { message } from host::fprime_core;\n\n\
     pub fn main() -> i32 {\n    let hello: [u8; 5] = [104, 101, 108, 108, 111];\n    \
     message(hello, 5);\n    let mut i: i32 = 0;\n    loop i < 1000000 {\n        \
     i = i + 1;\n    }\n    return i;\n}\n";

/// A run that exhausts its `--fuel` budget ends with exit status 1, naming the
/// budget and the flag, and saying the host calls it logged were made — only
/// when it logged any — in project mode and from the entry file alike. Without
/// `--fuel` the same program runs to its end.
///
/// Fails if the budget stops reaching the interpreter on either route, if a
/// count of one is spelled as a plural, or if the host-call clause is missing
/// after a host call or present before one.
#[test]
fn infs_run_stops_a_run_that_exhausts_its_fuel() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", SPACEWASM_SPIN_SRC, SPACEWASM_BUILD_TABLE);
    let advice = "before it returned. Either it never returns or it needs a larger budget: raise \
                  `--fuel`, or leave it out to run without one.";

    let entry = joined(&["src", "main.inf"]);
    let one = format!(
        "Error: `main` ran out of fuel: the SpaceWasm interpreter stopped it after 1 interpreter \
         instruction (`--fuel 1`) {advice}"
    );
    for args in [vec!["run", "--fuel", "1"], vec!["run", entry.to_str().unwrap(), "--fuel", "1"]] {
        let output = infs_without_wasmtime(&infc_path, temp.path(), &args);
        assert_eq!(output.status.code(), Some(1), "`infs {}`", args.join(" "));
        assert_eq!(host_log_lines(&output.stderr), Vec::<String>::new());
        assert_eq!(
            lines_of(&output.stderr).last(),
            Some(&one),
            "`infs {}`",
            args.join(" ")
        );
        assert_eq!(
            lines_of(&output.stdout).last().map(String::as_str),
            Some("Invoking 'main' with the SpaceWasm interpreter (spacewasm 0.7.1, fuel 1)..."),
            "`infs {}`",
            args.join(" ")
        );
    }

    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run", "--fuel", "1000"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(host_log_lines(&output.stderr), ["MESSAGE hello"]);
    assert_eq!(
        lines_of(&output.stderr).last().map(String::as_str),
        Some(
            format!(
                "Error: `main` ran out of fuel: the SpaceWasm interpreter stopped it after 1000 \
                 interpreter instructions (`--fuel 1000`) {advice} The host calls logged above \
                 had already been made."
            )
            .as_str()
        )
    );
    assert_eq!(
        lines_of(&output.stdout).last().map(String::as_str),
        Some("Invoking 'main' with the SpaceWasm interpreter (spacewasm 0.7.1, fuel 1000)...")
    );

    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    assert!(output.status.success(), "with no budget the loop runs to its end");
    assert_eq!(lines_of(&output.stdout).last().map(String::as_str), Some("1000000"));
}

/// `--fuel` on a build that runs under wasmtime is refused after the target is
/// resolved and before anything else — the wasmtime probe and the build
/// included — in the words of the scope the build came from: a `wasm32`
/// project, a file inside one, and a file outside any project.
///
/// `wasmtime` is absent from PATH, which is what tells the orders apart: a
/// refusal behind the probe reads `wasmtime not found`, and one behind the
/// build leaves an `out/`.
///
/// Fails if the refusal is dropped, moved behind the probe or the build, or
/// tells a file outside any project to edit a manifest.
#[test]
fn fuel_on_a_build_wasmtime_runs_is_refused_before_anything_is_built() {
    let project_text = "Error: `--fuel` applies only to a `spacewasm` build, and this project \
                        builds at the `wasm32` target, which `infs run` executes under wasmtime \
                        without an instruction budget. Remove `--fuel`, or set `target = \
                        \"spacewasm\"` under `[build]` in Inference.toml to run the program \
                        under the SpaceWasm interpreter, which counts its instructions.";
    let project = assert_fs::TempDir::new().unwrap();
    scaffold_project(&project, "demo", PROJECT_MAIN_SRC);
    let entry = joined(&["src", "main.inf"]);
    let loose = assert_fs::TempDir::new().unwrap();
    loose.child("sensor.inf").write_str(PROJECT_MAIN_SRC).unwrap();
    let loose_text = "Error: `--fuel` applies only to a `spacewasm` build, and sensor.inf is \
                      outside any project, so it builds at the default `wasm32` target, which \
                      `infs run` executes under wasmtime without an instruction budget. Remove \
                      `--fuel`.";

    let rows: [(&assert_fs::TempDir, Vec<&str>, &str); 3] = [
        (&project, vec!["run", "--fuel", "5"], project_text),
        (&project, vec!["run", "--fuel", "5", entry.to_str().unwrap()], project_text),
        (&loose, vec!["run", "sensor.inf", "--fuel", "5"], loose_text),
    ];
    for (dir, args, refusal) in rows {
        let output = Command::new(assert_cmd::cargo::cargo_bin!("infs"))
            .env("PATH", path_without_tools())
            .env_remove("INFC_PATH")
            .current_dir(dir.path())
            .args(&args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "`infs {}`", args.join(" "));
        assert_eq!(
            stderr.trim_end(),
            refusal,
            "`infs {}` must be refused before the probe and the build",
            args.join(" ")
        );
        assert!(
            !dir.child("out").path().exists(),
            "`infs {}` must build nothing",
            args.join(" ")
        );
    }
}

/// `--fuel 0` is refused by the argument parser, with the spelling of "no
/// budget", before any project is looked for.
#[test]
fn a_fuel_budget_of_zero_is_refused_with_the_spelling_of_no_budget() {
    let temp = assert_fs::TempDir::new().unwrap();
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.current_dir(temp.path()).args(["run", "--fuel", "0"]);
    cmd.assert().code(2).stderr(predicate::str::contains(
        "invalid value '0' for '--fuel <N>': `--fuel` must be at least 1; omit it to run without \
         a budget",
    ));
}

/// Imports the reference hosts do not provide as declared are refused after
/// the build and before anything is decoded or run: an unknown name, a
/// reference name at another signature — each with what is wrong, the
/// declaration that would match, the note on WebAssembly signatures and the
/// reference table — and a reference field under the other module name.
///
/// The artifact is asserted to exist, since the refusal reads it, and no
/// announcement to have been printed. The book's chapter is read too, so
/// renaming the section the refusal names reds this test.
///
/// Fails if an unsupported import reaches the interpreter, or if any part of
/// the refusal drifts.
#[test]
fn infs_run_refuses_imports_the_reference_hosts_do_not_provide() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        "external fn beep();\nexternal fn message(text: [u8; 5]);\n\
         use { beep, message } from host::fprime_core;\n\n\
         pub fn main() -> i32 {\n    beep();\n    let text: [u8; 5] = [1, 2, 3, 4, 5];\n    \
         message(text);\n    return 0;\n}\n",
        SPACEWASM_BUILD_TABLE,
    );
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let expected = format!(
        "Error: `infs run` cannot execute this program: {} imports 2 functions that `infs run` \
         does not provide as declared.\n  fprime_core.beep\n    not a host function `infs run` \
         provides\n  fprime_core.message\n    this program declares  (i32)\n    the host \
         provides      (ptr: i32, len: i32)\n    a declaration that matches: external fn \
         message(text: [u8; N], len: i32);   (N: your buffer's length)\nSignatures are \
         WebAssembly's: an array or struct argument is passed as its address, and every integer \
         narrower than 64 bits and every `bool` travels as one i32, so `text: [u8; 5]` is `i32` \
         here.\nA `spacewasm` build runs with the F Prime reference hosts of spacewasm_std, the \
         reference embedder in NASA's spacewasm repository, and with no others:\n  \
         fprime_core.panic(addr: i32, len: i32, line: i32)\n  fprime_core.rsleep(ticks: i64)\n  \
         fprime_core.command(opcode: i32, arg: i32) -> i32\n  fprime_core.message(ptr: i32, len: \
         i32)\n  fprime_core.telemetry(id: i32, time_ptr: i32, time_len: i32, value_ptr: i32, \
         value_len: i32) -> i32\n  env.clock_ms() -> i64\nNothing was executed. Change each \
         declaration to match, or run the program from an embedder that supplies these \
         functions. See the book's Compilation Targets chapter (\"Running a SpaceWasm build\").\n",
        joined(&["out", "main.wasm"]).display()
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr.ends_with(&expected),
        "the refusal must read exactly:\n{expected}\ngot:\n{stderr}"
    );
    assert!(
        temp.child("out").child("main.wasm").path().is_file(),
        "the refusal is decided from the artifact, so the build must have happened"
    );
    assert!(
        !lines_of(&output.stdout).iter().any(|line| line.starts_with("Invoking")),
        "nothing may be executed"
    );

    temp.child("src")
        .child("main.inf")
        .write_str(
            "external fn clock_ms() -> i64;\nuse { clock_ms } from host::fprime_core;\n\n\
             pub fn main() -> i32 {\n    let now: i64 = clock_ms();\n    return 0;\n}\n",
        )
        .unwrap();
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        stderr.contains(
            "imports 1 function that `infs run` does not provide as declared.\n  \
             fprime_core.clock_ms\n    not a host function `infs run` provides; `clock_ms` is \
             provided under `env`: use { clock_ms } from host::env;\n"
        ),
        "a reference field under the other module names the module it is under, got:\n{stderr}"
    );
    assert!(
        stderr.ends_with(
            "Nothing was executed. Change the declaration to match, or run the program from an \
             embedder that supplies it. See the book's Compilation Targets chapter (\"Running a \
             SpaceWasm build\").\n"
        ),
        "one import is named in the singular, got:\n{stderr}"
    );

    let chapter = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("book")
            .join("src")
            .join("compilation_targets.md"),
    )
    .expect("the book chapter must be readable");
    for heading in ["# Compilation Targets", "#### Running a SpaceWasm build"] {
        assert!(
            chapter.lines().any(|line| line == heading),
            "the refusal names `{heading}`, so the book must still carry it as a heading"
        );
    }
}

/// `[memory] pages` reaches the module the interpreter loads: a host handed a
/// buffer past the end of memory names the memory's size, which is one page by
/// default and four when the manifest asks for four.
///
/// Fails if the table is dropped on the way to the interpreter, or if a host's
/// out-of-bounds detail stops naming the size of the memory it read.
#[test]
fn infs_run_loads_the_memory_the_manifest_declares() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let source = "external fn message(text: [u8; 5], len: i32);\n\
                  use { message } from host::fprime_core;\n\n\
                  pub fn main() -> i32 {\n    let hello: [u8; 5] = [104, 101, 108, 108, 111];\n    \
                  message(hello, 300000);\n    return 0;\n}\n";
    for (memory, bytes) in [("", 65_536), ("\n[memory]\npages = 4\n", 262_144)] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            source,
            &format!("{SPACEWASM_BUILD_TABLE}{memory}"),
        );
        let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
        let stderr = lines_of(&output.stderr);
        let [report, explanation] = &stderr[stderr.len() - 2..] else {
            panic!("the run must end in a two-line report, got: {stderr:?}");
        };
        assert!(
            report.starts_with(
                "Error: `main` trapped: `fprime_core.message` was given 300000 bytes at address "
            ) && report.ends_with(&format!(
                ", outside the module's {bytes}-byte linear memory (Host)."
            )),
            "`{memory}` must load a {bytes}-byte memory, got: {report}"
        );
        assert_eq!(
            explanation,
            "The host reads `len` bytes from the address it is given; check the length you pass \
             with the array."
        );
    }
}

/// With `[build.wasm-opt]`, the interpreter runs the bytes the optimizer
/// wrote, and asks its import question of them: the fake optimizer replaces a
/// program that returns 42 and imports an unsupported host with one that
/// imports nothing and returns 0, so the run prints 0 — and the same project
/// run with `--no-wasm-opt` is refused for the import instead.
///
/// Fails if the interpreter loads the compiler's artifact rather than the
/// optimized one, or checks the imports of the wrong bytes.
#[test]
fn infs_run_executes_the_bytes_the_optimizer_wrote() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        "external fn beep();\nuse { beep } from host::env;\n\n\
         pub fn main() -> i32 {\n    return 42;\n}\n",
        &format!("{SPACEWASM_BUILD_TABLE}\n[build.wasm-opt]\nlevel = \"z\"\n"),
    );
    let run = |args: &[&str]| {
        Command::new(assert_cmd::cargo::cargo_bin!("infs"))
            .env("INFC_PATH", &infc_path)
            .env("PATH", path_without_tools())
            .env("WASM_OPT_PATH", fake_wasm_opt_binary())
            .env("FAKE_WASM_OPT_NO_IMPORTS", "1")
            .current_dir(temp.path())
            .args(args)
            .output()
            .unwrap()
    };

    let optimized = run(&["run"]);
    let stdout = lines_of(&optimized.stdout);
    assert!(
        optimized.status.success(),
        "the optimized bytes import nothing and run, got stdout: {stdout:?}\nstderr: {}",
        String::from_utf8_lossy(&optimized.stderr)
    );
    assert_eq!(
        stdout[stdout.len() - 2..],
        [interpreter_announcement("main"), "0".to_string()],
        "the value is the optimizer's module's, not the compiler's 42"
    );

    let unoptimized = run(&["run", "--no-wasm-opt"]);
    let stderr = String::from_utf8_lossy(&unoptimized.stderr).into_owned();
    assert_eq!(unoptimized.status.code(), Some(1));
    assert!(
        stderr.contains(
            "imports 1 function that `infs run` does not provide as declared.\n  env.beep\n    \
             not a host function `infs run` provides\n"
        ),
        "the compiler's bytes import `env.beep`, got:\n{stderr}"
    );
}

/// Project mode passes `main` no arguments, and on the interpreter a `main`
/// that takes any is refused before it is called, naming what it takes and the
/// single-file command that passes it — a parameter it declares, and the
/// hidden result address of an array return alike.
///
/// Fails if project mode calls such a `main` with nothing, or with arguments
/// of its own, or stops counting the compiled parameters.
#[test]
fn project_run_on_the_interpreter_refuses_a_main_that_takes_arguments() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    for (shape, source) in [
        ("an i32 parameter", MAIN_WITH_A_PARAMETER_SRC),
        ("an array result", MAIN_RETURNING_AN_ARRAY_SRC),
    ] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", source, SPACEWASM_BUILD_TABLE);
        let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
        assert_eq!(output.status.code(), Some(1), "a `main` with {shape}");
        assert_eq!(
            lines_of(&output.stderr).last().map(String::as_str),
            Some(
                format!(
                    "Error: `main` takes 1 argument (i32), and project mode passes none. Run the \
                     entry file with its arguments after the path: `infs run {} <i32>`.",
                    joined(&["src", "main.inf"]).display()
                )
                .as_str()
            ),
            "a `main` with {shape}"
        );
        assert!(
            !lines_of(&output.stdout).iter().any(|line| line.starts_with("Invoking")),
            "a `main` with {shape} must not be called"
        );
    }
}

/// A conformant module nesting deeper than the reference embedder's 64
/// control frames is refused on load, naming the nesting, the function, the
/// reference configuration `infs run` loads at, and the const generic an
/// embedder would raise, after the build's own warning about the same module.
///
/// The depth is the compiler's to decide, so it is read off the build's
/// warning rather than written here; what this pins is that the two agree and
/// that the refusal follows the warning it points at.
///
/// Fails if the module reaches the interpreter's decoder unexplained, if the
/// refusal and the warning disagree, or if the refusal precedes the warning.
#[test]
fn a_module_over_the_reference_configuration_is_refused_naming_the_limit() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let mut body = String::from("    r = r + 1;\n");
    for level in (0..70).rev() {
        body = format!("    if r > {level} {{\n{body}    }}\n");
    }
    let source =
        format!("pub fn main() -> i32 {{\n    let mut r: i32 = 100;\n{body}    return r;\n}}\n");
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", &source, SPACEWASM_BUILD_TABLE);
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stderr = lines_of(&output.stderr);
    assert_eq!(output.status.code(), Some(1));

    let warning = stderr
        .iter()
        .position(|line| line.starts_with("warning: spacewasm: control nesting "))
        .unwrap_or_else(|| panic!("the build must warn about the nesting, got: {stderr:?}"));
    let depth: u32 = stderr[warning]
        .trim_start_matches("warning: spacewasm: control nesting ")
        .split(' ')
        .next()
        .and_then(|depth| depth.parse().ok())
        .expect("the warning opens with the depth");
    assert!(depth > 64, "the program must nest past the reference bound, got {depth}");
    assert_eq!(
        stderr[stderr.len() - 2..],
        [
            format!(
                "Error: `infs run` cannot load {}: its control nesting of {depth} frames (in \
                 `main`) exceeds the 64 that `infs run` gives the SpaceWasm interpreter.",
                joined(&["out", "main.wasm"]).display()
            ),
            format!(
                "`infs run` loads every module at the spacewasm_std reference configuration (64 \
                 control frames, 256 operand-stack values, 256 IR code pages), and the build \
                 warned above that this module needs more. The module is conformant, and an \
                 embedder built with MAX_CONTROL_FRAMES >= {depth} loads it; to run it here, \
                 flatten the nesting in the functions that warning names."
            ),
        ]
    );
    assert!(warning < stderr.len() - 2, "the warning precedes the refusal");
}

/// `infs run` gives the interpreter the reference embedder's 1,024 words of
/// value stack: a chain of four calls whose frames hold 300 locals each needs
/// more, and traps, although it fits the 65,536 words the test tier runs with.
///
/// Fails if the run is given any stack but the reference one — the test tier's
/// among them, under which this chain returns.
#[test]
fn the_interpreter_runs_with_the_reference_embedders_stack() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let function = |name: &str, callee: Option<&str>| {
        let locals = (0..300)
            .map(|index| format!("    let v{index}: i32 = {index};\n"))
            .collect::<Vec<_>>()
            .concat();
        let call = callee.map(|callee| format!(" + {callee}()")).unwrap_or_default();
        format!("fn {name}() -> i32 {{\n{locals}    return v0 + v299{call};\n}}\n\n")
    };
    let source = format!(
        "pub fn main() -> i32 {{\n    return first();\n}}\n\n{}{}{}{}",
        function("first", Some("second")),
        function("second", Some("third")),
        function("third", Some("fourth")),
        function("fourth", None),
    );
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", &source, SPACEWASM_BUILD_TABLE);
    let output = infs_without_wasmtime(&infc_path, temp.path(), &["run"]);
    let stderr = lines_of(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "got stderr: {stderr:?}");
    assert_eq!(
        stderr[stderr.len() - 2..],
        [
            "Error: `main` trapped: the interpreter's call stack is full (StackOverflow)."
                .to_string(),
            "`infs run` gives the interpreter 1024 words of call stack, as spacewasm_std does, \
             and this call chain's frames need more. Recursion is refused at compile time \
             (A035), so a deep chain of large frames is the cause."
                .to_string(),
        ]
    );
}

// ---------------------------------------------------------------------------
// [host-imports]: forwarding, validation, and `infs run` on an artifact that
// imports functions
//
// The allowlist reaches `infc` from every route that spawns it, as one argv
// token, and only to a compiler that can honor it. A malformed table fails every
// command that loads the manifest, and a `[wasm-dependencies]` key under the
// reserved `host` segment is refused before a compiler is asked to build.
// `infs run` builds a `wasm32` program that binds host imports and then refuses
// to execute it: wasmtime runs it with no host function registered. When every
// import is an F´ reference host at its reference signature, the refusal names
// the `spacewasm` target, whose route provides them.
// ---------------------------------------------------------------------------

/// `src/main.inf` binding three host imports from two modules, in the F´
/// flight-software vocabulary and at the signatures the F´ reference embedder
/// registers: a telemetry downlink and a command dispatcher from `fprime_core`,
/// and a clock from `env`. `clock_ms` is bound and never called, which ships
/// its import all the same.
const PROJECT_MAIN_HOST_SRC: &str = "external fn telemetry(id: i32, mut time: [u8; 11], \
     time_len: i32, value: [u8; 4], value_len: i32) -> i32;\n\
     external fn command(opcode: i32, arg: i32) -> i32;\n\
     use { telemetry, command } from host::fprime_core;\n\
     external fn clock_ms() -> i64;\n\
     use { clock_ms } from host::env;\n\n\
     pub fn main() -> i32 {\n    let id: i32 = command(1, 0);\n    \
     let mut time: [u8; 11] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];\n    \
     let value: [u8; 4] = [21, 0, 0, 0];\n    \
     return telemetry(id, time, 11, value, 4);\n}\n";

/// A `[host-imports]` table admitting all three of those, written out of sorted
/// order in both directions — modules and the fields of one — so a forward that
/// kept the manifest's order is told apart from one that sorts.
const HOST_IMPORTS_TABLE: &str =
    "[host-imports]\nfprime_core = [\"telemetry\", \"command\"]\nenv = [\"clock_ms\"]\n";

/// The one argv token [`HOST_IMPORTS_TABLE`] is forwarded as.
#[cfg(unix)]
const HOST_IMPORTS_TOKEN: &str =
    "--host-imports=env.clock_ms,fprime_core.command,fprime_core.telemetry";

/// The echo [`HOST_IMPORTS_TABLE`] prints, in the token's order.
const HOST_IMPORTS_ECHO: &str =
    "host-imports allowlist: env.clock_ms, fprime_core.command, fprime_core.telemetry";

/// The four routes that spawn `infc` on behalf of a project: the command, and
/// the source file a single-file route names.
#[cfg(unix)]
fn project_routes() -> [(&'static str, Option<std::path::PathBuf>); 4] {
    let entry = joined(&["src", "main.inf"]);
    [
        ("build", None),
        ("build", Some(entry.clone())),
        ("run", None),
        ("run", Some(entry)),
    ]
}

/// How many lines of `stdout` are exactly `line`.
#[cfg(unix)]
fn count_lines(stdout: &str, line: &str) -> usize {
    stdout.lines().filter(|entry| entry.trim() == line).count()
}

/// What one route put on the wire, and what it printed.
#[cfg(unix)]
struct Forwarded {
    /// Every argv entry of the compile invocation, in order.
    argv: Vec<String>,
    /// Every handshake probe, in order.
    probes: Vec<String>,
    stdout: String,
}

#[cfg(unix)]
impl Forwarded {
    /// The argv entries that carry the host-import flag, in either spelling —
    /// the fused token or a bare flag a split value would follow.
    fn host_import_entries(&self) -> Vec<&str> {
        self.argv
            .iter()
            .map(String::as_str)
            .filter(|entry| entry.starts_with("--host-imports"))
            .collect()
    }
}

/// Runs `infs <command> [source]` over a fresh project whose manifest carries
/// `manifest_extra`, through a logging stub that reports `commit` and ABI minor
/// `abi_minor`, and returns the output alongside the two logs.
///
/// The stub compiles nothing, so the outcome is not asserted here: a `build`
/// succeeds and a `run` stops at its missing-artifact guard, and a caller that
/// expects a refusal asserts that instead.
#[cfg(unix)]
fn forward_through_stub(
    command: &str,
    source: Option<&std::path::Path>,
    manifest_extra: &str,
    commit: &str,
    abi_minor: u32,
) -> (std::process::Output, Forwarded) {
    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_HOST_SRC, manifest_extra);
    let argv_log = temp.child("argv.log");
    let probe_log = temp.child("probe.log");
    let stub = write_infc_stub_reporting(
        &temp,
        "infc_stub",
        argv_log.path(),
        Some(probe_log.path()),
        commit,
        abi_minor,
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &stub)
        .current_dir(temp.path())
        .arg(command);
    if let Some(source) = source {
        cmd.arg(source);
    }
    let output = cmd.output().expect("infs must run");
    let forwarded = Forwarded {
        argv: std::fs::read_to_string(argv_log.path())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect(),
        probes: logged_probes(probe_log.path()),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
    };
    (output, forwarded)
}

/// The three policies reach `infc` from every route in the one spelling it
/// accepts: a listed table as *one* token, sorted and comma-joined with no spaces;
/// a declared-empty table as exactly `--host-imports=`; no table as nothing at
/// all. Each is echoed to stdout in the token's order — `empty (no host function
/// admitted)` for the empty policy, never a `none` that reads as no policy —
/// except the absent one, which prints nothing.
///
/// One token rather than two because `infc` declares the flag `require_equals`
/// and refuses `--host-imports env.clock_ms` as two entries — the opposite of
/// `--wasm-features`, which travels as two. A forward copied from that
/// neighbour would put a bare `--host-imports` on the wire, which the
/// entries-carrying-the-flag assertion below reports as a second entry.
///
/// Every route is driven because each spawns `infc` from its own call site, and
/// a project is only as policed as its least-equipped route: `infs run
/// src/main.inf` skipping the table would overwrite the artifact `infs build`
/// policed with one nothing policed.
#[cfg(unix)]
#[test]
fn every_route_forwards_the_host_import_policy_as_one_token() {
    let minor = inference_compiler_interface::COMPILER_ABI_MINOR;
    for (command, source) in project_routes() {
        if command == "run" && !require_wasmtime() {
            continue;
        }
        let route = format!("`infs {command}` {source:?}");

        let (_, listed) = forward_through_stub(
            command,
            source.as_deref(),
            HOST_IMPORTS_TABLE,
            "nope",
            minor,
        );
        assert_eq!(
            listed.host_import_entries(),
            [HOST_IMPORTS_TOKEN],
            "{route} must forward the table as one sorted token, got argv: {:?}",
            listed.argv
        );
        assert_eq!(
            count_lines(&listed.stdout, HOST_IMPORTS_ECHO),
            1,
            "{route} must echo the allowlist once, in the token's order, got:\n{}",
            listed.stdout
        );

        let (_, empty) = forward_through_stub(
            command,
            source.as_deref(),
            "[host-imports]\n",
            "nope",
            minor,
        );
        assert_eq!(
            empty.host_import_entries(),
            ["--host-imports="],
            "{route} must forward the declared-empty table as the empty policy, got \
             argv: {:?}",
            empty.argv
        );
        assert_eq!(
            count_lines(
                &empty.stdout,
                "host-imports allowlist: empty (no host function admitted)"
            ),
            1,
            "{route} must echo the empty policy as what it admits, got:\n{}",
            empty.stdout
        );

        let (_, absent) = forward_through_stub(command, source.as_deref(), "", "nope", minor);
        assert!(
            absent.host_import_entries().is_empty(),
            "{route} with no table must forward no policy, got argv: {:?}",
            absent.argv
        );
        assert!(
            !absent.argv.is_empty(),
            "{route} must still have spawned the compiler, or the absence above is vacuous"
        );
        assert!(
            !absent.stdout.contains("host-imports allowlist"),
            "{route} with no table must echo nothing, got:\n{}",
            absent.stdout
        );
    }
}

/// An `infc` older than the flag is refused with remediation, on every route,
/// before the compiler is asked to build anything: the refusal names the flag,
/// the minor, the remedy, what removing the table would cost instead, and what
/// dropping the flag would cost.
///
/// The consequence clause is the part a reader cannot reconstruct. Told only
/// that the compiler is too old, the obvious response is to delete the table —
/// or to wish `infs` had quietly built without it — and a build without it is
/// byte for byte the build the table exists to police.
///
/// The probes are asserted to have run and the build argv to be empty, so the
/// refusal is shown to be the gate's and not something that stopped the route
/// earlier. The same compiler with no table is the control: every route still
/// asks it to build, with no policy on the wire, and both build routes succeed,
/// so the refusal is shown to answer the table, not the compiler's minor.
#[cfg(unix)]
#[test]
fn an_infc_predating_the_allowlist_is_refused_on_every_route() {
    for (command, source) in project_routes() {
        if command == "run" && !require_wasmtime() {
            continue;
        }
        let route = format!("`infs {command}` {source:?}");
        for table in [HOST_IMPORTS_TABLE, "[host-imports]\n"] {
            let (output, forwarded) =
                forward_through_stub(command, source.as_deref(), table, "nope", 7);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{route} must refuse a minor-7 infc, got stderr:\n{stderr}"
            );
            assert!(
                stderr.contains(
                    "the resolved infc does not support `--host-imports` (requires infc ABI ≥ \
                     1.8); update the toolchain. Removing `[host-imports]` from "
                ) && stderr.contains(
                    "Inference.toml also lets the build run, but with no host-import policy \
                     at all. The build is refused rather than run without the flag: an older \
                     infc would admit every host import the program binds, and nothing in the \
                     artifact would show that the table was never applied."
                ),
                "{route} must carry the gated refusal with its consequence, got:\n{stderr}"
            );
            assert!(
                forwarded.argv.is_empty(),
                "{route} must not ask the compiler to build, got argv: {:?}",
                forwarded.argv
            );
            assert_eq!(
                forwarded.probes,
                ["--commit-hash", "--abi-version"],
                "{route} must have run the handshake that refused it"
            );
        }

        let (output, absent) = forward_through_stub(command, source.as_deref(), "", "nope", 7);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("does not support `--host-imports`"),
            "{route} with no table must not be gated on the flag, got:\n{stderr}"
        );
        assert!(
            !absent.argv.is_empty(),
            "{route} with no table must still ask a minor-7 infc to build, got stderr:\n{stderr}"
        );
        assert!(
            absent.host_import_entries().is_empty(),
            "{route} with no table must forward no policy, got argv: {:?}",
            absent.argv
        );
        if command == "build" {
            assert!(
                output.status.success(),
                "{route} with no table must build against a minor-7 infc, got stderr:\n{stderr}"
            );
        }
    }
}

/// The two ways past the gate: a compiler reporting minor 8, and one reporting
/// minor 7 whose commit matches this `infs` — the short-circuit every other
/// predicate honors, which must answer without the ABI probe at all.
///
/// The commit row holds the minor below the gate deliberately: with a
/// passing minor a forwarded flag would not show which of the two let it
/// through.
#[cfg(unix)]
#[test]
fn the_allowlist_gate_opens_at_minor_eight_or_on_a_matching_commit() {
    let (output, at_eight) = forward_through_stub("build", None, HOST_IMPORTS_TABLE, "nope", 8);
    assert!(
        output.status.success(),
        "a minor-8 infc must be sent the flag"
    );
    assert_eq!(at_eight.host_import_entries(), [HOST_IMPORTS_TOKEN]);
    assert_eq!(at_eight.probes, ["--commit-hash", "--abi-version"]);

    let commit = env!("INFS_GIT_COMMIT");
    if commit == "unknown" {
        eprintln!(
            "note: skipping the commit-match row, this infs was built outside a git \
             checkout and has no commit to match"
        );
        return;
    }
    let (output, matched) = forward_through_stub("build", None, HOST_IMPORTS_TABLE, commit, 7);
    assert!(
        output.status.success(),
        "a same-build infc must be sent the flag whatever minor it reports, got stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(matched.host_import_entries(), [HOST_IMPORTS_TOKEN]);
    assert_eq!(
        matched.probes,
        ["--commit-hash"],
        "a matching commit answers the handshake without the ABI probe"
    );
}

/// `infs run` builds a `wasm32` program that binds host imports, then refuses to
/// execute it: wasmtime runs it with no host function registered, so handing it
/// the artifact would fail on an unknown import, in words that read as a broken
/// build. Every import here is an F´ reference host at its reference signature,
/// so the refusal names the target whose route provides them.
///
/// The whole diagnosis is pinned — the target, the count, one `module.field`
/// line per import sorted by module and then field, the policy, the target to
/// switch to, where else the program runs, and the book's chapter and section.
/// The book itself is read too, so renaming the chapter or the section the
/// refusal names reds this test rather than leaving the refusal pointing at a
/// heading that is gone. `out/main.wasm` is asserted to exist, because the
/// refusal is decided from the artifact and so must follow the build rather
/// than precede it; and wasmtime is asserted never to have been invoked.
#[test]
fn infs_run_refuses_a_project_whose_artifact_imports_host_functions() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROJECT_MAIN_HOST_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    let assert = cmd.assert().code(1);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();

    let expected = format!(
        "`infs run` cannot execute this program at the `wasm32` target: {} imports 3 \
         functions that its embedder must supply.\n  env.clock_ms\n  fprime_core.command\n  \
         fprime_core.telemetry\nA `wasm32` build runs under wasmtime, where `infs run` \
         registers no host functions. All three are F Prime reference hosts, which `infs run` \
         provides to a `spacewasm` build: set `target = \"spacewasm\"` under `[build]` in \
         Inference.toml and run it again to execute the program under the SpaceWasm \
         interpreter. Otherwise, run it from the embedder that supplies them. See the book's \
         External Functions and WASM Linking chapter (\"Running a program that binds host \
         imports\").",
        joined(&["out", "main.wasm"]).display()
    );
    assert!(
        stderr.contains(&expected),
        "the refusal must read exactly:\n{expected}\ngot:\n{stderr}"
    );
    assert!(
        temp.child("out").child("main.wasm").path().is_file(),
        "the refusal is decided from the artifact, so the build must have happened"
    );
    assert!(
        !stdout.contains("Invoking 'main'"),
        "wasmtime must never be invoked on the refused artifact, got:\n{stdout}"
    );

    let chapter_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("book")
        .join("src")
        .join("external-functions-and-wasm-linking.md");
    let chapter = std::fs::read_to_string(&chapter_path)
        .unwrap_or_else(|err| panic!("the book chapter must be readable: {err}"));
    for heading in [
        "# External Functions and WASM Linking",
        "### Running a program that binds host imports",
    ] {
        assert!(
            chapter.lines().any(|line| line == heading),
            "the refusal names `{heading}`, so the book must still carry it as a heading"
        );
    }
}

/// A `wasm32` project whose manifest sets `mode = "proof"` and a
/// `wasm-features` list, both of which the `spacewasm` target refuses, is told
/// to remove them as well as to set the target, from project mode and from a
/// file inside the project alike, which reads the same manifest. `infs run`
/// builds in compile mode whatever `[build] mode` says, so the program builds
/// and is refused for its imports.
///
/// Fails if the remedy promises a run that loading the edited manifest would
/// refuse, or if either route stops handing the refusal the manifest it built
/// with.
#[test]
fn infs_run_tells_a_project_to_remove_the_keys_the_spacewasm_target_refuses() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        "[build]\nmode = \"proof\"\nwasm-features = [\"bulk-memory\"]\n",
    );
    let remedy = "All three are F Prime reference hosts, which `infs run` provides to a \
                  `spacewasm` build: set `target = \"spacewasm\"` under `[build]` in \
                  Inference.toml, remove `mode = \"proof\"` and `wasm-features`, which that \
                  target refuses, and run it again to execute the program under the SpaceWasm \
                  interpreter.";
    let entry = joined(&["src", "main.inf"]);
    for args in [vec!["run"], vec!["run", entry.to_str().unwrap()]] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .args(&args);
        let assert = cmd.assert().code(1);
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(
            stderr.contains(remedy),
            "`infs {}` must read:\n{remedy}\ngot:\n{stderr}",
            args.join(" ")
        );
    }
}

/// A host import outside the F´ reference set, or a reference host at another
/// signature, is refused with no target to switch to, since the `spacewasm`
/// route would refuse it too: the policy, and only where the program runs.
///
/// Fails if the choice between the two refusals reads names and not
/// signatures, or offers the `spacewasm` target to a program it cannot run.
#[test]
fn infs_run_refuses_host_imports_outside_the_reference_set_with_no_target_to_switch_to() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    for (source, listed) in [
        (
            "external fn beep();\nexternal fn clock_ms() -> i64;\n\
             use { beep, clock_ms } from host::env;\n\n\
             pub fn main() -> i32 {\n    return 0;\n}\n",
            "imports 2 functions that its embedder must supply.\n  env.beep\n  env.clock_ms\n",
        ),
        (
            "external fn clock_ms() -> i32;\nuse { clock_ms } from host::env;\n\n\
             pub fn main() -> i32 {\n    return 0;\n}\n",
            "imports 1 function that its embedder must supply.\n  env.clock_ms\n",
        ),
    ] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project(&temp, "demo", source);
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        let assert = cmd.assert().code(1);
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(stderr.contains(listed), "got:\n{stderr}");
        assert!(
            stderr.contains(
                "A `wasm32` build runs under wasmtime, and `infs run` registers no host \
                 functions there — not even the WASI functions the wasmtime CLI provides on its \
                 own — so it executes no `wasm32` artifact that imports a function. `infs run` \
                 provides host functions only to a `spacewasm` build, and only the F Prime \
                 reference set at its reference signatures,"
            ),
            "got:\n{stderr}"
        );
        assert!(!stderr.contains("set `target"), "no target is offered, got:\n{stderr}");
    }
}

/// The same refusal on the single-file path, naming the artifact that path
/// writes — `out/<stem>.wasm` — and in the singular for a program binding one
/// host import, so every agreement in the sentence is exercised. The file is
/// outside any project, so it has no manifest to name a target in, and the
/// refusal says how to make one first. Single-file `run` refuses from its own
/// call site, so it is asserted on its own that wasmtime never ran: a refusal
/// printed after an attempt to execute would read the same.
#[test]
fn infs_run_refuses_a_single_file_whose_artifact_imports_a_host_function() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    temp.child("sensor.inf")
        .write_str(
            "external fn clock_ms() -> i64;\nuse { clock_ms } from host::env;\n\n\
             pub fn main() -> i32 {\n    return 0;\n}\n",
        )
        .unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg("sensor.inf");
    let assert = cmd.assert().code(1);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();

    let expected = format!(
        "`infs run` cannot execute this program at the `wasm32` target: {} imports 1 function \
         that its embedder must supply.\n  env.clock_ms\nA `wasm32` build runs under wasmtime, \
         where `infs run` registers no host functions. `env.clock_ms` is an F Prime reference \
         host, which `infs run` provides to a `spacewasm` build. This file is not inside a \
         project, so it builds at the default `wasm32` target: run `infs init` in its \
         directory, set `target = \"spacewasm\"` under `[build]` in the Inference.toml it \
         writes, and run it again. Otherwise, run it from the embedder that supplies it. See \
         the book's External Functions and WASM Linking chapter (\"Running a program that \
         binds host imports\").",
        joined(&["out", "sensor.wasm"]).display()
    );
    assert!(
        stderr.contains(&expected),
        "the refusal must read exactly:\n{expected}\ngot:\n{stderr}"
    );
    assert!(
        temp.child("out").child("sensor.wasm").path().is_file(),
        "the refusal is decided from the artifact, so the build must have happened"
    );
    assert!(
        !stdout.contains("Invoking 'main'"),
        "wasmtime must never be invoked on the refused artifact, got:\n{stdout}"
    );
}

/// Optimized bytes importing a function the compiler's module did not import
/// are refused before they land, and the original `out/main.wasm` is left
/// exactly as `infc` wrote it.
///
/// The allowlist was asked about the imports `infc` emitted, so an import the
/// optimizer added is one no policy admitted, and the step refuses it rather
/// than report it. The program binds three host imports, and the fake optimizer
/// replaces its module with one importing only `env.f`: the set lost three
/// imports and gained one, and the refusal names the gain alone, since the
/// losses are what an optimizer may do.
///
/// The original is compared byte for byte against a `--no-wasm-opt` build of
/// the same project, since the refused module is valid too and a validity check
/// could not tell the two apart. `infs run` builds before it runs, so under the
/// same optimizer it is refused by the same step, before wasmtime and before the
/// import question it would otherwise have asked of `env.f`, and it too leaves
/// the original in place.
#[test]
fn an_optimizer_output_that_adds_a_host_import_is_refused_and_leaves_the_original() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        "[build.wasm-opt]\nlevel = \"s\"\n",
    );
    let infs = |args: &[&str]| {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .env("WASM_OPT_PATH", fake_wasm_opt_binary())
            .env("FAKE_WASM_OPT_FUNCTION_IMPORT", "1")
            .current_dir(temp.path())
            .args(args);
        cmd
    };

    infs(&["build", "--no-wasm-opt"]).assert().success();
    let original = read_project_artifact(&temp);

    let expected = format!(
        "`[build.wasm-opt]` produced an artifact importing `env.f`, which the artifact it was \
         given did not import. The optimizer may only remove imports, never add one, so the \
         optimized output is discarded and {} is left as the compiler wrote it; try \
         `--no-wasm-opt`, or a different Binaryen version.",
        temp.path()
            .canonicalize()
            .unwrap()
            .join("out")
            .join("main.wasm")
            .display()
    );

    let build = infs(&["build"]).assert().code(1);
    let stdout = stdout_of(&build);
    let stderr = String::from_utf8_lossy(&build.get_output().stderr).into_owned();
    assert!(
        stderr.contains(&expected),
        "the refusal must read exactly:\n{expected}\ngot:\n{stderr}"
    );
    assert!(
        !stdout.lines().any(|line| line.starts_with("wasm-opt")),
        "a refused optimization must report no size and no import change, got:\n{stdout}"
    );
    assert_eq!(
        read_project_artifact(&temp),
        original,
        "the refused output must leave the artifact infc wrote in place"
    );
    assert!(
        !temp.child("out").child("main.wasm.opt").path().exists(),
        "the temp file must be cleaned up after the refusal"
    );

    let run = infs(&["run"]).assert().code(1);
    let stdout = stdout_of(&run);
    let stderr = String::from_utf8_lossy(&run.get_output().stderr).into_owned();
    assert!(
        stderr.contains(&expected),
        "`infs run` must be refused by its build's optimization step, reading:\n{expected}\n\
         got:\n{stderr}"
    );
    assert!(
        !stderr.contains("`infs run` cannot execute this program"),
        "`infs run` must never ask its import question of the refused bytes, got:\n{stderr}"
    );
    assert!(
        !stdout.contains("Invoking 'main'"),
        "wasmtime must never be invoked on the refused artifact, got:\n{stdout}"
    );
    assert_eq!(
        read_project_artifact(&temp),
        original,
        "`infs run` must leave the artifact infc wrote in place too"
    );
}

/// `src/main.inf` binding one host import, `env.clock_ms`, and never calling it:
/// the program an optimizer leaves importing nothing.
const PROJECT_MAIN_UNCALLED_HOST_SRC: &str = "external fn clock_ms() -> i64;\n\
     use { clock_ms } from host::env;\n\n\
     pub fn main() -> i32 {\n    return 0;\n}\n";

/// A host import the optimizer removed is reported, and no longer stands
/// between the program and `infs run`.
///
/// The fake optimizer does to the program what Binaryen does, since the one
/// host import it binds is never called: it writes a module that imports
/// nothing. `infc`'s inventory still names `env.clock_ms`, so the build log has
/// to say the import went, after the inventory and beside the optimizer's size
/// line, for its last word on the imports to describe the artifact that ships.
///
/// `infs run` then executes the program, because its refusal is asked of the
/// optimized bytes. The same project run with `--no-wasm-opt` is refused naming
/// `env.clock_ms`, which is what makes the run that succeeds a statement about
/// the optimization rather than about the program.
#[test]
fn a_host_import_the_optimizer_removed_is_reported_and_no_longer_blocks_infs_run() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_UNCALLED_HOST_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let infs = |args: &[&str]| {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .env("WASM_OPT_PATH", fake_wasm_opt_binary())
            .env("FAKE_WASM_OPT_NO_IMPORTS", "1")
            .current_dir(temp.path())
            .args(args);
        cmd
    };
    let removal = "wasm-opt removed 1 host import the program never calls: env.clock_ms; the \
                   artifact now imports nothing";

    let stdout = stdout_of(&infs(&["build"]).assert().success());
    let position = |line: &str| {
        stdout
            .lines()
            .position(|entry| entry.starts_with(line))
            .unwrap_or_else(|| panic!("the build log must carry `{line}`, got:\n{stdout}"))
    };
    let inventory = position("host imports (no allowlist): env.clock_ms");
    let size = position("wasm-opt -Oz: main.wasm ");
    assert!(
        inventory < size && position(removal) == size + 1,
        "the build log must read the inventory, then the size line with the removal right \
         after it, got:\n{stdout}"
    );
    assert!(
        stdout.lines().any(|line| line == removal),
        "the removal line must read exactly:\n{removal}\ngot:\n{stdout}"
    );

    let run = infs(&["run"]).assert().success();
    let stdout = stdout_of(&run);
    assert!(
        stdout.contains("Invoking 'main'"),
        "`infs run` must execute a program whose only host import was optimized away, got:\n\
         {stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&run.get_output().stderr)
    );
    assert!(
        stdout.lines().any(|line| line == removal),
        "`infs run` builds before it runs, and its build log must report the removal too, \
         got:\n{stdout}"
    );

    let refused = infs(&["run", "--no-wasm-opt"]).assert().code(1);
    let stderr = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
    let expected = format!(
        "`infs run` cannot execute this program at the `wasm32` target: {} imports 1 function \
         that its embedder must supply.\n  env.clock_ms\n",
        joined(&["out", "main.wasm"]).display()
    );
    assert!(
        stderr.contains(&expected),
        "without the optimizer the same program must be refused, reading:\n{expected}\ngot:\n\
         {stderr}"
    );
}

/// An optimizer that leaves the import set as it found it adds nothing to the
/// build log: `infc`'s inventory already describes the artifact, and a line
/// restating it would be one more for a reader to diff for no difference.
///
/// The program binds three host imports and calls two, and the fake optimizer
/// copies its input, so all three survive. The whole log is asserted, not the
/// lines of one prefix: it is a `--no-wasm-opt` build's log of the same project
/// followed by the size line and nothing else. The default target has no
/// envelope to re-measure, and the program has no arithmetic, so no
/// overflow-guard record is marked either.
#[test]
fn an_optimizer_that_keeps_every_host_import_adds_no_line_to_the_build_log() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let infs = |args: &[&str]| {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        cmd.env("INFC_PATH", &infc_path)
            .env("WASM_OPT_PATH", fake_wasm_opt_binary())
            .current_dir(temp.path())
            .args(args);
        cmd
    };

    let unoptimized = stdout_of(&infs(&["build", "--no-wasm-opt"]).assert().success());
    let inventory =
        "host imports (no allowlist): env.clock_ms, fprime_core.command, fprime_core.telemetry";
    assert!(
        unoptimized.lines().any(|line| line == inventory),
        "the build must ship all three imports, got:\n{unoptimized}"
    );

    let stdout = stdout_of(&infs(&["build"]).assert().success());
    let size = read_project_artifact(&temp).len();
    assert_eq!(
        stdout,
        format!("{unoptimized}wasm-opt -Oz: main.wasm {size} -> {size} bytes\n"),
        "an unchanged import set must add nothing to the log beside the size line"
    );
}

/// The `(module, field)` of every function `wasm` imports, spelled
/// `module.field`, in import-section order.
fn function_imports_of(wasm: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for payload in inf_wasmparser::Parser::new(0).parse_all(wasm) {
        let inf_wasmparser::Payload::ImportSection(reader) = payload.expect("the artifact parses")
        else {
            continue;
        };
        for import in reader {
            let import = import.expect("the import reads");
            if matches!(import.ty, inf_wasmparser::TypeRef::Func(_)) {
                names.push(format!("{}.{}", import.module, import.name));
            }
        }
    }
    names
}

/// Real-binary end-to-end: Binaryen removes the host import the program never
/// calls and keeps the two it does, and the build log names both halves.
///
/// This is the behaviour the removal line exists for, measured rather than
/// assumed: `env.clock_ms` is bound and never called, and every level but `0`
/// removes unused module elements. The artifact's import section is read too,
/// so the line is held to the bytes it describes. Gated on a real Binaryen
/// `wasm-opt`.
#[test]
fn wasm_opt_real_binary_removes_the_host_import_the_program_never_calls() {
    let Some(infc_path) = require_infc() else {
        return;
    };
    if !require_wasm_opt() {
        return;
    }

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        "[build.wasm-opt]\nlevel = \"z\"\n",
    );
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    let stdout = stdout_of(&cmd.assert().success());

    let removal = "wasm-opt removed 1 host import the program never calls: env.clock_ms; the \
                   artifact now imports fprime_core.command, fprime_core.telemetry";
    assert!(
        stdout.lines().any(|line| line == removal),
        "the build log must report the removal, reading:\n{removal}\ngot:\n{stdout}"
    );
    assert_eq!(
        function_imports_of(&read_project_artifact(&temp)),
        ["fprime_core.telemetry", "fprime_core.command"],
        "the optimized artifact must import exactly the two functions the program calls"
    );
}

/// A `[host-imports]` table alone never stops `infs run`: the refusal is
/// decided from the artifact, and a program binding no host import builds one
/// that imports nothing, under the declared-empty table and a listed one alike.
///
/// The declared-empty row is also what sends `--host-imports=` to the real
/// compiler for a program with no host import — the documented way for a
/// project to say it binds none — so the build is asserted to succeed and echo
/// the policy before the run is. A refusal keyed on the manifest declaring the
/// table, rather than on the artifact importing a function, fails both rows.
#[test]
fn a_host_imports_table_alone_does_not_stop_infs_run() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    for (table, echo) in [
        (
            "[host-imports]\n",
            "host-imports allowlist: empty (no host function admitted)",
        ),
        (
            "[host-imports]\nenv = [\"clock_ms\"]\n",
            "host-imports allowlist: env.clock_ms",
        ),
    ] {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(&temp, "demo", PROJECT_MAIN_SRC, table);

        let mut build = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        build
            .env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("build");
        let stdout = stdout_of(&build.assert().success());
        assert!(
            stdout.lines().any(|line| line.trim() == echo),
            "`infs build` under `{table}` must echo `{echo}`, got:\n{stdout}"
        );
        assert!(
            temp.child("out").child("main.wasm").path().is_file(),
            "`infs build` under `{table}` must write out/main.wasm"
        );

        let mut run = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
        run.env("INFC_PATH", &infc_path)
            .current_dir(temp.path())
            .arg("run");
        let assert = run.assert().success();
        let stdout = stdout_of(&assert);
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(
            stdout.contains("Invoking 'main'"),
            "`infs run` under `{table}` must execute a program that imports nothing, got:\n{stdout}"
        );
        assert!(
            !stderr.contains("cannot execute this program"),
            "`infs run` under `{table}` must not refuse a program that imports nothing, got:\n\
             {stderr}"
        );
    }
}

/// A `[wasm-dependencies]` key under the reserved `host` segment is refused on
/// the `infs` side, naming the key and the reason, before any compiler is asked
/// to build — on every route, since each resolves the table on its own path.
///
/// `infc` refuses the `--wasm-dep` such a key becomes as well, and that is
/// exactly why the build argv is asserted empty: without the manifest-side
/// check the key would still be refused, in `infc`'s words about a flag the
/// reader never typed.
#[cfg(unix)]
#[test]
fn a_host_wasm_dependency_key_is_refused_before_infc_builds() {
    for key in ["host", "host::a"] {
        let table = format!("[wasm-dependencies]\n\"{key}\" = {{ path = \"libs/a.wasm\" }}\n");
        for (command, source) in project_routes() {
            if command == "run" && !require_wasmtime() {
                continue;
            }
            let route = format!("`infs {command}` {source:?}");
            let (output, forwarded) = forward_through_stub(
                command,
                source.as_deref(),
                &table,
                "nope",
                inference_compiler_interface::COMPILER_ABI_MINOR,
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{route} must refuse `{key}`, got stderr:\n{stderr}"
            );
            assert!(
                stderr.contains(&format!(
                    "invalid [wasm-dependencies] key `{key}`: `host` is reserved as the first \
                     segment of a `use … from` clause for imports the embedder supplies"
                )),
                "{route} must name the key and the reserved segment, got:\n{stderr}"
            );
            assert!(
                forwarded.argv.is_empty(),
                "{route} must refuse before asking the compiler to build, got argv: {:?}",
                forwarded.argv
            );
        }
    }
}

/// A malformed `[host-imports]` table fails every command that loads the
/// manifest, naming the key, and fails it on load rather than where the table
/// is forwarded.
///
/// No `infs` command loads a manifest without forwarding the table, so the
/// eagerness cannot be shown by a command that never forwards; `infs run` with
/// wasmtime off the path stands in for one, in both modes. Each `run` route
/// probes for the runtime before it forwards anything, so a check made at the
/// forward would sit behind the probe and these rows would report the missing
/// runtime instead. The project rows take the manifest through discovery, the
/// single-file rows through the other loader, the walk up from a source file.
#[test]
fn a_malformed_host_imports_table_fails_every_command_that_loads_it() {
    let cases = [
        ("\"a::b\" = [\"f\"]\n", "invalid [host-imports] key `a::b`"),
        ("\"9x\" = [\"f\"]\n", "invalid [host-imports] key `9x`"),
        (
            "env = \"clock_ms\"\n",
            "invalid [host-imports] entry `env`: the value must be an array of strings",
        ),
        ("env = []\n", "invalid [host-imports] entry `env = []`"),
        (
            "env = [\"clock_ms\", \"clock_ms\"]\n",
            "invalid [host-imports] entry `env`: `\"clock_ms\"` is listed twice",
        ),
        (
            "env = [\"clock-ms\"]\n",
            "invalid [host-imports] entry `env`: `\"clock-ms\"` is not a host function name",
        ),
    ];
    for (body, refusal) in cases {
        let temp = assert_fs::TempDir::new().unwrap();
        scaffold_project_with_manifest(
            &temp,
            "demo",
            PROJECT_MAIN_HOST_SRC,
            &format!("[host-imports]\n{body}"),
        );

        let invocations: [(&str, Option<std::path::PathBuf>); 4] = [
            ("build", None),
            ("build", Some(joined(&["src", "main.inf"]))),
            ("run", None),
            ("run", Some(joined(&["src", "main.inf"]))),
        ];
        for (command, source) in invocations {
            let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
            cmd.current_dir(temp.path()).arg(command);
            if let Some(source) = &source {
                cmd.arg(source);
            }
            if command == "run" {
                cmd.env("PATH", path_without_tools());
            }
            let assert = cmd.assert().code(1);
            let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
            assert!(
                stderr.contains(refusal),
                "`infs {command}` {source:?} must refuse `{body}` with `{refusal}`, got:\n{stderr}"
            );
            assert!(
                !stderr.contains("wasmtime not found"),
                "the manifest must be refused on load, ahead of the runtime probe, got:\n{stderr}"
            );
        }
        assert!(
            !temp.child("out").path().exists(),
            "a refused manifest must build nothing"
        );
    }
}

/// Every function `wasm` imports, as `wasmprinter` renders its import with the
/// signature its type index names written in place of the index — `(import
/// "env" "clock_ms" (func (result i64)))` — in import-section order.
fn function_import_signatures(wasm: &[u8]) -> Vec<String> {
    let wat = wasmprinter::print_bytes(wasm).expect("the artifact must be printable");
    let types: Vec<&str> = wat
        .lines()
        .filter_map(|line| line.trim().strip_prefix("(type (;"))
        .enumerate()
        .map(|(position, rest)| {
            let (index, func) = rest.split_once(";) ").expect("a type is printed with its index");
            assert_eq!(index, position.to_string(), "types are printed in index order");
            func.strip_suffix(')').expect("a type's line closes it")
        })
        .collect();
    wat.lines()
        .filter_map(|line| line.trim().strip_prefix("(import "))
        .filter_map(|rest| {
            let (names, func) = rest.split_once(" (func ")?;
            let (_, index) = func.split_once("(type ")?;
            let (index, _) = index.split_once(')')?;
            let index: usize = index.parse().expect("an import's type index is a number");
            Some(format!("(import {names} {})", types[index]))
        })
        .collect()
}

/// End to end through the real compiler, at the one target that checks what a
/// host import may be named: the table is forwarded, `infc` accepts it in the
/// spelling it was given, and the build log shows each step in order — the
/// target, the policy `infs` applied, the imports `infc` admitted under it (with
/// no `(no allowlist)` qualifier), and the conformance summary. The manifest has
/// no `[build.wasm-opt]`, so the inventory is the last word on the imports: the
/// lines naming imports are the echo and the inventory, once each and in that
/// order, and no `wasm-opt` line follows them. The artifact's imports are read
/// back too, each at the signature the F´ reference embedder registers its host
/// with, which is what [`PROJECT_MAIN_HOST_SRC`] is written to.
///
/// The second project's table omits `env`, and its build fails with `infc`'s own
/// refusal — which is what proves the flag reached a real compiler at all, and
/// in a spelling it parses: a flag it could not read would fail differently, and
/// a flag it never received would build.
#[test]
fn a_host_imports_table_reaches_the_real_compiler() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        &format!("{SPACEWASM_BUILD_TABLE}\n{HOST_IMPORTS_TABLE}"),
    );
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    let stdout = stdout_of(&cmd.assert().success());

    let position = |line: &str| {
        stdout
            .find(line)
            .unwrap_or_else(|| panic!("the build log must carry `{line}`, got:\n{stdout}"))
    };
    let order = [
        position("target: spacewasm\n"),
        position(&format!("{HOST_IMPORTS_ECHO}\n")),
        position("host imports: env.clock_ms, fprime_core.command, fprime_core.telemetry\n"),
        position("spacewasm: conformant with WebAssembly 1.0"),
    ];
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "the build log must read target, policy, admitted imports, conformance, got:\n{stdout}"
    );
    assert!(
        !stdout.contains("(no allowlist)"),
        "a build given a table must not be reported as unpoliced, got:\n{stdout}"
    );
    let import_lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.to_ascii_lowercase().contains("import"))
        .collect();
    assert_eq!(
        import_lines,
        [
            HOST_IMPORTS_ECHO,
            "host imports: env.clock_ms, fprime_core.command, fprime_core.telemetry",
        ],
        "the echo and the inventory must be the only lines naming imports, got:\n{stdout}"
    );
    assert!(
        !stdout.lines().any(|line| line.starts_with("wasm-opt")),
        "a build with no `[build.wasm-opt]` must print no optimizer line, got:\n{stdout}"
    );
    assert!(
        temp.child("out").child("main.wasm").path().is_file(),
        "the admitted build must write out/main.wasm"
    );
    assert_eq!(
        function_import_signatures(&read_project_artifact(&temp)),
        [
            "(import \"fprime_core\" \"telemetry\" \
             (func (param i32 i32 i32 i32 i32) (result i32)))",
            "(import \"fprime_core\" \"command\" (func (param i32 i32) (result i32)))",
            "(import \"env\" \"clock_ms\" (func (result i64)))",
        ],
        "each import must carry the F´ reference embedder's signature for its host"
    );

    let omitting = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &omitting,
        "demo",
        PROJECT_MAIN_HOST_SRC,
        &format!(
            "{SPACEWASM_BUILD_TABLE}\n[host-imports]\nfprime_core = [\"telemetry\", \"command\"]\n"
        ),
    );
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(omitting.path())
        .arg("build");
    let assert = cmd.assert().failure();
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    for fragment in [
        "host import `env`.`clock_ms` is not in this build's host-import allowlist",
        "this build was given `fprime_core.command, fprime_core.telemetry`",
        "`infs` fills the flag from the `[host-imports]` table in Inference.toml, where \
         the same edit is to add `env = [\"clock_ms\"]`.",
    ] {
        assert!(
            stderr.contains(fragment),
            "the compiler's refusal must reach the reader, carrying `{fragment}`:\n{stderr}"
        );
    }
    assert!(
        !omitting.child("out").child("main.wasm").path().exists(),
        "a refused build must write no artifact"
    );
}

// ── [build] bounds-checks ───────────────────────────────────────────────────

/// A program whose one array access indexes with a loop counter the loop's own
/// condition bounds, so A056 proves it in bounds; `main` returns 10.
const PROVEN_INDEX_MAIN_SRC: &str = "pub fn main() -> i32 {\n\
     let a: [i32; 4] = [1, 2, 3, 4];\n\
     let mut s: i32 = 0;\n\
     let mut i: u32 = 0;\n\
     loop i < 4 {\n\
         s = s + a[i];\n\
         i = i + 1;\n\
     }\n\
     return s;\n\
}\n";

/// The echo line `infs` prints when it forwards a non-default policy.
const BOUNDS_CHECKS_ECHO: &str = "bounds-checks: omit-proven";

/// How many runtime bounds guards `wasm` carries: the `i32.ge_u; if; unreachable;
/// end` tail every guard ends in, as bytes.
fn bounds_guard_count(wasm: &[u8]) -> usize {
    wasm.windows(5)
        .filter(|w| *w == [0x4F, 0x04, 0x40, 0x00, 0x0B])
        .count()
}

/// Whether `wasm` carries the `inference.bounds_elided` record.
fn carries_bounds_elided_record(wasm: &[u8]) -> bool {
    let name = b"inference.bounds_elided";
    wasm.windows(name.len()).any(|w| w == name)
}

/// Asserts `stdout` echoes the forwarded policy exactly once, as a whole line.
fn assert_echoes_omit_proven_once(stdout: &str) {
    let matches = stdout
        .lines()
        .filter(|line| line.trim() == BOUNDS_CHECKS_ECHO)
        .count();
    assert_eq!(
        matches, 1,
        "expected exactly one `{BOUNDS_CHECKS_ECHO}` line, found {matches} in:\n{stdout}"
    );
}

/// Asserts the artifact is the `omit-proven` build: the proven access lost its
/// guard, and the module says so.
fn assert_artifact_omits_the_proven_guard(bytes: &[u8], context: &str) {
    assert_eq!(
        bounds_guard_count(bytes),
        0,
        "{context}: the guard is omitted"
    );
    assert!(
        carries_bounds_elided_record(bytes),
        "{context}: the artifact records the omitted guard"
    );
}

/// The baseline: with no `bounds-checks` key the proven access keeps its guard,
/// nothing is recorded, and nothing is echoed.
#[test]
fn project_build_without_bounds_checks_keeps_every_guard() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project(&temp, "demo", PROVEN_INDEX_MAIN_SRC);

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("bounds-checks:").not());

    let artifact = read_project_artifact(&temp);
    assert_eq!(bounds_guard_count(&artifact), 1);
    assert!(!carries_bounds_elided_record(&artifact));
}

/// `[build] bounds-checks = "omit-proven"` reaches `infc`: the proven access is
/// emitted without its guard, the artifact records it, and the policy is echoed
/// once.
#[test]
fn project_build_with_omit_proven_drops_the_proven_guard() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROVEN_INDEX_MAIN_SRC,
        "[build]\nbounds-checks = \"omit-proven\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build");
    assert_echoes_omit_proven_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_omits_the_proven_guard(&read_project_artifact(&temp), "a project build");
}

/// Single-file mode honors the enclosing project's policy: building
/// `src/main.inf` by path must keep the same guards `infs build` does.
#[test]
fn single_file_build_honors_enclosing_manifest_bounds_checks() {
    let Some(infc_path) = require_infc() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROVEN_INDEX_MAIN_SRC,
        "[build]\nbounds-checks = \"omit-proven\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("build")
        .arg(std::path::Path::new("src").join("main.inf"));
    assert_echoes_omit_proven_once(&stdout_of(&cmd.assert().success()));

    assert_artifact_omits_the_proven_guard(
        &read_project_artifact(&temp),
        "a single-file build inside the project",
    );
}

/// Project-mode `run` executes the module `infs build` ships, so it is built
/// under the same policy.
#[test]
fn project_run_honors_bounds_checks_and_executes() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROVEN_INDEX_MAIN_SRC,
        "[build]\nbounds-checks = \"omit-proven\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run");
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_omit_proven_once(&stdout);
    assert!(
        stdout.contains("10"),
        "wasmtime must print main's return value (1 + 2 + 3 + 4), got:\n{stdout}"
    );

    assert_artifact_omits_the_proven_guard(
        &read_project_artifact(&temp),
        "the artifact project-mode `run` executed",
    );
}

/// Single-file `run` takes the enclosing project's policy too, which is also
/// what makes it probe the compiler: a non-default policy is a request an older
/// `infc` could not honor.
#[test]
fn single_file_run_honors_enclosing_manifest_bounds_checks() {
    let Some(infc_path) = require_infc_and_wasmtime() else {
        return;
    };

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROVEN_INDEX_MAIN_SRC,
        "[build]\nbounds-checks = \"omit-proven\"\n",
    );

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", &infc_path)
        .current_dir(temp.path())
        .arg("run")
        .arg(std::path::Path::new("src").join("main.inf"));
    let stdout = stdout_of(&cmd.assert().success());
    assert_echoes_omit_proven_once(&stdout);
    assert!(stdout.contains("10"), "got:\n{stdout}");

    assert_artifact_omits_the_proven_guard(
        &read_project_artifact(&temp),
        "the artifact single-file `run` executed",
    );
}

/// Old-infc gate: a stub `infc` reporting ABI `1.8` — the newest before
/// `--bounds-checks` — paired with a manifest that chose `omit-proven` must
/// hard-error naming the required ABI and both remediations, rather than build
/// a module with every guard the manifest asked to omit.
///
/// Unix-only: relies on an executable shell stub. The gate fires before the
/// spawn, so the error is deterministic.
#[cfg(unix)]
#[test]
fn project_build_old_infc_with_bounds_checks_hard_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = assert_fs::TempDir::new().unwrap();
    scaffold_project_with_manifest(
        &temp,
        "demo",
        PROVEN_INDEX_MAIN_SRC,
        "[build]\nbounds-checks = \"omit-proven\"\n",
    );

    let stub = temp.child("infc_stub");
    stub.write_str(
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --commit-hash) printf 'nope\\n'; exit 0 ;;\n\
           --abi-version) printf '1.8\\n'; exit 0 ;;\n\
           *) exit 0 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(stub.path()).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(stub.path(), perms).unwrap();

    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("infs"));
    cmd.env("INFC_PATH", stub.path())
        .current_dir(temp.path())
        .arg("build");

    cmd.assert().failure().stderr(
        predicate::str::contains("--bounds-checks")
            .and(predicate::str::contains("1.9"))
            .and(predicate::str::contains("update the toolchain"))
            .and(predicate::str::contains("[build] bounds-checks")),
    );
}
