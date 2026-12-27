//! The static-merge pass: fold satisfied imports' closures into the main
//! module and rebuild a single self-contained module.
//!
//! ## Index spaces
//!
//! The merge defines one new function index space for the output. Every import
//! must be satisfied (an unsatisfiable one is a hard [`LinkError::UnsatisfiedImport`]
//! — the merge is fail-closed and never carries a surviving import), so the
//! output has no import section and:
//!
//! 1. The main module's local functions occupy the lowest indices, starting at
//!    0 (every satisfied import is removed, so there is no import block above
//!    them).
//! 2. Each merged external function is appended after the main locals, bar a
//!    copy of a routine the output already has; see "Shared routines".
//!
//! Every `call`, `ref.func`, and `call_indirect` type index inside a copied
//! body is rewritten through [`crate::rewrite`] to land in this space. The main
//! module's own bodies are re-encoded too, because removing imports shifts
//! their local-function indices and redirects their calls to satisfied imports
//! onto the merged bodies.
//!
//! The output **global** space is built the same way and rewritten through the
//! same pass: the main module's globals keep indices `0..`, and each external
//! whose merged closure reads or writes a global has its global section appended
//! after them. Main's indices being fixed is what leaves its bodies and its
//! global exports untouched. An external's recognized stack pointer is left out:
//! its accesses go to the main module's own, or to one the linker appends and
//! exports when main has no memory.
//!
//! ## Shared routines
//!
//! Code generation gives every module that needs one its own copy of a routine
//! for 128-bit arithmetic. The output keeps one copy of each: an external's
//! function that is the same routine as one of the main module's, or as one
//! appended before it, is not appended, and its callers are pointed at that one.
//! [`crate::routine`] says when two functions are the same routine. What is
//! special to the merge:
//!
//! - A closure root always gets a body of its own, and none is shared with it.
//!   A root is named after an import field, and an obligation applies it by that
//!   name.
//! - The kept copy may be one of the main module's functions, and then an
//!   external's function has an output index below the appended ones. Several
//!   external functions may also have one output index.
//! - What an input's function lists say about its functions holds for the shared
//!   body too, because the bodies are equal; see [`Plan::merged_func_list`].
//!
//! ## Adopted external specifications
//!
//! A library compiled in proof mode ships obligations about its own code. They
//! are not part of the output — a specification function is outside every export
//! closure — so they are carried into the merged module's own
//! `inference.spec_funcs` / `inference.hspecs` only when the caller asks for it
//! ([`crate::ExternalSpecPolicy::Adopt`]), and then only the **universal**
//! (`forall`) ones.
//!
//! An adopted specification is keyed under the logical module the library was
//! bound from, folded onto the library's own spec name, and every function
//! symbol its obligations apply is resolved in the *library's* own `name`
//! section, required to be one of the bodies this merge folded in, and rewritten
//! to the exact string the output's `name` section carries for that body. The
//! adopted key's `inference.spec_funcs` entry lists no index, because the
//! library's specification function did not cross the merge — which is the
//! correct shape for a universal obligation, whose judgment never reduces a
//! specification body.
//!
//! Adoption carries obligations, never proofs: each arrives downstream as a
//! `ValidSpec` theorem with an unfilled proof, to be discharged against the
//! merged module. That is what makes it sound across everything the merge
//! changes about the library's environment — one shared linear memory, remapped
//! globals, renumbered calls. Those change *what must be proved*; they cannot
//! turn a false claim into a discharged one. The one property the merge must
//! preserve is symbol identity, which is why every check below is about which
//! body a symbol denotes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use inf_wasmparser::ExternalKind;
use inference_hassert::{HAssert, HFnRef, HSpecMap, HTerm, SpecKind};
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, ExportKind, ExportSection, Function, FunctionSection,
    GlobalSection, GlobalType as EncGlobalType, MemorySection, MemoryType as EncMemoryType, Module,
    NameMap, NameSection, TypeSection, ValType as EncValType,
};

use crate::closure;
use crate::containment::EntryGuard;
use crate::func_list::FuncList;
use crate::parse::{
    DataOffset, DataSegment, DataSegmentKind, FuncSig, GlobalDef, GlobalInit, ParsedModule,
    STACK_POINTER_EXPORT, StackPointer, TypeEntry,
};
use crate::rewrite::{BodyOrigin, IndexMap, call_edges, reencode_body, reencode_body_guarded};
use crate::routine::{Routine, RoutineCopies};
use crate::stack_budget::{self, StackRefusal};
use crate::tier::{self, Tier, WriteContract};
use crate::{
    ExternalSpecPolicy, ImportWriteSet, LinkError, LinkOptions, LinkOutput, LinkWarning,
    OverriddenMaximum, ProgramStackProblem,
};

/// Resolves and merges every satisfiable import of `main` from the supplied
/// external modules, returning the unified module bytes and everything the
/// completed merge owes the user beyond them.
///
/// Each external arrives as `(logical_module, bytes)` so the merge can match an
/// import's recorded `(module, field)` against the external's logical module.
///
/// `contracts` carries the two write-set modes documented on [`crate::link`]:
/// `None` runs merge mechanics only, `Some(list)` holds every satisfied import
/// to a declared write set — and one `list` does not mention to the claim that
/// it writes nothing outside its own stack frames, which is what declaring
/// nothing about it says.
///
/// `options` carries what the merge does with the verification sections a linked
/// external ships, which is also what decides whether they are decoded at all.
pub(crate) fn link(
    main_bytes: &[u8],
    externals: &[(&str, &[u8])],
    contracts: Option<&[ImportWriteSet]>,
    options: &LinkOptions,
) -> Result<LinkOutput, LinkError> {
    // The contract list is checked before anything reads a byte: it is a pure
    // property of the caller's argument, says nothing about either module, and
    // decides how every import below is judged, so a defect in it must not be
    // reported behind a diagnostic about the bytes.
    validate_contracts(contracts)?;

    // Structural validation of the main module on entry. The main module is the
    // linker's own codegen output on the live CLI pipeline, but the public
    // library API (`inference_wasm_linker::link`, `inference::link`) accepts
    // arbitrary `main_bytes`, so this entry point must never panic on a hostile
    // main. Without this gate a main whose FunctionSection names an out-of-range
    // type index, or any other structural corruption, would reach a raw
    // main-derived slice index in `emit`/the re-encoder and abort *before* the
    // post-merge gate ever runs. Validating structurally here (under the parser's
    // default features, the same validation the post-merge gate applies to the
    // merged module — which embeds these same main bodies — so no legitimate
    // proof-mode main is regressed) turns that panic into a clean `Parse` error.
    inf_wasmparser::validate(main_bytes)
        .map_err(|e| LinkError::Parse(format!("main module is invalid WASM: {e}")))?;

    // Two-pass entry gate over every external, before any closure or provenance
    // work touches its bytes. The CLI driver validates each resolved external
    // (`wasm_link/driver.rs`) before it reaches this crate, but the public
    // library API is an entry point in its own right whose contract previously
    // only *assumed* pre-validated input. Validating here makes that backstop
    // universal: a structurally-invalid or adversarially-crafted external (e.g.
    // an over-declared locals count) is rejected as a clean `Parse`, and a
    // well-formed but post-1.0 external is rejected up front with a feature-named
    // `UnsupportedWasmFeature` rather than late, when a specific unmodeled opcode
    // happens to reach the merge.
    for (logical_module, bytes) in externals {
        validate_external(logical_module, bytes)?;
    }

    let main = ParsedModule::parse(main_bytes)?;
    let decode_specs = options.external_specs == ExternalSpecPolicy::Adopt;
    let externals = externals
        .iter()
        .map(|(logical_module, bytes)| {
            ParsedModule::parse_external(bytes, logical_module, decode_specs)
        })
        .collect::<Result<Vec<_>, _>>()?;

    let plan = Plan::build(&main, &externals, contracts, options)?;

    // The obligation symbols are cleared against the module the plan describes,
    // before a byte of it exists. An obligation that names nothing, or names two
    // things, is a defect in the deliverable this whole pass exists to produce,
    // and the plan is the last place that still knows what each name was
    // supposed to refer to.
    plan.check_obligation_symbols(&main, &externals)?;

    // And the merged bodies are cleared against the program's reachability
    // claims, for the same reason and at the same phase: whether a merged body
    // traps on overflow is a fact only this phase holds, because the dependency
    // bytes reach the process here and nowhere earlier.
    plan.check_checked_guards_under_reachability_specs(&main, &externals)?;

    let merged = plan.emit(&main, &externals)?;

    // Post-merge validation gate. The effect scanner is an allow-list and can
    // never be proven complete against an adversarial external `.wasm`; this
    // final check ensures the merge never persists a structurally-invalid
    // artifact (the input to formal verification), converting every effect-
    // scanner gap into a clean diagnostic instead of a silent miscompile.
    inf_wasmparser::validate(&merged).map_err(|e| LinkError::InvalidMergedModule(e.to_string()))?;

    // Measured on the finished module, because only there does one call graph hold
    // the program's functions and the libraries'.
    if let Some(stack_pointer) = plan.stack_pointer {
        check_stack_budget(&merged, stack_pointer, &options.entry_stack_reserves)?;
    }

    Ok(LinkOutput {
        wasm: merged,
        warnings: plan.warnings,
    })
}

/// Refuses a merged module whose deepest call chain does not fit the stack that
/// `stack_pointer`, one of its globals, starts.
///
/// The linker's proof that a library stays inside its frames assumes that no
/// frame wraps past address 0, and this is what makes that true; see the
/// documentation of `provenance::containment`.
fn check_stack_budget(
    merged: &[u8],
    stack_pointer: StackPointer,
    reserves: &BTreeMap<String, u32>,
) -> Result<(), LinkError> {
    let module = ParsedModule::parse(merged)?;
    match stack_budget::check(&module, stack_pointer, reserves)? {
        None => Ok(()),
        Some(StackRefusal::Exceeded {
            chain,
            needed,
            available,
        }) => Err(LinkError::StackBudgetExceeded {
            chain,
            needed,
            available,
        }),
        Some(StackRefusal::Unbounded { cycle }) => Err(LinkError::StackUnbounded { cycle }),
        // Every merged closure passed the same check before the merge, so the
        // function is one of the program's own.
        Some(StackRefusal::NotCanonical { function }) => Err(LinkError::ProgramStackUnsupported(
            ProgramStackProblem::NotCanonical { function },
        )),
    }
}

/// The stack pointer the program shares with the libraries in `stack_users`,
/// which holds the address each one's own pointer starts at, or `None` when no
/// library has a frame.
///
/// A program without a memory has no stack, and none of its addresses are in use.
/// It gets a pointer of its own, at the first index past its globals and starting
/// where the largest library stack does.
fn shared_stack_pointer(
    main: &ParsedModule,
    stack_users: &BTreeMap<(&str, &str), u32>,
) -> Result<Option<StackPointer>, LinkError> {
    let Some(((module, field), _)) = stack_users.first_key_value() else {
        return Ok(None);
    };
    if let Some(pointer) = main.stack_pointer() {
        return Ok(Some(pointer));
    }
    if main.memory.is_some() {
        return Err(LinkError::ProgramStackUnsupported(
            ProgramStackProblem::NoStackPointer {
                module: (*module).to_string(),
                field: (*field).to_string(),
            },
        ));
    }
    Ok(stack_users.values().max().map(|&initial| StackPointer {
        index: main.globals.len() as u32,
        initial,
    }))
}

/// The declaration of a stack pointer the linker adds.
fn stack_pointer_global(pointer: StackPointer) -> GlobalDef {
    GlobalDef {
        ty: inf_wasmparser::GlobalType {
            content_type: inf_wasmparser::ValType::I32,
            mutable: true,
            shared: false,
        },
        init: GlobalInit::I32(pointer.initial.cast_signed()),
    }
}

/// Resolves the write-set contract governing one satisfied import.
///
/// The unchecked mode passes straight through. In the checked mode an import the
/// list does not mention resolves to [`WriteContract::Unmentioned`], which is
/// checked as strictly as an empty declared write set — "nothing declared" is
/// exactly the claim that the closure writes nothing outside its own stack
/// frames — and is never an exemption. It is kept distinct from an empty
/// [`WriteContract::Declared`] so the rejection can say which of the two happened
/// rather than describe a declaration nobody wrote.
///
/// The `find` is unambiguous because [`validate_contracts`] has already refused
/// a list holding two entries for one `(module, field)`.
fn resolve_contract<'a>(
    contracts: Option<&'a [ImportWriteSet]>,
    logical_module: &str,
    field: &str,
) -> WriteContract<'a> {
    let Some(list) = contracts else {
        return WriteContract::Unchecked;
    };
    match list
        .iter()
        .find(|c| c.module == logical_module && c.field == field)
    {
        Some(contract) => WriteContract::Declared {
            mut_params: &contract.mut_params,
            param_names: &contract.param_names,
            param_regions: &contract.param_regions,
        },
        None => WriteContract::Unmentioned,
    }
}

/// Refuses a contract list that holds more than one entry for one
/// `(module, field)` pair.
///
/// The list is a map written as a slice, and the lookup that reads it takes the
/// first match — so two entries for one key would decide the link by their order
/// in the slice, silently and in either direction: a permissive entry ahead of a
/// restrictive one admits bytes the reverse order refuses. Neither answer is
/// derivable from the pair, so the list is rejected instead of resolved.
///
/// Rejecting is what the front end already guarantees. It folds two agreeing
/// declarations of one import into a single entry and reports a hard error
/// naming both files when they disagree, so a list it produced never carries a
/// duplicate key; the check makes the public API hold the same invariant its own
/// caller does, rather than assume it.
fn validate_contracts(contracts: Option<&[ImportWriteSet]>) -> Result<(), LinkError> {
    let Some(list) = contracts else {
        return Ok(());
    };
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for contract in list {
        if !seen.insert((contract.module.as_str(), contract.field.as_str())) {
            return Err(LinkError::DuplicateWriteContract {
                module: contract.module.clone(),
                field: contract.field.clone(),
            });
        }
    }
    Ok(())
}

/// Validates one external against the linker's supported-version contract in two
/// passes, so the diagnostic distinguishes a malformed module from a well-formed
/// but unsupported one.
///
/// 1. **Structural** pass under the parser's default features: a failure here is
///    genuinely malformed or adversarial bytes, surfaced as
///    [`LinkError::Parse`]. This keeps the prior universal pre-validation
///    behavior (a structurally-invalid external is rejected before the permissive
///    `parse_external` reader or the provenance interpreter sees it).
/// 2. **Feature** pass under [`crate::SUPPORTED_WASM_FEATURES`]: a failure here
///    means the module is valid WebAssembly but uses a proposal beyond the
///    supported WASM 1.0 subset, surfaced as
///    [`LinkError::UnsupportedWasmFeature`] with the validator's feature-named
///    message.
///
/// Running structural-first is deliberate: a malformed module reported by the
/// restricted-feature pass alone could mask the real defect behind a feature
/// name, so the broad pass classifies malformedness first and the narrow pass
/// classifies version.
pub(crate) fn validate_external(logical_module: &str, bytes: &[u8]) -> Result<(), LinkError> {
    inf_wasmparser::validate(bytes).map_err(|e| {
        LinkError::Parse(format!(
            "external module `{logical_module}` is invalid WASM: {e}"
        ))
    })?;

    inf_wasmparser::Validator::new_with_features(crate::SUPPORTED_WASM_FEATURES)
        .validate_all(bytes)
        .map_err(|e| LinkError::UnsupportedWasmFeature {
            module: logical_module.to_string(),
            details: e.to_string(),
        })?;

    Ok(())
}

/// The offset at which `emit` re-emits main-module data segment `index`, or the
/// refusal naming the one property that keeps the merge from carrying it.
///
/// Admitted is exactly the shape Inference codegen emits for module-scope
/// constants: active, over memory 0, at a lone `i32.const` offset. Why that
/// shape survives the merge unchanged is argued at the call site in
/// [`Plan::build`]; each refusal here is one of the assumptions that argument
/// rests on failing. `emit` calls it again rather than trusting the plan, so
/// the shape it writes and the shape the plan admitted cannot drift apart.
fn main_data_offset(index: usize, segment: &DataSegment) -> Result<i32, LinkError> {
    let reason = match segment.kind {
        DataSegmentKind::Active {
            memory_index: 0,
            offset: DataOffset::I32Const(offset),
        } => return Ok(offset),
        DataSegmentKind::Passive => "is passive; the static merge preserves only active \
             segments, and a passive one exists only to be named by a `memory.init` the merge \
             does not carry"
            .to_string(),
        DataSegmentKind::Active {
            memory_index: memory_index @ 1..,
            ..
        } => format!(
            "targets memory {memory_index}; the static merge preserves only segments over \
             memory 0, the single memory the merged output shares"
        ),
        DataSegmentKind::Active {
            offset: DataOffset::Unsupported,
            ..
        } => "has an offset expression other than a lone `i32.const`; the static merge \
             preserves only segments whose offset it can read as a plain address"
            .to_string(),
    };
    Err(LinkError::UnsupportedConstruct(format!(
        "main module data segment {index} {reason}"
    )))
}

/// One merged external function, ready to be appended to the output. One that
/// is a routine may stand for an equal function of a later external as well, so
/// its source is the first that brought the body.
struct MergedFunc {
    /// Index of the source external module within the `externals` slice.
    external_idx: usize,
    /// The function's index within that external module.
    source_func_idx: u32,
    /// The function's type index within the *output* type section.
    out_type_idx: u32,
    /// The name to record for this function in the output `name` section, so
    /// the Rocq translator emits a `Definition <name>` rather than an opaque
    /// `func_<uuid>`. A closure root takes a satisfied import field; an inner
    /// callee keeps its own debug name, marked, when the source module carried
    /// one; a routine keeps its name unmarked when that is free.
    ///
    /// One name, because a WASM name map holds one per function index — a body
    /// satisfying several imports records the least of its root names, and
    /// [`Plan::root_symbols`] is what keeps the rest resolvable.
    name: Option<String>,
}

/// Appends the function-list section `name` recording `list`, or nothing when
/// the list is empty: absence is the statement that no merged function is
/// listed, and an empty section would say the same thing at a cost. A list that
/// absorbed an opaque input is re-emitted opaque, for the reason
/// [`MergedGuards::is_opaque`] gives.
fn emit_merged_func_list(module: &mut wasm_encoder::Module, name: &str, list: &MergedGuards) {
    if list.all.is_empty() {
        return;
    }
    let payload = if list.is_opaque() {
        crate::func_list::encode_opaque()
    } else {
        let listed: Vec<u32> = list.all.keys().copied().collect();
        crate::func_list::encode(&listed)
    };
    module.section(&wasm_encoder::CustomSection {
        name: name.into(),
        data: (&payload[..]).into(),
    });
}

/// The merged module's functions that trap on arithmetic overflow, in output
/// index space, against where the merge learned it of each.
///
/// The same shape serves `inference.bounds_elided`, whose merged list is the
/// functions holding an access emitted without its bounds guard; there only
/// [`GuardOrigin::opaque`] is read.
///
/// One set, not two. It is what the merged `inference.checked` section carries,
/// so a downstream link against this artifact reads the same fact about it that
/// this one read about its inputs, and it is also the set the reachability check
/// searches — every entry, whichever module supplied it. Narrowing that search
/// to the library-supplied entries would rest on the compiler driver having
/// refused the program's own already, which is true of the driver and not of the
/// public [`crate::link`], whose main bytes never went through code generation
/// at all.
#[derive(Default)]
struct MergedGuards {
    /// Every guarded function of the output, ascending, against its origin.
    all: BTreeMap<u32, GuardOrigin>,
}

impl MergedGuards {
    /// Whether any input said only that *some* of its functions trap. The merged
    /// section then says the same of the output: a list naming the exact inputs'
    /// functions alone would state that the opaque input's bodies are unguarded,
    /// which is the one thing it denies.
    fn is_opaque(&self) -> bool {
        self.all.values().any(|origin| origin.opaque)
    }

    /// Records that the output function at `out_idx` is listed, on the word of
    /// `external` or of the program when that is `None`, unless an origin is
    /// recorded for it already.
    fn record(&mut self, out_idx: u32, external: Option<&ParsedModule>, opaque: bool) {
        self.all.entry(out_idx).or_insert_with(|| GuardOrigin {
            external: external.map(|module| module.logical_module.clone()),
            opaque,
        });
    }
}

/// Where the merge learned that one output function traps on arithmetic
/// overflow.
#[derive(Clone)]
struct GuardOrigin {
    /// The logical module a linked library supplied the body under; `None` for
    /// one of the program's own.
    external: Option<String>,
    /// Whether the input said only that some function of it traps, rather than
    /// which. Every function that module contributed is then an entry here, bar
    /// one an exact input answers for, the fail-closed reading of a producer that
    /// can no longer name its own.
    opaque: bool,
}

/// The merged module's direct call graph, in output index space.
#[derive(Default)]
struct MergedCallGraph {
    /// `output function index -> the functions it names as call targets`.
    edges: BTreeMap<u32, Vec<u32>>,
    /// Output functions performing at least one `call_indirect`, whose target
    /// no operand names.
    indirect: BTreeSet<u32>,
}

impl MergedCallGraph {
    /// Every function reachable from `root` through calls, or `None` when the
    /// walk crosses a `call_indirect` and the reachable set is therefore not
    /// bounded by any edge this graph holds.
    ///
    /// `None` means "reaches everything", not "reaches nothing": a caller that
    /// treated it as an empty set would turn the one construct this graph cannot
    /// follow into a licence to conclude nothing is reached.
    fn reachable_from(&self, root: u32) -> Option<BTreeSet<u32>> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            if !seen.insert(idx) {
                continue;
            }
            if self.indirect.contains(&idx) {
                return None;
            }
            if let Some(targets) = self.edges.get(&idx) {
                stack.extend(targets.iter().copied());
            }
        }
        Some(seen)
    }
}

/// One retained reachability specification function of the output: the symbol
/// its obligation names it by, and the function that symbol resolves to.
struct ReachabilityRoot {
    /// The obligation's own `fn_symbol`, as the payload spells it — the
    /// specification-folded name, so it names the specification as well as the
    /// function.
    symbol: String,
    /// The output function index the walk starts from.
    index: u32,
}

/// The fully-resolved merge plan: which imports are satisfied, the output type
/// table, and the output index of every function.
struct Plan {
    /// Output type section: the main module's types followed by the deduped
    /// external function types pulled in by closures.
    out_types: Vec<FuncSig>,
    /// For each main-module type index, its index in `out_types`.
    main_type_remap: Vec<u32>,
    /// `satisfied main import index -> output function index of its body`.
    import_target: BTreeMap<u32, u32>,
    /// Output function index of the first main local function.
    main_local_base: u32,
    /// The external functions the output appends after main locals, in output
    /// order.
    merged: Vec<MergedFunc>,
    /// `(external_idx, source_func_idx) -> output function index`, for every
    /// function of every merged closure.
    ///
    /// The index is one of [`Self::merged`]'s unless the function is a routine
    /// the output already had. Such a function shares the index of the kept copy,
    /// which may be one of the main module's own functions.
    merged_index: BTreeMap<(usize, u32), u32>,
    /// Every merged root name the satisfied imports asked for, against the
    /// output function index of the body that answers it.
    ///
    /// This is the `(logical_module, export_field) -> merged function index`
    /// table the name section cannot be: one foreign body may satisfy several
    /// imports, and a WASM name map holds one name per index. It is what makes
    /// an alias the section could not record still resolvable, and it is what
    /// lets a failure to resolve an obligation symbol say which imports the
    /// merge actually satisfied.
    root_symbols: BTreeMap<String, u32>,
    /// The main module's obligation payload as the output will carry it: every
    /// applied symbol naming an unrecorded root alias rewritten onto the name
    /// the output's name section records for that body — bar a contested one,
    /// which is left as written and rejected by
    /// [`Self::check_obligation_symbols`] instead.
    ///
    /// Held on the plan rather than re-derived in [`Self::emit`] so the symbols
    /// the post-merge check clears are the symbols the emitted bytes carry.
    hspecs: Option<inference_hassert::HSpecMap>,
    /// The distinct function symbols [`Self::hspecs`] applies, after that
    /// rewrite — the set [`Self::check_obligation_symbols`] must resolve.
    ///
    /// Adopted symbols join it, so a library's obligation is held to naming
    /// exactly one body of the merged module, exactly as the program's own are.
    obligation_symbols: BTreeSet<String>,
    /// The `inference.spec_funcs` keys minted for adopted external
    /// specifications, ascending. Empty under every policy but adoption.
    ///
    /// Only the keys: an adopted specification has no specification function in
    /// the output — the library's never crossed the merge — so its entry lists
    /// no index. The obligations themselves fold into [`Self::hspecs`], because
    /// the emitted section makes no distinction between an adopted key and one
    /// the program declared, and neither does the proof translation.
    adopted_spec_keys: BTreeSet<String>,
    /// Applied symbols that name a merged root the output's `name` section could
    /// not record, against the output index of the body that root binds.
    ///
    /// A name map holds one name per function index, so a body satisfying
    /// several imports leaves its other root names off the section. Such a name
    /// is normally repaired by the alias rewrite in [`Self::build`]; it lands
    /// here instead when some other function of the output is already named that
    /// string, which leaves the symbol naming two bodies at once. This is the
    /// carrier [`Self::check_obligation_symbols`] cannot read off the emitted
    /// section, and adding it is what turns the collision into a rejection
    /// rather than a silent choice between the two.
    contested_root_aliases: BTreeMap<String, u32>,
    /// Per external module: `source_type_idx -> output type idx` for the types
    /// its merged closure references.
    external_type_remap: Vec<BTreeMap<u32, u32>>,
    /// Output global section: the main module's globals at their original
    /// indices, followed by the globals of each external that contributes one.
    ///
    /// Main keeps indices `0..main.globals.len()` so its own bodies and its
    /// global exports need no rewriting at all.
    out_globals: Vec<GlobalDef>,
    /// Per external module: `source_global_idx -> output global idx`, total over
    /// the external's declared globals when it contributes them and **empty**
    /// when it does not. The empty case is load-bearing rather than incidental:
    /// it is what turns a body that names a global against the closure scanner's
    /// verdict into a clean [`LinkError`] instead of a rebind onto main's state.
    ///
    /// A recognized stack pointer is the exception: it maps to
    /// [`Self::stack_pointer`], and is missing here when that is `None`.
    external_global_remap: Vec<BTreeMap<u32, u32>>,
    /// The entry guard each guarded closure root must carry, keyed like
    /// `merged_index` on `(external index, source function index)`. A root
    /// absent from the map is emitted as its library shipped it.
    ///
    /// The guard is the condition the containment proof of that root's closure
    /// rests on. One body satisfying several imports carries the conjunction of
    /// their guards, so each import's proof holds on entry.
    entry_guards: BTreeMap<(usize, u32), EntryGuard>,
    /// The one stack pointer of the output, by its output global index, when a
    /// merged closure has a frame. `None` when none has, and then the program's
    /// own pointer, if any, is a global like the others.
    stack_pointer: Option<StackPointer>,
    /// What the completed merge owes the user beyond the bytes themselves.
    warnings: Vec<LinkWarning>,
    /// The single shared linear memory the output declares, reconciled across
    /// the main module and every memory-using merged external. `None` when no
    /// module needs a memory (a fully pure merge).
    reconciled_memory: Option<EncMemoryType>,
}

impl Plan {
    fn build(
        main: &ParsedModule,
        externals: &[ParsedModule],
        contracts: Option<&[ImportWriteSet]>,
        options: &LinkOptions,
    ) -> Result<Self, LinkError> {
        // 0. Admit the main module's data segments only in the shape `emit` can
        //    carry verbatim, and refuse its element segments outright.
        //
        //    Inference codegen places module-scope compound constants in linear
        //    memory above the shadow stack, in one active segment over memory 0
        //    at an `i32.const` offset, so the merge must keep that segment or the
        //    output reads zeroes where the constants should be: a valid-but-wrong
        //    `.wasm`/`.v`. `emit` re-emits each segment unchanged, and three
        //    facts are what make "unchanged" correct rather than merely easy:
        //
        //    - **No data index moves.** Only `memory.init` and `data.drop` name a
        //      segment by index. Inference codegen emits neither, the main-body
        //      re-encoder refuses both (so no reference survives to need
        //      renumbering, nor a `DataCount` section to declare one), and an
        //      external closure using either is Tier C, so no external segment
        //      joins the space to shift main's.
        //    - **No offset moves.** Main's memory stays memory 0 of the output,
        //      so a constant offset names the same byte before and after.
        //    - **The segment still fits.** The reconciled memory's minimum only
        //      ever widens from main's (`MemoryReconciler::finish` takes the
        //      largest of every module's), so a segment instantiation could place
        //      in main's memory it can place in the output's.
        //
        //    Anything else is refused in [`main_data_offset`] rather than
        //    carried: a passive segment exists only to be named by a
        //    `memory.init` the re-encoder refuses; a segment over another memory
        //    has no memory to land in once the output's single shared memory is
        //    the only one; and an offset that is not a lone `i32.const` is a
        //    constant expression codegen never emits, which would need its own
        //    argument that it still denotes the same address after the merge,
        //    where a plain number needs none. The output never carries a
        //    `DataCount` section either — SpaceWasm cannot decode section id 12
        //    — and the validator demands one only of a module whose code names a
        //    segment, which the first fact rules out.
        //
        //    An element segment is refused outright: `emit` writes no
        //    `ElementSection` and no table for it to initialize, so it would
        //    survive as an orphaned table reference. Inference codegen emits
        //    none, so that guard protects the public library API rather than the
        //    live CLI pipeline.
        for (index, segment) in main.data_segments.iter().enumerate() {
            main_data_offset(index, segment)?;
        }
        if main.element_count > 0 {
            return Err(LinkError::UnsupportedConstruct(format!(
                "main module declares {} element segment(s); the static merge does not yet \
                 preserve and re-index main-side element segments",
                main.element_count
            )));
        }
        // A main-side start function runs side-effecting initialization that
        // `emit` rebuilds no `StartSection` for — so it would be silently dropped,
        // losing its initializer effects in a valid-but-wrong `.wasm`/`.v`. Reject
        // it up front, mirroring the external-side start guard. Inference codegen
        // emits no start section, so this guards the public library API.
        if main.start.is_some() {
            return Err(LinkError::UnsupportedConstruct(
                "main module declares a start function; the static merge does not \
                 preserve the start section"
                    .into(),
            ));
        }
        // `emit` writes no import section: every function import is satisfied and
        // removed, and the merge models *function* imports only. A main-side
        // non-function import (global/memory/table) would be silently dropped, and
        // a body's `global.get`/etc. would then rebind to the first *defined*
        // entity — a wrong value in a valid-but-wrong output, with no diagnostic.
        // Reject it up front.
        if main.non_func_imports > 0 {
            return Err(LinkError::UnsupportedConstruct(format!(
                "main module imports {} non-function (global/memory/table) entit{} from its \
                 environment; the static merge models function imports only",
                main.non_func_imports,
                if main.non_func_imports == 1 {
                    "y"
                } else {
                    "ies"
                }
            )));
        }
        // `emit` writes no `TableSection`, so a main-side table is silently
        // dropped; a surviving `call_indirect`/`table.*` then fails *after* the
        // merge as `InvalidMergedModule("unknown table 0")`, blaming the linker's
        // own output rather than naming the unsupported construct. Reject the
        // table section up front so the diagnostic names the real cause.
        if !main.tables.is_empty() {
            return Err(LinkError::UnsupportedConstruct(format!(
                "main module declares {} table(s); the static merge does not preserve tables",
                main.tables.len()
            )));
        }
        // The output declares a single shared linear memory. The parser keeps only
        // the first declared memory, so a second main-side memory would be silently
        // dropped and a body's memarg over it would rebind to memory 0 — a
        // valid-but-wrong output. Reject up front, mirroring the external-side
        // multi-memory guard below.
        if main.memory_count > 1 {
            return Err(LinkError::UnsupportedConstruct(format!(
                "main module declares {} memories; the static merge models a single shared memory",
                main.memory_count
            )));
        }

        // 1. Seed the output type table with the main module's function types,
        //    recording where each main type index lands.
        let mut out_types: Vec<FuncSig> = Vec::new();
        let mut sig_to_out: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
        let mut main_type_remap = vec![0u32; main.types.len()];
        for (i, entry) in main.types.iter().enumerate() {
            if let TypeEntry::Func(sig) = entry {
                let out_idx = intern_sig(&mut out_types, &mut sig_to_out, sig)?;
                main_type_remap[i] = out_idx;
            }
        }

        // 2. Resolve each satisfied import to an external export and close over
        //    it. An import is satisfiable when the external bound under its
        //    logical module exports a function of its field name: the merge
        //    keys on the full `(module, field)` pair codegen records for every
        //    import, so two libraries exporting the same field under different
        //    logical modules are never conflated.
        let main_import_count = main.imported_funcs.len() as u32;
        // With every import removed, main locals occupy indices `0..`, and
        // merged functions follow them.
        let main_local_base = 0u32;
        let mut import_target = BTreeMap::new();
        // Every merged root name the imports ask for, against the body that
        // satisfies it. Keyed by the joined name rather than the pair it is
        // built from because that is the form an obligation writes and the name
        // section carries; the pair is recoverable from neither on its own, and
        // nothing here needs it split.
        let mut root_symbols: BTreeMap<String, u32> = BTreeMap::new();
        let mut merged: Vec<MergedFunc> = Vec::new();
        let mut merged_index: BTreeMap<(usize, u32), u32> = BTreeMap::new();
        let applied_by_main = main.hspecs.clone().map_or_else(BTreeSet::new, |mut map| {
            canonicalize_applied_symbols(&mut map, &BTreeMap::new())
        });
        let mut routines = RoutineCopies::of_program(main, main_local_base, &applied_by_main);
        let mut external_type_remap: Vec<BTreeMap<u32, u32>> =
            externals.iter().map(|_| BTreeMap::new()).collect();

        // Every import of the main module must be satisfiable: the driver
        // resolves all extern bindings before linking, so an unsatisfied import
        // is a real error rather than a survivor to keep. Resolving them all up
        // front also lets every main local function start at index 0.
        let mut satisfied: Vec<(usize, u32)> = Vec::with_capacity(main_import_count as usize);
        for import in &main.imported_funcs {
            let Some((ext_idx, root)) = find_export(externals, &import.module, &import.field)?
            else {
                return Err(LinkError::UnsatisfiedImport {
                    field: import.field.clone(),
                });
            };
            satisfied.push((ext_idx, root));
        }
        // The root of every import, so whether a function is one does not depend
        // on which import's closure reaches it first.
        let roots: BTreeSet<(usize, u32)> = satisfied.iter().copied().collect();

        let mut next_output_idx = main.local_funcs.len() as u32;

        // The output declares one shared linear memory, reconciled across the
        // main module and every memory-using external. Seed it with the main
        // module's memory (if any); each satisfied external folds its memory and
        // memory-effect requirements in below.
        let mut memory = MemoryReconciler::new(main.memory.as_ref())?;

        // The import fields satisfied by a Tier-B external, in import order. A
        // duplicate import entry (valid WASM: two entries may name the same
        // module and field) must not name the same function twice in the
        // warning, so each field is recorded once.
        let mut tier_b_fields: Vec<String> = Vec::new();

        // Whether any merged closure of each external reads or writes a global,
        // which decides whether that external's global declarations are carried
        // into the output. One external may satisfy several imports, so this
        // accumulates across its closures: the whole module's globals are
        // contributed once, as a unit, if any of them are touched.
        let mut external_contributes_globals = vec![false; externals.len()];

        // The containment entry guard of each guarded root, and the imports it
        // was found for, which the warning names.
        let mut entry_guards: BTreeMap<(usize, u32), EntryGuard> = BTreeMap::new();
        let mut guarded_imports: Vec<(usize, u32, String, String)> = Vec::new();
        // Every satisfied import with the functions of its closure, to find
        // the ones that call into a body guarded for another import.
        let mut import_closures: Vec<(usize, u32, String, String, Vec<u32>)> = Vec::new();
        // The `(module, field)` of every import whose closure has a frame on the
        // stack, against the address its module's stack pointer starts at.
        // Ordered, so nothing decided from it depends on the import order.
        let mut stack_users: BTreeMap<(&str, &str), u32> = BTreeMap::new();

        // 3. For every satisfied import, compute its closure, classify the tier,
        //    and allocate output indices + output types for the whole closure.
        for (import_idx, &(ext_idx, root)) in satisfied.iter().enumerate() {
            let external = &externals[ext_idx];

            if external.non_func_imports > 0 {
                return Err(LinkError::UnsupportedConstruct(format!(
                    "external module providing `{}` imports its environment",
                    main.imported_funcs[import_idx].field
                )));
            }

            // A start function runs side-effecting initialization (e.g.
            // `__wasm_call_ctors`) whose closure the merge never folds in. Were
            // it silently dropped, those effects would vanish and a host import
            // reachable only via the start function would bypass the
            // `TransitiveHostImport` gate. Reject rather than miscompile.
            if external.start.is_some() {
                return Err(LinkError::UnsupportedConstruct(format!(
                    "external module providing `{}` declares a start function, which the static merge cannot run",
                    main.imported_funcs[import_idx].field
                )));
            }

            // The output has a single shared linear memory. An external with
            // more than one memory would carry memargs naming memories the
            // output lacks; keeping only the first (the prior behavior) silently
            // miscompiled. Reject the whole module.
            if external.memory_count > 1 {
                return Err(LinkError::UnsupportedConstruct(format!(
                    "external module providing `{}` declares {} memories; the static merge supports a single shared memory",
                    main.imported_funcs[import_idx].field, external.memory_count
                )));
            }

            let cl = closure::compute(external, root)?;
            let logical_module = &main.imported_funcs[import_idx].module;
            let field = &main.imported_funcs[import_idx].field;
            // Tier C is rejected here, before any output index is committed. The
            // classifier runs the address-provenance analysis for memory-using
            // closures, so an absolute-address access is rejected as Tier C, and
            // holds a Tier-B closure to the import's declared write set.
            let contract = resolve_contract(contracts, logical_module, field);
            let admission = tier::classify(external, &cl, root, logical_module, field, &contract)?;
            // Only an import no declaration governs is admitted on derivation
            // alone; a declared one was held to containment above, so the
            // unbounded-reach warning does not apply to it.
            if admission.tier == Tier::B
                && matches!(contract, WriteContract::Unchecked)
                && !tier_b_fields.contains(field)
            {
                tier_b_fields.push(field.clone());
            }
            if !admission.guard.is_empty() {
                let slot = entry_guards.entry((ext_idx, root)).or_default();
                *slot = slot.intersect(&admission.guard);
            }
            guarded_imports.push((ext_idx, root, logical_module.clone(), field.clone()));
            import_closures.push((
                ext_idx,
                root,
                logical_module.clone(),
                field.clone(),
                cl.local_func_indices.clone(),
            ));
            if admission.uses_stack
                && let Some(pointer) = external.stack_pointer()
            {
                stack_users.insert((logical_module, field), pointer.initial);
            }
            external_contributes_globals[ext_idx] |= cl.effects.uses_globals;

            // Record this external's memory for the shared output memory: its
            // declared limits and its closure's memory effects. Nothing is
            // decided against the other imports yet — the memory is computed
            // and checked once, after this loop, so the result cannot depend on
            // the order the imports are listed in. Incompatible fundamental
            // shapes (`memory64`/`shared`/page size) are rejected here, per
            // memory. Only a closure that needs a memory contributes limits: one
            // that touches it, or one that moves the stack pointer, since a
            // program without a memory takes that pointer over and with it the
            // stack below.
            memory.fold(
                external.memory.as_ref(),
                cl.effects.uses_memory || admission.uses_stack,
                cl.effects.uses_memory_grow,
                logical_module,
                field,
            )?;

            for &src_func in &cl.local_func_indices {
                let key = (ext_idx, src_func);
                if merged_index.contains_key(&key) {
                    continue;
                }
                let routine = if roots.contains(&key) {
                    None
                } else {
                    Routine::of(external, src_func)
                };
                if let Some(existing) = routine.as_ref().and_then(|r| routines.get(r)) {
                    merged_index.insert(key, existing);
                    continue;
                }
                // Allocate the output type for this function (deduped).
                let sig = external
                    .func_sig(src_func)
                    .ok_or_else(|| {
                        LinkError::Parse(format!(
                            "external function {src_func} has no function type"
                        ))
                    })?
                    .clone();
                let out_type_idx = intern_sig(&mut out_types, &mut sig_to_out, &sig)?;
                let local = external
                    .local_funcs
                    .get((src_func - external.local_func_base()) as usize)
                    .ok_or_else(|| {
                        LinkError::Parse(format!(
                            "external function index {src_func} is out of range"
                        ))
                    })?;
                let src_type_idx = local.type_idx;
                external_type_remap[ext_idx].insert(src_type_idx, out_type_idx);

                // Make the type remap total: a body's function-typed blocks and
                // indirect calls reference type indices other than the
                // function's own, which the re-encoder must remap. Intern each
                // referenced signature now so re-encoding never hits an unmapped
                // index (the prior `.expect()` panic, H2) — and an out-of-range
                // source type index surfaces as a clean parse error.
                for type_idx in scan_body_type_indices(&local.body)? {
                    if external_type_remap[ext_idx].contains_key(&type_idx) {
                        continue;
                    }
                    let referenced = match external.types.get(type_idx as usize) {
                        Some(TypeEntry::Func(s)) => s.clone(),
                        _ => {
                            return Err(LinkError::Parse(format!(
                                "merged body references type index {type_idx}, which is not a function type"
                            )));
                        }
                    };
                    let out_idx = intern_sig(&mut out_types, &mut sig_to_out, &referenced)?;
                    external_type_remap[ext_idx].insert(type_idx, out_idx);
                }

                let out_func_idx = next_output_idx;
                next_output_idx += 1;
                merged_index.insert(key, out_func_idx);
                // A routine keeps its own name when that is free. Any other
                // merged inner callee is named under its logical module and the
                // internal mark (`mathlib::#helper`). Two externals bound
                // under different logical modules may export — and internally
                // call — functions of the same name; without the prefix those
                // names would collide in the output name section and force
                // wasm-to-v's index-suffix disambiguation (`helper` vs
                // `helper_2`), which is index-dependent and shifts across
                // merges. The mark additionally holds a private callee apart
                // from a root of its own module: an inner debug name comes from
                // the foreign module and is unconstrained, so it may be exactly
                // an export field one of that module's roots is named after.
                //
                // Both separations are *wasm-level*. Neither is a collision
                // guarantee at the Rocq level: wasm-to-v maps every
                // non-identifier byte to `_` and collapses the runs, so two
                // distinct sources can still sanitize to one Rocq identifier,
                // and its index suffix remains the final disambiguator there.
                let name = match routine {
                    Some(routine) => {
                        Some(routines.append(routine, out_func_idx, &external.logical_module))
                    }
                    None => external.func_name(src_func).map(|name| {
                        inference_fn_key::merged_name::callee(&external.logical_module, name)
                    }),
                };
                merged.push(MergedFunc {
                    external_idx: ext_idx,
                    source_func_idx: src_func,
                    out_type_idx,
                    name,
                });
            }

            let root_output = merged_index[&(ext_idx, root)];
            import_target.insert(import_idx as u32, root_output);
            root_symbols.insert(
                inference_fn_key::merged_name::root(&external.logical_module, field),
                root_output,
            );
        }

        // Every import has contributed its memory, so the shared memory can be
        // computed and checked against all of them at once.
        let Reconciled {
            memory: reconciled_memory,
            maximum_override,
        } = memory.finish()?;

        // Name every closure root after an import field it satisfies, under its
        // external's logical module (`mathlib::sum`), so the merged function
        // reads as an ordinary named definition traceable to its source module.
        // A proof-mode obligation applying that external writes the same string
        // through the same producer, so the name comes from there rather than a
        // second `format!` that could drift from it. An explicit debug name on
        // the source module is overwritten, because the field the import names
        // is what an obligation can refer to. No root shares its body with
        // another module's function, so the name describes nothing else.
        //
        // One foreign body can satisfy several imports — an external exporting
        // one function under two fields, bound by two `external fn`
        // declarations, roots both at the same output index — and only one of
        // those names can be recorded. A WASM name map is a map from a function
        // index to *one* name, and the Rocq translator's own model of the
        // section is likewise index-keyed, so a second entry for one index is
        // dropped downstream even where the encoder accepts the bytes. What
        // keeps the unrecorded alias usable is `root_symbols`, which holds every
        // `(logical_module, export_field)` pair the merge was asked for against
        // the body that satisfies it: the obligation payload is rewritten
        // through it below, so an obligation over either alias applies the name
        // the section does carry.
        //
        // The recorded name is the least of a body's aliases rather than the
        // last one written, so the output depends on the set of imports and not
        // on the order the main module happens to list them in — the rule the
        // output global space already follows.
        let mut canonical_root: BTreeMap<u32, &str> = BTreeMap::new();
        for (root_name, out_idx) in &root_symbols {
            canonical_root.entry(*out_idx).or_insert(root_name.as_str());
        }
        for m in &mut merged {
            if let Some(out_idx) = merged_index.get(&(m.external_idx, m.source_func_idx))
                && let Some(name) = canonical_root.get(out_idx)
            {
                m.name = Some((*name).to_string());
            }
        }

        // Give every still-nameless merged inner callee a name derived from its
        // output function index, under its logical module and the internal mark
        // (`lib::#func_5`). An external stripped of its `name` section
        // (third-party / `wasm-tools`-stripped) leaves inner callees with
        // `name: None`; without a name `build_func_names` emits no name-section
        // entry, and `wasm-to-v` then falls back to a per-process random UUID
        // `Definition` name, making the `.v` non-reproducible for byte-identical
        // input. Naming each from its deterministic output index keeps the name
        // section complete and the proof artifact reproducible. The prefix and
        // the mark keep the synthesized name in the same merged namespace as the
        // roots and callees above, so two stripped externals can never produce
        // the same fallback name for distinct functions and no root can be
        // shadowed by one.
        let merged_base = main_local_base + main.local_funcs.len() as u32;
        for (i, m) in merged.iter_mut().enumerate() {
            if m.name.is_none() {
                let logical_module = &externals[m.external_idx].logical_module;
                m.name = Some(inference_fn_key::merged_name::anonymous(
                    logical_module,
                    merged_base + i as u32,
                ));
            }
        }

        // Point every obligation that applies an unrecorded root alias at the
        // name the section carries for that body, and collect the symbol set
        // the merged module must answer for.
        //
        // The rewrite is a repair for a name the merge could not record, and it
        // applies only where the alias names nothing else. An alias some other
        // function of the output is already named has two readings that are both
        // genuine — the body an import bound under that field, and the function
        // the section records under that string — and neither may be picked
        // silently: rewriting moves the obligation onto the merged body, dropping
        // the alias leaves it resolving against the other function, and whichever
        // is wrong yields a *true* obligation about a body nobody wrote it about,
        // at exit 0. So a contested alias is neither rewritten nor dropped. It is
        // recorded against the root it binds, becoming a second carrier of the
        // symbol, and the check that rejects any other two-carrier symbol rejects
        // it as ambiguous — which is the one outcome that says what happened
        // instead of guessing past it.
        //
        // Only a contested alias an obligation *applies* is recorded. One nothing
        // names misresolves nothing, and rejecting it would fail a link whose
        // proof artifact is correct. The applied set is what the rewrite returns,
        // and a contested alias is left unrewritten, so a contested name an
        // obligation applies reaches that set verbatim and no second traversal is
        // needed to find it.
        //
        // `link` takes arbitrary main bytes, so a contested alias is reachable
        // even though code generation cannot give one of the program's own
        // functions a `::`-joined name.
        let output_names: BTreeMap<u32, &str> =
            name_section_entries(main, main_local_base, &merged)
                .into_iter()
                .collect();
        let carried: BTreeSet<&str> = output_names.values().copied().collect();
        let mut hspecs = main.hspecs.clone();
        let mut contested_root_aliases: BTreeMap<String, u32> = BTreeMap::new();
        let mut obligation_symbols: BTreeSet<String> = BTreeSet::new();
        if let Some(map) = &mut hspecs {
            let mut aliases: BTreeMap<&str, &str> = BTreeMap::new();
            let mut contested: BTreeMap<&str, u32> = BTreeMap::new();
            for (root_name, out_idx) in &root_symbols {
                let Some(&canonical) = canonical_root.get(out_idx) else {
                    continue;
                };
                if canonical == root_name.as_str() {
                    continue;
                }
                if carried.contains(root_name.as_str()) {
                    contested.insert(root_name.as_str(), *out_idx);
                } else {
                    aliases.insert(root_name.as_str(), canonical);
                }
            }
            obligation_symbols = canonicalize_applied_symbols(map, &aliases);
            for (root_name, out_idx) in contested {
                if obligation_symbols.contains(root_name) {
                    contested_root_aliases.insert(root_name.to_string(), out_idx);
                }
            }
        }

        // Report on, or carry in, the verification sections the linked libraries
        // ship. Both run only for a library that contributed at least one merged
        // body: one nothing imports from is not part of the artifact, so nothing
        // about it was dropped and nothing about it is adoptable.
        let mut adopted_spec_keys: BTreeSet<String> = BTreeSet::new();
        let mut policy_warnings: Vec<LinkWarning> = Vec::new();
        match options.external_specs {
            ExternalSpecPolicy::Ignore => {}
            ExternalSpecPolicy::Warn => {
                policy_warnings.extend(external_spec_warning(externals, &merged_index));
            }
            ExternalSpecPolicy::Adopt => {
                let adopted =
                    adopt_external_specs(main, externals, &output_names, &merged_index, &carried)?;
                if !adopted.specs.is_empty() {
                    let map = hspecs.get_or_insert_with(inference_hassert::HSpecMap::default);
                    for (key, entries) in adopted.specs {
                        map.insert(key.clone(), entries);
                        adopted_spec_keys.insert(key);
                    }
                }
                obligation_symbols.extend(adopted.symbols);
                policy_warnings.extend(adopted.warnings);
            }
        }

        // Re-validating is not ceremony: the payload arrived validated, but every
        // edit above — the alias rewrite and the adoption — is this crate's own,
        // and `encode` *panics* on a map its decoder would reject. Checking the
        // edited map turns a producer defect into a diagnosable link failure. The
        // reachable one is a name pushed past the codec's cap by the adopted
        // symbol's prefix, which is why the message names adoption rather than
        // only the rewrite it used to be raised for.
        if let Some(map) = &hspecs {
            inference_hassert::validate(map).map_err(|e| {
                LinkError::Parse(format!(
                    "inference.hspecs section, after rewriting merged-body aliases and \
                     adopting external obligations: {e}"
                ))
            })?;
        }

        // Build the output global space: main's globals keep indices `0..`, and
        // each contributing external's are appended after them, all but a
        // recognized stack pointer. That one is the same variable in every
        // module, the lowest address in use of the one stack they share, so a
        // library's accesses to it go to the program's. Two pointers into one
        // memory would start at the same address and put the library's frames on
        // top of the program's.
        //
        // Identical globals across two externals are **not** deduplicated, and
        // this is where the merge's treatment of globals must diverge from its
        // treatment of signatures and of routines. `intern_sig` collapses two
        // structurally identical function types because a type is a *description*
        // — two modules naming the same shape mean the same thing by it. Two
        // copies of a routine become one because a self-contained body has no
        // state: whose copy runs cannot be told. A global is not a description but
        // a variable: two externals that each declare
        // `(global (mut i32) (i32.const 0))` have a counter apiece, and collapsing
        // them would splice two modules' independent state into one cell, where
        // each module's writes silently become the other's reads. Nothing
        // downstream would object — the module validates, and the `.v` describes
        // the collapsed machine faithfully.
        //
        // Externals are walked in slice order rather than in the order their
        // imports were satisfied, so the output global space depends only on the
        // input, not on the order the main module happens to list its imports in.
        let mut out_globals = main.globals.clone();
        let stack_pointer = match shared_stack_pointer(main, &stack_users)? {
            Some(pointer) => {
                if pointer.index as usize == out_globals.len() {
                    out_globals.push(stack_pointer_global(pointer));
                }
                Some(pointer)
            }
            None => None,
        };
        let mut external_global_remap: Vec<BTreeMap<u32, u32>> =
            externals.iter().map(|_| BTreeMap::new()).collect();
        for (ext_idx, external) in externals.iter().enumerate() {
            if !external_contributes_globals[ext_idx] {
                continue;
            }
            let own_pointer = external.stack_pointer().map(|pointer| pointer.index);
            for (source_idx, global) in (0u32..).zip(&external.globals) {
                if own_pointer == Some(source_idx) {
                    // Without a shared pointer no merged body names this one, and
                    // leaving it out of the map keeps a body that did an error.
                    if let Some(shared) = stack_pointer {
                        external_global_remap[ext_idx].insert(source_idx, shared.index);
                    }
                    continue;
                }
                external_global_remap[ext_idx].insert(source_idx, out_globals.len() as u32);
                out_globals.push(global.clone());
            }
        }

        // The warning names the Tier-B fields in sorted order rather than in
        // the order the main module lists its imports in, as the memory it
        // reports on is computed.
        tier_b_fields.sort();

        // One warning per guarded import, sorted by module and field, each
        // stating the guard its body ends up carrying.
        guarded_imports.sort_by(|a, b| (&a.2, &a.3).cmp(&(&b.2, &b.3)));
        guarded_imports.dedup();
        //
        // Every import of a guarded body is named, including one whose own
        // proof needed no guard: the body it resolves to carries the other
        // import's all the same.
        let names_of = |module: &str, field: &str| {
            contracts
                .and_then(|list| list.iter().find(|c| c.module == module && c.field == field))
                .map(|c| c.param_names.clone())
                .unwrap_or_default()
        };
        let mut guard_warnings: Vec<LinkWarning> = guarded_imports
            .iter()
            .filter_map(|(ext_idx, root, module, field)| {
                let conditions = entry_guards.get(&(*ext_idx, *root))?.params.clone();
                Some(LinkWarning::ContainmentGuardInserted {
                    module: module.clone(),
                    field: field.clone(),
                    conditions,
                    param_names: names_of(module, field),
                })
            })
            .collect();
        // Then one per import whose closure calls a body guarded for another
        // import: its own proof needed no such condition, and it meets the
        // guard anyway. The guarded body is named by the least of its imports.
        import_closures.sort_by(|a, b| (&a.2, &a.3).cmp(&(&b.2, &b.3)));
        import_closures.dedup();
        for (ext_idx, root, module, field, funcs) in &import_closures {
            for (&(guarded_ext, guarded_root), guard) in &entry_guards {
                if guarded_ext != *ext_idx
                    || guarded_root == *root
                    || !funcs.contains(&guarded_root)
                {
                    continue;
                }
                let Some((_, _, through_module, through)) = guarded_imports
                    .iter()
                    .find(|g| g.0 == guarded_ext && g.1 == guarded_root)
                else {
                    continue;
                };
                guard_warnings.push(LinkWarning::ContainmentGuardReached {
                    module: module.clone(),
                    field: field.clone(),
                    through: through.clone(),
                    conditions: guard.params.clone(),
                    param_names: names_of(through_module, through),
                });
            }
        }

        Ok(Plan {
            out_types,
            main_type_remap,
            import_target,
            main_local_base,
            merged,
            merged_index,
            root_symbols,
            hspecs,
            obligation_symbols,
            adopted_spec_keys,
            contested_root_aliases,
            external_type_remap,
            out_globals,
            external_global_remap,
            entry_guards,
            stack_pointer,
            // Fixed order: Tier-B, then the containment guards, then the
            // maximum override, then the verification policy's warnings.
            warnings: unbounded_reach_warning(&tier_b_fields, reconciled_memory.as_ref())
                .into_iter()
                .chain(guard_warnings)
                .chain(maximum_override)
                .chain(policy_warnings)
                .collect(),
            reconciled_memory,
        })
    }

    /// Maps a main-module function index into the output index space.
    ///
    /// Every import is satisfied and removed, so an import index maps to its
    /// merged body's output index, and a main local shifts down by the
    /// (now fully removed) import count onto `main_local_base`.
    ///
    /// The local index is bounds-checked against the main module's local
    /// function count. Most callers feed indices the parser already validated
    /// (a body's `call` targets, an export), but `remap_spec_funcs` feeds indices
    /// straight from the `inference.spec_funcs` custom section — which the
    /// post-merge `inf_wasmparser::validate` treats as opaque, so a garbage or
    /// out-of-range spec index would otherwise be silently remapped onto the
    /// wrong or a nonexistent function and emitted into the Rocq proof obligation.
    /// Rejecting an out-of-range local here keeps that verification deliverable
    /// honest.
    fn map_main_func(&self, main: &ParsedModule, idx: u32) -> Result<u32, LinkError> {
        let import_count = main.imported_funcs.len() as u32;
        if idx < import_count {
            return self.import_target.get(&idx).copied().ok_or_else(|| {
                LinkError::Parse(format!(
                    "main function index {idx} references an unsatisfied import"
                ))
            });
        }
        let local_idx = idx - import_count;
        if local_idx as usize >= main.local_funcs.len() {
            return Err(LinkError::Parse(format!(
                "function index {idx} out of range"
            )));
        }
        Ok(self.main_local_base + local_idx)
    }

    /// Emits the unified module bytes.
    fn emit(&self, main: &ParsedModule, externals: &[ParsedModule]) -> Result<Vec<u8>, LinkError> {
        let mut module = Module::new();

        // Type section.
        let mut types = TypeSection::new();
        for sig in &self.out_types {
            let params = sig
                .params
                .iter()
                .map(map_val_type)
                .collect::<Result<Vec<_>, _>>()?;
            let results = sig
                .results
                .iter()
                .map(map_val_type)
                .collect::<Result<Vec<_>, _>>()?;
            types.ty().function(params, results);
        }
        module.section(&types);

        // No import section: every import is satisfied and removed. The merge is
        // fail-closed (an unsatisfiable import is rejected in `Plan::build` as
        // `UnsatisfiedImport`), so no import can survive to be re-emitted here.

        // Function section: main locals (remapped types) then merged functions.
        let mut functions = FunctionSection::new();
        for local in &main.local_funcs {
            // Checked lookup, mirroring the `reencode_main_body` `ty` closure: a
            // main FunctionSection naming an out-of-range type index must surface
            // as a clean error rather than panic on a raw slice index (S3). The
            // entry-side structural validation already rejects such a main, but
            // this keeps the index access self-defending in its own right.
            let out_type = self
                .main_type_remap
                .get(local.type_idx as usize)
                .copied()
                .ok_or_else(|| {
                    LinkError::Parse(format!(
                        "main function references type index {} out of range",
                        local.type_idx
                    ))
                })?;
            functions.function(out_type);
        }
        for m in &self.merged {
            functions.function(m.out_type_idx);
        }
        module.section(&functions);

        // Memory section: the single shared linear memory reconciled across the
        // main module and every memory-using merged external.
        if let Some(mem) = &self.reconciled_memory {
            let mut memory = MemorySection::new();
            memory.memory(*mem);
            module.section(&memory);
        }

        // Global section: main's globals, then each contributing external's.
        // Emitted from the plan rather than from `main` directly, so a main
        // module that declares no globals of its own still gets a section when an
        // external brings one.
        if !self.out_globals.is_empty() {
            let mut globals = GlobalSection::new();
            for g in &self.out_globals {
                globals.global(map_global_type(g)?, &map_global_init(g.init));
            }
            module.section(&globals);
        }

        // Export section: main's, with function indices rewritten into the output
        // space, then a stack pointer the merge added. The name is what a later
        // link knows a stack pointer by, so without it the output, linked as a
        // library, would have frames nobody can recognize. Main may have given
        // the name to something of its own, and two exports cannot share one.
        let added_pointer = self.stack_pointer.filter(|pointer| {
            pointer.index as usize >= main.globals.len()
                && main
                    .exports
                    .iter()
                    .all(|export| export.name != STACK_POINTER_EXPORT)
        });
        if !main.exports.is_empty() || added_pointer.is_some() {
            let mut exports = ExportSection::new();
            for export in &main.exports {
                let (kind, index) = match export.kind {
                    ExternalKind::Func => {
                        (ExportKind::Func, self.map_main_func(main, export.index)?)
                    }
                    ExternalKind::Memory => (ExportKind::Memory, export.index),
                    ExternalKind::Global => (ExportKind::Global, export.index),
                    ExternalKind::Table => (ExportKind::Table, export.index),
                    ExternalKind::Tag => (ExportKind::Tag, export.index),
                };
                exports.export(&export.name, kind, index);
            }
            if let Some(pointer) = added_pointer {
                exports.export(STACK_POINTER_EXPORT, ExportKind::Global, pointer.index);
            }
            module.section(&exports);
        }

        // Code section: re-encode every main body, then every merged body, each
        // under its own index map.
        let mut code = CodeSection::new();
        for local in &main.local_funcs {
            let body = self.reencode_main_body(main, &local.body)?;
            code.function(&body);
        }
        for m in &self.merged {
            let external = &externals[m.external_idx];
            let local = external
                .local_funcs
                .get((m.source_func_idx - external.local_func_base()) as usize)
                .ok_or_else(|| {
                    LinkError::Parse(format!(
                        "merged external function index {} is out of range",
                        m.source_func_idx
                    ))
                })?;
            let guard = self.entry_guards.get(&(m.external_idx, m.source_func_idx));
            let body = self.reencode_external_body(m.external_idx, &local.body, guard)?;
            code.function(&body);
        }
        module.section(&code);

        // Data section: the main module's segments in data-index order, each at
        // its own offset with its own bytes — section id 11, so it must follow
        // Code and precede the custom sections below. `Plan::build` admitted
        // only active, memory-0, `i32.const`-offset segments, and why each
        // survives the merge unchanged is argued there. No `DataCount` section
        // is written ahead of it: the validator requires one only of code that
        // names a segment, which no emitted body does, and SpaceWasm cannot
        // decode section id 12.
        //
        // Nothing is emitted for a module with no segments, so a data-free
        // module's output is byte-identical to what it was before segments were
        // carried at all.
        if !main.data_segments.is_empty() {
            let mut data = DataSection::new();
            for (index, segment) in main.data_segments.iter().enumerate() {
                let offset = main_data_offset(index, segment)?;
                data.active(
                    0,
                    &ConstExpr::i32_const(offset),
                    segment.bytes.iter().copied(),
                );
            }
            module.section(&data);
        }

        // Name section: preserve sane debug names so the Rocq translator emits
        // named `Definition`s. Subsections must appear in ascending id order:
        // module (0), then functions (1), then locals (2). Without this section
        // every function — main locals included — would translate to an opaque
        // `func_<uuid>`, and the module/local debug names would be lost.
        let func_names = self.build_func_names(main);
        let local_names = self.build_local_names(main);
        if main.module_name.is_some() || func_names.is_some() || local_names.is_some() {
            let mut name_section = NameSection::new();
            if let Some(module_name) = &main.module_name {
                name_section.module(module_name);
            }
            if let Some(names) = &func_names {
                name_section.functions(names);
            }
            if let Some(locals) = &local_names {
                name_section.locals(locals);
            }
            module.section(&name_section);
        }

        // `inference.spec_funcs` section: rewrite each recorded spec function
        // index into the post-link output space and re-emit it. Codegen records
        // these indices in the pre-link space (which includes the now-removed
        // imports); without this rewrite a bare linked `.wasm` would name the
        // wrong functions in its proof obligations (C1), or — were the section
        // simply dropped (H25) — carry no obligations at all.
        //
        // Adopted keys follow main's own entries, ascending, each listing no
        // index: the library's specification function did not cross the merge,
        // and a synthetic index naming the merged body the obligation is *about*
        // would be a lie — that body is not a specification function, and listing
        // it would drop it from the module record the obligation applies.
        //
        // The condition keys on the sections' presence rather than on the
        // concatenation being non-empty: a main module carrying an *empty*
        // `inference.spec_funcs` section still re-emits an empty one, because the
        // section's presence is itself a producer's statement.
        if main.spec_funcs.is_some() || !self.adopted_spec_keys.is_empty() {
            let mut entries = match &main.spec_funcs {
                Some(spec_funcs) => self.remap_spec_funcs(main, spec_funcs)?,
                None => Vec::new(),
            };
            entries.extend(
                self.adopted_spec_keys
                    .iter()
                    .map(|key| (key.clone(), Vec::new())),
            );
            let payload = crate::spec_funcs::encode(&entries);
            module.section(&wasm_encoder::CustomSection {
                name: crate::spec_funcs::SECTION_NAME.into(),
                data: (&payload[..]).into(),
            });
        }

        // `inference.hspecs` section: the obligation payload references functions
        // by symbolic name, not index, so — unlike `spec_funcs` — no index remap
        // applies. The main module's function names survive the rebuilt name
        // section verbatim (only merged external names are synthesized), and the
        // plan has already pointed any applied symbol naming an unrecorded root
        // alias at the name this section does record, so every symbol resolves
        // against the module emitted here. `Plan::build` re-validated the map
        // after that rewrite, which is what keeps `encode` — it panics on a map
        // its own decoder would reject — off a payload this crate edited.
        if let Some(hspecs) = &self.hspecs {
            let payload = inference_hassert::encode(hspecs);
            module.section(&wasm_encoder::CustomSection {
                name: inference_hassert::HSPECS_SECTION_NAME.into(),
                data: (&payload[..]).into(),
            });
        }

        // `inference.checked` section: one merged list, gathered from every
        // input and rewritten into the output space, so a later link against
        // this artifact reads the same fact about it that this link read about
        // its inputs. Unknown custom sections are dropped by design — carrying
        // one forward would restate, about the merged module, a claim its
        // producer made about a different one — and this one is kept for the
        // reason `inference.spec_funcs` is: its claim survives the merge exactly
        // once its indices are rewritten.
        //
        // Emitted only when some function of the output is guarded. Absence is
        // the statement that none is, which is what makes a foreign module's
        // missing section readable rather than merely unknown, so an empty
        // section would say the same thing at a cost and leave the two spellings
        // to be told apart by every future reader.
        //
        // A merge that absorbed an input which could no longer name its own
        // guarded functions re-emits that same admission rather than a list:
        // the exact inputs' indices are all known, but a section naming only
        // them would state that the opaque input's bodies are unguarded.
        let guards = self.merged_guards(main, externals)?;
        emit_merged_func_list(&mut module, crate::checked::SECTION_NAME, &guards);

        // `inference.bounds_elided` section: the same treatment, for the record
        // of which merged bodies hold an array access emitted without its
        // bounds guard. Kept rather than dropped because a guarded program that
        // absorbs a library built under `omit-proven` is the case the record
        // exists for, and the merged module is the only artifact left to carry
        // it. Absent when no merged body omits a guard.
        let elided = self.merged_elided_bounds(main, externals)?;
        emit_merged_func_list(&mut module, crate::bounds_elided::SECTION_NAME, &elided);

        Ok(module.finish())
    }

    /// Rewrites every recorded spec-function index from the pre-link space into
    /// the post-link output space via [`Self::map_main_func`].
    ///
    /// Each index names a main-module function (a spec function is emitted by
    /// codegen as an ordinary local function), so the same import-removal shift
    /// that re-indexes calls applies here.
    fn remap_spec_funcs(
        &self,
        main: &ParsedModule,
        spec_funcs: &[(String, Vec<u32>)],
    ) -> Result<Vec<(String, Vec<u32>)>, LinkError> {
        spec_funcs
            .iter()
            .map(|(name, indices)| {
                let mapped = indices
                    .iter()
                    .map(|&idx| self.map_main_func(main, idx))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((name.clone(), mapped))
            })
            .collect()
    }

    /// Builds the output `name`-section local map: each main local function's
    /// local-variable names, re-indexed onto the import-free output space. The
    /// local indices within a function are unchanged by the merge; only the
    /// enclosing function index shifts. Returns `None` when no local carries a
    /// name.
    fn build_local_names(&self, main: &ParsedModule) -> Option<wasm_encoder::IndirectNameMap> {
        let import_count = main.imported_funcs.len() as u32;
        let mut entries: Vec<(u32, &Vec<(u32, String)>)> = Vec::new();
        for (local_idx, _) in main.local_funcs.iter().enumerate() {
            let source_idx = import_count + local_idx as u32;
            if let Some(locals) = main.local_names.get(&source_idx) {
                entries.push((self.main_local_base + local_idx as u32, locals));
            }
        }
        if entries.is_empty() {
            return None;
        }
        entries.sort_unstable_by_key(|(idx, _)| *idx);
        let mut indirect = wasm_encoder::IndirectNameMap::new();
        for (func_idx, locals) in entries {
            let mut map = NameMap::new();
            for (local_idx, name) in locals {
                map.append(*local_idx, name);
            }
            indirect.append(func_idx, &map);
        }
        Some(indirect)
    }

    /// The output `name` section's function entries, ascending by output index:
    /// main locals under their source debug names (re-indexed onto the
    /// import-free output space), then each merged function under the name
    /// resolved at plan-build time.
    ///
    /// The single source of what the emitted section says. The encoder,
    /// [`Self::check_obligation_symbols`] and the alias rewrite in
    /// [`Self::build`] all read it, so each clears the names the artifact
    /// actually carries rather than a second reconstruction of them.
    fn func_name_entries<'a>(&'a self, main: &'a ParsedModule) -> Vec<(u32, &'a str)> {
        name_section_entries(main, self.main_local_base, &self.merged)
    }

    /// Output function index of the first merged external body.
    fn merged_base(&self, main: &ParsedModule) -> u32 {
        self.main_local_base + main.local_funcs.len() as u32
    }

    /// Builds the output `name`-section function map from
    /// [`Self::func_name_entries`]. Returns `None` when no function carries a
    /// name, leaving the section out entirely.
    fn build_func_names(&self, main: &ParsedModule) -> Option<NameMap> {
        let entries = self.func_name_entries(main);
        if entries.is_empty() {
            return None;
        }
        let mut names = NameMap::new();
        for (idx, name) in entries {
            names.append(idx, name);
        }
        Some(names)
    }

    /// Main's specification functions, at their post-merge output indices.
    ///
    /// Reads the same `inference.spec_funcs` payload [`Self::remap_spec_funcs`]
    /// re-encodes into the output, through the same index mapping, so the set
    /// this returns is exactly the set the emitted section names. Empty when
    /// main carries no such section, which is every compile-mode build.
    fn merged_spec_func_indices(&self, main: &ParsedModule) -> Result<BTreeSet<u32>, LinkError> {
        let Some(spec_funcs) = &main.spec_funcs else {
            return Ok(BTreeSet::new());
        };
        let mut indices = BTreeSet::new();
        for (_, listed) in spec_funcs {
            for &idx in listed {
                indices.insert(self.map_main_func(main, idx)?);
            }
        }
        Ok(indices)
    }

    /// The merged module's guarded functions, in output index space.
    ///
    /// Gathered from every input's `inference.checked` section through the same
    /// index mappings the bodies themselves are re-encoded under, so a listed
    /// index names the same function after the merge that it named before it, or
    /// the kept copy of a routine whose body equals it.
    /// An external's guarded function that no closure pulled in simply is not in
    /// the output, and contributes nothing.
    ///
    /// An input carrying the opaque form has no list to map. Every function it
    /// brought into the output — main's own locals, or the functions of that
    /// external the closures reach — is then a candidate, because "some function
    /// of this module traps and I can no longer say which" excludes none of them.
    /// The exception is a routine it shares with an input that does say, whether
    /// by a list or by having no section: the bodies are equal, so that input's
    /// answer holds for both. Without it, a library that lost its list would make
    /// the program's own division count as one that traps. An opaque external
    /// that no closure drew from contributes nothing, exactly as an exact one
    /// whose guarded bodies stayed behind does.
    fn merged_guards(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
    ) -> Result<MergedGuards, LinkError> {
        self.merged_func_list(main, externals, |module| module.checked.as_ref())
    }

    /// The merged module's functions holding an array access emitted without
    /// its bounds guard, in output index space.
    ///
    /// Gathered from every input's `inference.bounds_elided` section exactly as
    /// [`Self::merged_guards`] gathers `inference.checked`, and for the same
    /// reasons: a listed index is rewritten through the mapping its body was, a
    /// library function no closure pulled in contributes nothing, and an opaque
    /// input contributes every function it brought that no exact input answers
    /// for.
    fn merged_elided_bounds(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
    ) -> Result<MergedGuards, LinkError> {
        self.merged_func_list(main, externals, |module| module.bounds_elided.as_ref())
    }

    /// One function-list section of every input, `list`, rewritten into the
    /// output index space; see [`Self::merged_guards`].
    ///
    /// Several inputs may speak of one shared routine. The first origin recorded
    /// for it stays, the program's before a library's and an exact one before an
    /// opaque one.
    fn merged_func_list(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
        list: impl Fn(&ParsedModule) -> Option<&FuncList>,
    ) -> Result<MergedGuards, LinkError> {
        let mut guards = MergedGuards::default();
        // Every output function an input that names its own listed functions
        // brought, listed or not.
        let mut answered_for: BTreeSet<u32> = BTreeSet::new();
        let main_funcs = self.main_local_base..self.merged_base(main);

        let main_list = list(main);
        if let Some(FuncList::Exact(listed)) = main_list {
            for &idx in listed {
                guards.record(self.map_main_func(main, idx)?, None, false);
            }
        }
        if !matches!(main_list, Some(FuncList::Opaque)) {
            answered_for.extend(main_funcs.clone());
        }
        for (ext_idx, external) in externals.iter().enumerate() {
            let external_list = list(external);
            if matches!(external_list, Some(FuncList::Opaque)) {
                continue;
            }
            answered_for.extend(self.outputs_of_external(ext_idx));
            if let Some(FuncList::Exact(listed)) = external_list {
                for &idx in listed {
                    if let Some(&out) = self.merged_index.get(&(ext_idx, idx)) {
                        guards.record(out, Some(external), false);
                    }
                }
            }
        }

        if matches!(main_list, Some(FuncList::Opaque)) {
            for out in main_funcs.filter(|out| !answered_for.contains(out)) {
                guards.record(out, None, true);
            }
        }
        for (ext_idx, external) in externals.iter().enumerate() {
            if !matches!(list(external), Some(FuncList::Opaque)) {
                continue;
            }
            for out in self.outputs_of_external(ext_idx) {
                if !answered_for.contains(&out) {
                    guards.record(out, Some(external), true);
                }
            }
        }
        Ok(guards)
    }

    /// The output index of every function the external at `ext_idx` brought,
    /// whether appended or replaced by a copy the output already had.
    fn outputs_of_external(&self, ext_idx: usize) -> impl Iterator<Item = u32> + '_ {
        self.merged_index
            .range((ext_idx, 0)..=(ext_idx, u32::MAX))
            .map(|(_, &out)| out)
    }

    /// The merged module's direct call graph, in output index space.
    ///
    /// Built from the source bodies under the same index maps `emit` re-encodes
    /// them with, rather than from the emitted bytes, so the graph exists before
    /// a byte of the output does — which is what lets a rejection be raised at
    /// the phase that still knows which external supplied each body.
    fn merged_call_graph(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
    ) -> Result<MergedCallGraph, LinkError> {
        let mut graph = MergedCallGraph::default();
        for (local_idx, local) in main.local_funcs.iter().enumerate() {
            let out = self.main_local_base + local_idx as u32;
            let calls = call_edges(&local.body)?;
            let mut targets = Vec::with_capacity(calls.direct.len());
            for target in calls.direct {
                targets.push(self.map_main_func(main, target)?);
            }
            if calls.indirect {
                graph.indirect.insert(out);
            }
            graph.edges.insert(out, targets);
        }
        let merged_base = self.merged_base(main);
        for (position, m) in self.merged.iter().enumerate() {
            let out = merged_base + position as u32;
            let external = &externals[m.external_idx];
            let local = external
                .local_funcs
                .get((m.source_func_idx - external.local_func_base()) as usize)
                .ok_or_else(|| {
                    LinkError::Parse(format!(
                        "merged external function index {} is out of range",
                        m.source_func_idx
                    ))
                })?;
            let calls = call_edges(&local.body)?;
            let mut targets = Vec::with_capacity(calls.direct.len());
            for target in calls.direct {
                let mapped = self
                    .merged_index
                    .get(&(m.external_idx, target))
                    .copied()
                    .ok_or_else(|| {
                        LinkError::Parse(format!(
                            "merged body references function index {target} not in its closure"
                        ))
                    })?;
                targets.push(mapped);
            }
            if calls.indirect {
                graph.indirect.insert(out);
            }
            graph.edges.insert(out, targets);
        }
        Ok(graph)
    }

    /// The retained reachability specification functions of the output, each
    /// against the symbol its obligation names it by.
    ///
    /// The obligation carries a symbol, not an index: its own function is a
    /// name-section string, and which function that string names is decided by
    /// stripping the specification's own prefix and intersecting the name
    /// section's carriers of the result with the indices `inference.spec_funcs`
    /// lists under that specification.
    ///
    /// The stripping half is [`inference_hassert::HFnRef::bare_in_spec`], shared
    /// with the proof translator rather than spelled again here. Both phases
    /// have to spell it the same way, and a copy that drifted would resolve
    /// nothing — which, before this returned an error for that, meant the whole
    /// check silently passed. The intersecting half stays local: it works in the
    /// output's index space, which the translator does not have, and
    /// `wasm-to-v`'s `classify_reachability_targets` is the authority on the
    /// rule both implement.
    ///
    /// That intersection exists here to pick where a walk starts, and for
    /// nothing else. The translator resolves the same symbol under its own rule
    /// and rejects a module whose symbol resolves to several; this does not
    /// re-decide that. It walks from **every** candidate, so a module the
    /// translator will reject for ambiguity is judged fail-closed here rather
    /// than skipped, and a module the translator accepts has exactly one
    /// candidate for the walk to start from either way.
    ///
    /// Resolving to **no** candidate is refused instead of skipped. A walk that
    /// cannot start reaches no guarded function, so leaving it out would turn
    /// every way of failing to resolve — a producer that spells its symbols
    /// differently, a specification section that lost its index list, a name
    /// section an optimizer dropped — into a silent pass of the one check the
    /// section exists for.
    ///
    /// An adopted specification is not such a case and cannot reach the error:
    /// only a library's **universal** obligations are adopted, and a universal
    /// obligation needs no root because nothing about it is judged by running
    /// the retained body.
    ///
    /// # Errors
    ///
    /// [`LinkError::UnresolvedReachabilitySpecFunction`] for an `exists`- or
    /// `unique`-quantified obligation whose symbol names no function of the
    /// merged module under its own specification.
    fn reachability_spec_roots(
        &self,
        main: &ParsedModule,
    ) -> Result<Vec<ReachabilityRoot>, LinkError> {
        let Some(hspecs) = &self.hspecs else {
            return Ok(Vec::new());
        };
        let entries = self.func_name_entries(main);
        let mut spec_names: Vec<&String> = hspecs.keys().collect();
        spec_names.sort_unstable();
        let mut roots = Vec::new();
        for spec_name in spec_names {
            let listed: &[u32] = match &main.spec_funcs {
                Some(spec_funcs) => spec_funcs
                    .iter()
                    .find(|(name, _)| name == spec_name)
                    .map_or(&[][..], |(_, indices)| indices.as_slice()),
                None => &[],
            };
            let mut listed_out = BTreeSet::new();
            for &idx in listed {
                listed_out.insert(self.map_main_func(main, idx)?);
            }
            for entry in &hspecs[spec_name] {
                if matches!(entry.kind, SpecKind::Forall) {
                    continue;
                }
                let symbol = entry.fn_symbol.0.as_str();
                let bare = entry.fn_symbol.bare_in_spec(spec_name);
                let before = roots.len();
                for (idx, name) in &entries {
                    if *name == bare && listed_out.contains(idx) {
                        roots.push(ReachabilityRoot {
                            symbol: symbol.to_string(),
                            index: *idx,
                        });
                    }
                }
                if roots.len() == before {
                    let named = entries.iter().any(|(_, name)| *name == bare);
                    let reason = if named {
                        format!(
                            "the functions the merged module names `{bare}` are not the ones its \
                             `inference.spec_funcs` section lists under `{spec_name}`"
                        )
                    } else {
                        format!("no function of the merged module is named `{bare}`")
                    };
                    return Err(LinkError::UnresolvedReachabilitySpecFunction {
                        spec: spec_name.clone(),
                        symbol: symbol.to_string(),
                        reason,
                    });
                }
            }
        }
        Ok(roots)
    }

    /// Rejects a merge in which a reachability specification reaches, through
    /// calls, a merged body that traps on arithmetic overflow.
    ///
    /// An `exists`/`unique` obligation is a claim about *running* the retained
    /// body: the judgment fixes an entry vector first and only then lets the
    /// choices range, so a trap anywhere in that activation — the body's own
    /// frame or any frame it calls into — leaves no successful run at all and
    /// makes the claim false rather than narrowing it to the entries that avoid
    /// the trap. For `unique` it is worse than false: shrinking the successful
    /// set is exactly how a claim of uniqueness becomes true by accident.
    ///
    /// Code generation refuses that reach for every callee it can see, and it
    /// cannot see an `external fn`'s: `codegen` receives a typed context, and a
    /// dependency's bytes arrive at `link`, one phase later. So the compiler
    /// records what its own bodies carry and this is where a merged one is
    /// judged.
    ///
    /// **Every** guarded function of the output is a rejection here, whichever
    /// module supplied it. Narrowing to the library-supplied ones would rest on
    /// the program's own having been refused already, which holds on the
    /// compiler driver — `P018` reports it against the source line that wrote
    /// the arithmetic, a better place to hear it than a link diagnostic naming
    /// two output functions — and does not hold on [`crate::link`], whose main
    /// bytes are whatever a caller handed over. The two phases do not
    /// double-report even so: a library's closure never leads back into main,
    /// because a closure that reaches the external's own imports is refused as
    /// needing a relocatable build (`LinkError::TransitiveHostImport`). The one
    /// function of main a library's body may call is a routine they share, which
    /// makes no call and which code generation never lists as trapping. So the
    /// path from a specification to a guarded main body lies wholly inside the
    /// program and `P018` has already walked it. The message says as much where
    /// it fires on one.
    ///
    /// An input that can no longer name its own guarded functions makes every
    /// function it contributed a hit, bar one an exact input answers for. That is
    /// the fail-closed reading of the opaque section form, and it is what makes
    /// optimizing a library with `[build.wasm-opt]` a refusal to *verify* against
    /// it rather than a silent loss of the guard facts the verification turns on.
    ///
    /// The walk is deliberately not narrowed to any module — it follows every
    /// edge, whichever module the body came from — because a path from the
    /// specification into a library may run through the program's own functions,
    /// and a walk that stopped at them would miss it.
    ///
    /// A `call_indirect` anywhere in the walked set makes the reachable set
    /// unbounded: the target is a table entry chosen at run time, so no operand
    /// names it and no walk can exclude anything. The check then treats the
    /// specification as reaching every function of the module, which is the
    /// fail-closed reading. Nothing in this pipeline produces one today —
    /// Inference code generation emits no `call_indirect`, and an external whose
    /// closure names the table space is refused as needing a relocatable build —
    /// so the arm stands for the public library API, which accepts arbitrary
    /// main bytes.
    fn check_checked_guards_under_reachability_specs(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
    ) -> Result<(), LinkError> {
        // The roots are resolved first, and whether or not anything is guarded.
        // An obligation naming no function of the merged module is malformed
        // metadata however the rest of the module is built, so the verdict on it
        // must not turn on whether some unrelated function happens to carry a
        // guard — a module would otherwise link or be refused according to a
        // property of code its obligation says nothing about. Resolution reads
        // only the main module's own `inference.spec_funcs`, `inference.hspecs`
        // and name entries, so it costs no more than they do.
        let roots = self.reachability_spec_roots(main)?;
        let guards = self.merged_guards(main, externals)?;
        // With nothing guarded anywhere, or nothing to walk from, no walk can
        // reach a trap. The merged call graph is built below only when one is
        // going to run.
        // The bodies the merge itself guarded on entry for containment trap
        // too, and no input's `inference.checked` section lists them: the
        // guard was added here.
        let mut contained: BTreeMap<u32, usize> = BTreeMap::new();
        for &(ext_idx, source) in self.entry_guards.keys() {
            if let Some(&out) = self.merged_index.get(&(ext_idx, source)) {
                contained.insert(out, ext_idx);
            }
        }
        if (guards.all.is_empty() && contained.is_empty()) || roots.is_empty() {
            return Ok(());
        }
        let graph = self.merged_call_graph(main, externals)?;
        for root in roots {
            let reached = graph.reachable_from(root.index);
            let hit = match &reached {
                Some(set) => contained.iter().find(|(idx, _)| set.contains(idx)),
                None => contained.iter().next(),
            };
            if let Some((&idx, &ext_idx)) = hit {
                let guarded_function = self
                    .func_name_entries(main)
                    .into_iter()
                    .find(|(entry_idx, _)| *entry_idx == idx)
                    .map_or_else(
                        || format!("the unnamed function at index {idx}"),
                        |(_, name)| format!("`{name}`"),
                    );
                return Err(LinkError::ContainmentGuardUnderReachabilitySpec {
                    spec_function: root.symbol,
                    guarded_function,
                    external: externals[ext_idx].logical_module.clone(),
                });
            }
            let hit = match &reached {
                Some(set) => guards.all.keys().find(|idx| set.contains(idx)).copied(),
                None => guards.all.keys().next().copied(),
            };
            if let Some(idx) = hit {
                let origin = &guards.all[&idx];
                return Err(LinkError::CheckedGuardUnderReachabilitySpec {
                    spec_function: root.symbol,
                    guarded_function: self.describe_reached_guard(main, idx, origin),
                    external: origin.external.clone(),
                });
            }
        }
        Ok(())
    }

    /// How a diagnostic names the reached function at `idx`, and says where the
    /// merge learned that it traps.
    ///
    /// The output's own `name` section is the answer wherever it has one, since
    /// that is the name every other report about the merged module uses. A
    /// merged body a foreign module left unnamed has only its index.
    ///
    /// An opaque origin is named by its module instead. The index is honest —
    /// the walk really did reach that function — but reporting it would say the
    /// merge knows this one traps, and what it knows is that the module no
    /// longer says which of its functions do.
    fn describe_reached_guard(
        &self,
        main: &ParsedModule,
        idx: u32,
        origin: &GuardOrigin,
    ) -> String {
        if origin.opaque {
            return match &origin.external {
                Some(module) => format!(
                    "a function of linked module `{module}`, an optimized module whose guarded \
                     functions can no longer be named: its `inference.checked` section records \
                     only that some function of it traps when its arithmetic overflows, so every \
                     function it supplies is read as one that does"
                ),
                None => "a function of the program's own bytes, which no longer name their \
                     guarded functions: the `inference.checked` section they carry records only \
                     that some function traps when its arithmetic overflows, so every one of \
                     them is read as one that does"
                    .to_string(),
            };
        }
        let name = self
            .func_name_entries(main)
            .into_iter()
            .find(|(entry_idx, _)| *entry_idx == idx)
            .map_or_else(
                || format!("the unnamed function at index {idx}"),
                |(_, name)| format!("`{name}`"),
            );
        match &origin.external {
            Some(module) => format!(
                "{name}, a function linked module `{module}` supplies whose body traps when its \
                 arithmetic overflows"
            ),
            None => format!(
                "{name}, a function of the program's own whose body traps when its arithmetic \
                 overflows"
            ),
        }
    }

    /// Rejects a merge whose obligation payload applies a function symbol the
    /// merged module does not answer for with exactly one function.
    ///
    /// The proof translator resolves an obligation's `T_app` / `HA_app_ok`
    /// symbol by looking it up in the emitted `name` section, so a symbol no
    /// function carries has nothing to say and a symbol two functions share
    /// silently picks one. Either way the obligation stops describing the
    /// program it was written about — and a *true* obligation about the wrong
    /// body is the worst outcome, because it discharges.
    ///
    /// Carriers are read off that section, plus one the section cannot show: a
    /// contested root alias binds a merged body under a name the section could
    /// not record, so the symbol reaches that body as well as the function the
    /// section names it against. [`Self::contested_root_aliases`] holds those,
    /// and they are weighed here so the collision is reported rather than
    /// resolved by whichever of the two meanings the lookup happens to reach.
    ///
    /// The check belongs here rather than in the translator because this is the
    /// last phase that knows what the symbol was supposed to name: which imports
    /// were satisfied, from which logical module, under which export field, and
    /// which external supplied each merged body. `emit` writes no import
    /// section, so downstream all of that is gone and the only honest report
    /// left is the symbol itself.
    ///
    /// Only *applied* symbols are checked. An obligation's own `fn_symbol`
    /// names a specification function, which is resolved against the
    /// `inference.spec_funcs` index list under a spec-name-stripping rule the
    /// translator owns; re-deciding it here would be a second implementation of
    /// that rule, free to disagree with the one that governs.
    ///
    /// A carrier the merged `inference.spec_funcs` lists is not a candidate:
    /// the narrowing is [`applicable_carriers`], the same rule the translator
    /// applies downstream, so counting one here would fail a link the
    /// translator resolves correctly.
    ///
    /// When *every* carrier is a specification function the full set stands, so
    /// the count is over specification functions after all: two or more are
    /// still ambiguous here, and exactly one is deliberately let through. That
    /// one is not resolvable either, but the translator is the phase that can
    /// say *why* — naming the target as an omitted or a retained specification
    /// function — where a rejection here could report only the symbol.
    fn check_obligation_symbols(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
    ) -> Result<(), LinkError> {
        if self.obligation_symbols.is_empty() {
            return Ok(());
        }
        let entries = self.func_name_entries(main);
        let spec_funcs = self.merged_spec_func_indices(main)?;
        for symbol in &self.obligation_symbols {
            let mut all: Vec<u32> = entries
                .iter()
                .filter(|(_, name)| *name == symbol)
                .map(|(idx, _)| *idx)
                .collect();
            // A root name the section could not record still binds its body: an
            // import asked the merge for it, so the symbol reaches that body as
            // much as it reaches the function the section names. Only a contested
            // one is held here, so this can only ever add a second carrier.
            if let Some(&idx) = self.contested_root_aliases.get(symbol.as_str()) {
                all.push(idx);
                all.sort_unstable();
            }
            let carriers = applicable_carriers(&all, &spec_funcs);
            match carriers[..] {
                [_one] => {}
                [] => {
                    return Err(LinkError::UnresolvedObligationSymbol {
                        symbol: symbol.clone(),
                        merged_roots: self.root_symbols.keys().cloned().collect(),
                    });
                }
                _ => {
                    return Err(LinkError::AmbiguousObligationSymbol {
                        symbol: symbol.clone(),
                        carriers: carriers
                            .iter()
                            .map(|&idx| self.describe_function(main, externals, symbol, idx))
                            .collect(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Where the output function at `idx` came from, in the terms the user
    /// wrote: their own program, an import they declared, or a private function
    /// of a module they linked against. A routine several of them share is the
    /// program's when it has a copy, and otherwise the first module's.
    ///
    /// A merged body is reported under the import field `symbol` names whenever
    /// that is one of its roots. A body satisfying several imports has several,
    /// and describing it under the arbitrary least of them would answer a
    /// question about one field by naming another.
    fn describe_function(
        &self,
        main: &ParsedModule,
        externals: &[ParsedModule],
        symbol: &str,
        idx: u32,
    ) -> String {
        let merged_base = self.merged_base(main);
        if idx < merged_base {
            return format!("the program's own function at index {idx}");
        }
        let bound_root = self
            .root_symbols
            .iter()
            .find(|(root, out)| **out == idx && root.as_str() == symbol)
            .or_else(|| self.root_symbols.iter().find(|(_, out)| **out == idx));
        if let Some((root, _)) = bound_root {
            return format!("the body merged to satisfy `{root}`, at index {idx}");
        }
        let module = self
            .merged
            .get((idx - merged_base) as usize)
            .and_then(|m| externals.get(m.external_idx))
            .map(|external| external.logical_module.as_str());
        match module {
            Some(module) => {
                format!("a private function of linked module `{module}`, at index {idx}")
            }
            None => format!("the function at index {idx}"),
        }
    }

    fn reencode_main_body(&self, main: &ParsedModule, body: &[u8]) -> Result<Function, LinkError> {
        // A re-encode failure inside the `func` closure cannot be returned
        // through `IndexMap`'s `Fn` signature, so it is captured in a `RefCell`
        // (keeping the closure `Fn`) and surfaced after `reencode_body` returns.
        let func_err: RefCell<Option<LinkError>> = RefCell::new(None);
        let func = |idx: u32| match self.map_main_func(main, idx) {
            Ok(mapped) => mapped,
            Err(e) => {
                func_err.borrow_mut().get_or_insert(e);
                0
            }
        };
        let ty = |idx: u32| {
            self.main_type_remap
                .get(idx as usize)
                .copied()
                .ok_or_else(|| {
                    LinkError::Parse(format!(
                        "main body references type index {idx} out of range"
                    ))
                })
        };
        // Identity: main's globals are emitted first and keep their source
        // indices, so no main-module body needs rewriting. The bounds check is
        // not redundant with that — it keeps the identity honest, so a main body
        // naming a global the module never declared errors here instead of
        // selecting whichever external's global landed at that index.
        let global = |idx: u32| {
            if (idx as usize) < main.globals.len() {
                Ok(idx)
            } else {
                Err(LinkError::Parse(format!(
                    "main body references global index {idx} out of range"
                )))
            }
        };
        let map = IndexMap {
            func: &func,
            ty: &ty,
            global: &global,
        };
        let function = reencode_body(body, &map, BodyOrigin::Main)?;
        if let Some(e) = func_err.into_inner() {
            return Err(e);
        }
        Ok(function)
    }

    fn reencode_external_body(
        &self,
        external_idx: usize,
        body: &[u8],
        guard: Option<&EntryGuard>,
    ) -> Result<Function, LinkError> {
        // As in `reencode_main_body`, a missing function-index mapping is
        // captured and surfaced after re-encoding rather than panicking.
        let func_err: RefCell<Option<LinkError>> = RefCell::new(None);
        let func = |idx: u32| match self.merged_index.get(&(external_idx, idx)) {
            Some(&mapped) => mapped,
            None => {
                func_err
                    .borrow_mut()
                    .get_or_insert(LinkError::Parse(format!(
                        "merged body references function index {idx} not in its closure"
                    )));
                0
            }
        };
        let remap = &self.external_type_remap[external_idx];
        let ty = |idx: u32| {
            remap.get(&idx).copied().ok_or_else(|| {
                LinkError::UnsupportedConstruct(format!(
                    "merged body references an unmapped type index {idx}"
                ))
            })
        };
        let global_remap = &self.external_global_remap[external_idx];
        let global = |idx: u32| {
            global_remap.get(&idx).copied().ok_or_else(|| {
                LinkError::UnsupportedConstruct(format!(
                    "merged body references an unmapped global index {idx}"
                ))
            })
        };
        let map = IndexMap {
            func: &func,
            ty: &ty,
            global: &global,
        };
        let no_guard = EntryGuard::default();
        let function =
            reencode_body_guarded(body, &map, BodyOrigin::External, guard.unwrap_or(&no_guard))?;
        if let Some(e) = func_err.into_inner() {
            return Err(e);
        }
        Ok(function)
    }
}

/// The warning owed to a merge that admits a Tier-B external into a linear
/// memory of more than one page, or `None` when it does not.
///
/// Tier B proves *derivation* — every address the external computes flows from a
/// parameter of the call — and not *containment*: it carries no sizes, so it
/// cannot show the address stays inside the buffer that parameter points into
/// (`p + q` reaches arbitrarily far with no constant at all, and is
/// admitted). What has kept such a reach harmless is that memory beyond the
/// caller's buffer was usually beyond the memory itself, and trapped. That is an
/// accidental backstop, and every page above the first erodes it.
///
/// The condition is therefore the **reconciled** page count, not "the user asked
/// for more pages". A main module configured to two pages and a memoryless main
/// that adopts a seventeen-page external memory are equally exposed: the
/// out-of-buffer address lands in valid memory either way, and which module
/// enlarged it changes nothing about the reach. Rewriting this as a check on the
/// manifest would silence the second case, which is the harder one to see.
///
/// The count read is the reconciled *minimum* — the pages the instantiated
/// module addresses.
fn unbounded_reach_warning(
    tier_b_fields: &[String],
    reconciled: Option<&EncMemoryType>,
) -> Option<LinkWarning> {
    let pages = reconciled?.minimum;
    if tier_b_fields.is_empty() || pages <= 1 {
        return None;
    }
    Some(LinkWarning::TierBInMultiPageMemory {
        fields: tier_b_fields.to_vec(),
        pages,
    })
}

/// Interns a signature into `out_types`, returning its index. Two functions
/// with identical signatures share one type entry (type dedup).
///
/// # Errors
///
/// Returns [`LinkError::UnsupportedConstruct`] if the signature contains a
/// reference-typed parameter or result. The static merge models no reference
/// types: collapsing `Ref(_)` to `i32` (the prior behavior) silently produced a
/// module whose bodies still operated on the reference, which no runtime
/// accepts. Rejecting here, at the single interning chokepoint, keeps every
/// merged signature representable.
fn intern_sig(
    out_types: &mut Vec<FuncSig>,
    cache: &mut BTreeMap<Vec<u8>, u32>,
    sig: &FuncSig,
) -> Result<u32, LinkError> {
    let key = sig_key(sig)?;
    if let Some(&idx) = cache.get(&key) {
        return Ok(idx);
    }
    let idx = out_types.len() as u32;
    out_types.push(sig.clone());
    cache.insert(key, idx);
    Ok(idx)
}

/// A stable byte key for a signature, used for dedup. Value types are encoded
/// as their discriminant; a `0xFF` separator distinguishes params from results.
///
/// Fails if any value type is a reference type, so a ref-typed signature can
/// never be interned and silently emitted.
fn sig_key(sig: &FuncSig) -> Result<Vec<u8>, LinkError> {
    let mut key = Vec::with_capacity(sig.params.len() + sig.results.len() + 1);
    for ty in &sig.params {
        key.push(val_type_tag(*ty)?);
    }
    key.push(0xFF);
    for ty in &sig.results {
        key.push(val_type_tag(*ty)?);
    }
    Ok(key)
}

/// A dedup discriminant for a supported value type. Floating-point, SIMD, and
/// reference types have no tag: each is an unsupported construct, surfaced as a
/// clean error (a float because the Inference language has no `f32`/`f64` types;
/// a `v128` because it has no SIMD types and every SIMD operator is rejected; a
/// reference rather than the prior `Ref(_) => I32` collapse). This is the
/// signature-axis chokepoint, paired with the operator-stream gate in
/// [`crate::safety`].
fn val_type_tag(ty: inf_wasmparser::ValType) -> Result<u8, LinkError> {
    use inf_wasmparser::ValType::*;
    Ok(match ty {
        I32 => 0,
        I64 => 1,
        F32 | F64 => {
            return Err(LinkError::UnsupportedConstruct(
                "floating-point value type (f32/f64) in merged function signature: \
                 the Inference language has no f32/f64 types"
                    .into(),
            ));
        }
        V128 => {
            return Err(LinkError::UnsupportedConstruct(
                "v128 value type in merged function signature: \
                 the Inference language has no SIMD types"
                    .into(),
            ));
        }
        Ref(_) => {
            return Err(LinkError::UnsupportedConstruct(
                "reference-typed value in merged function signature".into(),
            ));
        }
    })
}

/// Finds the external module bound under `module` that exports a function named
/// `field`, returning `(external_idx, func_idx)`.
///
/// Matches on the full `(module, field)` pair codegen records for every import,
/// not the field alone: an external is a candidate only when its logical module
/// equals `module`. This disambiguates two libraries that export the same field
/// but were bound under different logical modules — the earlier behavior, which
/// matched on field alone, let the path-sort order decide which body was merged.
///
/// Returns `Ok(None)` when no external bound under `module` exports `field`, and
/// [`LinkError::AmbiguousImport`] when more than one external is bound under the
/// same `(module, field)` pair, in which case the merge cannot soundly choose a
/// body and fails rather than silently linking the first.
fn find_export(
    externals: &[ParsedModule],
    module: &str,
    field: &str,
) -> Result<Option<(usize, u32)>, LinkError> {
    let mut found: Option<(usize, u32)> = None;
    for (i, ext) in externals.iter().enumerate() {
        if ext.logical_module != module {
            continue;
        }
        if let Some(idx) = ext.exported_func_index(field) {
            if found.is_some() {
                return Err(LinkError::AmbiguousImport {
                    module: module.to_string(),
                    field: field.to_string(),
                });
            }
            found = Some((i, idx));
        }
    }
    Ok(found)
}

/// Points every function symbol the obligations *apply* at its entry in
/// `aliases`, and returns the distinct symbols left applied.
///
/// An applied symbol is a `T_app`'s or an `HA_app_ok`'s head — the two positions
/// in which an obligation names a function whose body the module must contain,
/// and so the two the merge has to answer for. An entry's own `fn_symbol` is
/// deliberately left alone here: for one of the main module's own entries it
/// names a specification function of the main module, which is never a merged
/// body, so no root alias can reach it; an adopted entry's is rewritten by
/// [`adopt_external_specs`] instead, which is the only producer that has the
/// logical module in hand.
///
/// An empty `aliases` makes this a pure collector, which is how the adoption
/// step learns what an obligation applies before it can resolve any of it.
///
/// The matches below are exhaustive on purpose. Both languages are a wire
/// format shared with the proof translator, and a variant added without a case
/// here would quietly stop being rewritten and stop being checked; a compile
/// error is the only notice that carries.
fn canonicalize_applied_symbols(
    map: &mut HSpecMap,
    aliases: &BTreeMap<&str, &str>,
) -> BTreeSet<String> {
    let mut applied = BTreeSet::new();
    for entries in map.values_mut() {
        for entry in entries {
            canonicalize_in_assert(&mut entry.hassert, aliases, &mut applied);
        }
    }
    applied
}

/// The assertion half of [`canonicalize_applied_symbols`]. Recursion is bounded
/// by the decoder's tree-depth cap, which every payload reaching here has
/// already passed.
fn canonicalize_in_assert(
    assert: &mut HAssert,
    aliases: &BTreeMap<&str, &str>,
    applied: &mut BTreeSet<String>,
) {
    match assert {
        HAssert::True | HAssert::False => {}
        HAssert::Not(inner) | HAssert::Ex(inner) | HAssert::All(inner) => {
            canonicalize_in_assert(inner, aliases, applied);
        }
        HAssert::And(left, right) | HAssert::Imp(left, right) | HAssert::Or(left, right) => {
            canonicalize_in_assert(left, aliases, applied);
            canonicalize_in_assert(right, aliases, applied);
        }
        HAssert::TermEq(left, right) => {
            canonicalize_in_term(left, aliases, applied);
            canonicalize_in_term(right, aliases, applied);
        }
        HAssert::HasType(term, _) | HAssert::Defined(term) => {
            canonicalize_in_term(term, aliases, applied);
        }
        HAssert::AppOk(symbol, args) => {
            canonicalize_symbol(symbol, aliases, applied);
            for arg in args {
                canonicalize_in_term(arg, aliases, applied);
            }
        }
        HAssert::WideDef(def) => {
            for term in def.terms_mut() {
                canonicalize_in_term(term, aliases, applied);
            }
        }
        HAssert::WideDiv(form) => {
            for term in form.terms_mut() {
                canonicalize_in_term(term, aliases, applied);
            }
        }
    }
}

/// The term half of [`canonicalize_applied_symbols`].
fn canonicalize_in_term(
    term: &mut HTerm,
    aliases: &BTreeMap<&str, &str>,
    applied: &mut BTreeSet<String>,
) {
    match term {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
        HTerm::App(symbol, args) => {
            canonicalize_symbol(symbol, aliases, applied);
            for arg in args {
                canonicalize_in_term(arg, aliases, applied);
            }
        }
        HTerm::Binop(_, _, left, right) | HTerm::Relop(_, _, left, right) => {
            canonicalize_in_term(left, aliases, applied);
            canonicalize_in_term(right, aliases, applied);
        }
        HTerm::Cvt(_, operand) => canonicalize_in_term(operand, aliases, applied),
        HTerm::WideRel(_, a, b) => {
            for term in a.terms_mut().chain(b.terms_mut()) {
                canonicalize_in_term(term, aliases, applied);
            }
        }
    }
}

/// The output `name` section's function entries, ascending by output index:
/// main locals under their source debug names (re-indexed onto the import-free
/// output space), then each merged function under the name resolved at
/// plan-build time.
///
/// Taken as loose parts rather than a `&Plan` so the alias rewrite, which runs
/// while the plan is still being assembled, reads the same listing the encoder
/// will emit instead of rebuilding it.
fn name_section_entries<'a>(
    main: &'a ParsedModule,
    main_local_base: u32,
    merged: &'a [MergedFunc],
) -> Vec<(u32, &'a str)> {
    let import_count = main.imported_funcs.len() as u32;
    let mut entries: Vec<(u32, &str)> = Vec::new();

    for (local_idx, _) in main.local_funcs.iter().enumerate() {
        let source_idx = import_count + local_idx as u32;
        if let Some(name) = main.func_name(source_idx) {
            entries.push((main_local_base + local_idx as u32, name));
        }
    }
    let merged_base = main_local_base + main.local_funcs.len() as u32;
    for (i, m) in merged.iter().enumerate() {
        if let Some(name) = &m.name {
            entries.push((merged_base + i as u32, name));
        }
    }

    entries.sort_unstable_by_key(|(idx, _)| *idx);
    entries
}

/// Rewrites one applied symbol through `aliases` and records the result.
fn canonicalize_symbol(
    symbol: &mut HFnRef,
    aliases: &BTreeMap<&str, &str>,
    applied: &mut BTreeSet<String>,
) {
    if let Some(canonical) = aliases.get(symbol.0.as_str()) {
        symbol.0 = (*canonical).to_string();
    }
    applied.insert(symbol.0.clone());
}

/// The `name`-section symbol the output will carry for the body of
/// `(external_idx, source_func_idx)`, or `None` when no merged closure holds that
/// function. For a routine the output already had, that is the kept copy's name,
/// which is the program's own when the copy is the program's.
///
/// `output_names` is [`name_section_entries`] by output index, the listing the
/// encoder and [`Plan::check_obligation_symbols`] read. No name is formatted
/// here, so a symbol an adopted obligation is pointed at cannot drift from the
/// symbol the section records.
///
/// Every body in `merged_index` has a name by the time this is reachable — the
/// anonymous fallback fills the last of the appended ones, and a copy of the
/// program's is found by its name — so a `None` here means the key names no
/// merged body, never a merged body with no name. The call site maps it to
/// exactly that fault.
fn merged_output_symbol<'a>(
    output_names: &BTreeMap<u32, &'a str>,
    merged_index: &BTreeMap<(usize, u32), u32>,
    key: (usize, u32),
) -> Option<&'a str> {
    output_names.get(merged_index.get(&key)?).copied()
}

/// The `inference.spec_funcs` / `inference.hspecs` key an external's
/// specification is adopted under: the logical module the external was bound
/// from, folded onto the specification's own (already file-folded) name.
///
/// `mathlib` + `DoubleSpec` → `mathlib_DoubleSpec`;
/// `a::b` + `DoubleSpec` → `a_b_DoubleSpec`.
///
/// The same fold code generation uses for a spec's defining file
/// (`inference_fn_key::fold_spec_name`), for the same reason: the result has to
/// be a plain Rocq identifier, so `_` is the only joiner available. That fold is
/// documented lossy, which is why every collision it admits is refused by the
/// caller rather than resolved.
///
/// An empty `logical_module` is not a case this handles — the fold would emit a
/// leading `_` and the key would not be namespaced at all — and the caller
/// refuses it before calling.
fn adopted_spec_key(logical_module: &str, spec: &str) -> String {
    let segments: Vec<String> = logical_module
        .split(inference_fn_key::MERGED_SEPARATOR)
        .map(str::to_string)
        .collect();
    inference_fn_key::fold_spec_name(&segments, spec)
}

/// Why `name` cannot be a specification name in the emitted proof, or `None`
/// when it can.
///
/// The proof translator turns a spec name into Rocq identifiers
/// (`<module>__<spec>_specs`, `valid_<module>__<spec>`, …), so a name it cannot
/// spell has to be refused before the merge mints it. That rule lives in
/// `wasm-to-v`, which sits *above* this crate, so its structural half is
/// restated here and pinned to the original by a test.
///
/// The Rocq stdlib / keyword denylist is deliberately **not** restated. It is a
/// list, not a rule: it changes on the translator's schedule, and a second copy
/// here would drift into admitting a name the translator rejects (a link that
/// fails one phase later, with a worse message) or into rejecting one it admits
/// (a link that fails for no reason at all). A key colliding with a reserved
/// name is still fail-closed — the translator validates every key of the
/// embedded `inference.spec_funcs` section, in the same `infc -v` invocation,
/// before any artifact is written — and both directions of that split are pinned
/// by test so it cannot become a hole silently.
///
/// The clauses are checked in the translator's own order, so a name breaking
/// several rules is reported here under the same clause the translator would
/// report. The trailing-`_` clause is last, after the length cap, for exactly
/// that reason; it is owned here alone because the downstream rule that enforces
/// it is crate-private to `wasm-to-v`, so nothing outside that crate can observe
/// it.
///
/// Each clause is a sentence fragment, lowercase and unpunctuated, so a caller
/// can set it inside its own message.
fn spec_name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("it is empty".to_string());
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty checked above");
    if !first.is_ascii_alphabetic() {
        return Some(format!(
            "it starts with `{first}`, and a generated identifier must start with an ASCII letter"
        ));
    }
    for c in chars {
        if !(c.is_ascii_alphanumeric() || c == '_') {
            return Some(format!(
                "it contains `{c}`, and a generated identifier admits only ASCII letters, \
                 digits and `_`"
            ));
        }
    }
    if name.contains("__") {
        return Some(
            "it contains a `__` run, which the generated `<module>__<spec>` grammar reserves"
                .to_string(),
        );
    }
    if name.len() > MAX_SPEC_NAME_BYTES {
        return Some(format!(
            "it is {} bytes long, past the {MAX_SPEC_NAME_BYTES}-byte limit on a generated \
             identifier",
            name.len()
        ));
    }
    if name.ends_with('_') {
        return Some(
            "it ends with `_`, which the generated `<module>__<spec>` grammar reserves".to_string(),
        );
    }
    None
}

/// The byte length a generated Rocq identifier may not exceed, restated from the
/// proof translator's own cap and pinned to it by test.
const MAX_SPEC_NAME_BYTES: usize = 255;

/// What adoption contributes to a plan: the specifications to fold into the
/// merged module's own sections, the symbols they apply, and what was left
/// behind.
struct AdoptedSpecs {
    /// `(adopted key, universal obligations)` in mint order. Every key is
    /// distinct; the caller inserts them into the merged obligation map and
    /// records each key for the `inference.spec_funcs` section.
    specs: Vec<(String, Vec<inference_hassert::HSpecEntry>)>,
    /// Every function symbol the adopted obligations apply, after the rewrite
    /// onto merged bodies — the set the post-merge obligation check must resolve
    /// alongside the program's own.
    symbols: BTreeSet<String>,
    /// One entry per contributing library that shipped reachability obligations,
    /// ascending by logical module.
    warnings: Vec<LinkWarning>,
}

/// Reports every contributing library whose own proof obligations this merge did
/// not carry into the output.
///
/// Keyed on the presence of an `inference.hspecs` section alone: a library
/// carrying only `inference.spec_funcs` records spec membership — indices of its
/// own specification functions, which no export closure reaches — and loses
/// nothing worth reporting. Presence is all this can report, because under this
/// policy the section is never decoded, and that is the point of the policy.
///
/// Scoped to libraries that supplied at least one merged body. One nothing
/// imports from is not part of the artifact, so nothing about it was dropped in
/// a sense the reader can act on, and reporting it would fire on every unrelated
/// dependency of a program that links one.
fn external_spec_warning(
    externals: &[ParsedModule],
    merged_index: &BTreeMap<(usize, u32), u32>,
) -> Option<LinkWarning> {
    let modules: BTreeSet<&str> = externals
        .iter()
        .enumerate()
        .filter(|(ext_idx, external)| {
            external.carries_hspecs && contributes_a_body(*ext_idx, merged_index)
        })
        .map(|(_, external)| external.logical_module.as_str())
        .collect();
    if modules.is_empty() {
        return None;
    }
    Some(LinkWarning::ExternalSpecsDropped {
        modules: modules.into_iter().map(str::to_string).collect(),
    })
}

/// Whether the merge folded at least one body in from the external at
/// `ext_idx`. Any key of an external shows it: a function is there only through
/// some root's closure, and a root's body is always appended.
fn contributes_a_body(ext_idx: usize, merged_index: &BTreeMap<(usize, u32), u32>) -> bool {
    merged_index.keys().any(|(idx, _)| *idx == ext_idx)
}

/// The carriers of an applied obligation symbol that could legitimately be its
/// target, narrowed from every function of that name in a module's `name`
/// section by dropping the ones `spec_funcs` records as specification
/// functions.
///
/// A specification function's name-section symbol is deliberately left
/// *unqualified* by its defining file — spec membership travels as indices in
/// `inference.spec_funcs` — so a spec-inner `fn helper` and the module's own
/// `fn helper` really do share one string. That coincidence is not an
/// ambiguity: no obligation may apply a specification function at all, so the
/// spec carriers are not candidates and dropping them leaves the one function
/// the symbol can mean. When *every* carrier is a specification function the
/// full set stands, so the rejection downstream reports the real count rather
/// than "nothing carries the name".
///
/// This is the same rule the proof translator applies to the merged module's
/// own obligations (`applicable_carriers` in `core/wasm-to-v/src/translator.rs`,
/// over its `FuncRemap`), reached here over a library's own decoded section
/// because a library's obligations are resolved before the translator ever
/// sees them. The two cannot be allowed to drift: this pass hands the
/// translator a symbol already rewritten onto a merged body, so a narrowing
/// only one of them performed would either reject a library the translator
/// resolves correctly, or resolve one it would refuse.
fn applicable_carriers(named: &[u32], spec_funcs: &BTreeSet<u32>) -> Vec<u32> {
    let applicable: Vec<u32> = named
        .iter()
        .copied()
        .filter(|idx| !spec_funcs.contains(idx))
        .collect();
    if applicable.is_empty() {
        return named.to_vec();
    }
    applicable
}

/// Carries each contributing library's **universal** obligations into the merged
/// module's own verification sections, resolving every symbol they apply onto
/// the merged body it names.
///
/// An applied symbol is resolved against the library's whole `name` section
/// narrowed by [`applicable_carriers`], which is the translator's rule: a
/// library's specification functions carry unqualified names, so a library that
/// declares `fn scale` and states a specification whose inner function is also
/// named `scale` names two functions `scale` and only one of them is a body an
/// obligation can be about. The type checker permits that pair whenever the two
/// live in different files of the library, so it is reachable from ordinary
/// source rather than only from hand-built bytes.
///
/// Two ordering facts this relies on, both established by its caller:
///
/// * it runs **after** the anonymous-name fallback, because
///   [`merged_output_symbol`] reads the output's final names;
/// * it runs **before** the post-merge obligation check, because the symbols it
///   returns must be in that check's input.
///
/// An adopted symbol is not a candidate for the contested-alias treatment. A
/// contested alias is a string whose *intended* referent (the body an import
/// bound under that field) differs from the string's *resolvable* referent (the
/// function the name section records under it); the ambiguity is a property of a
/// human-written obligation naming an export field. An adopted symbol has no
/// such gap: it is not written by anyone, it is produced by
/// [`merged_output_symbol`] from the exact name the section will carry, so its
/// intended referent *is* its resolvable referent by construction. Recording a
/// contested alias for it would add a second carrier to a symbol that names
/// exactly one body, rejecting a link the translator resolves correctly. What
/// genuinely is dangerous — two merged bodies carrying one name-section string
/// — is caught anyway, because the post-merge check counts every name-section
/// entry matching the symbol.
///
/// Entries are partitioned by kind **first**, and the key is computed only if a
/// universal entry survives. Doing it the other way round would let a
/// specification this pass declines to adopt hard-fail a link on an invalid or
/// colliding key that would never be minted.
///
/// # Errors
///
/// Every way an adoption can be refused, each naming the library and the
/// specification: the library's own two sections disagreeing, a key the proof
/// translation cannot spell or that is already claimed, an applied symbol the
/// library's own `name` section carries on no function or on several, an
/// obligation over a body this merge did not fold in, and an adopted
/// specification symbol the merged output already carries.
fn adopt_external_specs(
    main: &ParsedModule,
    externals: &[ParsedModule],
    output_names: &BTreeMap<u32, &str>,
    merged_index: &BTreeMap<(usize, u32), u32>,
    carried: &BTreeSet<&str>,
) -> Result<AdoptedSpecs, LinkError> {
    let mut claimed: BTreeSet<&str> = BTreeSet::new();
    if let Some(spec_funcs) = &main.spec_funcs {
        claimed.extend(spec_funcs.iter().map(|(name, _)| name.as_str()));
    }
    if let Some(hspecs) = &main.hspecs {
        claimed.extend(hspecs.keys().map(String::as_str));
    }

    let mut adopted = AdoptedSpecs {
        specs: Vec::new(),
        symbols: BTreeSet::new(),
        warnings: Vec::new(),
    };
    // `key -> the logical module that minted it`, so a second library folding to
    // the same key can name the first in its rejection.
    let mut minted_by: BTreeMap<String, String> = BTreeMap::new();
    // `(module, specs adopted from it, obligations left behind)`. The count is
    // what tells a partial adoption from one that carried nothing at all, which
    // the report has to say out loud: a library whose every obligation is a
    // reachability obligation mints no key, and a reader told only what was left
    // behind would read the rest as having been adopted.
    let mut left_behind: Vec<(&str, usize, Vec<String>)> = Vec::new();

    for (ext_idx, external) in externals.iter().enumerate() {
        if !contributes_a_body(ext_idx, merged_index) {
            continue;
        }
        let Some(hspecs) = &external.hspecs else {
            continue;
        };
        let module = external.logical_module.as_str();
        let listed: BTreeSet<&str> = external
            .spec_funcs
            .iter()
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        let library_spec_funcs: BTreeSet<u32> = external
            .spec_funcs
            .iter()
            .flatten()
            .flat_map(|(_, indices)| indices.iter().copied())
            .collect();
        let mut dropped: Vec<String> = Vec::new();
        let already_adopted = adopted.specs.len();

        // The obligation map is an `FxHashMap`, so the walk is sorted
        // explicitly: every diagnostic and every warning must be reproducible.
        let mut spec_names: Vec<&String> = hspecs.keys().collect();
        spec_names.sort_unstable();
        for spec in spec_names {
            if !listed.contains(spec.as_str()) {
                return Err(LinkError::AdoptedSpecUnlisted {
                    module: module.to_string(),
                    spec: spec.clone(),
                });
            }
            let mut universal: Vec<inference_hassert::HSpecEntry> = Vec::new();
            for entry in &hspecs[spec] {
                let kind = match entry.kind {
                    inference_hassert::SpecKind::Forall => {
                        universal.push(entry.clone());
                        continue;
                    }
                    inference_hassert::SpecKind::Exists(_) => "exists",
                    inference_hassert::SpecKind::Unique(_) => "unique",
                };
                dropped.push(format!("`{spec}` / `{}` ({kind})", entry.fn_symbol.0));
            }
            if universal.is_empty() {
                // A specification whose obligations are all reachability
                // obligations mints no key at all. The alternative is a
                // `ValidSpec` over an empty list, a theorem trivially true of
                // every module and stating nothing about the program; a vacuous
                // obligation that discharges is worse than an absent one.
                continue;
            }

            if module.is_empty() {
                return Err(LinkError::AdoptedSpecNameInvalid {
                    module: module.to_string(),
                    spec: spec.clone(),
                    key: spec.clone(),
                    reason: "the external was bound under an empty logical module, so its \
                             specifications cannot be namespaced apart from the program's own"
                        .to_string(),
                });
            }
            let key = adopted_spec_key(module, spec);
            if let Some(reason) = spec_name_problem(&key) {
                return Err(LinkError::AdoptedSpecNameInvalid {
                    module: module.to_string(),
                    spec: spec.clone(),
                    key,
                    reason,
                });
            }
            if claimed.contains(key.as_str()) {
                return Err(LinkError::AdoptedSpecNameCollision {
                    spec: key,
                    module: module.to_string(),
                    contender: None,
                });
            }
            if let Some(first) = minted_by.get(&key) {
                return Err(LinkError::AdoptedSpecNameCollision {
                    spec: key.clone(),
                    module: first.clone(),
                    contender: Some(module.to_string()),
                });
            }

            for entry in &mut universal {
                let symbol =
                    inference_fn_key::merged_name::adopted_spec(module, &entry.fn_symbol.0);
                if carried.contains(symbol.as_str()) {
                    return Err(LinkError::AdoptedSpecSymbolCollision {
                        module: module.to_string(),
                        spec: spec.clone(),
                        symbol,
                    });
                }
                entry.fn_symbol = HFnRef(symbol);
            }

            let mut pending = HSpecMap::default();
            pending.insert(key.clone(), universal);
            // Two passes over the same walker rather than a second traversal of
            // the same two languages: an empty alias map collects what the
            // obligations apply, resolution happens between the passes in
            // ordinary control flow, and the second pass rewrites.
            let applied = canonicalize_applied_symbols(&mut pending, &BTreeMap::new());
            let mut aliases: BTreeMap<&str, &str> = BTreeMap::new();
            for symbol in &applied {
                let named: Vec<u32> = external
                    .func_names
                    .iter()
                    .filter(|(_, name)| name.as_str() == symbol.as_str())
                    .map(|(idx, _)| *idx)
                    .collect();
                let carriers = applicable_carriers(&named, &library_spec_funcs);
                let [src_idx] = carriers[..] else {
                    if carriers.is_empty() {
                        return Err(LinkError::AdoptedObligationSymbolUnresolved {
                            module: module.to_string(),
                            spec: spec.clone(),
                            symbol: symbol.clone(),
                        });
                    }
                    return Err(LinkError::AdoptedObligationSymbolAmbiguous {
                        module: module.to_string(),
                        spec: spec.clone(),
                        symbol: symbol.clone(),
                        carriers,
                    });
                };
                let Some(output) =
                    merged_output_symbol(output_names, merged_index, (ext_idx, src_idx))
                else {
                    return Err(LinkError::AdoptedObligationUnmergedSymbol {
                        module: module.to_string(),
                        spec: spec.clone(),
                        symbol: symbol.clone(),
                        imported: src_idx < external.local_func_base(),
                    });
                };
                aliases.insert(symbol.as_str(), output);
            }
            adopted
                .symbols
                .extend(canonicalize_applied_symbols(&mut pending, &aliases));

            let entries = pending
                .remove(&key)
                .expect("the pending map holds exactly the key just inserted");
            minted_by.insert(key.clone(), module.to_string());
            adopted.specs.push((key, entries));
        }

        if !dropped.is_empty() {
            left_behind.push((module, adopted.specs.len() - already_adopted, dropped));
        }
    }

    left_behind.sort_by_key(|(module, _, _)| *module);
    adopted.warnings = left_behind
        .into_iter()
        .map(
            |(module, count, obligations)| LinkWarning::ReachabilityObligationsNotAdopted {
                module: module.to_string(),
                adopted: count,
                obligations,
            },
        )
        .collect();
    Ok(adopted)
}

/// Collects the type indices a body references through function-typed
/// `block`/`loop`/`if` and `call_indirect`/`return_call_indirect`, so the merge
/// can intern each signature and keep the type remap total.
///
/// Every operator is also gated through the fail-closed allow-list, matching
/// the closure scanner: a body reaching here has been closure-scanned already,
/// but re-checking keeps this walk self-contained. The verification-only non-det
/// blocks share the `blockty` payload, but they are rejected by the allow-list
/// (they have no executable semantics, so an external body that carries one is
/// not mergeable), so this walk never interns a type index on their behalf.
fn scan_body_type_indices(body: &[u8]) -> Result<Vec<u32>, LinkError> {
    use inf_wasmparser::{BinaryReader, BlockType, FunctionBody, Operator};

    let func_body = FunctionBody::new(BinaryReader::new(body, 0));
    let ops = func_body
        .get_operators_reader()
        .map_err(|e| LinkError::Parse(e.to_string()))?;

    let mut indices = Vec::new();
    for op in ops {
        let op = op.map_err(|e| LinkError::Parse(e.to_string()))?;
        crate::safety::check_operator(&op)?;
        match op {
            Operator::Block {
                blockty: BlockType::FuncType(idx),
            }
            | Operator::Loop {
                blockty: BlockType::FuncType(idx),
            }
            | Operator::If {
                blockty: BlockType::FuncType(idx),
            }
            | Operator::CallIndirect {
                type_index: idx, ..
            }
            | Operator::ReturnCallIndirect {
                type_index: idx, ..
            } => indices.push(idx),
            _ => {}
        }
    }
    Ok(indices)
}

/// Maps a value type into the encoder equivalent, rejecting floating-point and
/// reference types.
///
/// A float value type cannot appear in a merged signature: the Inference language
/// has no `f32`/`f64` types. A `v128` likewise cannot: the language has no SIMD
/// types and every SIMD operator is rejected, so the type axis must stay
/// consistent rather than carry the SIMD type into the output. A reference-typed
/// value cannot be soundly emitted either: the static merge models no reference
/// types, and collapsing `Ref(_)` to `i32` (the prior behavior) silently produced
/// a module whose bodies still operate on the reference, which no runtime
/// accepts. Surface each as a clean error. This duplicates the rejection in
/// [`val_type_tag`] as defense in depth: the two functions are reached on
/// independent paths (dedup keying vs. type emission), so each must guard the
/// unsupported value-type axes itself.
fn map_val_type(ty: &inf_wasmparser::ValType) -> Result<EncValType, LinkError> {
    use inf_wasmparser::ValType::*;
    Ok(match ty {
        I32 => EncValType::I32,
        I64 => EncValType::I64,
        F32 | F64 => {
            return Err(LinkError::UnsupportedConstruct(
                "floating-point value type (f32/f64) in merged function signature: \
                 the Inference language has no f32/f64 types"
                    .into(),
            ));
        }
        V128 => {
            return Err(LinkError::UnsupportedConstruct(
                "v128 value type in merged function signature: \
                 the Inference language has no SIMD types"
                    .into(),
            ));
        }
        Ref(_) => {
            return Err(LinkError::UnsupportedConstruct(
                "reference-typed value in merged function signature".into(),
            ));
        }
    })
}

/// Reconciles the linear memories of the main module and every memory-using
/// merged external into one shared output memory.
///
/// The merge folds every body onto a *single* memory, so the output's memory
/// must satisfy all of them at once. [`MemoryReconciler::fold`] only records
/// what each satisfied import contributes, and [`MemoryReconciler::finish`]
/// computes the memory and runs every limit check once, over the whole set.
/// Nothing may depend on the order the contributions arrive in: it is the order
/// the main module lists its imports in, which is the order its `external fn`
/// declarations were written in, so a result that depended on it would change
/// when two source lines swap — in the emitted `.wasm`, in the machine the
/// paired `.v` describes, and in what `memory.grow` returns at runtime.
///
/// - **Fundamental shape** (`memory64`, `shared`, page size) is checked per
///   memory by [`reject_unsupported_memory_shape`], so every memory that reaches
///   the computation has the one shape the output models.
/// - **Minimum** is the largest of every contributing module's minimum, so the
///   output reserves enough pages for every module's static range (closing the
///   out-of-bounds miscompile, H15).
/// - **Maximum** depends on whether the main module declares a memory:
///   - When it does, main's maximum is kept whatever the externals declare. It
///     is the bound the program was built with, and it governs every linked
///     module, so an external's own cap is overridden in either direction; a
///     reserved minimum above it is rejected. Each growing import whose module
///     declared a different maximum is named in
///     [`LinkWarning::MemoryMaximumOverridden`]; a module that only uses memory
///     is not, since nothing it runs can observe the maximum.
///   - When main is memoryless (H24), there is no such bound, and the output is
///     the tightest fit to the externals' own declarations: the smallest
///     declared maximum. That is the memory WebAssembly import matching would
///     accept for every one of them (at least each minimum, at most each
///     maximum), so no module's bound is relaxed. The merge is rejected when no
///     memory fits every declaration, and when the shared maximum differs from a
///     growing module's own, since its `memory.grow` would then stop somewhere
///     its module did not declare. The linker does not choose one module's bound
///     over another's; the main module's own memory can.
/// - A closure that **grows** memory needs a maximum above the minimum, checked
///   against the final memory: a later module raising the minimum to the
///   maximum pins it just as surely as an earlier one.
/// - An external whose closure **neither touches memory nor moves the stack
///   pointer** contributes nothing, whatever its module declares. Its memory
///   section describes the machine it was compiled for, not one the merged
///   output has to provide; see [`MemoryReconciler::fold`] for why dropping it
///   is unobservable.
/// - A closure that addresses memory when neither its module nor main declares
///   one has nothing to address, and is rejected (the guard, part C).
struct MemoryReconciler {
    /// The main module's memory. When present, its maximum governs the output.
    main: Option<EncMemoryType>,
    /// The declared memory of every external whose closure needs one, one record
    /// per satisfied import.
    contributions: Vec<Contribution>,
    /// The `(field, module, grows)` of every import whose closure addresses
    /// memory although its module declares none. Ordered, so the one the guard
    /// names is the same whatever order the imports arrived in.
    unbacked: BTreeSet<(String, String, bool)>,
}

/// One satisfied import's contribution to the reconciled memory: the limits its
/// external declares, and whether its closure grows memory.
///
/// The derived order — field, then module, then the limits — is what
/// [`MemoryReconciler::finish`] sorts by before it names a contributor in a
/// diagnostic, so the name depends on the set of imports and not on their order.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Contribution {
    field: String,
    module: String,
    minimum: u64,
    maximum: Option<u64>,
    grows: bool,
}

impl Contribution {
    /// How a diagnostic names this contributor beside the one it reports:
    /// `module::field`, the same producer that names the merged root, so two
    /// modules exporting one field name stay distinguishable.
    fn display_name(&self) -> String {
        inference_fn_key::merged_name::root(&self.module, &self.field)
    }
}

/// What [`MemoryReconciler::finish`] decided for an accepted link.
struct Reconciled {
    /// The memory to emit, or `None` when no module needs one.
    memory: Option<EncMemoryType>,
    /// [`LinkWarning::MemoryMaximumOverridden`], when a growing module's
    /// declared maximum differs from `memory`'s.
    maximum_override: Option<LinkWarning>,
}

impl MemoryReconciler {
    /// Seeds the reconciler with the main module's memory, if it has one.
    ///
    /// The main memory's shape is rejected here for the same reasons an
    /// external's is rejected in [`MemoryReconciler::fold`]: the output models a
    /// single 32-bit, non-shared, default-page-size memory, and wasm-to-v encodes
    /// only that model. A `memory64`, `shared`, or custom-page-size main memory
    /// would be merged into an output the translator silently re-encodes as
    /// 32-bit, so it is rejected absolutely rather than on the reconcile path
    /// alone (audit C-4/L-1).
    ///
    /// Main's memory is the anchor and, unlike an external's, is never dropped:
    /// it is what the main module's own data segments initialize, and `emit`
    /// re-emits those at their original offsets. That is sound only because the
    /// output never shrinks it — [`MemoryReconciler::finish`] widens main's
    /// minimum and keeps its maximum — so every segment main's memory could
    /// hold, the output's can.
    fn new(main_mem: Option<&inf_wasmparser::MemoryType>) -> Result<Self, LinkError> {
        if let Some(main_mem) = main_mem {
            reject_unsupported_memory_shape(main_mem, "<main module>")?;
        }
        Ok(MemoryReconciler {
            main: main_mem.map(to_enc_memory),
            contributions: Vec::new(),
            unbacked: BTreeSet::new(),
        })
    }

    /// Records one satisfied import's memory and memory effects.
    ///
    /// `needs_memory` says whether the import's closure touches memory or moves the
    /// stack pointer, and decides whether this external's own declaration
    /// contributes to the reconciled result at all; `uses_memory_grow` decides
    /// whether the result must admit growth. The two are not independent: every operator
    /// that grows memory also uses it, so no growing closure goes unrecorded.
    ///
    /// Nothing is checked against the other imports here; that waits for
    /// [`MemoryReconciler::finish`], which sees them all.
    fn fold(
        &mut self,
        ext_mem: Option<&inf_wasmparser::MemoryType>,
        needs_memory: bool,
        uses_memory_grow: bool,
        module: &str,
        field: &str,
    ) -> Result<(), LinkError> {
        if let Some(ext_mem) = ext_mem {
            // Reject an unsupported memory shape for *every* declared external
            // memory, recorded or not, including onto a memoryless main —
            // otherwise a memory64/shared/custom-page external would reach the
            // output and wasm-to-v would silently re-encode it as a 32-bit memory
            // (audit C-4/L-1). The check stays outside the recording gate below:
            // it costs nothing on the dropped path and keeps the rejection
            // absolute rather than conditional on an effect flag.
            reject_unsupported_memory_shape(ext_mem, field)?;
        }

        // Record the external's declared limits only when its closure needs a
        // memory. A module's memory section describes the machine
        // *that module* was built for; it becomes a fact about the merged
        // output only if some merged body reads it. Folding it in
        // unconditionally let a pure function impose its module's page count
        // on the output — visible in the emitted `.wasm` and restated in the
        // paired `.v` as the machine the proof is about — and, against a main
        // that pins its own bound, rejected the link outright over a memory
        // nothing would have touched.
        //
        // Dropping it is unobservable, on three facts that must hold together:
        //
        // - `needs_memory` is *closure-scoped*. `closure::compute` accumulates
        //   the memory effect in `scan_body` over exactly the functions it
        //   returns in `local_func_indices` — the same set the merge copies
        //   below — so `false` means no body that reaches the output contains a memory
        //   operator. This is the argument `tier` already relies on to drop an
        //   external's globals and tables.
        // - Every operator family that reaches linear memory sets it:
        //   integer load/store, `memory.copy`, `memory.fill`, `memory.init`,
        //   and `memory.size`/`memory.grow`. The last two are the ones worth
        //   spelling out — they yield or extend a *page count* rather than
        //   addressing a byte, so they read as unrelated to a memory's limits
        //   when they are in fact the operators that observe them most
        //   directly: `memory.size` returns the reconciled minimum, and
        //   `memory.grow` is answered by the reconciled maximum. Both count as
        //   use, and both are excluded here when `needs_memory` is false.
        //   Anything outside the allow-list is rejected before it could reach
        //   a body, so no unlisted operator can address memory silently.
        // - No dropped memory is written behind the closure's back at
        //   instantiation: `tier::classify` runs before this fold and rejects
        //   any external declaring a data segment, so an external reaching
        //   here has none to initialize the memory being dropped.
        if !needs_memory {
            return Ok(());
        }
        match ext_mem {
            Some(ext_mem) => self.contributions.push(Contribution {
                field: field.to_string(),
                module: module.to_string(),
                minimum: ext_mem.initial,
                maximum: ext_mem.maximum,
                grows: uses_memory_grow,
            }),
            None => {
                self.unbacked
                    .insert((field.to_string(), module.to_string(), uses_memory_grow));
            }
        }
        Ok(())
    }

    /// Returns the reconciled memory to emit, or `None` when no module needs
    /// one, after checking it against every recorded contribution, together
    /// with the warning owed for the growing maxima it replaced.
    ///
    /// The contributions are sorted first, so which one a diagnostic names, and
    /// the warning, are decided by the set of imports rather than by the order
    /// they arrived in.
    fn finish(mut self) -> Result<Reconciled, LinkError> {
        self.contributions.sort();
        let memory = match self.main {
            Some(main) => Some(self.anchor_on_main(main)?),
            None => self.fit_externals()?,
        };
        let Some(memory) = memory else {
            // A closure that uses memory but no module supplies one to address
            // has no valid shared memory to fold onto — reject rather than emit a
            // body that references a memory the output lacks (the guard, part C).
            if let Some((field, _, _)) = self.unbacked.first() {
                return Err(LinkError::IncompatibleMemory {
                    field: field.clone(),
                    reason: "the external accesses linear memory, but neither it nor the main \
                             module declares a memory to share"
                        .to_string(),
                });
            }
            return Ok(Reconciled {
                memory: None,
                maximum_override: None,
            });
        };
        self.admit_growth(&memory)?;
        let maximum_override = self.maximum_override_warning(&memory);
        Ok(Reconciled {
            memory: Some(memory),
            maximum_override,
        })
    }

    /// The warning owed when the linked memory's maximum differs from the one a
    /// growing contribution's module declares, or `None` when no growing
    /// module's maximum moved.
    ///
    /// Only a closure that grows memory can observe the maximum, so only a
    /// growing contribution is compared. Which mode produced `memory` is not
    /// consulted: under a memoryless main, [`Self::fit_externals`] has already
    /// refused every growing contribution whose maximum differs from the shared
    /// one, so nothing is left to name, and a check on the mode would be a
    /// branch no input can tell apart. An unbacked import is never named: its
    /// module declares no memory, so there is no declaration to replace.
    ///
    /// The map deduplicates repeated imports and orders the entries by module,
    /// then field. `(module, field)` names one external, because the link
    /// refuses a pair two externals could satisfy, so it names one declared
    /// maximum.
    fn maximum_override_warning(&self, memory: &EncMemoryType) -> Option<LinkWarning> {
        let overridden: BTreeMap<(&str, &str), Option<u64>> = self
            .contributions
            .iter()
            .filter(|c| c.grows && c.maximum != memory.maximum)
            .map(|c| ((c.module.as_str(), c.field.as_str()), c.maximum))
            .collect();
        if overridden.is_empty() {
            return None;
        }
        Some(LinkWarning::MemoryMaximumOverridden {
            program_maximum: memory.maximum,
            overridden: overridden
                .into_iter()
                .map(|((module, field), declared_maximum)| OverriddenMaximum {
                    module: module.to_string(),
                    field: field.to_string(),
                    declared_maximum,
                })
                .collect(),
        })
    }

    /// The output memory when the main module declares one: main's maximum,
    /// kept unchanged, over the largest of every module's minimum.
    ///
    /// Main's maximum is *authoritative* and is never relaxed by an external:
    /// widening the output maximum to the larger bound or to unbounded (an
    /// earlier behavior) silently relaxed a main that declared `(memory 1 1)` to
    /// admit an external's looser cap, and removed the runtime backstop that
    /// would otherwise trap an over-long fill early. An external declaring a
    /// larger or unbounded maximum is not rejected for it: main's bound is the
    /// one the program was built with, so it governs every linked module, and
    /// a closure that actually grows memory is held to it by
    /// [`MemoryReconciler::admit_growth`]. A growing closure whose module
    /// declared a different maximum is named in
    /// [`LinkWarning::MemoryMaximumOverridden`].
    ///
    /// The one requirement that *cannot* be honored is a reserved minimum above
    /// main's maximum — an external's static footprint that does not fit under
    /// the program's declared cap — which is rejected rather than emitting an
    /// invalid `min > max` memory. That rejection names the page-count knob: the
    /// fix lies on the main module's side, which the author is unlikely to guess
    /// from a diagnostic that only reports the two numbers.
    fn anchor_on_main(&self, main: EncMemoryType) -> Result<EncMemoryType, LinkError> {
        let widest = self.widest();
        let minimum = widest.map_or(main.minimum, |c| c.minimum.max(main.minimum));
        if let Some(main_max) = main.maximum
            && minimum > main_max
        {
            // Main's own memory is valid, so only a contribution can exceed it.
            let field = widest.map_or("<main module>", |c| c.field.as_str());
            return Err(LinkError::IncompatibleMemory {
                field: field.to_string(),
                reason: format!(
                    "the reconciled minimum ({minimum} pages) exceeds the declared maximum \
                     ({main_max} pages) of the memory it is merged into; the kept memory bound \
                     is not relaxed. Give the main module a memory large enough to hold the \
                     external: `pages` in the `[memory]` table of `Inference.toml`, or \
                     `infc --memory-pages <N>`"
                ),
            });
        }
        Ok(EncMemoryType { minimum, ..main })
    }

    /// The output memory when the main module is memoryless: the tightest fit
    /// to every contributing external's declaration, or `None` when nothing
    /// contributes one.
    ///
    /// Its minimum is the largest declared minimum and its maximum the smallest
    /// declared maximum, unbounded only when no contributor declares one. That
    /// is the meet of the declarations under WebAssembly import matching, so it
    /// is the same memory whatever order they arrive in, and a lone contribution
    /// is adopted exactly as its module declared it.
    ///
    /// Two outcomes are rejected rather than resolved by picking one module's
    /// bound over another's. A minimum above the maximum means no memory
    /// satisfies every declaration, whether or not anything grows. And a
    /// growing contributor whose own maximum differs from the shared one would
    /// see `memory.grow` stop somewhere its module never declared — the only
    /// place a shared maximum is observable, since `memory.grow` is the operator
    /// it answers, only a growing closure changes the size, and a memoryless
    /// main exports no memory for a host to grow. Both rejections
    /// point at the main module's own memory, whose maximum would then govern
    /// every module explicitly.
    fn fit_externals(&self) -> Result<Option<EncMemoryType>, LinkError> {
        let Some(widest) = self.widest() else {
            return Ok(None);
        };
        let minimum = widest.minimum;
        let tightest = self.tightest();
        let maximum = tightest.and_then(|c| c.maximum);

        if let Some(tightest) = tightest
            && let Some(max) = maximum
            && minimum > max
        {
            let other = tightest.display_name();
            return Err(LinkError::IncompatibleMemory {
                field: widest.field.clone(),
                reason: format!(
                    "the external needs at least {minimum} pages of linear memory, but the \
                     module providing `{other}`, which shares that memory, declares a maximum \
                     of {max} pages, and no memory satisfies both declarations. Give the main \
                     module its own memory with a maximum of at least {minimum} pages, which \
                     then governs every linked module, `{other}`'s included: `max-pages` in the \
                     `[memory]` table of `Inference.toml`, or `infc --max-memory-pages <N>`"
                ),
            });
        }

        if let Some(tightest) = tightest
            && let Some(max) = maximum
            && let Some(grower) = self
                .contributions
                .iter()
                .find(|c| c.grows && c.maximum != Some(max))
        {
            let field = &grower.field;
            let other = tightest.display_name();
            let (declared, stop) = match grower.maximum {
                Some(own) => (
                    format!("grows linear memory up to {own} pages"),
                    format!("would stop at {max} pages instead of {own}"),
                ),
                None => (
                    "grows linear memory and its module declares no maximum".to_string(),
                    format!("would stop at {max} pages instead of growing without bound"),
                ),
            };
            return Err(LinkError::IncompatibleMemory {
                field: field.clone(),
                reason: format!(
                    "the external {declared}, but the module providing `{other}`, which shares \
                     that memory, declares a maximum of {max} pages, so `memory.grow` in \
                     `{field}` {stop}; the linker does not choose one module's bound over \
                     another's. Give the main module its own memory, whose maximum then governs \
                     `memory.grow` in every linked module: `max-pages` in the `[memory]` table \
                     of `Inference.toml`, or `infc --max-memory-pages <N>`"
                ),
            });
        }

        // Every contribution passed `reject_unsupported_memory_shape`, so the
        // output takes the one shape the merge models.
        Ok(Some(EncMemoryType {
            minimum,
            maximum,
            memory64: false,
            shared: false,
            page_size_log2: None,
        }))
    }

    /// The contribution with the largest minimum; of several, the first in
    /// sorted order.
    fn widest(&self) -> Option<&Contribution> {
        self.contributions
            .iter()
            .reduce(|kept, c| if c.minimum > kept.minimum { c } else { kept })
    }

    /// The contribution with the smallest declared maximum; of several, the
    /// first in sorted order. `None` when no contribution declares one.
    ///
    /// Only declared maxima are compared: `Option`'s order puts `None` first,
    /// so comparing the options would read an unbounded declaration as the
    /// tightest one.
    fn tightest(&self) -> Option<&Contribution> {
        self.contributions
            .iter()
            .filter(|c| c.maximum.is_some())
            .reduce(|kept, c| if c.maximum < kept.maximum { c } else { kept })
    }

    /// Verifies the reconciled memory can actually grow when some merged
    /// closure grows it: its maximum must exceed its minimum (or be unbounded).
    /// When the reconciled memory is pinned (`max == min`), a `memory.grow`
    /// always fails at runtime (returning -1), so the merge rejects it with a
    /// clear diagnostic rather than emit a module that silently mis-grows.
    /// Widening main's fixed maximum is avoided deliberately: an external must
    /// not silently relax the host program's own memory bound.
    ///
    /// The check reads the final memory, after every contribution has widened
    /// its minimum, so a module recorded after the growing one cannot pin the
    /// memory behind its back.
    ///
    /// The rejection names the maximum knob, as [`Self::anchor_on_main`]'s
    /// names the page-count one: the fix is on the main module's side —
    /// declaring a maximum above its size — which a diagnostic reporting only
    /// the two numbers would leave the author to guess.
    fn admit_growth(&self, memory: &EncMemoryType) -> Result<(), LinkError> {
        let grower = self
            .contributions
            .iter()
            .filter(|c| c.grows)
            .map(|c| &c.field)
            .chain(
                self.unbacked
                    .iter()
                    .filter(|(_, _, grows)| *grows)
                    .map(|(field, _, _)| field),
            )
            .min();
        let Some(field) = grower else {
            return Ok(());
        };
        if let Some(max) = memory.maximum
            && max <= memory.minimum
        {
            return Err(LinkError::IncompatibleMemory {
                field: field.clone(),
                reason: format!(
                    "the external grows linear memory, but the reconciled memory's maximum \
                     ({max} pages) does not exceed its minimum ({} pages); the kept memory \
                     bound is not relaxed. Give the main module a memory that may grow: \
                     `max-pages` in the `[memory]` table of `Inference.toml`, or \
                     `infc --max-memory-pages <N>`",
                    memory.minimum
                ),
            });
        }
        Ok(())
    }
}

/// Rejects a memory whose fundamental shape the static merge and the Rocq
/// translator cannot model: a `memory64` (i64-addressed) memory, a `shared`
/// memory, or a memory with a non-default page size.
///
/// The output module declares a single 32-bit, non-shared, default-page-size
/// memory, and wasm-to-v encodes exactly that model (`Mm {|lim_min; lim_max|}`,
/// with no `memory64`/`shared`/page-size field). Adopting any other shape would
/// produce a `.wasm` whose machine the paired `.v` silently misdescribes — the
/// worst failure class for a verification-first toolchain. Every contributed
/// memory (the main module's and each external's) is checked, so the rejection
/// is absolute rather than reachable only when two memories meet (audit
/// C-4/L-1). It is also what lets [`MemoryReconciler`] reconcile limits alone:
/// every memory that reaches it has this one shape, so no two can disagree on
/// anything else.
fn reject_unsupported_memory_shape(
    mem: &inf_wasmparser::MemoryType,
    field: &str,
) -> Result<(), LinkError> {
    let reason = if mem.memory64 {
        "the memory is `memory64` (i64-addressed); the static merge models only a 32-bit memory \
         and would require a relocatable build"
    } else if mem.shared {
        "the memory is `shared`; the static merge models only a non-shared memory"
    } else if mem.page_size_log2.is_some() {
        "the memory declares a custom page size; the static merge models only the default page size"
    } else {
        return Ok(());
    };
    Err(LinkError::IncompatibleMemory {
        field: field.to_string(),
        reason: reason.to_string(),
    })
}

fn to_enc_memory(mem: &inf_wasmparser::MemoryType) -> EncMemoryType {
    EncMemoryType {
        minimum: mem.initial,
        maximum: mem.maximum,
        memory64: mem.memory64,
        shared: mem.shared,
        page_size_log2: mem.page_size_log2,
    }
}

fn map_global_type(g: &GlobalDef) -> Result<EncGlobalType, LinkError> {
    Ok(EncGlobalType {
        val_type: map_val_type(&g.ty.content_type)?,
        mutable: g.ty.mutable,
        shared: g.ty.shared,
    })
}

fn map_global_init(init: GlobalInit) -> ConstExpr {
    match init {
        GlobalInit::I32(v) => ConstExpr::i32_const(v),
        GlobalInit::I64(v) => ConstExpr::i64_const(v),
    }
}

#[cfg(test)]
mod tests {
    //! Direct unit tests for memory reconciliation: its independence from the
    //! order imports arrive in, checked over every order at once, and the paths
    //! the public `link` API cannot reach through valid WAT — notably the guard
    //! for a memory-using closure with no memory to address, which would
    //! require a structurally invalid external the `wat` assembler refuses to
    //! build.

    use super::*;
    use inf_wasmparser::MemoryType;

    fn mem(initial: u64, maximum: Option<u64>) -> MemoryType {
        MemoryType {
            memory64: false,
            shared: false,
            initial,
            maximum,
            page_size_log2: None,
        }
    }

    /// One satisfied import as the reconciler sees it: the arguments of one
    /// [`MemoryReconciler::fold`] call.
    #[derive(Clone, Copy, Debug)]
    struct Import {
        module: &'static str,
        field: &'static str,
        memory: Option<MemoryType>,
        uses_memory: bool,
        grows: bool,
    }

    /// An import whose closure addresses the memory its module declares.
    fn user(module: &'static str, field: &'static str, memory: MemoryType) -> Import {
        Import {
            module,
            field,
            memory: Some(memory),
            uses_memory: true,
            grows: false,
        }
    }

    /// An import whose closure also grows that memory.
    fn grower(module: &'static str, field: &'static str, memory: MemoryType) -> Import {
        Import {
            grows: true,
            ..user(module, field, memory)
        }
    }

    /// The reconciler's verdict, reduced to what the output carries: the
    /// emitted limits, or the rendered diagnostic.
    type Outcome = Result<Option<(u64, Option<u64>)>, String>;

    /// [`Outcome`] with the maximum-override warning an accepted link raises.
    type Full = Result<(Option<(u64, Option<u64>)>, Option<LinkWarning>), String>;

    /// Folds `imports` in the order given onto a reconciler seeded with `main`,
    /// and returns the memory with the warning.
    fn reconcile_full(main: Option<MemoryType>, imports: &[&Import]) -> Full {
        let mut r = MemoryReconciler::new(main.as_ref()).map_err(|e| e.to_string())?;
        for import in imports {
            r.fold(
                import.memory.as_ref(),
                import.uses_memory,
                import.grows,
                import.module,
                import.field,
            )
            .map_err(|e| e.to_string())?;
        }
        r.finish()
            .map(|reconciled| {
                (
                    reconciled.memory.map(|m| (m.minimum, m.maximum)),
                    reconciled.maximum_override,
                )
            })
            .map_err(|e| e.to_string())
    }

    /// Every ordering of `0..n`.
    fn permutations(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![Vec::new()];
        }
        let mut all = Vec::new();
        for rest in permutations(n - 1) {
            for at in 0..=rest.len() {
                let mut order = rest.clone();
                order.insert(at, n - 1);
                all.push(order);
            }
        }
        all
    }

    /// Reconciles `imports` in every order, asserts that every order gives the
    /// same memory, diagnostic and warning, and returns them.
    fn reconcile_full_in_every_order(main: Option<MemoryType>, imports: &[Import]) -> Full {
        let orders = permutations(imports.len());
        let outcomes: Vec<Full> = orders
            .iter()
            .map(|order| {
                let ordered: Vec<&Import> = order.iter().map(|&i| &imports[i]).collect();
                reconcile_full(main, &ordered)
            })
            .collect();
        for (order, outcome) in orders.iter().zip(&outcomes) {
            assert_eq!(
                outcome, &outcomes[0],
                "import order {order:?} changed the reconciled memory of {imports:?}"
            );
        }
        outcomes[0].clone()
    }

    /// [`reconcile_full_in_every_order`] without the warning.
    fn reconcile_in_every_order(main: Option<MemoryType>, imports: &[Import]) -> Outcome {
        reconcile_full_in_every_order(main, imports).map(|(memory, _)| memory)
    }

    /// Reconciles `imports` in every order, asserts that every order is
    /// accepted with the same warning, and returns it.
    fn warning_in_every_order(main: Option<MemoryType>, imports: &[Import]) -> Option<LinkWarning> {
        match reconcile_full_in_every_order(main, imports) {
            Ok((_, warning)) => warning,
            Err(message) => panic!("expected {imports:?} onto {main:?} to link, got: {message}"),
        }
    }

    /// The warning naming `overridden`, each as `(module, field, declared
    /// maximum)`, under a program maximum of `program_maximum`.
    fn overridden(
        program_maximum: Option<u64>,
        overridden: &[(&str, &str, Option<u64>)],
    ) -> Option<LinkWarning> {
        Some(LinkWarning::MemoryMaximumOverridden {
            program_maximum,
            overridden: overridden
                .iter()
                .map(|&(module, field, declared_maximum)| OverriddenMaximum {
                    module: module.to_string(),
                    field: field.to_string(),
                    declared_maximum,
                })
                .collect(),
        })
    }

    /// Asserts `outcome` is a rejection for `field` whose text contains every
    /// one of `parts`.
    fn assert_rejected(outcome: &Outcome, field: &str, parts: &[&str]) {
        let Err(message) = outcome else {
            panic!("expected a rejection for `{field}`, got {outcome:?}");
        };
        let prefix = format!("cannot reconcile linear memory for `{field}`: ");
        assert!(
            message.starts_with(&prefix),
            "the rejection names `{field}`: {message}"
        );
        for part in parts {
            assert!(message.contains(part), "missing {part:?} in: {message}");
        }
    }

    #[test]
    fn the_reconciled_memory_is_the_same_in_every_import_order() {
        // Every ordered sequence of two and three imports drawn with
        // replacement from the pool — a repeat is one external satisfying
        // several imports — onto each kind of main, compared with the same
        // imports in one fixed order. The pool spans the limits that interact:
        // unbounded and bounded maxima, a pinned memory, minimums above other
        // maxima, each as a closure that only uses memory and as one that grows
        // it; a field two modules both export, with different memories; a
        // declared memory no closure uses; and an import touching no memory at
        // all. Rejections are compared too, so the field a diagnostic names
        // cannot depend on the order either, and so is the warning an accepted
        // link raises when main's maximum replaces a growing module's.
        const LIMITS: [(u64, Option<u64>); 6] = [
            (1, None),
            (1, Some(2)),
            (1, Some(10)),
            (2, None),
            (5, Some(5)),
            (10, Some(10)),
        ];
        const MODULES: [&str; 6] = ["m0", "m1", "m2", "m3", "m4", "m5"];
        const USERS: [&str; 6] = ["use0", "use1", "use2", "use3", "use4", "use5"];
        const GROWERS: [&str; 6] = ["grow0", "grow1", "grow2", "grow3", "grow4", "grow5"];

        let mut pool = Vec::new();
        for (i, &(initial, maximum)) in LIMITS.iter().enumerate() {
            pool.push(user(MODULES[i], USERS[i], mem(initial, maximum)));
            pool.push(grower(MODULES[i], GROWERS[i], mem(initial, maximum)));
        }
        pool.push(user("x", "dup", mem(1, Some(3))));
        pool.push(grower("y", "dup", mem(2, Some(4))));
        pool.push(Import {
            module: "z",
            field: "idle",
            memory: Some(mem(7, Some(7))),
            uses_memory: false,
            grows: false,
        });
        pool.push(Import {
            module: "p",
            field: "pure",
            memory: None,
            uses_memory: false,
            grows: false,
        });

        let n = pool.len();
        let mains = [
            None,
            Some(mem(1, Some(1))),
            Some(mem(1, Some(10))),
            Some(mem(1, None)),
        ];
        let (mut runs, mut linked, mut rejected, mut warned) = (0, 0, 0, 0);
        for main in mains {
            for len in 2..=3u32 {
                for code in 0..n.pow(len) {
                    let mut seq: Vec<usize> =
                        (0..len).map(|digit| code / n.pow(digit) % n).collect();
                    let ordered: Vec<&Import> = seq.iter().map(|&i| &pool[i]).collect();
                    let outcome = reconcile_full(main, &ordered);
                    seq.sort_unstable();
                    let canonical: Vec<&Import> = seq.iter().map(|&i| &pool[i]).collect();
                    assert_eq!(
                        outcome,
                        reconcile_full(main, &canonical),
                        "main {main:?}: {ordered:?} and {canonical:?} reconcile differently"
                    );
                    runs += 1;
                    match &outcome {
                        Ok((_, warning)) => {
                            linked += 1;
                            if let Some(warning) = warning {
                                // A memoryless main refuses every grower whose
                                // maximum moves, and a pinned one every grower.
                                assert!(
                                    main.is_some_and(|m| m.maximum != Some(m.initial)),
                                    "only a main with a growable memory of its own warns, but \
                                     main {main:?} with {ordered:?} gave {warning:?}"
                                );
                                warned += 1;
                            }
                        }
                        Err(_) => rejected += 1,
                    }
                }
            }
        }
        assert_eq!(runs, 4 * (n.pow(2) + n.pow(3)), "every sequence ran");
        assert!(
            linked > 0 && rejected > 0,
            "the matrix exercises both verdicts ({linked} linked, {rejected} rejected)"
        );
        assert!(
            warned > 0,
            "the matrix never raises the maximum-override warning ({linked} linked)"
        );
    }

    #[test]
    fn a_memoryless_main_takes_the_smallest_declared_maximum() {
        let outcome = reconcile_in_every_order(
            None,
            &[
                user("a", "wide", mem(1, Some(10))),
                user("b", "narrow", mem(1, Some(2))),
            ],
        );
        assert_eq!(
            outcome,
            Ok(Some((1, Some(2)))),
            "no module's declared cap is relaxed"
        );
    }

    #[test]
    fn a_memoryless_main_takes_the_largest_declared_minimum() {
        let outcome = reconcile_in_every_order(
            None,
            &[
                user("a", "small", mem(1, Some(9))),
                user("b", "large", mem(3, Some(9))),
            ],
        );
        assert_eq!(outcome, Ok(Some((3, Some(9)))));
    }

    #[test]
    fn unbounded_declarations_stay_unbounded() {
        let outcome = reconcile_in_every_order(
            None,
            &[user("a", "f", mem(1, None)), user("b", "g", mem(2, None))],
        );
        assert_eq!(outcome, Ok(Some((2, None))));
    }

    #[test]
    fn one_bounded_declaration_bounds_the_unbounded_ones() {
        // An unbounded declaration is the loosest, not the tightest: the bound
        // one decides the maximum however the two arrive.
        let outcome = reconcile_in_every_order(
            None,
            &[
                user("a", "f", mem(1, None)),
                user("b", "g", mem(1, Some(5))),
            ],
        );
        assert_eq!(outcome, Ok(Some((1, Some(5)))));
    }

    #[test]
    fn a_single_contribution_is_adopted_as_declared() {
        assert_eq!(
            reconcile_in_every_order(None, &[user("a", "f", mem(4, None))]),
            Ok(Some((4, None)))
        );
        assert_eq!(
            reconcile_in_every_order(None, &[grower("a", "f", mem(3, Some(7)))]),
            Ok(Some((3, Some(7))))
        );
    }

    #[test]
    fn declarations_no_memory_satisfies_are_rejected_without_a_grower() {
        // One module needs five pages, the other caps its memory at two. No
        // memory matches both declarations, so the link is refused even though
        // nothing grows — whichever was listed first used to win.
        let outcome = reconcile_in_every_order(
            None,
            &[
                user("c", "peek", mem(5, Some(5))),
                user("q", "peekQ", mem(1, Some(2))),
            ],
        );
        assert_rejected(
            &outcome,
            "peek",
            &[
                "at least 5 pages",
                "`q::peekQ`",
                "maximum of 2 pages",
                "no memory satisfies both declarations",
                "at least 5 pages, which then governs every linked module",
                "`max-pages` in the `[memory]` table of `Inference.toml`",
                "--max-memory-pages",
            ],
        );
    }

    #[test]
    fn a_grower_whose_cap_the_shared_maximum_lowers_is_rejected() {
        // The issue's case: `growA` may grow to ten pages and `growB` to two.
        // Sharing one memory moves where one of them stops, so the link is
        // refused rather than settled by declaration order.
        let outcome = reconcile_in_every_order(
            None,
            &[
                grower("a", "growA", mem(1, Some(10))),
                grower("b", "growB", mem(1, Some(2))),
            ],
        );
        assert_rejected(
            &outcome,
            "growA",
            &[
                "grows linear memory up to 10 pages",
                "`b::growB`",
                "`memory.grow` in `growA` would stop at 2 pages instead of 10",
                "does not choose one module's bound over another's",
                "`max-pages` in the `[memory]` table of `Inference.toml`",
                "--max-memory-pages",
            ],
        );
    }

    #[test]
    fn an_unbounded_grower_capped_by_another_module_is_rejected() {
        let outcome = reconcile_in_every_order(
            None,
            &[
                grower("g", "expand", mem(1, None)),
                user("n", "read", mem(1, Some(4))),
            ],
        );
        assert_rejected(
            &outcome,
            "expand",
            &[
                "its module declares no maximum",
                "`n::read`",
                "would stop at 4 pages instead of growing without bound",
            ],
        );
    }

    #[test]
    fn a_grower_whose_cap_is_the_shared_maximum_links() {
        // Only the non-growing module's cap is lowered, from ten pages to two,
        // and nothing can observe that: `growB` stops where it always did.
        let outcome = reconcile_in_every_order(
            None,
            &[
                grower("b", "growB", mem(1, Some(2))),
                user("e", "peekE", mem(1, Some(10))),
            ],
        );
        assert_eq!(outcome, Ok(Some((1, Some(2)))));
    }

    #[test]
    fn growth_is_checked_against_the_final_memory_of_a_memoryless_main() {
        // `growA`'s own memory can grow, but `peekD` raises the shared minimum
        // to the shared maximum. Checked mid-fold, the order decided whether
        // that pinned memory slipped through.
        let outcome = reconcile_in_every_order(
            None,
            &[
                grower("a", "growA", mem(1, Some(10))),
                user("d", "peekD", mem(10, Some(10))),
            ],
        );
        assert_rejected(
            &outcome,
            "growA",
            &[
                "maximum (10 pages) does not exceed its minimum (10 pages)",
                "`max-pages`",
            ],
        );
    }

    #[test]
    fn growth_is_checked_against_the_final_memory_of_a_main_with_its_own() {
        let outcome = reconcile_in_every_order(
            Some(mem(1, Some(10))),
            &[
                grower("a", "growA", mem(1, Some(10))),
                user("d", "peekD", mem(10, Some(10))),
            ],
        );
        assert_rejected(
            &outcome,
            "growA",
            &["maximum (10 pages) does not exceed its minimum (10 pages)"],
        );
    }

    #[test]
    fn a_declared_memory_no_closure_uses_contributes_nothing() {
        let idle = Import {
            module: "z",
            field: "idle",
            memory: Some(mem(7, Some(7))),
            uses_memory: false,
            grows: false,
        };
        assert_eq!(
            reconcile_in_every_order(None, &[idle, user("b", "f", mem(1, Some(2)))]),
            Ok(Some((1, Some(2))))
        );
        assert_eq!(reconcile_in_every_order(None, &[idle]), Ok(None));
    }

    #[test]
    fn two_modules_exporting_one_field_are_told_apart() {
        let outcome = reconcile_in_every_order(
            None,
            &[
                user("x", "dup", mem(1, Some(3))),
                grower("y", "dup", mem(2, Some(4))),
            ],
        );
        assert_rejected(&outcome, "dup", &["up to 4 pages", "`x::dup`"]);
    }

    #[test]
    fn the_main_minimum_check_names_the_widest_external() {
        let outcome = reconcile_in_every_order(
            Some(mem(1, Some(5))),
            &[
                user("a", "six", mem(6, None)),
                user("b", "nine", mem(9, None)),
            ],
        );
        assert_rejected(
            &outcome,
            "nine",
            &["reconciled minimum (9 pages)", "declared maximum (5 pages)"],
        );
    }

    /// A closure that uses memory although its module declares none. The `wat`
    /// assembler refuses to build one, so only these unit tests reach it.
    fn unbacked(field: &'static str, grows: bool) -> Import {
        Import {
            module: "m",
            field,
            memory: None,
            uses_memory: true,
            grows,
        }
    }

    #[test]
    fn memory_using_closure_without_any_memory_is_rejected() {
        // The guard (part C): a closure that touches memory while no module —
        // neither main nor the external — declares one has nothing to address.
        // Of two such imports, the same one is named in either order.
        let outcome =
            reconcile_in_every_order(None, &[unbacked("f2", false), unbacked("f1", false)]);
        assert_rejected(
            &outcome,
            "f1",
            &["neither it nor the main module declares a memory to share"],
        );
    }

    #[test]
    fn a_memory_using_closure_without_its_own_memory_addresses_mains() {
        assert_eq!(
            reconcile_in_every_order(Some(mem(1, Some(10))), &[unbacked("f", true)]),
            Ok(Some((1, Some(10))))
        );
        assert_rejected(
            &reconcile_in_every_order(Some(mem(1, Some(1))), &[unbacked("f", true)]),
            "f",
            &["does not exceed its minimum"],
        );
    }

    #[test]
    fn pure_closure_without_memory_is_fine() {
        // No memory effect, no memory declared: a pure merge needs no memory.
        let pure = Import {
            module: "m",
            field: "f",
            memory: None,
            uses_memory: false,
            grows: false,
        };
        assert_eq!(
            reconcile_in_every_order(None, &[pure]),
            Ok(None),
            "no memory is emitted for a pure merge"
        );
    }

    #[test]
    fn minimum_is_widened_to_the_larger_of_two_memories() {
        assert_eq!(
            reconcile_in_every_order(Some(mem(1, Some(20))), &[user("m", "f", mem(10, Some(20)))]),
            Ok(Some((10, Some(20)))),
            "reconciled minimum is the larger of 1 and 10"
        );
    }

    #[test]
    fn an_unbounded_external_maximum_does_not_relax_a_bounded_main() {
        // S4: a main that declared `(memory 1 5)` must NOT be relaxed to unbounded
        // by an external with no maximum. The external's static footprint (min 2)
        // fits under the cap, so the merge succeeds — but the output maximum stays
        // the main's declared 5, never silently unbounded, and the minimum widens
        // to the external's larger footprint.
        assert_eq!(
            reconcile_in_every_order(Some(mem(1, Some(5))), &[user("m", "f", mem(2, None))]),
            Ok(Some((2, Some(5))))
        );
    }

    #[test]
    fn a_larger_external_maximum_is_clamped_to_the_main_cap() {
        // S4: an external declaring a larger maximum (9) than the main's cap (5)
        // is held to the main's bound, not widened up to the external's. The
        // external's static minimum (1) fits, so the merge succeeds with the
        // main's maximum preserved.
        assert_eq!(
            reconcile_in_every_order(Some(mem(1, Some(5))), &[user("m", "f", mem(1, Some(9)))]),
            Ok(Some((1, Some(5))))
        );
    }

    #[test]
    fn an_external_minimum_above_the_main_cap_is_rejected() {
        // S4: when the external's static footprint (min 9) exceeds the main's cap
        // (5), the reservation cannot be honored without relaxing the host's
        // declared maximum — reject rather than emit an invalid `min > max`.
        assert_rejected(
            &reconcile_in_every_order(Some(mem(1, Some(5))), &[user("m", "f", mem(9, None))]),
            "f",
            &["exceeds the declared maximum (5 pages)", "`pages`"],
        );
    }

    #[test]
    fn grow_against_a_fixed_reconciled_memory_is_rejected() {
        assert_rejected(
            &reconcile_in_every_order(Some(mem(1, Some(1))), &[grower("m", "f", mem(1, Some(1)))]),
            "f",
            &["does not exceed its minimum (1 pages)"],
        );
    }

    #[test]
    fn a_smaller_bounded_external_keeps_the_main_maximum() {
        // Reconciling a `(memory 10 10)` main with a `(memory 1 3)` external: the
        // minimum widens to 10 (the larger), and the maximum stays the main's
        // declared 10 — the main's bound governs every linked module — so the
        // result is a valid `10..10` memory, not an invalid `min > max`.
        assert_eq!(
            reconcile_in_every_order(Some(mem(10, Some(10))), &[user("m", "f", mem(1, Some(3)))]),
            Ok(Some((10, Some(10)))),
            "the main's declared maximum is preserved"
        );
    }

    #[test]
    fn a_no_max_external_keeps_a_pinned_main_cap_not_unbounded() {
        // S4 (the audit's named case): main `(memory 1 1)` + external `(memory 1)`
        // (no maximum). The external's static footprint (min 1) fits under the
        // pinned cap, so the merge succeeds — and the output maximum stays the
        // main's pinned 1, never silently unbounded.
        assert_eq!(
            reconcile_in_every_order(Some(mem(1, Some(1))), &[user("m", "f", mem(1, None))]),
            Ok(Some((1, Some(1))))
        );
    }

    /// An import whose closure touches no memory, from a module that declares
    /// none. It contributes nothing, so a case gains one only to make its import
    /// orders differ.
    fn pure(module: &'static str, field: &'static str) -> Import {
        Import {
            module,
            field,
            memory: None,
            uses_memory: false,
            grows: false,
        }
    }

    #[test]
    fn a_growing_module_whose_maximum_main_raises_is_named() {
        // #553's case: `b` declares `(memory 1 2)` and grows it, and the
        // program's own `1..10` governs, so `memory.grow` in `growB` now stops
        // at ten pages instead of two.
        let main = Some(mem(1, Some(10)));
        let imports = [grower("b", "growB", mem(1, Some(2))), pure("p", "pure")];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((
                Some((1, Some(10))),
                overridden(Some(10), &[("b", "growB", Some(2))])
            ))
        );
    }

    #[test]
    fn a_growing_module_whose_maximum_main_lowers_is_named() {
        // `growA`'s module allows ten pages and the program five. `peekE` only
        // reads, so its ten pages moving to five is not reported.
        let main = Some(mem(1, Some(5)));
        let imports = [
            grower("a", "growA", mem(1, Some(10))),
            user("e", "peekE", mem(1, Some(10))),
        ];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((
                Some((1, Some(5))),
                overridden(Some(5), &[("a", "growA", Some(10))])
            ))
        );
    }

    #[test]
    fn a_growing_module_that_declares_no_maximum_is_named_under_a_bounded_program() {
        let main = Some(mem(1, Some(10)));
        let imports = [grower("g", "expand", mem(1, None)), pure("p", "pure")];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((
                Some((1, Some(10))),
                overridden(Some(10), &[("g", "expand", None)])
            ))
        );
    }

    #[test]
    fn a_bounded_growing_module_is_named_under_an_unbounded_program() {
        // Inference codegen never emits an unbounded main, but the public API
        // takes one, and it lifts the module's bound entirely.
        let main = Some(mem(1, None));
        let imports = [grower("b", "growB", mem(1, Some(2))), pure("p", "pure")];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((
                Some((1, None)),
                overridden(None, &[("b", "growB", Some(2))])
            ))
        );
    }

    #[test]
    fn a_growing_module_whose_maximum_equals_mains_is_not_named() {
        assert_eq!(
            reconcile_full_in_every_order(
                Some(mem(1, Some(10))),
                &[grower("a", "growA", mem(1, Some(10))), pure("p", "pure")]
            ),
            Ok((Some((1, Some(10))), None))
        );
        assert_eq!(
            reconcile_full_in_every_order(
                Some(mem(1, None)),
                &[grower("u", "growU", mem(1, None)), pure("p", "pure")]
            ),
            Ok((Some((1, None)), None))
        );
    }

    #[test]
    fn a_non_growing_user_is_never_named() {
        // Both users' maxima move, to ten pages from two and from none, but
        // neither closure runs `memory.grow`, so neither can observe it.
        let main = Some(mem(1, Some(10)));
        let imports = [
            user("b", "peekB", mem(1, Some(2))),
            user("u", "peekU", mem(1, None)),
        ];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((Some((1, Some(10))), None))
        );
    }

    #[test]
    fn several_growing_modules_share_one_warning_sorted_by_module() {
        // One warning for the whole link, one entry per growing import whose
        // maximum moved, in module order: `x::dup` and `y::dup` share a field
        // name, so ordering by field would put them first. `d::growD` declares
        // main's ten pages and is absent, and the repeated `a::growA` is named
        // once. Eight imports: every one of the 40 320 orders is checked.
        let main = Some(mem(1, Some(10)));
        let imports = [
            grower("c", "growC", mem(1, Some(20))),
            grower("a", "growA", mem(1, Some(2))),
            grower("a", "growA2", mem(1, Some(2))),
            grower("b", "grow", mem(1, None)),
            grower("d", "growD", mem(1, Some(10))),
            grower("a", "growA", mem(1, Some(2))),
            grower("x", "dup", mem(1, Some(3))),
            grower("y", "dup", mem(1, Some(4))),
        ];
        assert_eq!(
            warning_in_every_order(main, &imports),
            overridden(
                Some(10),
                &[
                    ("a", "growA", Some(2)),
                    ("a", "growA2", Some(2)),
                    ("b", "grow", None),
                    ("c", "growC", Some(20)),
                    ("x", "dup", Some(3)),
                    ("y", "dup", Some(4)),
                ]
            )
        );
    }

    #[test]
    fn a_memoryless_main_never_warns() {
        // The meet takes the growers' own shared maximum, and a grower whose
        // maximum it would move is refused instead, so an accepted link onto a
        // memoryless main has nothing to report.
        assert_eq!(
            reconcile_full_in_every_order(
                None,
                &[
                    grower("a", "growA", mem(1, Some(10))),
                    grower("b", "growB", mem(1, Some(10))),
                ]
            ),
            Ok((Some((1, Some(10))), None))
        );
        assert_eq!(
            reconcile_full_in_every_order(
                None,
                &[
                    grower("b", "growB", mem(1, Some(2))),
                    user("e", "peekE", mem(1, Some(10))),
                ]
            ),
            Ok((Some((1, Some(2))), None))
        );
    }

    #[test]
    fn a_pinned_main_refuses_a_grower_whose_maximum_it_would_replace() {
        // `growB`'s module allows two pages, so main's one would replace its
        // maximum, but a pinned memory cannot grow at all: the grower is
        // refused rather than named.
        assert_rejected(
            &reconcile_in_every_order(
                Some(mem(1, Some(1))),
                &[grower("b", "growB", mem(1, Some(2))), pure("p", "pure")],
            ),
            "growB",
            &["does not exceed its minimum"],
        );
    }

    #[test]
    fn an_unbacked_growing_import_is_not_named() {
        // Its module declares no memory, so there is no maximum to replace.
        assert_eq!(
            reconcile_full_in_every_order(
                Some(mem(1, Some(10))),
                &[unbacked("g", true), pure("p", "pure")]
            ),
            Ok((Some((1, Some(10))), None))
        );
    }

    #[test]
    fn a_growing_module_is_named_when_the_minimum_widens_past_its_maximum() {
        // `wide` raises the minimum to five pages, above the two `growB`'s
        // module allows, and main's ten govern: growth there is raised, not
        // refused.
        let main = Some(mem(1, Some(10)));
        let imports = [
            grower("b", "growB", mem(1, Some(2))),
            user("w", "wide", mem(5, None)),
        ];
        assert_eq!(
            reconcile_full_in_every_order(main, &imports),
            Ok((
                Some((5, Some(10))),
                overridden(Some(10), &[("b", "growB", Some(2))])
            ))
        );
    }

    fn memory64(initial: u64, maximum: Option<u64>) -> MemoryType {
        MemoryType {
            memory64: true,
            ..mem(initial, maximum)
        }
    }

    fn shared(initial: u64, maximum: Option<u64>) -> MemoryType {
        MemoryType {
            shared: true,
            ..mem(initial, maximum)
        }
    }

    fn custom_page(initial: u64, maximum: Option<u64>) -> MemoryType {
        MemoryType {
            page_size_log2: Some(0),
            ..mem(initial, maximum)
        }
    }

    /// Asserts the reconciler's `new` rejected the main memory by shape. `new`
    /// returns `Result<MemoryReconciler, _>`, whose `Ok` arm is not `Debug`, so
    /// we match the `Err` directly rather than calling `expect_err`.
    fn assert_new_rejects(main_mem: &MemoryType) {
        let result = MemoryReconciler::new(Some(main_mem));
        assert!(
            matches!(result, Err(LinkError::IncompatibleMemory { .. })),
            "expected IncompatibleMemory, got {:?}",
            result.err()
        );
    }

    #[test]
    fn a_memory64_main_is_rejected_absolutely() {
        // C-4: the main memory's shape is checked in `new`, so a 64-bit main can
        // never reach the output the translator re-encodes as 32-bit.
        assert_new_rejects(&memory64(1, Some(1)));
    }

    #[test]
    fn a_shared_main_is_rejected_absolutely() {
        // L-1: a bare `shared` main memory (no atomic op) is rejected by shape.
        assert_new_rejects(&shared(1, Some(1)));
    }

    #[test]
    fn a_custom_page_main_is_rejected_absolutely() {
        assert_new_rejects(&custom_page(1, Some(1)));
    }

    /// Asserts folding `ext_mem` as a memory-using external onto `main` is
    /// rejected by its shape, at the fold itself.
    fn assert_fold_rejects(main: Option<MemoryType>, ext_mem: MemoryType) -> String {
        let mut r = MemoryReconciler::new(main.as_ref()).expect("a 32-bit main is supported");
        let err = r
            .fold(Some(&ext_mem), true, false, "m", "f")
            .expect_err("an unsupported external memory shape must be rejected");
        let LinkError::IncompatibleMemory { reason, .. } = err else {
            panic!("got {err:?}");
        };
        reason
    }

    #[test]
    fn a_memory64_external_on_a_memoryless_main_is_rejected_on_the_adopt_path() {
        // C-4: a memoryless main adopts its only external's memory, so that path
        // must reject too, and a 64-bit external is never adopted as 32-bit.
        assert_fold_rejects(None, memory64(1, Some(1)));
    }

    #[test]
    fn a_shared_external_on_a_memoryless_main_is_rejected_on_the_adopt_path() {
        // L-1: a bare `shared` external (non-atomic body) onto a memoryless main
        // is rejected by shape on the adopt path, not just beside main's memory.
        assert_fold_rejects(None, shared(1, Some(1)));
    }

    #[test]
    fn a_custom_page_external_on_a_memoryless_main_is_rejected_on_the_adopt_path() {
        assert_fold_rejects(None, custom_page(1, Some(1)));
    }

    #[test]
    fn a_memory64_external_against_a_32_bit_main_is_rejected_before_reconcile() {
        // The fold-path shape guard runs before anything is reconciled, so the
        // rejection reason names the unsupported shape itself.
        let reason = assert_fold_rejects(Some(mem(1, Some(1))), memory64(1, Some(1)));
        assert!(
            reason.contains("memory64"),
            "reason names the unsupported shape: {reason}"
        );
    }

    #[test]
    fn ref_typed_signature_is_rejected_at_intern_time() {
        // Defense-in-depth behind the WASM 1.0 feature gate: the gate rejects a
        // ref-typed external up front, but `intern_sig` is the chokepoint every
        // merged signature passes through, so it must independently reject a
        // reference type rather than collapse it to `i32` (the prior silent
        // miscompile). This is the unit-level coverage for the layer the
        // integration test
        // `reference_typed_parameter_signature_is_rejected_at_the_feature_gate`
        // can no longer reach (the gate fronts it).
        use inf_wasmparser::{RefType, ValType};

        let ref_param = FuncSig {
            params: vec![ValType::Ref(RefType::FUNCREF)],
            results: vec![],
        };
        let err = sig_key(&ref_param).expect_err("a ref-typed param must not be interned");
        assert!(
            matches!(&err, LinkError::UnsupportedConstruct(msg) if msg.contains("reference-typed")),
            "expected an UnsupportedConstruct naming reference types, got {err:?}"
        );

        let ref_result = FuncSig {
            params: vec![],
            results: vec![ValType::Ref(RefType::FUNCREF)],
        };
        let mut out_types = Vec::new();
        let mut cache = std::collections::BTreeMap::new();
        let err = intern_sig(&mut out_types, &mut cache, &ref_result)
            .expect_err("a ref-typed result must not be interned");
        assert!(
            matches!(err, LinkError::UnsupportedConstruct(_)),
            "expected an UnsupportedConstruct, got {err:?}"
        );
        assert!(
            out_types.is_empty(),
            "no signature is committed on rejection"
        );
    }

    #[test]
    fn v128_signature_is_rejected_at_intern_time() {
        // The Inference language has no SIMD types, and every SIMD operator is
        // rejected, so a `v128` in a function signature must be rejected on the
        // signature axis too rather than carried through into the merged type
        // table. `sig_key` is the dedup chokepoint every signature passes through;
        // `intern_sig` reaches it. This parallels the float/reference rejections.
        use inf_wasmparser::ValType;

        let v128_param = FuncSig {
            params: vec![ValType::V128],
            results: vec![],
        };
        let err = sig_key(&v128_param).expect_err("a v128 param must not be interned");
        assert!(
            matches!(&err, LinkError::UnsupportedConstruct(msg) if msg.contains("v128")),
            "expected an UnsupportedConstruct naming v128, got {err:?}"
        );

        let v128_result = FuncSig {
            params: vec![],
            results: vec![ValType::V128],
        };
        let mut out_types = Vec::new();
        let mut cache = std::collections::BTreeMap::new();
        let err = intern_sig(&mut out_types, &mut cache, &v128_result)
            .expect_err("a v128 result must not be interned");
        assert!(
            matches!(&err, LinkError::UnsupportedConstruct(msg) if msg.contains("v128")),
            "expected an UnsupportedConstruct naming v128, got {err:?}"
        );
        assert!(
            out_types.is_empty(),
            "no signature is committed on rejection"
        );
    }
    /// The table the three identifier-rule pins share: names the linker admits,
    /// one name per structural clause it refuses, and the reserved names whose
    /// treatment is the documented carve-out.
    fn identifier_pin_table() -> Vec<&'static str> {
        vec![
            // Admitted by both rules.
            "mathlib_DoubleSpec",
            "a_b_S",
            "S",
            "Spec2",
            // One per structural clause.
            "",
            "_leading",
            "9leading",
            "has.dot",
            "a__b",
            "trailing_",
            // The carve-out: syntactically legal, refused by the translator's
            // stdlib/keyword denylist alone.
            "eq_refl",
            "well_founded",
            "nat",
            "Qed",
            // Legal, and *not* denylisted — the neighbourhood of `Spec_` without
            // its trailing underscore.
            "Spec",
        ]
    }

    /// The pin that matters: the linker must never mint a key the proof
    /// translation refuses for a **structural** reason. The linker's rule is a
    /// restatement of the translator's, so an implication in this direction is
    /// what keeps the restatement honest; the reverse direction is the
    /// deliberate carve-out below.
    #[test]
    fn every_key_the_linker_admits_wasm_to_v_admits() {
        use inference_wasm_to_v_translator::errors::{InvalidIdentifierReason, WasmToVError};
        use inference_wasm_to_v_translator::rocq_names::validate_rocq_identifier;

        for name in identifier_pin_table() {
            if spec_name_problem(name).is_some() {
                continue;
            }
            match validate_rocq_identifier(name) {
                Ok(()) => {}
                Err(WasmToVError::RocqStdlibShadow { .. })
                | Err(WasmToVError::InvalidRocqIdentifier {
                    reason: InvalidIdentifierReason::ReservedKeyword,
                    ..
                }) => {}
                Err(other) => panic!(
                    "the linker admits `{name}` for a structural reason the translator refuses: \
                     {other}"
                ),
            }
        }
    }

    /// The carve-out, pinned in both directions so it cannot widen silently: the
    /// linker deliberately does not restate the translator's stdlib/keyword
    /// denylist, and the only errors that split the two rules are those two.
    #[test]
    fn reserved_names_pass_the_linker_rule_and_fail_the_translator_rule() {
        use inference_wasm_to_v_translator::errors::{InvalidIdentifierReason, WasmToVError};
        use inference_wasm_to_v_translator::rocq_names::validate_rocq_identifier;

        for name in ["eq_refl", "well_founded", "nat", "Qed"] {
            assert_eq!(
                spec_name_problem(name),
                None,
                "the linker's rule is structural only and must admit `{name}`"
            );
            let err = validate_rocq_identifier(name)
                .expect_err("the translator's denylist must refuse `{name}`");
            assert!(
                matches!(
                    err,
                    WasmToVError::RocqStdlibShadow { .. }
                        | WasmToVError::InvalidRocqIdentifier {
                            reason: InvalidIdentifierReason::ReservedKeyword,
                            ..
                        }
                ),
                "the deferred half of the rule is the denylist alone, got {err} for `{name}`"
            );
        }
    }

    /// A trailing `_` is the one clause the linker owns outright: the
    /// translator's identifier rule admits it, and the rule that does refuse it
    /// downstream is crate-private there, so no test outside that crate can
    /// observe it. Refusing at the link is also what lets the message name the
    /// library and the specification, which the translator's cannot.
    #[test]
    fn a_trailing_underscore_key_is_rejected_here_though_the_identifier_rule_admits_it() {
        use inference_wasm_to_v_translator::rocq_names::validate_rocq_identifier;

        assert!(
            validate_rocq_identifier("mathlib_Double_").is_ok(),
            "the translator's identifier rule has no trailing-underscore clause"
        );
        let reason = spec_name_problem("mathlib_Double_")
            .expect("the linker must refuse a key ending in `_`");
        assert!(
            reason.contains("ends with `_`"),
            "the clause must name the defect, got {reason}"
        );
    }

    /// Each clause's own text, not merely that something was refused: the clause
    /// is set verbatim inside a user-facing rejection, and the order is the
    /// translator's, so a name breaking several rules is reported under the
    /// clause the translator would report.
    #[test]
    fn spec_name_problem_names_each_structural_defect() {
        assert_eq!(spec_name_problem(""), Some("it is empty".to_string()));
        assert_eq!(
            spec_name_problem("_leading"),
            Some(
                "it starts with `_`, and a generated identifier must start with an ASCII letter"
                    .to_string()
            )
        );
        assert_eq!(
            spec_name_problem("has.dot"),
            Some(
                "it contains `.`, and a generated identifier admits only ASCII letters, digits \
                 and `_`"
                    .to_string()
            )
        );
        assert_eq!(
            spec_name_problem("a__b"),
            Some(
                "it contains a `__` run, which the generated `<module>__<spec>` grammar reserves"
                    .to_string()
            )
        );
        let over_long = "a".repeat(MAX_SPEC_NAME_BYTES + 1);
        assert_eq!(
            spec_name_problem(&over_long),
            Some(format!(
                "it is {} bytes long, past the 255-byte limit on a generated identifier",
                MAX_SPEC_NAME_BYTES + 1
            ))
        );
        assert_eq!(
            spec_name_problem("trailing_"),
            Some(
                "it ends with `_`, which the generated `<module>__<spec>` grammar reserves"
                    .to_string()
            )
        );
        // The cap is checked before the trailing-`_` clause, so an over-long name
        // ending in `_` reports the clause the translator would.
        let over_long_underscore = format!("{}_", "a".repeat(MAX_SPEC_NAME_BYTES));
        assert!(
            spec_name_problem(&over_long_underscore)
                .expect("refused")
                .contains("bytes long"),
            "the length cap must be reported ahead of the trailing-underscore clause"
        );
        assert_eq!(spec_name_problem("mathlib_DoubleSpec"), None);
    }

    /// The `name` section is one listing, `name_section_entries`, which the
    /// encoder writes out. The adoption rewrite must read that same listing, so
    /// a symbol an adopted obligation is pointed at cannot drift from the
    /// symbol the section records. All three producers are covered: a canonical
    /// root, a marked inner callee, and the index-derived fallback.
    #[test]
    fn merged_output_symbol_reads_the_name_the_section_will_carry() {
        let main = ParsedModule::default();
        let merged = vec![
            MergedFunc {
                external_idx: 0,
                source_func_idx: 4,
                out_type_idx: 0,
                name: Some(inference_fn_key::merged_name::root("mathlib", "double")),
            },
            MergedFunc {
                external_idx: 0,
                source_func_idx: 5,
                out_type_idx: 0,
                name: Some(inference_fn_key::merged_name::callee("mathlib", "helper")),
            },
            MergedFunc {
                external_idx: 1,
                source_func_idx: 2,
                out_type_idx: 0,
                name: Some(inference_fn_key::merged_name::anonymous("crypto", 2)),
            },
        ];
        let merged_index: BTreeMap<(usize, u32), u32> = [((0, 4), 0), ((0, 5), 1), ((1, 2), 2)]
            .into_iter()
            .collect();

        let section = name_section_entries(&main, 0, &merged);
        let output_names: BTreeMap<u32, &str> = section.iter().copied().collect();
        for (key, out_idx) in &merged_index {
            let recorded = section
                .iter()
                .find(|(idx, _)| idx == out_idx)
                .map(|(_, name)| *name)
                .expect("every merged body is named by the time this runs");
            assert_eq!(
                merged_output_symbol(&output_names, &merged_index, *key),
                Some(recorded),
                "the lookup must agree with the section for {key:?}"
            );
        }
    }

    /// `None` means the key names no merged body, never a merged body with no
    /// name — which is the single fault the adoption call site reports. The key
    /// at an index the listing leaves out must not pick up another entry.
    #[test]
    fn merged_output_symbol_is_none_for_a_key_outside_the_merge() {
        let output_names: BTreeMap<u32, &str> = [(7, "mathlib::double")].into_iter().collect();
        let merged_index: BTreeMap<(usize, u32), u32> =
            [((0, 4), 7), ((0, 9), 3)].into_iter().collect();

        assert_eq!(
            merged_output_symbol(&output_names, &merged_index, (0, 3)),
            None,
            "a key the merge folded nothing in for names no body"
        );
        assert_eq!(
            merged_output_symbol(&output_names, &merged_index, (0, 9)),
            None,
            "an output index the listing does not hold has no name"
        );
        assert_eq!(
            merged_output_symbol(&output_names, &merged_index, (0, 4)),
            Some("mathlib::double")
        );
    }

    /// A call graph built from `(caller, callees)` pairs, with no indirect call
    /// anywhere.
    fn graph(edges: &[(u32, &[u32])]) -> MergedCallGraph {
        MergedCallGraph {
            edges: edges
                .iter()
                .map(|(from, to)| (*from, to.to_vec()))
                .collect(),
            indirect: BTreeSet::new(),
        }
    }

    #[test]
    fn the_walk_follows_calls_transitively() {
        // The two-hop case the check exists for: a specification calls into the
        // program, and the program calls into the library.
        let g = graph(&[(0, &[1]), (1, &[2]), (2, &[]), (3, &[4])]);
        assert_eq!(
            g.reachable_from(0),
            Some([0, 1, 2].into_iter().collect::<BTreeSet<u32>>())
        );
        assert_eq!(
            g.reachable_from(3),
            Some([3, 4].into_iter().collect::<BTreeSet<u32>>()),
            "a root reaches only what its own edges lead to"
        );
    }

    #[test]
    fn the_walk_terminates_on_a_call_cycle() {
        // Mutual recursion is ordinary in a linked library, and a walk that
        // revisited a function it had already seen would not return at all.
        let g = graph(&[(0, &[1]), (1, &[2]), (2, &[1, 0])]);
        assert_eq!(
            g.reachable_from(0),
            Some([0, 1, 2].into_iter().collect::<BTreeSet<u32>>())
        );
    }

    #[test]
    fn a_function_with_no_recorded_edges_reaches_only_itself() {
        // An imported function has no body in the output and so no entry in the
        // graph; a walk that reached one must not treat the missing entry as a
        // reason to stop looking at anything else.
        let g = graph(&[(0, &[7])]);
        assert_eq!(
            g.reachable_from(0),
            Some([0, 7].into_iter().collect::<BTreeSet<u32>>())
        );
    }

    #[test]
    fn a_call_indirect_anywhere_on_the_path_makes_the_reach_unbounded() {
        // The target of a `call_indirect` is a table entry chosen at run time,
        // so no operand names it and the walk can exclude nothing. `None` is
        // "reaches everything": a caller that read it as an empty set would turn
        // the one construct the graph cannot follow into a licence to conclude
        // nothing is reached.
        let mut g = graph(&[(0, &[1]), (1, &[]), (2, &[])]);
        g.indirect.insert(1);
        assert_eq!(g.reachable_from(0), None, "an indirect call one hop down");
        assert_eq!(
            g.reachable_from(2),
            Some([2].into_iter().collect::<BTreeSet<u32>>()),
            "a root that reaches no indirect call is still bounded"
        );
        g.indirect.insert(2);
        assert_eq!(g.reachable_from(2), None, "the root's own indirect call");
    }

    /// The adopted key namespaces a library's specification under the logical
    /// module the program bound it as, and a `::`-joined module contributes each
    /// of its segments — the same fold code generation applies to a spec's
    /// defining file, so both reach a plain Rocq identifier the same way.
    #[test]
    fn adopted_spec_key_folds_the_logical_module_segments() {
        assert_eq!(
            adopted_spec_key("mathlib", "DoubleSpec"),
            "mathlib_DoubleSpec"
        );
        assert_eq!(adopted_spec_key("a::b", "S"), "a_b_S");
        assert_eq!(adopted_spec_key("a::b::c", "S"), "a_b_c_S");
    }

    /// Every pairing of what a program and a library say about their functions,
    /// with a routine they share. An input that lost its list marks what it
    /// brought, the shared routine only when the other one lost its list too.
    #[test]
    fn a_shared_routine_is_marked_on_the_word_of_an_exact_input_or_of_none() {
        use FuncList::{Exact, Opaque};
        let module = |wat: &str| wat::parse_str(wat).expect("valid WAT");
        let routine = "(func $__inf_x (param i32) (result i32) local.get 0)";
        // `run` is function 1 of the program and 0 of the output, its routine 2
        // and 1, and the library's `f` is appended at 2.
        let mut main = ParsedModule::parse(&module(&format!(
            "(module (import \"a\" \"f\" (func $f (param i32) (result i32)))
               (func $run (param i32) (result i32) local.get 0 call $f call $__inf_x)
               {routine})"
        )))
        .expect("parses");
        let library = module(&format!(
            "(module (func $f (export \"f\") (param i32) (result i32) local.get 0 call $__inf_x)
               {routine})"
        ));
        let mut library = ParsedModule::parse_external(&library, "a", false).expect("parses");
        // Whether each entry is on the library's word, and whether that is opaque.
        let program = |opaque| (false, opaque);
        let external = |opaque| (true, opaque);
        for (of_main, of_library, expected) in [
            (None, None, vec![]),
            (None, Some(Opaque), vec![(2, external(true))]),
            (None, Some(Exact(vec![1])), vec![(1, external(false))]),
            (
                Some(Exact(vec![1])),
                Some(Opaque),
                vec![(0, program(false)), (2, external(true))],
            ),
            (
                Some(Exact(vec![2])),
                Some(Exact(vec![0, 1])),
                vec![(1, program(false)), (2, external(false))],
            ),
            (Some(Opaque), None, vec![(0, program(true))]),
            (
                Some(Opaque),
                Some(Exact(vec![0])),
                vec![(0, program(true)), (2, external(false))],
            ),
            (
                Some(Opaque),
                Some(Exact(vec![1])),
                vec![(0, program(true)), (1, external(false))],
            ),
            (
                Some(Opaque),
                Some(Opaque),
                vec![(0, program(true)), (1, program(true)), (2, external(true))],
            ),
        ] {
            let what = format!("{of_main:?} and {of_library:?}");
            (main.checked, main.bounds_elided) = (of_main.clone(), of_main);
            (library.checked, library.bounds_elided) = (of_library.clone(), of_library);
            let externals = std::slice::from_ref(&library);
            let plan = Plan::build(&main, externals, None, &LinkOptions::default()).expect("links");
            for list in [
                plan.merged_guards(&main, externals),
                plan.merged_elided_bounds(&main, externals),
            ] {
                let entries: Vec<(u32, (bool, bool))> = list
                    .expect("every index maps")
                    .all
                    .into_iter()
                    .map(|(out, origin)| (out, (origin.external.is_some(), origin.opaque)))
                    .collect();
                assert_eq!(entries, expected, "{what}");
            }
        }
    }
}
