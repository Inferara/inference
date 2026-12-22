# Inference VS Code Extension -- Manual QA Guide

**Version:** 0.0.6
**Date:** 2026-09-27

---

## Prerequisites

- VS Code 1.85+
- Node.js 20+
- Access to a Linux x64, macOS arm64, or Windows x64 machine
- Internet connection (for toolchain download tests)
- Optionally: a second machine or VM for cross-platform testing

> **Managed toolchain root:** unless `INFERENCE_HOME` is set, the managed
> location is `~/.inference` on Linux/macOS and `%APPDATA%\inference` on
> Windows (matching `infs`). Steps below write `~/.inference` for brevity —
> on Windows substitute `%APPDATA%\inference` and `.exe` binary names.

---

## Automated Test Coverage

Many QA cases below are covered by automated tests (`npm test`). Cases marked with **[A]** are fully automated and only need re-checking if the automated test suite itself is changed or if visual/UX aspects need human judgment.

| Section | Automated Coverage |
|---------|--------------------|
| 0. Build & Tests | CI |
| 1. Activation | Manual (requires VS Code host) |
| 2. Toolchain Detection | Partial -- detection logic tested; UI notifications manual |
| 3. Status Bar | **[A]** Logic automated (`status-bar-state.test.ts`); click behavior manual |
| 3a. Configuration Sidebar | Manual (requires VS Code host and TreeView interaction) |
| 3b. Terminal PATH Integration | Manual (requires VS Code integrated terminal) |
| 4. Commands | Partial -- formatting, version picker, update check logic automated; UI interactions manual |
| 5. Syntax Highlighting | Manual (requires VS Code host) |
| 5a. Rocq Highlighting | Partial -- grammar, language configuration and file selection automated (`test/rocq-grammar.test.ts`, `rocq-language.test.ts`); switching open documents manual |
| 6. Language Configuration | Manual (requires VS Code host) |
| 7. Walkthrough | **[A]** Schema validated (`settings-schema.test.ts`); interactive steps manual |
| 8. Settings | **[A]** Schema validated (7 settings, 24 commands in `settings-schema.test.ts`) |
| 9. Error Handling | **[A]** Most paths automated (`install-failures.test.ts`, `version-parsing.test.ts`, `e2e-installation.test.ts`) |
| 10. Cross-Platform | Manual (requires physical platforms); detection and extraction logic tested |
| 11. Privacy & Security | **[A]** HTTPS redirect + SHA-256 automated (`https-redirect.test.ts`, `download.test.ts`) |
| 12. Component Management | Partial -- component args + doctor-attention logic automated (`components.test.ts`, `doctor.test.ts`); UI flows manual |
| 13. Language Server | Partial -- binary resolution + config-change logic automated (`lsp-resolve.test.ts`), start-timeout helper automated (`timeout.test.ts`); client lifecycle and editor features manual |
| 14. Proving & Proof Jobs | Partial -- compiler check, build/submit flow (fake `infs`/`infc` + HTTP stub), preflight, API client, SSE, event formatting, detail rendering and menu wiring automated (`prover-*.test.ts`); panels, tree and notifications manual |

---

## 0. Build & Automated Tests

| # | Step | Expected |
|---|------|----------|
| 0.1 | `npm install` in `editors/vscode/` | Installs without errors |
| 0.2 | `npm run build` | Builds `dist/extension.js` without errors |
| 0.3 | `npm run build:prod` | Production build succeeds |
| 0.4 | `npm test` | All 436 tests pass, 0 failures |
| 0.5 | `npm run package` | Runs `build:prod` first (the `vscode:prepublish` script), then produces `inference-0.0.6.vsix` without errors. `npx vsce ls --no-dependencies` lists only `package.json`, `README.md`, `LICENSE`, `dist/extension.js`, `icons/`, `language-configuration.json` and `syntaxes/`: no `node_modules`, sources, tests or source map |

---

## 1. Extension Activation

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 1.1 | Install the VSIX into VS Code via `Extensions: Install from VSIX...` | Extension appears in installed list as "Inference" by "inference-lang" | |
| 1.2 | Open a folder containing a `.inf` file | Extension activates (check Output > Inference channel for "Inference Activation" log line) | |
| 1.3 | Open a folder with **no** `.inf` files, then create a new file and save as `test.inf` | Extension activates upon file creation | |
| 1.4 | Check the Output channel ("Inference") | Shows: Platform, INFERENCE_HOME, INFS_DIST_SERVER, infs binary path and source, toolchain status | |

---

## 2. Toolchain Detection

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 2.1 | **No infs installed:** Remove/rename `~/.inference/bin/infs`, clear `inference.path` setting, ensure `infs` not in PATH. Reload window. | Notification: "Inference toolchain not found. Would you like to install it?" with buttons: Install / Download Manually / Configure Path | |
| 2.2 | Click "Configure Path" in the notification | Opens Settings editor filtered to `inference.path` | |
| 2.3 | Click "Download Manually" | Opens `https://github.com/Inferara/inference/releases` in browser | |
| 2.4 | **Custom path (settings):** Set `inference.path` to a valid `infs` binary path. Reload. | Extension detects and uses the custom path. Output shows: `infs binary: /your/path (settings)` | |
| 2.5 | **Custom path (invalid):** Set `inference.path` to `/nonexistent/infs`. Reload. | Extension treats it as not found. Shows "toolchain not found" notification | |
| 2.6 | **PATH detection:** Clear `inference.path`, put `infs` in system PATH but not in managed location. Reload. | Extension finds infs via PATH. Output shows: `infs binary: /path/to/infs (path)` | |
| 2.7 | **Managed location:** Clear `inference.path`, remove from PATH, place at `~/.inference/bin/infs`. Reload. | Extension finds infs at managed location. Output shows: `infs binary: ~/.inference/bin/infs (managed)` | |
| 2.8 | **INFERENCE_HOME override:** Set env var `INFERENCE_HOME=/custom/dir`, place `infs` at `/custom/dir/bin/infs`. Reload. | Extension uses custom home directory. Output shows the custom path. | |
| 2.9 | **PATH fallback warning:** Set `INFERENCE_HOME=/custom/dir` (no infs there), but have `infs` in PATH. Reload. | Warning: "infs binary not found in INFERENCE_HOME (/custom/dir). Found via PATH instead." with Install / Dismiss buttons | |
| 2.10 | Click "Dismiss" on PATH fallback warning, then reload | Warning is suppressed (remembered in globalState) | |
| 2.11 | **Reset PATH acceptance:** Ctrl+Shift+P > "Inference: Reset PATH Fallback Preference" | Info: "PATH fallback preference has been reset." Reloading will show the PATH fallback warning again. | |
| 2.12 | **Unsupported platform** (if testable) | Warning: "unsupported platform (platform-arch)" with "Download Page" button | |

---

## 3. Status Bar

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 3.1 | Observe status bar immediately after activation | Status bar shows `$(loading~spin) Inference`. Tooltip: "Checking toolchain..." **[A]** initial state tested | |
| 3.2 | Activate extension with **no** toolchain installed | Status bar shows `$(dash) Inference` (grey). Tooltip: "Inference: Toolchain not found. Click to run doctor." **[A]** | |
| 3.3 | Activate extension with a **healthy** toolchain | Status bar shows `$(check) Inference`. Tooltip: "Inference: Toolchain healthy" **[A]** | |
| 3.4 | Activate with toolchain that has **warnings** (e.g., infc found but not in managed location) | Status bar shows `$(warning) Inference` (warning background). Tooltip shows doctor summary. **[A]** | |
| 3.5 | Activate with toolchain that has **errors** | Status bar shows `$(error) Inference` (error background). Tooltip shows doctor summary. **[A]** | |
| 3.5a | Activate with a custom `inference.path` whose doctor fails only a non-compiler check (e.g. Platform) while `Resolved infc` is OK | Status bar shows `$(warning) Inference` without a red background; tooltip says the compiler works and names the failing check; Configuration shows "Status: works with issues" **[A]** | |
| 3.6 | Click the status bar item | Runs `inference.runDoctor` command | |

---

## 3a. Configuration Sidebar

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 3a.1 | Observe activity bar | Inference icon (file_icon.svg) appears in activity bar | |
| 3a.2 | Click the Inference icon | Configuration view opens with "Toolchain", "Proof Server" and "Settings" groups; the Proof Jobs view is below it | |
| 3a.3 | Toolchain group shows infs path, version, home, platform, status | Each property shows correct resolved value | |
| 3a.4 | Settings group shows Path, Auto Install, Check for Updates | Each shows current setting value (e.g., "(auto-detect)", "enabled") | |
| 3a.5 | Click a Settings item (e.g., "Auto Install: enabled") | VS Code settings editor opens filtered to that setting key | |
| 3a.6 | Click "Status: healthy" | Runs `inference.runDoctor` command | |
| 3a.7 | With no toolchain installed | Welcome content shows "Install Toolchain" and "Configure Path" buttons | |
| 3a.8 | Click "Install Toolchain" in welcome content | Triggers `inference.installToolchain` | |
| 3a.9 | Right-click a path item (infs path or Home) | Context menu shows "Copy Value" and "Reveal in File Explorer" | |
| 3a.10 | Click "Copy Value" on infs path item | Path string copied to clipboard; info notification shown | |
| 3a.11 | Click refresh button in Configuration view title bar | View refreshes, re-reads all state | |
| 3a.12 | Change an `inference.*` setting | Configuration view auto-refreshes to reflect new value | |
| 3a.13 | Run install or doctor command | Configuration view auto-refreshes afterward | |

---

## 3b. Terminal PATH Integration

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 3b.1 | After fresh install, open a new integrated terminal | `infs version` works immediately without manual PATH configuration | |
| 3b.2 | With an existing open terminal, run install/update | Terminal shows relaunch indicator (env changed icon) | |
| 3b.3 | Click the relaunch indicator on the terminal | Terminal relaunches; `infs version` now works | |
| 3b.4 | Hover the terminal env indicator | Tooltip shows "Adds the Inference toolchain to PATH" | |
| 3b.5 | Close and reopen VS Code | PATH modification persists; new terminals still have `infs` on PATH | |

---

## 4. Commands

### 4.1 Install Toolchain (`inference.installToolchain`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.1.1 | Ctrl+Shift+P > "Inference: Install Toolchain" (no prior toolchain) | Progress notification: "Fetching release manifest..." -> "Downloading infs vX.Y.Z..." (with %) -> "Extracting archive..." -> "Running infs install..." -> "Verifying installation..." | |
| 4.1.2 | Wait for install to complete | Success notification: "Inference toolchain vX.Y.Z installed successfully." with "Show Output" button. Status bar updates. | |
| 4.1.3 | Run install command **again** while one is already running | Shows: "Inference toolchain installation is already in progress." | |
| 4.1.4 | If install succeeds with doctor warnings | Warning: "Inference toolchain vX.Y.Z installed, but doctor reported issues. See output for details." with "Show Output" button | |
| 4.1.5 | Click "Show Output" on any install notification | Opens the Inference output channel | |
| 4.1.6 | **Offline test:** Disconnect network, run install | Error: "Inference toolchain installation failed: ..." with Retry / Download Manually / Settings buttons **[A]** network error tested | |
| 4.1.7 | Click "Retry" on error notification | Re-runs the install command | |
| 4.1.8 | Click "Download Manually" on error notification | Opens `https://github.com/Inferara/inference/releases` in browser | |
| 4.1.9 | Click "Settings" on error notification | Opens Settings filtered to `inference.path` | |
| 4.1.10 | Run on unsupported platform (if testable) | Error: "Inference: unsupported platform (platform-arch)." **[A]** "No compatible infs release" tested | |

### 4.2 Run Doctor (`inference.runDoctor`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.2.1 | Ctrl+Shift+P > "Inference: Run Doctor" (toolchain installed) | Doctor output appears in Output channel with formatted checks: `[OK]  `, `[WARN]`, `[FAIL]` wrapped in separator lines **[A]** formatting tested | |
| 4.2.2 | Doctor with all checks passing | Info notification: "Inference: Toolchain is healthy." | |
| 4.2.3 | Doctor with warnings | Warning notification: "Inference doctor: {summary}" with "Show Output" button | |
| 4.2.4 | Doctor with errors | Error notification: "Inference doctor: {summary}" with "Show Output" button | |
| 4.2.5 | Run doctor with no toolchain | Warning: "Inference toolchain not found. Install it first." with "Install" button | |
| 4.2.6 | Click "Install" on that warning | Triggers `inference.installToolchain` | |
| 4.2.7 | Run doctor **while** doctor is already running | Silently no-ops (no duplicate runs) | |
| 4.2.8 | Verify status bar updates after doctor completes | Status bar icon and tooltip reflect doctor result | |

### 4.3 Update Toolchain (`inference.updateToolchain`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.3.1 | Ctrl+Shift+P > "Inference: Update Toolchain" (already on latest) | Info: "Inference toolchain is up to date (vX.Y.Z)." **[A]** | |
| 4.3.2 | With an older toolchain installed | Info: "Inference toolchain update available: vX.Y.Z (current: vA.B.C)" with Update / Release Notes buttons **[A]** | |
| 4.3.3 | Click "Update" | Progress notification "Updating to vX.Y.Z...". On success: "Inference toolchain updating to to vX.Y.Z." and doctor re-runs. | |
| 4.3.4 | Click "Release Notes" | Opens `https://github.com/Inferara/inference/releases/tag/vX.Y.Z` in browser | |
| 4.3.5 | Run update with no toolchain | Warning: "Inference toolchain not found. Install it first." with Install button **[A]** | |
| 4.3.6 | Run update while update is already in progress | Shows: "Update check is already in progress." | |
| 4.3.7 | **Auto-update on activation:** Set `inference.checkForUpdates: true`. Reload with outdated toolchain. | Automatic update notification appears (non-blocking) | |
| 4.3.8 | **Auto-update disabled:** Set `inference.checkForUpdates: false`. Reload with outdated toolchain. | No update notification on activation | |

### 4.4 Select Toolchain Version (`inference.selectVersion`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.4.1 | Ctrl+Shift+P > "Inference: Select Toolchain Version" | QuickPick appears with available versions, sorted descending by semver. Only versions available for current platform shown. **[A]** | |
| 4.4.2 | Current version is marked | Shows "(current)" tag next to the active version. Current version appears first. **[A]** | |
| 4.4.3 | Stable versions are marked | Shows "(stable)" tag. Current stable shows "(current, stable)". **[A]** | |
| 4.4.4 | Select a different version | Progress notification "Switching to vX.Y.Z...". On success: info notification and doctor re-runs. | |
| 4.4.5 | Select the current version | Info: "Already using toolchain vX.Y.Z." | |
| 4.4.6 | Press Escape on QuickPick | No action taken | |
| 4.4.7 | Run with no toolchain | Warning: "Inference toolchain not found. Install it first." with Install button | |
| 4.4.8 | If install succeeds but setting default fails | Warning: "Inference: vX.Y.Z was installed but could not be set as default. Run `infs default X.Y.Z` manually." with "Show Output" button | |
| 4.4.9 | If install itself fails | Error: "Inference: Failed to install vX.Y.Z: {error}" | |

### 4.5 Restart Language Server (`inference.restartLsp`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.5.1 | Ctrl+Shift+P > "Inference: Restart Language Server" (server running) | Output channel "Inference" logs "Language server stopped." then "Language server started: {path} ({source})" | |
| 4.5.2 | Run the command with **no** `inference-lsp` binary available | No notification; Output channel logs "Language server not started: inference-lsp not found ..." | |

### 4.6 Show Output (`inference.showOutput`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.6.1 | Ctrl+Shift+P > "Inference: Show Output" | Opens the "Inference" output channel panel | |

### 4.7 Reset PATH Fallback Preference (`inference.resetPathAcceptance`)

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 4.7.1 | Ctrl+Shift+P > "Inference: Reset PATH Fallback Preference" | Info: "Inference: PATH fallback preference has been reset." | |
| 4.7.2 | Reload window after reset (with INFERENCE_HOME set, infs only in PATH) | PATH fallback warning reappears | |

---

## 5. Syntax Highlighting

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 5.1 | Open a `.inf` file | Language mode shows "Inference" in status bar | |
| 5.2 | Keywords `fn`, `struct`, `enum`, `const`, `let`, `pub`, `mut`, `spec`, `external`, `use`, `from` | Highlighted as keywords | |
| 5.3 | Control flow `if`, `else`, `loop`, `break`, `return`, `assert` | Highlighted as control keywords | |
| 5.4 | Non-det constructs `forall`, `exists`, `assume`, `unique` | Highlighted distinctly | |
| 5.5 | Uzumaki symbol `@` | Highlighted as a special symbol | |
| 5.6 | Primitive types `i32`, `u64`, `i128`, `u128`, `bool`, etc. | Highlighted as type keywords | |
| 5.7 | String literals `"hello"` | Highlighted as strings | |
| 5.8 | Numeric literals: `42`, `0xFF`, `0b1010`, `0o77` | All highlighted as numbers | |
| 5.9 | Line comment `//` | Grayed out/highlighted as comment | |
| 5.10 | Doc comment `///` | Highlighted as doc comment | |
| 5.11 | Block comment `/* ... */` | Highlighted as comment | |
| 5.12 | Function names in declarations | Highlighted as function definitions | |
| 5.13 | `checked(a + b)` and `wrapping(a + b)` | `checked` and `wrapping` highlighted as keywords, not as function calls | |
| 5.13a | `let w: u64 = x as u64;` and `assert x;` | `as` highlighted as a keyword (operator); `assert` keeps its control-keyword scope, so `as` is not matched inside it | |
| 5.14 | `fn unit() {` and `-> unit` | `unit` highlighted as a reserved word, not as a function or type name; `unit_count` stays an ordinary name | |
| 5.15 | `type A = i32;` | `type` is NOT highlighted as a keyword (type aliases were removed from the language) | |

---

## 5a. Rocq (`.v`) Highlighting

Use a profile without a Rocq or Verilog extension unless the step says otherwise.

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 5a.1 | Open a generated `out/*.v` in a workspace with `.inf` files | Language mode shows "Rocq (Inference)"; `Require`/`Definition`/`Theorem` and theorem names, `Proof`/`Qed`, comments, numbers and `0%N` are coloured | |
| 5a.2 | Open a returned proof from a job panel ("Open proof", "Compare with input") | Both sides are highlighted as Rocq | |
| 5a.3 | In a `.v` file, select lines and press Shift+Alt+A (or Ctrl+/) | Toggles `(* *)` | |
| 5a.4 | Change the language mode of a highlighted `.v` file to Plain Text | It stays plain text; after closing and reopening the file it is Rocq again | |
| 5a.5 | Add `"files.associations": { "*.v": "plaintext" }`, reopen a `.v` file | It stays plain text | |
| 5a.6 | Install VsCoq (or coq-lsp), reload, open a `.v` file | Language mode is that extension's (e.g. "Coq"); its highlighting and checking work unchanged | |
| 5a.7 | Open a `.txt` file and a `.v` file in a workspace without `.inf` files, with the Inference views closed | The extension does not activate for them | |

---

## 6. Language Configuration

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 6.1 | Type `{` | Auto-closes with `}` | |
| 6.2 | Type `[` | Auto-closes with `]` | |
| 6.3 | Type `(` | Auto-closes with `)` | |
| 6.4 | Type `"` | Auto-closes with `"` (not inside strings) | |
| 6.5 | Type `'` | Auto-closes with `'` (not inside strings/comments) | |
| 6.6 | Select text, type `{` | Wraps selection with `{}` | |
| 6.7 | Ctrl+/ on a line | Toggles `//` line comment | |
| 6.8 | Shift+Alt+A on selection | Toggles `/* */` block comment | |
| 6.9 | Click bracket `{` | Matching `}` is highlighted | |
| 6.10 | Add `// #region` and `// #endregion` markers | Code between markers is foldable | |
| 6.11 | Type `fn foo() {` then Enter | Next line is auto-indented | |
| 6.12 | Type `}` on indented line | Line is auto-dedented | |

---

## 7. Walkthrough

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 7.1 | Ctrl+Shift+P > "Get Started: Open Walkthrough..." > "Get Started with Inference" | Walkthrough opens with 5 steps **[A]** schema validated | |
| 7.2 | Step 1: "Install the Toolchain" | Shows install button, manual download link, configure path link. Completion event: `onCommand:inference.installToolchain` **[A]** step IDs validated | |
| 7.3 | Click "Install Toolchain" in walkthrough | Triggers install command, step completes | |
| 7.4 | Step 2: "Verify Your Installation" | Shows "Run Doctor" button. Completion event: `onCommand:inference.runDoctor` | |
| 7.5 | Click "Run Doctor" in walkthrough | Triggers doctor command, step completes | |
| 7.6 | Step 3: "Create a Project" | Shows "Create New File" link and instructs saving the file with the `.inf` extension (language-server features are file-scheme only; untitled buffers get grammar-level highlighting but no diagnostics/hover/goto). Completion event: `onLanguage:inference` **[A]** description validated | |
| 7.7 | Step 4: "Build Your Program" | Shows terminal command example: `infs build main.inf`. Completion event: `stepSelected` | |
| 7.8 | Step 5: "Prove Your Specifications" | Shows "Set API Key" and "Prove This File" links. Completion event: `onCommand:inference.proveFile` | |

---

## 8. Settings

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 8.1 | Open Settings, search "inference" | Shows exactly 7 settings: path, autoInstall, checkForUpdates, lsp.enabled, lsp.path, prover.serverUrl, and the `inference-lsp.trace.server` protocol-trace knob **[A]** | |
| 8.2 | `inference.path` | Type: string, default: empty, scope: machine. Accepts file path to infs binary. **[A]** | |
| 8.3 | `inference.autoInstall` | Type: boolean, default: true. Toggleable. **[A]** | |
| 8.4 | `inference.checkForUpdates` | Type: boolean, default: true. Toggleable. **[A]** | |
| 8.5 | `inference.lsp.enabled` | Type: boolean, default: true. Toggleable. **[A]** | |
| 8.6 | `inference.lsp.path` | Type: string, default: empty, scope: machine. Accepts file path to inference-lsp binary. **[A]** | |
| 8.7 | `inference-lsp.trace.server` | Type: string enum `off`/`messages`/`verbose`, default: `off`, scope: window. Recognized by settings.json IntelliSense (no "unknown configuration setting" marker). **[A]** | |
| 8.8 | `inference.prover.serverUrl` | Type: string, default: empty (hosted proof service), scope: machine. **[A]** | |

---

## 9. Error Handling & Edge Cases

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 9.1 | Corrupt `infs` binary (wrong architecture or truncated) | Graceful error: "infs version failed (exit N): ..." in Output. Status bar shows dash (not found state). | |
| 9.2 | `infs version` returns unexpected format | Output: "Could not parse infs version from: ..." **[A]** `parseCurrentVersion` edge cases tested | |
| 9.3 | `infs` version below minimum (0.0.1-beta.1) | Warning: "Inference: infs version X is outdated (minimum: 0.0.1-beta.1). Please update." with "Update" button **[A]** `compareSemver` ordering tested | |
| 9.4 | Click "Update" on outdated warning | Triggers `inference.updateToolchain` | |
| 9.5 | Network error during manifest fetch | Error: "Inference toolchain installation failed: Network error fetching ..." with Retry / Download Manually / Settings buttons **[A]** | |
| 9.6 | SHA-256 mismatch after download | Error: "SHA-256 verification failed for infs vX.Y.Z. Expected ..., got ..." **[A]** | |
| 9.7 | Archive missing infs binary after extraction | Error: "infs binary not found at ... after extraction." **[A]** | |
| 9.8 | `infs install` command fails after extraction | Error: "infs install failed (exit N): {stderr}" **[A]** | |
| 9.9 | Version switch: install succeeds but `infs default` fails | Warning: "vX.Y.Z was installed but could not be set as default. Run `infs default X.Y.Z` manually." with "Show Output" button | |
| 9.10 | Rapidly invoke same command multiple times | Concurrency guard prevents parallel execution; shows "already in progress" | |
| 9.11 | No compatible release for current platform in manifest | Error: "No compatible infs release found for {platform}." **[A]** | |

---

## 10. Cross-Platform (if applicable)

| # | Platform | Step | Expected | Pass? |
|---|----------|------|----------|-------|
| 10.1 | Linux x64 | Full install flow | Downloads `.tar.gz`, extracts with `tar`, sets +x permissions | |
| 10.2 | macOS arm64 | Full install flow | Downloads `.tar.gz`, extracts with `tar`, sets +x permissions | |
| 10.3 | Windows x64 | Full install flow | Downloads `.zip`, extracts with PowerShell `Expand-Archive` | |
| 10.4 | Windows x64 | Doctor output with CRLF | Parses correctly, no extra blank lines | |
| 10.5 | Windows x64 | File detection uses `F_OK` (not `X_OK`) | `infs.exe` detected without needing executable permission bit | |

---

## 11. Privacy & Security

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 11.1 | Monitor network during activation (e.g., with DevTools or proxy) | Only contacts `inference-lang.org` (manifest) and `github.com/Inferara/inference` (releases). Configurable via `INFS_DIST_SERVER` env var. The proof server is contacted only after an API key is stored. | |
| 11.2 | Verify no telemetry endpoints are contacted | No analytics or tracking requests | |
| 11.3 | Downloaded archive SHA-256 is verified before extraction | If hash tampered, install fails: "SHA-256 verification failed for infs vX.Y.Z" **[A]** | |
| 11.4 | HTTPS-to-HTTP redirect is blocked | If manifest/download redirects to HTTP, fails with "Refusing HTTPS-to-HTTP redirect: {url} -> {target}" **[A]** | |
| 11.5 | JSON response size limit | Responses larger than 10 MB are rejected | |
| 11.6 | Redirect chain limit | More than 5 redirects are rejected: "Too many redirects fetching {url}" | |
| 11.7 | Set a proof-server API key, then search settings.json and the workspace | The key is not in any settings file; it lives in VS Code secret storage | |
| 11.8 | Set `inference.prover.serverUrl` to `http://example.com` | Rejected: "must use https; plain http is allowed only for localhost" **[A]** | |
| 11.9 | First Prove/Submit against a server | A modal upload notice appears once per server; declining uploads nothing | |
| 11.10 | Proof-server redirect to another origin | The API key is not sent to the other origin **[A]** | |

---

## 12. Component Management (wasm-opt)

The `inference.installComponent` command shells out to `infs component add wasm-opt`
to provision the managed Binaryen `wasm-opt` binary. These cases require the extension
host (F5) and, unless noted, a working toolchain (`infs` on PATH or in `INFERENCE_HOME`).

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 12.1 | In `editors/vscode/`: `npm install`, `npm run build`, `npm test` | Installs and builds clean; all 257 tests pass, 0 failures | |
| 12.2 | Ctrl+Shift+P > "Inference: Install Component (wasm-opt)" | Progress notification "Inference Component" ("Installing wasm-opt..."). On success: info "Inference: component 'wasm-opt' installed." Doctor re-runs and the status bar refreshes. | |
| 12.3 | After install, run `~/.inference/tools/binaryen/version_130/bin/wasm-opt --version` in a terminal | Prints a Binaryen version (>= 116) | |
| 12.4 | Run the install command **again** (component already installed) | Completes quickly with a skip message in the Output channel; success info notification; no error | |
| 12.5 | Invoke the install command while one is already running | Shows: "Inference component installation is already in progress." | |
| 12.6 | Run the command with **no** toolchain detected (rename `~/.inference/bin/infs`, clear `inference.path`, remove from PATH) | Warning: "Inference toolchain not found. Install it first." with an "Install" button that routes to `inference.installToolchain` | |
| 12.7 | Break the managed install (delete `~/.inference/tools/binaryen/version_130/bin/wasm-opt`), then Ctrl+Shift+P > "Inference: Run Doctor" | Doctor reports a WARN for `wasm-opt`. The warning notification shows an "Install wasm-opt" action alongside "Show Output". | |
| 12.8 | Click "Install wasm-opt" on the doctor warning | Triggers `inference.installComponent`, repairs the managed install; a follow-up doctor run reports `wasm-opt` as OK | |
| 12.9 | **Offline failure:** disconnect the network, delete the managed install, run the install command | Error: "Inference: failed to install component 'wasm-opt'. See output for details." with "Show Output" and "Retry" buttons | |
| 12.10 | Click "Show Output" on the failure notification | Reveals the Inference output channel with the failure details | |
| 12.11 | Click "Retry" on the failure notification | Re-invokes the install command | |
| 12.12 | **PATH shadowing:** place a `wasm-opt` on PATH while the managed copy exists, then Run Doctor | Doctor's `wasm-opt` OK line notes the managed copy is shadowed by PATH | |

---

## 13. Language Server

The extension starts the `inference-lsp` binary (stdio LSP server) automatically
when it can be resolved. Resolution mirrors `infs` detection: `inference.lsp.path`
setting (no fallback if set but not executable) > `INFERENCE_HOME/bin/inference-lsp`
> PATH. The client registers for `file`-scheme documents only: untitled buffers
get grammar-level syntax highlighting but no language-server features until saved
as `.inf` (the server's URI layer ignores non-file URIs by design). Resolution and
config-change logic are automated in `lsp-resolve.test.ts` and the start-timeout
helper in `timeout.test.ts`; the cases below need a live extension host (F5) and
a built `inference-lsp` binary.

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 13.1 | With `inference-lsp` in `~/.inference/bin` (or on PATH), open a `.inf` file | Output channel "Inference" logs `Language server started: {path} (managed|path)`. A second output channel "Inference Language Server" appears for server traces. | |
| 13.2 | Introduce a syntax/type error in the `.inf` file | Squiggles appear; Problems panel lists the diagnostic | |
| 13.3 | Hover a non-deterministic construct (e.g. `forall`) | Hover popup explains the operator | |
| 13.4 | Hover a variable or function name | Hover shows type information | |
| 13.5 | F12 (Go to Definition) on a function call | Cursor jumps to the function definition | |
| 13.6 | Trigger completion (Ctrl+Space) in a function body | Context-aware completion items appear | |
| 13.7 | Open the Outline view | Document symbols (functions, types) are listed | |
| 13.8 | Rename note | Rename (F2) is not provided yet -- no crash, VS Code reports no rename provider | |
| 13.9 | **Missing binary (quiet path):** remove `inference-lsp` from all locations, reload window | NO notification. Output channel logs `Language server not started: inference-lsp not found ...`. Toolchain-missing notification (if any) comes from the toolchain check only. | |
| 13.10 | **Out-of-the-box story:** from 13.9, run "Inference: Install Toolchain" and wait for success | Language server starts automatically after the install completes, WITHOUT a window reload (Output shows `Language server started: ...`) | |
| 13.11 | **Disable:** set `inference.lsp.enabled: false` while the server is running | Server stops (Output: "Language server stopped."); diagnostics disappear | |
| 13.12 | **Re-enable:** set `inference.lsp.enabled: true` | Server starts again without a reload | |
| 13.13 | **Custom path:** set `inference.lsp.path` to a valid binary | Server restarts using that path; Output shows `(settings)` as the source | |
| 13.14 | **Invalid custom path (no fallback):** set `inference.lsp.path` to a nonexistent path while managed/PATH binaries exist | Server stops and does NOT fall back; Output logs the path is not executable; no notification | |
| 13.15 | Ctrl+Shift+P > "Inference: Restart Language Server" | Server stops and starts; fresh `Language server started` line in Output | |
| 13.16 | **Toolchain switch pickup:** with the server running, run "Inference: Update Toolchain" or "Inference: Select Toolchain Version" and let it succeed | Server restarts automatically on the new toolchain's binary WITHOUT a manual restart or window reload (Output shows "Language server stopped." then a fresh `Language server started: ...`) | |
| 13.17 | Close VS Code / reload window | No orphan `inference-lsp` processes remain (check with `ps`/Task Manager) | |
| 13.18 | **Untitled buffer (by design):** create an untitled buffer and set its language to Inference | Syntax highlighting works; NO diagnostics/hover/goto (file-scheme document selector). Saving the buffer as `.inf` activates the full feature set. | |
| 13.19 | **Hung start:** point `inference.lsp.path` at a script that spawns but never answers initialize (e.g. `#!/bin/sh` + `sleep 1000`), restart the server | After 30s the attempt is abandoned: Output logs `Language server failed to start ... no response to the initialize request within 30s`, a warning notification with a "Show Output" button appears, the process is shut down, and later lifecycle commands (restart, disable) still work — the queue is not wedged | |
| 13.20 | **Disable during slow start:** with a slow-to-initialize server, set `inference.lsp.enabled: false` while the start is still in flight | The server ends up STOPPED once the in-flight start completes — the last setting wins regardless of interleaving | |
| 13.21 | **Protocol trace:** set `inference-lsp.trace.server` to `verbose` | "Inference Language Server" output channel logs LSP protocol traffic; setting back to `off` silences it | |

---

## 14. Proving & Proof Jobs

These cases need the extension host (F5), a proof server (hosted, or a local
deployment on `http://localhost`), and a service API key issued by its operator.
For "Prove This File", the installed `infc` must be the compiler the server
accepts (`GET /api/v1/meta` → `acceptedToolchain`).

| # | Step | Expected | Pass? |
|---|------|----------|-------|
| 14.1 | Without a key, open the Inference sidebar | Proof Jobs shows the welcome with "Set API Key"; Configuration > Proof Server shows "API key: not set" | |
| 14.2 | Run "Inference: Set Proof Server API Key" with a wrong key | "The proof server rejected this API key; nothing was stored." | |
| 14.3 | Same, with a valid key | "Connected to {server} as a {role} account"; the jobs list loads | |
| 14.4 | Edit an `.inf` without saving, click "Prove This File" in the editor title | The file is saved (status bar note, no dialog); progress shows compiler check → compile → upload; the upload notice appears once per server, after the compile and with no progress toast under it; `out/<file>.v` appears beside the source; the job panel opens and the job is selected in Proof Jobs | |
| 14.5 | Same, with a compiler the server does not accept | Modal names commit/ABI differences and yours vs accepted; nothing is compiled or uploaded. When the accepted compiler is a release, "Install X and Prove" switches the toolchain ("Inference toolchain vX is now the default.") and proves again | |
| 14.5a | Against a server without `acceptedToolchain` | "This proof server doesn't say which compiler it accepts" is asked once; "Continue for This Server" is remembered and not asked on the next Prove | |
| 14.6 | Cancel the progress notification during compilation | The build process stops; nothing is uploaded | |
| 14.7 | Prove an `.inf` with a syntax error, then one with a type error | "{file} has N compile errors. L:C message" with "Show Problems"; the Problems panel lists each error at its line (source "infc (proof build)"); editing the file clears them | |
| 14.7a | Prove `clamp.inf` containing `fn clamp` | Not uploaded: "the generated Rocq file defines “clamp” twice…"; "Go to fn clamp" selects the function; Problems shows it | |
| 14.7b | Prove an entry that imports a file with a syntax error (`use lib::broken;`); then fix `lib/broken.inf` and prove again | The error is listed under `lib/broken.inf`, not the entry; after the fixed build the entry is gone from Problems. Editing a file while its build runs leaves no stale entries for it | |
| 14.8 | Submit the same `.v` twice ("Submit Rocq File for Proof"); also re-prove an unchanged `.inf` whose job finished | The second submit opens the existing job with "already being proved" (running) or "this exact file was already proved … — {result}" with "Run Again" (finished) | |
| 14.9 | Watch a running job | The step row advances; obligations update in place (an expanded obligation stays open); the timer shows elapsed and remaining time; Activity groups lines by obligation, Steps/Agent/All and the text filter work and survive updates; the list keeps up to 2000 rows | |
| 14.10 | Cancel a running job (tree inline button or panel) while its worker is still starting | Confirmation mentions up to ~90 s; the job shows "Canceling…" with that explanation, then Canceled | |
| 14.11 | Open a finished Verified job | "Proved and independently verified" (green) only with the verifier's full acceptance; "Open proof", "Compare with input" and "Certificate" work; the compare is a read-only diff; "How this was verified" lists five passing checks and the assumptions | |
| 14.12 | Open a StructuralOnly job | "Structural validity only" (amber): not a functional-correctness result | |
| 14.12a | Open a job that failed to compile on the server | "The prover could not compile your file" with the first Rocq error and "Go to line N"; the line opens in the local `.v` when unchanged, else in the uploaded copy | |
| 14.12a2 | In a finished Verified job, expand a proved obligation → "Go to proof"; in a running or failed job, expand an obligation → "Go to theorem" | "Go to proof" opens the returned proof (read-only) at that theorem, not at a `TODO` marker; "Go to theorem" opens the submitted `.v` at the `Theorem` line (the local file when unchanged) | |
| 14.12b | Reload the window with a job panel open | The panel comes back and loads the job | |
| 14.12c | Switch to a light, dark and high-contrast theme with a panel open | Every state stays readable; focus outlines are visible when tabbing | |
| 14.12d | Start a proof, hide the Proof Jobs view and wait for it to finish | The status bar item shows the job and its progress; a notification reports the result with "Open" | |
| 14.13 | Run a finished job again from its menu | A new job starts from the stored input and opens | |
| 14.14 | Delete a finished job | Confirmation mentions purge within 7 days; the job leaves the list | |
| 14.15 | Filter by status, then "Load more…" past 50 jobs | Only that status is listed (view description shows it, the title bar shows "Show All Proof Jobs"); older jobs append | |
| 14.16 | Set `inference.prover.serverUrl` to `http://localhost:8088` against a local deployment | Jobs list, submit and live updates work over plain HTTP on loopback | |
| 14.17 | With jobs listed and a job panel open, change `inference.prover.serverUrl` (or clear the key) | Open job panels close and the list shows only the new server's jobs; nothing from the previous server reappears | |
| 14.18 | With a running job's panel in polling mode (block the stream, e.g. a proxy that drops SSE), let the job finish | The final events (`job.verifying`, `job.completed`) appear in the log without a manual refresh | |
| 14.19 | Cancel "Prove This File" while a slow compile runs | The progress ends promptly and no `infs`/`infc` process remains (`ps`) | |

