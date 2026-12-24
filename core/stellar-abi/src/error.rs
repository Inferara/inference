//! Every way the rewrite refuses a module.
//!
//! One variant per refusal, each naming the export it is about and the element
//! that made it inadmissible, because the reader of the message is looking at
//! Inference source and needs to know which declaration to change.

use thiserror::Error;

use crate::meta::STELLAR_ENV_PROTOCOL;
use crate::rewrite::{MAX_EXPORT_NAME_BYTES, MAX_VAL_PARAMETERS};
use crate::spec::MAX_INPUT_NAME_BYTES;

/// Why a module cannot become a Soroban contract.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StellarAbiError {
    /// A contract with no methods can be uploaded and never called.
    #[error("the module exports no function, so the contract would have no method to call")]
    NoExportedFunctions,

    /// An exported function the descriptor does not describe. Shipping it would
    /// mean a method that is reachable by name and fails every call, so the
    /// mismatch is refused rather than carried.
    #[error(
        "the module exports `{export}`, which the export descriptor does not describe, so its \
         parameter and return types are unknown"
    )]
    UnknownExport { export: String },

    /// A described export the module does not have. The linker renames nothing
    /// today, so this means the function was dropped, and the contract would be
    /// silently missing a method.
    #[error(
        "the export descriptor describes `{export}`, which the linked module does not export, so \
         the contract would be missing that method"
    )]
    MissingExport { export: String },

    /// The host turns a method name into a `Symbol`, and the empty string is not
    /// one.
    #[error("an exported function has an empty name, which is not a callable contract method")]
    EmptyExportName,

    /// Over the `Symbol` limit: no caller can express the name, so the method is
    /// unreachable however it is invoked.
    #[error(
        "the export `{export}` is {len} bytes long; a contract method name is at most \
         {MAX_EXPORT_NAME_BYTES} bytes, and a longer one cannot be named by any caller"
    )]
    ExportNameTooLong { export: String, len: usize },

    /// The host reserves the `__` prefix and refuses to dispatch to it.
    #[error(
        "the export `{export}` starts with `__`, a prefix the host reserves: the method uploads \
         and then refuses every call with `can't invoke a reserved function directly`"
    )]
    ReservedExportName { export: String },

    /// Outside `[A-Za-z0-9_]`, so the name is not a `Symbol` and no caller can
    /// express it.
    #[error(
        "the export `{export}` contains `{offending}`; a contract method name may hold only \
         letters, digits and `_`, and a name with anything else cannot be reached by any caller"
    )]
    ExportNameNotASymbol { export: String, offending: char },

    /// Past the host's argument-count limit.
    #[error(
        "the export `{export}` takes {count} parameters; a contract method takes at most \
         {MAX_VAL_PARAMETERS}"
    )]
    TooManyParameters { export: String, count: usize },

    /// A parameter type outside the scalar set.
    #[error(
        "the export `{export}` takes `{ty}` at parameter {position}; a contract method parameter \
         must be `u32`, `i32`, `u128`, `i128` or `bool`"
    )]
    UnsupportedParameter {
        export: String,
        /// One-based, counting the parameters as the source declared them.
        ///
        /// A user can reach this refusal and the source-level gate's for the
        /// same mistake — the gate refuses what it can see, this pass refuses
        /// what reaches it — and two logs numbering the same parameter
        /// differently would read as two different defects.
        position: usize,
        ty: String,
    },

    /// A return type outside the scalar set.
    #[error(
        "the export `{export}` returns `{ty}`; a contract method must return `u32`, `i32`, \
         `u128`, `i128`, `bool` or nothing"
    )]
    UnsupportedReturn { export: String, ty: String },

    /// A parameter with no name: one the source wrote as `_`, which the
    /// descriptor records as `None`, or one a hand-built descriptor names with
    /// the empty string, which would give a caller the flag `--`.
    ///
    /// The contract spec records every parameter by name, and that name is how
    /// a caller reaches it: `stellar contract invoke` takes each argument as a
    /// `--<name>` flag. A parameter with none cannot be described, and
    /// inventing one would publish a name the author never wrote.
    #[error(
        "the export `{export}` gives parameter {position} no name — `_` in the source, or an \
         empty name in the descriptor; a contract method's parameters are named, because the \
         `contractspecv0` section records each one by name and `stellar contract invoke` takes \
         each argument as a `--<name>` flag, so name the parameter"
    )]
    UnnamedParameter {
        export: String,
        /// One-based, as [`StellarAbiError::UnsupportedParameter`] counts.
        position: usize,
    },

    /// A parameter name wider than the field the contract spec records it in.
    #[error(
        "the export `{export}` names parameter {position} `{name}`, which is {len} bytes long; \
         a contract method's parameter name is at most {MAX_INPUT_NAME_BYTES} bytes, the width \
         of the `contractspecv0` section's input-name field, so shorten it"
    )]
    ParameterNameTooLong {
        export: String,
        /// One-based, as [`StellarAbiError::UnsupportedParameter`] counts.
        position: usize,
        name: String,
        len: usize,
    },

    /// Two parameters the `stellar` CLI cannot tell apart: one whose name is
    /// the second flag the CLI derives for the other, such as `x` beside `_x`,
    /// `X` or `x_`, or two whose names are identical.
    ///
    /// The contract spec records both as written and describes the method
    /// correctly; what fails is reaching the two apart. `stellar contract
    /// invoke` gives every parameter the flag `--<name>` and a second one, the
    /// name in kebab case (`build_custom_cmd`, `stellar-cli` 28.0.0;
    /// [`inference_wasm_codegen::stellar_cli_flag_alias`]), and resolves a flag
    /// to whichever parameter claims it first, in an order that changes from
    /// run to run; `tests/tests/stellar/MEASURED_ABI.md` records how often such
    /// calls failed, with the CLI itself and with a replica of its argument
    /// table. Names whose second flags merely agree, such as `_x` and `__x`,
    /// keep a flag each and are admitted. An exact duplicate is refused here
    /// too; only a hand-built descriptor carries one, since the type checker's
    /// `DuplicateParameterName` keeps it out of every descriptor built from
    /// source.
    #[error(
        "the export `{export}` names parameter {first} `{first_name}` and parameter {second} \
         `{second_name}`, which claim one `stellar` CLI flag: {claim}; the `stellar` CLI gives \
         every parameter a second flag in kebab case and resolves a flag to whichever \
         parameter claims it first, in an order that changes from run to run, so a call may \
         reach the wrong parameter or be refused, so rename one of them",
        claim = flag_claim(.first_name, .second_name, .flag)
    )]
    ParameterNamesCollide {
        export: String,
        /// One-based position of the earlier parameter of the two, as
        /// [`StellarAbiError::UnsupportedParameter`] counts: the earliest
        /// parameter that collides with a later one.
        first: usize,
        /// One-based position of the later one: the earliest parameter after
        /// `first` that collides with it.
        second: usize,
        first_name: String,
        second_name: String,
        /// The flag both claim, without its `--`: the name of one of the two
        /// and the second flag the CLI derives for the other, or the name of
        /// both when they are identical.
        flag: String,
    },

    /// A struct or array return, which is passed through a hidden pointer into
    /// linear memory and has no `Val` counterpart.
    #[error(
        "the export `{export}` returns the compound type `{ty}` through a pointer into linear \
         memory, which a contract method cannot give back to a caller"
    )]
    CompoundReturn { export: String, ty: String },

    /// The descriptor and the module disagree about an export's WebAssembly
    /// signature, which means one of them is describing a different function.
    #[error(
        "the export `{export}` is described as `{expected}` but the module declares it as \
         `{found}`, so the descriptor and the module disagree about what it is"
    )]
    DescriptorDisagreesWithModule {
        export: String,
        expected: String,
        found: String,
    },

    /// A 128-bit return from a module exporting no `__stack_pointer`.
    ///
    /// The result comes back through a pointer the wrapper supplies, into
    /// memory it takes off the shadow stack. Code generation exports that
    /// global for every module with a memory, and a function returning through
    /// a pointer needs a memory, so only a hand-built module lacks one.
    #[error(
        "the export `{export}` returns `{ty}` through a pointer into linear memory, and the \
         module exports no `__stack_pointer` global to take that memory from"
    )]
    NoResultSlot { export: String, ty: String },

    /// Something that may hold a function index this pass cannot move, in a
    /// contract whose functions have to move.
    ///
    /// A 128-bit integer in a signature makes the contract import host
    /// functions, and imported functions come first in the index space. An
    /// index left behind would still resolve, to the wrong function, so the
    /// module is refused instead. Nothing the toolchain builds earns this.
    #[error(
        "{part} may name a function by its index, and this pass does not know how to update it; \
         a contract with a `u128` or `i128` in a method's signature imports host functions, \
         which moves every function index"
    )]
    CannotRenumber { part: String },

    /// A surviving import, which the program declared: the wrappers' own are
    /// added after this check. Every host function a program may name is a
    /// separate design question, and the convention behind them all is unbound
    /// at this target.
    #[error(
        "the module imports `{module}::{name}`; a contract may import only host functions, and \
         such an import is refused at this target until the Soroban host-call convention is \
         bound"
    )]
    ImportsUnsupported { module: String, name: String },

    /// A start function, which would run at instantiation, outside any call.
    #[error(
        "the module declares function {function} as its start function; a contract is entered \
         only through a method call"
    )]
    StartSectionPresent { function: u32 },

    /// The module already carries one of the three sections this pass writes —
    /// `contractspecv0`, `contractmetav0` or `contractenvmetav0` — so it has
    /// already been rewritten into a contract. Rewriting it again would wrap
    /// the wrappers and write that section a second time, and a second copy is
    /// not merely redundant. A spec reader either takes the first
    /// `contractspecv0` it meets, as `soroban_spec::read::raw_from_wasm`
    /// (`soroban-spec` 28.0.0) does, or merges every copy, and neither
    /// describes the contract this pass produced.
    ///
    /// For `contractspecv0` and `contractmetav0` only a caller of the library
    /// API reaches this today. `infc` always links before it rewrites, and the
    /// static-merge linker drops every custom section it does not name, so a
    /// foreign `.wasm` built with the Soroban SDK arrives here stripped of its
    /// sections. Should the linker ever carry a foreign module's custom sections
    /// through, such a dependency would be refused here as already rewritten,
    /// and this variant is where that would surface.
    #[error(
        "the module already carries a `{section}` section, one of the three this pass writes, \
         so it has already been rewritten into a contract; rewriting it again would wrap the \
         wrappers and append a second `{section}` after the first, and a reader takes the \
         first copy it meets — the one already there — or merges both, and neither is the \
         section this pass wrote"
    )]
    AlreadyAContract { section: String },

    /// A declared environment protocol older than the one Soroban arrived in.
    /// The section it would produce is well formed, so nothing refuses it until
    /// upload, where every host that has ever existed refuses it.
    #[error(
        "the declared environment protocol {protocol} predates Soroban, which arrived in \
         protocol {STELLAR_ENV_PROTOCOL}; a contract declaring it is well formed and no host \
         has ever accepted one"
    )]
    ProtocolPredatesSoroban { protocol: u32 },

    /// More than one `name` custom section. WebAssembly permits repeated custom
    /// sections and no validator rejects them, but this pass extends exactly one
    /// function-name map and has no way to say which of two a reader would
    /// believe.
    #[error(
        "the module carries more than one `name` custom section; this pass extends exactly one \
         function-name map and cannot tell which of them names the module's functions"
    )]
    MultipleNameSections,

    /// The bytes are not a WebAssembly module this pass can read.
    #[error("the module could not be parsed: {reason}")]
    MalformedModule { reason: String },

    /// The module uses something outside WebAssembly 1.0, which is the dialect a
    /// Soroban host runs.
    #[error("the module is not a WebAssembly 1.0 module, which a contract must be: {reason}")]
    InputNotWasm1 { reason: String },

    /// The rewrite produced a module that does not validate. Nothing is written:
    /// this is a defect in this pass, reported rather than shipped.
    #[error("the Val ABI rewrite produced a module that does not validate: {reason}")]
    RewrittenNotWasm1 { reason: String },
}

/// Which of two colliding parameter names the contested flag belongs to, in
/// the words of [`StellarAbiError::ParameterNamesCollide`].
fn flag_claim(first_name: &str, second_name: &str, flag: &str) -> String {
    if first_name == second_name {
        return format!("the two names are identical, so `--{flag}` is the flag of both");
    }
    let aliased = if first_name == flag { second_name } else { first_name };
    format!("`--{flag}` is the flag of `{flag}` and also the one the CLI derives for `{aliased}`")
}
