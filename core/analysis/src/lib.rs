#![warn(clippy::pedantic)]
//! Static Analysis Pass for the Inference Compiler
//!
//! This crate provides semantic analysis that validates invariants beyond what
//! the type checker covers. It operates on the fully-typed AST and runs after
//! type checking but before code generation.
//!
//! The type checker focuses on type correctness only — blocking dead-end type
//! errors that would prevent further analysis. Everything else (control flow,
//! codegen restrictions, lint warnings) is handled here.
//!
//! ## Current Analyses
//!
//! ### Control Flow (A001–A008)
//!
//! - A001: `break` must appear inside a loop body
//! - A002: `break` must not appear inside a non-deterministic block
//! - A003: `return` must not appear inside a loop body
//! - A004: Infinite loops (`loop { ... }`) must contain a `break` statement
//! - A005: `return` must not appear inside a non-deterministic block
//! - A006: Uzumaki (`@`) must not appear outside a non-deterministic block
//! - A007: Non-void functions must have a return on every execution path
//! - A008: Standalone uzumaki expression (not assigned to a variable)
//!
//! ### Lint Warnings (A009–A011)
//!
//! - A009: Enum definition with no variants
//! - A010: Method declares `self` but never accesses it
//! - A011: Struct definition with no fields and no methods. A field-less struct
//!   that declares methods is deliberately not warned: that is the supported
//!   method-namespace idiom, and A045 governs its values.
//!
//! ### Dead Code (A020)
//!
//! - A020: Unreachable code after `return`, `break`, or infinite loop
//!
//! ### Variable Initialization (A025)
//!
//! - A025: Variable declarations must have an initializer
//!
//! ### Codegen Restrictions (A012–A019, A022–A023, A026–A032, A038–A040)
//!
//! These rules describe constructs that are valid in the type system but cannot
//! be lowered by the current code generator.
//!
//! - A012: Compound literal (array or struct) passed directly as a function argument
//! - A014: Array uzumaki passed directly as a function argument
//! - A015: Compound literal (array or struct) in an unsupported expression position
//! - A016: Compound-returning function call in a general expression position
//! - A017: Compound-returning function call on the RHS of an assignment statement
//! - A018: Method call chained on the result of a compound-returning function
//! - A019: 64-bit integer used as an array index
//! - A022: Numeric literal out of range for its declared type
//! - A023: Uzumaki used in a variable reassignment (only `let` initializers allowed)
//! - A026: Nested compound type depth exceeds one level
//! - A027: Uzumaki on struct with compound fields (nested struct)
//! - A028: Uzumaki on array of structs
//! - A029: Compound literal in compound element assignment
//! - A030: (removed — uzumaki on scalar arrays now supported at any depth)
//! - A031: Unsupported expression form in compound-returning function return
//! - A032: A `const` declared inside a `spec` block (not yet implemented;
//!   module-scope `const` is supported)
//! - A038: Uzumaki (`@`) on a struct- or array-typed struct-literal field
//! - A039: Struct uzumaki (`@`) passed directly as a function argument
//! - A040: Uzumaki (`@`) on a struct- or array-typed array-literal element
//!
//! ### Syntactic Restrictions (A033, A046)
//!
//! - A033: Combined/adjacent prefix unary operators (`--x`, `-~x`, `!!x`, including parenthesized variants)
//! - A046: A unary minus applied to a numeric literal must be written glued to
//!   the digits. `-128` is one token whose text carries the sign; `- 128` is a
//!   negation of the bare literal `128`, which every later rule measures on its
//!   own — so the same value used to compile or fail depending on a space
//!   (`- 100` was accepted at `i8`, `- 128` was not). Rejecting the separated
//!   spelling leaves one canonical way to write a negative literal. A022 skips
//!   exactly the literals this rule claims, so the range check never reports a
//!   magnitude the author did not write; nothing is silently accepted, since
//!   every skipped literal is rejected here. Negating a non-literal (`- x`),
//!   `-(128)`, and binary subtraction are out of scope. See
//!   [`rules::spaced_negative_literal`].
//!
//! ### External Function Contracts (A024, A047)
//!
//! - A024: A call to an `external fn` that no `use … from` directive binds. A
//!   bound external lowers to a WASM import the static-merge linker satisfies, so
//!   calling one is supported everywhere — including from inside a `spec`. An
//!   unbound declaration names no module, so nothing supplies a body for the call
//!   to reach, in any mode. See [`rules::extern_function_call`].
//! - A047: A compound argument at a `mut` `external fn` parameter must be rooted
//!   at a `mut` binding. A linked external shares the caller's linear memory, so
//!   a struct or array argument reaches it as a raw pointer with no copy in
//!   between; `mut` on the declaration states that the foreign body may store
//!   through that pointer, and the linker checks the claim against the merged
//!   body. This is the one place a write to a binding is invisible in Inference
//!   source — the store lives in a `.wasm` the type checker never reads — so the
//!   call site must carry the statement instead. Scalars and enums are out of
//!   scope: neither passes a region. See [`rules::extern_mut_argument`].
//!
//! ### Recursion (A035)
//!
//! - A035: Direct or indirect (mutual) recursion is forbidden (Power of 10, Rule 1)
//!
//! ### Static Memory Footprint (A036, A058)
//!
//! - A036: Cumulative shadow-stack usage along a call chain must not exceed the
//!   stack the build's layout leaves once the program's static data is placed
//!   (64 KB by default, less what constant data needs). Because A035 makes the
//!   call graph acyclic, the worst-case usage is the maximum-weight root-to-leaf
//!   path (node weight = that function's frame size). The estimator
//!   over-approximates each frame to stay sound against codegen. At the
//!   Stellar target a method returning a 128-bit integer is charged the slot
//!   its contract wrapper lends it. See [`rules::stack_depth`].
//! - A058: The shadow stack and the constant data placed above it must fit the
//!   memory's pages. Together with A036 this proves a program never needs more
//!   linear memory than it declares; see [`rules::static_data_footprint`].
//!
//! ### Array Bounds (A037, A056, A057)
//!
//! - A037: A constant array index must be in bounds. When `arr[c]` has a literal
//!   index `c` and the array's type is `[T; length]`, the access is rejected if
//!   `c < 0` or `c >= length`. This is a compile-time check with zero runtime
//!   cost; dynamic (non-literal) indices are out of scope for this rule.
//! - A056: A dynamic array index must be proven in bounds. The runtime guard
//!   every such access carries traps on an out-of-range index, and a trap is a
//!   halt rather than a recovery, so a value-range analysis over the body must
//!   prove from the code the programmer wrote — an enclosing `if` or loop
//!   condition, an early exit, the index's initializer and arithmetic — that
//!   the guard is unreachable. An `assert` is not a source of facts. A build
//!   that chose [`BoundsChecks::OmitProven`] is handed the accesses it proves,
//!   and code generation omits their guards ([`ProvenInBounds`]). See
//!   [`rules::array_index_not_proven`].
//! - A057: An `assert` in executable code must not fail on every run that
//!   reaches it; such an `assert` is an unconditional halt written as a check,
//!   and would otherwise stand in for the recovery A056 asks a guard's failing
//!   branch to perform. See [`rules::assert_always_fails`].
//!
//! ### Duplicate Local Names (A041)
//!
//! - A041: A function-local name (`let` or `const`) may be declared at most once
//!   per function body. Reusing a name across disjoint sibling blocks is well
//!   typed but collides in the flat WebAssembly local namespace, so it is
//!   rejected with a rename-or-hoist hint. This is a simplicity and auditability
//!   rule — it preserves a 1:1 source-name to local to proof-index mapping per
//!   function — not a proof-soundness requirement.
//!
//! ### Non-Deterministic Constructs Outside `spec` (A042)
//!
//! - A042: The non-deterministic block forms (inline `forall`/`exists`/`assume`/
//!   `unique` blocks and the function-body-modifier form `fn f() forall { … }`)
//!   describe formal specifications and are valid only lexically inside a `spec`
//!   declaration. Used in a top-level function, a top-level struct method, or a
//!   block nested inside either, they are rejected. The check is lexical, hence
//!   independent of the compilation mode. Only the outermost non-det block on
//!   each path is reported.
//!
//! ### Reserved Export Names (A043)
//!
//! - A043: An entry-file top-level `pub fn` may not be named `memory` or
//!   `__stack_pointer`. Codegen exports such a function under its plain source
//!   name and separately reserves those names for the module's synthetic linear
//!   memory and stack-pointer exports; a user function with either name would
//!   produce a duplicate export name (invalid wasm) or hijack the standard
//!   `memory` export with a Function. The check is unconditional so the ABI
//!   surface does not depend on whether the program happens to use memory.
//!
//! ### Field-less Struct Values (A045)
//!
//! - A045: A struct with no fields occupies zero bytes, so it has no value
//!   representation: there is no memory region to hold, copy, or reason about one
//!   of its values. Such a type is rejected as a struct literal, as the declared
//!   type of a `let`/`const`, as a parameter, as a return type, as a struct field,
//!   and as a `self` receiver — with arrays of it looked through at any depth.
//!   Rejecting it as a *field* type collapses the transitive case (a struct all of
//!   whose fields are zero-sized is itself zero-sized) into the base case, so no
//!   value of a zero-sized type exists in an accepted program. *Declaring* a
//!   field-less struct stays legal: a field-less struct with associated functions
//!   is the supported method-namespace idiom (`E::helper()`), which needs no
//!   values. See [`rules::fieldless_struct_value`].
//!
//! ### Value Representation (A048, A049)
//!
//! Two more types that no value can be produced of, alongside the field-less
//! struct A045 covers above.
//!
//! - A048: `string` has no value representation in a compiled program. The type
//!   checker accepts `string` and `String` as builtin type names, but no phase
//!   after it can lower one — there is no layout in linear memory, no
//!   WebAssembly value type, and no proof term. A string literal, a `string`
//!   binding, parameter, return type or struct field is rejected, with arrays
//!   peeled at any depth. The type name is kept and the values rejected, so the
//!   author is told the feature is missing and what to model text with instead
//!   rather than that `string` is unknown. The `self` receiver is a documented
//!   non-scope. This is a gate on an unimplemented feature: it
//!   is deleted whole the day strings land. See [`rules::string_not_supported`].
//! - A049: the unit type has no value representation. `()` is legitimate as the
//!   *absence* of a value — a return type of `()`, or nothing at all —
//!   and illegitimate as a value: a parameter declared `()` is given no argument
//!   slot, a binding of it has nothing to store, an array of it has no element
//!   size, and a struct field of it has no meaningful offset. The return
//!   position is deliberately not covered, and a unit literal standing as the
//!   whole expression of a `return` or of an expression statement is exempt,
//!   because the parser spells a bare `return;` with a synthesized one. The rule
//!   generalizes the linker's existing extern-only rejection of a unit parameter
//!   to every function and moves it to analysis. See [`rules::unit_as_value`].
//!
//! ### Unnamed Parameters (A050)
//!
//! - A050: a parameter of a function with a body must be written with a name or
//!   with `_`. A parameter with no name can be neither read in the body nor
//!   labelled at a call site, and the language already has one spelling for
//!   that: `_: T` says the parameter is present and deliberately unused, while a
//!   bare `T` says nothing at all, leaving two spellings for one thing. The
//!   reported index counts the declared parameters from zero with a `self`
//!   receiver excluded, matching the numbering the type checker's own argument
//!   messages use. `external fn` keeps the form, because an extern declares an
//!   ABI signature with no body to read a parameter in. Unlike A048 and A049
//!   this is not a gate on an unimplemented feature — `_: T` is supported — but
//!   a removal of the weaker of two spellings, as A033 and A046 already do. See
//!   [`rules::unnamed_parameter`].
//!
//! ### Generic Code (A051)
//!
//! - A051: generic code has no lowering, and neither a type parameter nor a type
//!   argument may be written. The type checker infers a type argument at each
//!   call site and checks the body against it, but nothing carries that
//!   substitution further: the compiler does not monomorphize, so a type
//!   parameter reaches code generation standing for no type at all. A type
//!   *argument* has no declaration to apply to in the first place — a struct, an
//!   enum and an `external fn` each declare a bare name, and only a function
//!   binds a type parameter. Rejected are a `fn` declaring type
//!   parameters (one finding per declaration, no reachability filter and no
//!   entry-point carve-out), a type application as a parameter, return type,
//!   struct field, or the declared type of a `let` or `const`, and a type
//!   application in expression position at any depth. Function types are a
//!   documented non-scope. Only the declaration half is a gate on an
//!   unimplemented feature; the type-application half states a property of the
//!   language and survives monomorphization. See
//!   [`rules::generic_not_supported`].
//!
//! ### Arithmetic Overflow Known Before the Program Runs (A052, A059)
//!
//! - A052: an operation whose operands fold to constants and whose result leaves
//!   the type it is performed at is rejected, because `+`, `-`, `*` and unary
//!   `-` trap on such a result: it is not a value the program computes but a
//!   trap it takes on every run that reaches it, and no envelope or
//!   specification recovers it. Literals, function-body `const` bindings,
//!   parentheses, annotations and nested arithmetic fold; a `let` binding and a
//!   call do not. An operator inside a `wrapping(...)` is exempt and folds
//!   modularly, that spelling being the only way left to write a constant that
//!   wraps. An operation with an operand A022 owns is skipped, so a literal out
//!   of range is one finding rather than two. An `as` conversion folds too: to
//!   its operand's value when the target holds it, to the wrap under
//!   `wrapping(...)`, and to nothing when a checked one cannot hold it. See
//!   [`rules::constant_arithmetic_overflow`].
//! - A059: a checked `as` conversion that can lose a value, whose operand folds
//!   to a constant outside the target, is rejected for the same reason: it traps
//!   on every run that reaches it. It runs on A052's walk with A052's fold, so a
//!   conversion of an overflowing operation is A052's finding alone, and
//!   `wrapping(A + B) as u8` is a conversion of the wrapped sum. A conversion
//!   inside a `wrapping(...)` is exempt. The operand folds only as far as A052's
//!   fold reaches, so a module-scope constant operand is not folded and its
//!   conversion is left to the run-time guard. See
//!   [`rules::conversion_always_traps`].
//!
//! ### Operators on `@` (A060)
//!
//! - A060: `-@`, `~@` and `!@` are rejected. Each can be exactly the values `@`
//!   can be, so the operator changes nothing, while `-@` reads as a restriction
//!   to negative numbers. A restriction is stated with `assume`. See
//!   [`rules::negated_uzumaki`].
//!
//! ### Struct and array comparisons (A061)
//!
//! - A061: the right operand of a struct or array `==` or `!=` must not
//!   contain a call. The comparison reads the left operand after the right one
//!   is evaluated, so a call there could change the value being compared. The
//!   call's result is bound with `let` first. See
//!   [`rules::call_in_compound_comparison`].
//!
//! ### Arithmetic-Mode Annotations (A053, A054)
//!
//! - A053: `checked(e)` and `wrapping(e)` must contain an operator to govern.
//!   The annotation reaches the `+`, `-`, `*`, unary `-` and lossy `as`
//!   conversions written between its own parentheses and nothing else — not a
//!   conversion that cannot lose a value, not the body of a function called
//!   inside it, and not a glued negative literal such as `-2147483648`, which is
//!   one token carrying its own sign rather than a negation. An error rather
//!   than a warning, because this is a typo: the annotation is somewhere other
//!   than where it was meant to go, and no default makes it right. Two wordings,
//!   because a `wrapping(...)` with nothing to govern is inert while a
//!   `checked(...)` reads as a guarantee nothing backs. See
//!   [`rules::arith_mode_governs_nothing`].
//! - A054: an annotation naming the mode already in force where it is written —
//!   from the language's default at the top level, or from an enclosing
//!   annotation of the same mode — changes no arithmetic. A **warning**: which
//!   spelling is redundant is decided by the default, so a rule that made the
//!   redundant one a hard error would break source the previous release taught
//!   people to write. The comparison is against the enclosing effective mode, so
//!   `checked(a * wrapping(b + c))` is redundant nowhere; a stack of same-mode
//!   annotations reports its outermost member once, the convention A048 and A049
//!   already use. An annotation A053 owns is skipped. See
//!   [`rules::arith_mode_changes_nothing`].
//!
//! ### Target Limits (A055)
//!
//! - A055: a function's parameters must fit the words the runtime its build
//!   targets can declare for one function. Only `spacewasm` sets such a limit:
//!   its interpreter counts a function's parameters in four-byte words — two for
//!   `i64` and `u64`, one for any other type, a struct or an array being passed
//!   as its address — and keeps the count in a single byte, so 255 is the most a
//!   function may declare. The count is the signature code generation emits:
//!   the declared parameters, a `self` receiver, and the hidden pointer a struct
//!   or array result is written through. Every function the artifact defines is
//!   measured — top-level functions and struct methods, not a `spec`, which a
//!   compile-mode build strips, and not an `external fn`, which is an import.
//!   The target comes from [`AnalysisOptions::target`], and the rule is silent
//!   for every other one. The post-link conformance check still asks the same
//!   question of the finished module, which is the only place a function a
//!   linked module brings in is measured. See [`rules::param_words_exceeded`].
//!
//! ## Pipeline Position
//!
//! ```text
//! parse -> type_check -> analyze -> codegen
//! ```
//!
//! The `analyze()` function is called by the orchestration layer in
//! `core/inference/src/lib.rs` after type checking succeeds.
//!
//! ## Rule Architecture
//!
//! Each analysis check is an independent struct implementing the [`rule::Rule`]
//! trait. Rules are registered in [`rules::all_rules()`] and executed
//! sequentially. The [`rule!`] macro reduces boilerplate for rule definitions.
//!
//! ## Design
//!
//! This crate depends on `inference-ast` and `inference-type-checker`, on
//! `inference-compiler-interface` for the build settings some rules measure a
//! program against, and on `inference-fn-key` for the function identity it
//! shares with code generation. The entry point accepts `&TypedContext` from the
//! type checker.

use inference_type_checker::typed_context::TypedContext;

mod call_graph;
pub mod errors;
mod range;
pub mod rule;
pub mod rules;
mod walker;

use errors::{AnalysisErrors, AnalysisResult, Severity};

pub use rules::array_index_not_proven::ProvenInBounds;
pub use rules::param_words_exceeded::param_words;
pub use rules::stack_depth::estimate_frame_sizes;

/// Re-exported because [`errors::AnalysisDiagnostic::LiteralOutOfRange`] carries
/// one: a consumer that destructures that diagnostic would otherwise need a
/// direct dependency on the type checker to name the field's type.
pub use inference_type_checker::errors::TypeMismatchContext;

/// Re-exported because [`AnalysisOptions::target`] and
/// [`AnalysisOptions::bounds_checks`] are these: a caller that can set the
/// fields must be able to build the values, without a direct dependency on
/// `inference-compiler-interface` to name their types.
pub use inference_compiler_interface::{BoundsChecks, MemoryLayout, MemoryRequest, TargetName};

/// The facts about the artifact a program will be compiled into that some rules
/// must measure the program against.
///
/// A rule of this kind is not checking a property of the source alone: A036 asks
/// whether a call chain's frames fit the shadow stack the emitted module will
/// actually declare, which is a code generation setting, and A055 whether each
/// function's parameters fit the runtime the module is built for. Carrying the
/// settings here is what lets the answer follow the build instead of a constant
/// that has to be kept in sync by hand.
///
/// One setting is read by no rule but by the analysis itself:
/// [`Self::bounds_checks`] decides whether a passing analysis also hands code
/// generation the accesses it proved in bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnalysisOptions {
    /// The linear memory the build declares, as resolved from its request and
    /// before the program's static data is placed in it. A036 measures the
    /// deepest call chain against the stack this leaves once the data is
    /// placed, and A058 judges the stack and the data together against the
    /// pages. Must be the layout code generation is handed for the same build:
    /// both place the same data the same way, so they then agree on the stack
    /// the artifact has.
    pub layout: MemoryLayout,
    /// The runtime the build targets. A055 measures each function's parameter
    /// words against the limit that runtime sets, and is silent for a runtime
    /// that sets none. A036 charges the stack a Stellar contract's wrapper takes
    /// for a 128-bit result. Must name the target code generation builds for, or
    /// the rules police a runtime the artifact is not built for — refusing a
    /// program that builds, or passing one that the post-link check then refuses
    /// without a source location or that overflows its stack when it runs.
    pub target: TargetName,
    /// Which array accesses the build keeps a runtime bounds guard on. Under
    /// [`BoundsChecks::OmitProven`] a passing analysis carries the accesses it
    /// proved in bounds ([`AnalysisResult::proven_in_bounds`]), read off the
    /// same range analysis A056 runs for its findings; under
    /// [`BoundsChecks::All`] no build reads them, so they are not computed and
    /// the set is empty. Must name the policy code generation builds under, or
    /// the build either pays for proofs it discards or omits no guard at all.
    ///
    /// [`AnalysisResult::proven_in_bounds`]: errors::AnalysisResult::proven_in_bounds
    pub bounds_checks: BoundsChecks,
}

/// Implemented by hand rather than derived: a derived `Default` would give a
/// zero-byte budget, under which every program that touches memory fails. The
/// values here are the stack region a default build emits and the target a
/// build gets when it names none.
impl Default for AnalysisOptions {
    fn default() -> Self {
        Self {
            layout: MemoryLayout::default(),
            target: TargetName::DEFAULT,
            bounds_checks: BoundsChecks::DEFAULT,
        }
    }
}

/// Performs static analysis on the typed AST under the default artifact
/// settings.
///
/// This is the *default-artifact* entry point: the default memory layout and
/// the default target. A caller that configures either for code generation
/// must call [`analyze_with_options`] instead and pass the matching settings,
/// or a rule measures the program against an artifact that is not the one
/// being built — A036 against a shadow stack the artifact does not have, and
/// A055 against the default target, which sets no parameter-word limit.
///
/// # Errors
///
/// See [`analyze_with_options`].
pub fn analyze(typed_context: &TypedContext) -> Result<AnalysisResult, AnalysisErrors> {
    analyze_with_options(typed_context, AnalysisOptions::default())
}

/// Performs static analysis on the typed AST under the given artifact settings.
///
/// Runs all registered analysis rules and collects findings. Rules cover
/// control flow validation, lint warnings, and codegen restrictions. See the
/// module-level documentation for the full rule list.
///
/// # Errors
///
/// Returns `AnalysisErrors` if any `Error`-severity findings are produced.
/// All findings are collected before returning, allowing the user to see all
/// issues at once. `Warning`-severity findings are returned via `AnalysisResult`
/// on both success and error paths.
///
/// A passing result under [`BoundsChecks::OmitProven`] also carries the array
/// accesses proven in bounds ([`AnalysisResult::proven_in_bounds`]), which code
/// generation reads to omit their runtime guards. They are computed only when
/// the build will omit a guard, since the default build keeps every one and
/// would discard them, and then in the same pass that produces A056's
/// findings; they are returned only once every rule has passed, since a proof
/// about a program that does not compile has no build to reach.
///
/// [`AnalysisResult::proven_in_bounds`]: errors::AnalysisResult::proven_in_bounds
pub fn analyze_with_options(
    typed_context: &TypedContext,
    options: AnalysisOptions,
) -> Result<AnalysisResult, AnalysisErrors> {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut infos = Vec::new();
    let mut proven = rules::array_index_not_proven::ProvenInBounds::default();
    let a056 = rule::Rule::id(&rules::array_index_not_proven::ArrayIndexNotProven);
    for &r in rules::all_rules() {
        // A build that omits proven guards needs A056's proofs as well as its
        // findings, and both come from one run of the range analysis.
        let findings = if options.bounds_checks.omits_proven() && r.id() == a056 {
            let (findings, proofs) = rules::array_index_not_proven::check_and_prove(typed_context);
            proven = proofs;
            findings
        } else {
            r.check(typed_context, options)
        };
        match r.severity() {
            Severity::Error => errors.extend(findings),
            Severity::Warning => warnings.extend(findings),
            Severity::Info => infos.extend(findings),
        }
    }
    if errors.is_empty() {
        Ok(AnalysisResult::new(warnings, infos).with_proven_in_bounds(proven))
    } else {
        Err(AnalysisErrors::new(errors, warnings, infos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::{AnalysisDiagnostic, NonDetBlockKind};
    use inference_ast::nodes::Location;

    fn dummy_location() -> Location {
        Location::default()
    }

    #[test]
    fn rule_ids_match_diagnostic_rule_ids() {
        let diagnostics: Vec<AnalysisDiagnostic> = vec![
            AnalysisDiagnostic::BreakOutsideLoop { location: dummy_location() },
            AnalysisDiagnostic::BreakInsideNonDetBlock { location: dummy_location(), block_kind: NonDetBlockKind::Forall },
            AnalysisDiagnostic::ReturnInsideLoop { location: dummy_location() },
            AnalysisDiagnostic::InfiniteLoopWithoutBreak { location: dummy_location() },
            AnalysisDiagnostic::ReturnInsideNonDetBlock { location: dummy_location(), block_kind: NonDetBlockKind::Forall },
            AnalysisDiagnostic::UzumakiOutsideNonDetBlock { location: dummy_location() },
            AnalysisDiagnostic::MissingReturn { function_name: "f".to_string(), location: dummy_location() },
            AnalysisDiagnostic::StandaloneUzumaki { location: dummy_location() },
            AnalysisDiagnostic::EmptyEnumDefinition { name: "E".to_string(), location: dummy_location() },
            AnalysisDiagnostic::MethodNeverAccessesSelf { struct_name: "S".to_string(), method_name: "m".to_string(), location: dummy_location() },
            AnalysisDiagnostic::EmptyStructDefinition { name: "S".to_string(), location: dummy_location() },
            AnalysisDiagnostic::CompoundLiteralAsArgument { kind: "Array", location: dummy_location() },
            AnalysisDiagnostic::ArrayUzumakiAsArgument { location: dummy_location() },
            AnalysisDiagnostic::CompoundLiteralInUnsupportedPosition { kind: "struct", location: dummy_location() },
            AnalysisDiagnostic::CompoundReturnCallInExpressionPosition { location: dummy_location() },
            AnalysisDiagnostic::CompoundReturnCallInAssignment { location: dummy_location() },
            AnalysisDiagnostic::MethodCallChainOnCompoundReturn { location: dummy_location() },
            AnalysisDiagnostic::ArrayIndex64Bit { found: "i64".to_string(), location: dummy_location() },
            AnalysisDiagnostic::DeadCode { terminator: "return", location: dummy_location() },
            AnalysisDiagnostic::LiteralOutOfRange { value: "256".to_string(), type_name: "u8".to_string(), min: 0.into(), max: 255.into(), type_source: None, location: dummy_location() },
            AnalysisDiagnostic::UzumakiInReassignment { location: dummy_location() },
            AnalysisDiagnostic::ExternFunctionCall { name: "print".to_string(), location: dummy_location() },
            AnalysisDiagnostic::UninitializedVariable { name: "x".to_string(), location: dummy_location() },
            AnalysisDiagnostic::NestedCompoundDepthExceeded { outer: "Outer".to_string(), field: "inner".to_string(), ty: "Inner".to_string(), location: dummy_location() },
            AnalysisDiagnostic::UzumakiOnNestedStruct { name: "Outer".to_string(), location: dummy_location() },
            AnalysisDiagnostic::UzumakiOnStructInArray { location: dummy_location() },
            AnalysisDiagnostic::CompoundLiteralInCompoundAssign { location: dummy_location() },
            AnalysisDiagnostic::UnsupportedCompoundReturnExpression { location: dummy_location() },
            AnalysisDiagnostic::ConstInSpecNotSupported { name: "X".to_string(), spec_name: "S".to_string(), location: dummy_location() },
            AnalysisDiagnostic::CombinedUnaryOperators { op_outer: "-", op_inner: "~", location: dummy_location() },
            AnalysisDiagnostic::VisibilityInsideSpec { spec_name: "S".to_string(), def_name: "f".to_string(), def_kind: "fn", location: dummy_location() },
            AnalysisDiagnostic::RecursionDetected { cycle: "f -> f".to_string(), location: dummy_location() },
            AnalysisDiagnostic::StackDepthExceeded { chain: errors::StackChain { frames: Vec::new() }, layout: MemoryLayout::default(), location: dummy_location() },
            AnalysisDiagnostic::ArrayIndexConstOutOfBounds { index: "3".to_string(), length: 3, location: dummy_location() },
            AnalysisDiagnostic::UzumakiOnCompoundField { field: "i".to_string(), ty: "Inner".to_string(), location: dummy_location() },
            AnalysisDiagnostic::StructUzumakiAsArgument { location: dummy_location() },
            AnalysisDiagnostic::UzumakiOnCompoundArrayElement { ty: "Point".to_string(), location: dummy_location() },
            AnalysisDiagnostic::DuplicateLocalName { name: "x".to_string(), location: dummy_location(), first_location: dummy_location() },
            AnalysisDiagnostic::NonDetOutsideSpec { location: dummy_location(), block_kind: NonDetBlockKind::Forall },
            AnalysisDiagnostic::ReservedExportName { name: "memory".to_string(), location: dummy_location() },
            AnalysisDiagnostic::ShiftCountOutOfRange { value: "32".to_string(), type_name: "i32".to_string(), max: 31, location: dummy_location() },
            AnalysisDiagnostic::FieldLessStructValue { name: "E".to_string(), position: "a struct literal", location: dummy_location() },
            AnalysisDiagnostic::SpacedNegativeLiteral { value: "128".to_string(), location: dummy_location() },
            AnalysisDiagnostic::ExternWriteThroughImmutableArgument { arg: "arr".to_string(), param: "a".to_string(), callee: "sort_pair".to_string(), ty: "[i32; 2]".to_string(), root: errors::ImmutableArgumentRoot::Binding, location: dummy_location() },
            AnalysisDiagnostic::StringNotSupported { position: "the type of a string literal", location: dummy_location() },
            AnalysisDiagnostic::UnitAsValue { position: "a value", location: dummy_location() },
            AnalysisDiagnostic::UnnamedParameter { function: "f".to_string(), index: 0, ty: "i32".to_string(), location: dummy_location() },
            AnalysisDiagnostic::GenericNotSupported { site: errors::GenericSite::Declaration { function: "f".to_string(), params: "T'".to_string() }, location: dummy_location() },
            AnalysisDiagnostic::ConstantArithmeticOverflow { expression: "max + 1".to_string(), operands: errors::FoldedOperands::Binary(2_147_483_647.into(), 1.into()), op: inference_ast::nodes::GuardedOp::Add, number: inference_type_checker::type_info::NumberType::I32, exact: errors::ExactValue::Exact(2_147_483_648_i64.into()), wrapped: (-2_147_483_648).into(), location: dummy_location() },
            AnalysisDiagnostic::ArithModeGovernsNothing { mode: inference_ast::nodes::ArithMode::Wrapping, location: dummy_location() },
            AnalysisDiagnostic::ArithModeChangesNothing { mode: inference_ast::nodes::ArithMode::Wrapping, enclosure: errors::RedundantArithMode::AgainstTheDefault, location: dummy_location() },
            AnalysisDiagnostic::ParamWordsExceeded { function: "f".to_string(), words: errors::ParamWords { receiver: false, params: Vec::new(), result_pointer: None }, location: dummy_location() },
            AnalysisDiagnostic::ArrayIndexNotProvenInBounds { index: Some("i".to_string()), number: inference_type_checker::type_info::NumberType::I32, length: 8, lo: -1, hi: 7, location: dummy_location() },
            AnalysisDiagnostic::AssertAlwaysFails { location: dummy_location() },
            AnalysisDiagnostic::StaticDataExceedsMemory { data: errors::ConstantData { items: Vec::new(), total: 0 }, refusal: inference_compiler_interface::StaticDataError { data_bytes: 0, stack_bytes: 0, stack_requested: false, pages: 1 }, chain_bytes: 0, layout: MemoryLayout::default(), location: dummy_location() },
            AnalysisDiagnostic::ConversionAlwaysTraps { expression: "X as u8".to_string(), operand_source: "X".to_string(), value: 300.into(), from: inference_type_checker::type_info::NumberType::U16, to: inference_type_checker::type_info::NumberType::U8, wrapped: 44.into(), location: dummy_location() },
            AnalysisDiagnostic::NegatedUzumaki { op: "-", restriction: "x < 0", location: dummy_location() },
            AnalysisDiagnostic::CallInCompoundComparison { operator: "==", location: dummy_location() },
        ];

        let rules = rules::all_rules();
        assert_eq!(rules.len(), diagnostics.len(), "rule count must match diagnostic variant count");

        for (rule, diag) in rules.iter().zip(diagnostics.iter()) {
            assert_eq!(
                rule.id(),
                diag.rule_id(),
                "Rule '{}' has id '{}' but its diagnostic variant has rule_id '{}'",
                rule.name(),
                rule.id(),
                diag.rule_id()
            );
        }
    }
}
