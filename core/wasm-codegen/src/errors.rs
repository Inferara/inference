use inference_ast::nodes::Location;
use thiserror::Error;

/// The reason code generation refused to emit a module.
///
/// Every variant is a refusal, not a report of progress: the module is
/// abandoned and no artifact is written. Refusals fall into two families —
/// limits a real program can reach (a spec name past the section's byte cap, an
/// over-large uzumaki unrolling) and guarantees an earlier phase was supposed to
/// establish (a construct with no lowering, a callee that resolved to nothing).
///
/// Most of the second family is reachable only from a caller that drives code
/// generation straight off a typed context without running analysis, or that
/// ignores the diagnostics it was handed; for those it exists so such a caller
/// gets a refusal rather than a malformed artifact. It is not a backstop
/// throughout, and a variant must not be documented as one without a shape to
/// point at: a `spec` block's name written as a type has no earlier owner at all
/// — nothing rejects it before code generation — so where one is written in a
/// position a signature or a layout reaches, the refusal here is the only
/// diagnostic there is, and the whole pipeline reaches it. A *declaration*
/// nothing lays out is the residue: a struct no lowered signature names is never
/// asked for a layout, so a field of one carrying such a type is accepted today
/// and nothing owns that gap.
///
/// The error travels out of `codegen` as an `anyhow::Error`; the CLI renders it
/// as `Codegen failed: {e}` and exits 1.
#[derive(Debug, Error)]
#[must_use = "errors must not be silently ignored"]
pub(crate) enum CodegenError {
    /// A construct with no WebAssembly lowering reached code generation. Every
    /// shape reported here is rejected with a source location by the named
    /// analysis rule (or by the type checker); this is the defense for a caller
    /// that goes straight from type checking to code generation, so an
    /// unlowerable construct can never be silently dropped or emitted as a
    /// malformed body.
    ///
    /// `rule` names what rejects the shape earlier — an `A0xx` rule id, a family
    /// of them, or a prose phrase such as `the type checker`. Every shape refused
    /// this way has such an owner, which is what points a caller who reached the
    /// backend directly at the located diagnostic the full pipeline would have
    /// produced for the same program. The field is written to fit the template as
    /// the subject of "rejects it before code generation", so a plural family is
    /// phrased as a singular noun.
    ///
    /// Code generation mints no diagnostic code of its own: the `P0xx` namespace
    /// belongs to proof-mode obligations, and a second compile-mode namespace
    /// would give every shape two catalog entries, one of which a user can only
    /// reach by skipping analysis.
    #[error(
        "{}{construct} has no WebAssembly lowering; {rule} rejects it before code generation",
        .location.map_or_else(String::new, |l| format!("{}:{}: ", l.start_line, l.start_column))
    )]
    UnsupportedConstruct {
        construct: String,
        rule: &'static str,
        /// `None` where the refusal is made against a type rather than a node:
        /// the layout helpers in [`super::memory`] are handed a
        /// `TypeInfoKind` and have no source position to report.
        location: Option<Location>,
    },
    /// A single function's frame is larger than the whole shadow stack, so no
    /// call of it could ever be allocated. A036 rejects the same program with
    /// the function's call chain named — a one-function chain is a chain — so
    /// this is reachable only from a caller that skipped analysis.
    #[error(
        "{}:{}: a function body's frame needs {frame_bytes} bytes, more than the whole \
         {stack_bytes}-byte shadow stack; A036 rejects it before code generation",
        .location.start_line, .location.start_column
    )]
    FrameExceedsStack {
        frame_bytes: u32,
        stack_bytes: u32,
        location: Location,
    },
    /// The scalar adapter built for an obligation does not have the signature the
    /// obligation's terms apply it at. The translator reads the callee's types to
    /// write the terms and the adapter builder reads them to write the function;
    /// nothing downstream compares the two beyond counting the arguments, so a
    /// disagreement would become an obligation nobody can prove. It is a bug of
    /// the compiler, never of the program.
    #[error(
        "the function `{symbol}`, generated for a specification, does not have the signature the \
         specification's obligation applies it at. This is a compiler bug: please report it \
         together with the program"
    )]
    SpecAdapterMismatch { symbol: String },
    /// The program's static data does not fit the memory beside its stack. A058
    /// rejects the same program naming its constants and the keys to change, so
    /// this is reachable only from a caller that skipped analysis.
    #[error("{0}; A058 rejects it before code generation")]
    StaticDataDoesNotFit(inference_compiler_interface::StaticDataError),
    /// The function name was not found in the pre-built index map.
    /// This should never happen if the type-checker ran successfully.
    #[error(
        "function '{0}' not found in module — the type-checker should have caught undefined functions"
    )]
    UnknownFunction(String),
    /// The return expression in an sret function is not a supported form.
    /// Supported forms: identifier, array literal, or call to another sret function.
    #[error(
        "unsupported sret return expression in function — expected identifier, array literal, or array-returning function call"
    )]
    UnsupportedSretReturnExpression,
    /// An array (or nested array) has too many total elements for uzumaki
    /// unrolling. Each element produces several WASM instructions, so
    /// unbounded unrolling leads to O(n) instruction explosion.
    #[error(
        "array has {total_elements} elements which exceeds the maximum of {max} for uzumaki unrolling"
    )]
    ArrayTooLargeForUzumaki { total_elements: u32, max: u32 },
    /// Cycle detected in struct layout computation. The type checker should
    /// prevent recursive struct definitions, so this variant is defense-in-depth.
    #[error(
        "cycle detected in struct layout for '{name}' -- the struct transitively contains itself"
    )]
    CycleInStructLayout { name: String },
    /// A nominal name in a layout position resolved to neither a struct nor an
    /// enum, and the field it was written on could not be traced back to its
    /// declaration.
    ///
    /// The blame in the message is the reason the second half matters. A name the
    /// type checker canonicalizes into nothing reaches a layout unresolved — a
    /// `spec` block's name is one — and for a program containing one the type
    /// checker did *not* fail to catch anything: it accepts it. Such a field is
    /// re-reported against its own declaration on the way out of the field loop
    /// (see `memory::classify_unlowerable_field`), so this variant never leaves
    /// the layout for it, which is what keeps the accusation off every program a
    /// user can write.
    ///
    /// Two ways out are left, and neither is a source program. A
    /// [`StructInfo`](inference_type_checker::StructInfo) may have no declaration
    /// behind it to re-report against — one registered directly into a context,
    /// as the crate's own unit tests do. And the alignment walk iterates a
    /// struct's fields itself rather than through that loop; every path asks the
    /// *size* of a type before its alignment, so a field that has no width is
    /// refused at the size boundary first and the alignment question is never
    /// reached. So the message keeps its blame.
    #[error(
        "struct '{name}' not found in type context -- the type checker should have caught this"
    )]
    StructNotFoundInTypeContext { name: String },
    /// A `spec` block contained another `spec` block. Nested specs have no
    /// defined Rocq emission; the codegen pipeline refuses rather than
    /// silently dropping the inner definitions.
    #[error("nested specs are not supported: spec '{outer_spec}' contains spec '{inner_spec}'")]
    NestedSpecsNotSupported {
        outer_spec: String,
        inner_spec: String,
    },
    /// A written type has no WASM value-type representation.
    ///
    /// Unlike [`Self::UnsupportedConstruct`] this variant names no rule, because
    /// the shapes it reports have no earlier owner: nothing rejects a function
    /// type or a `spec` block's name used as a type before code generation, so a
    /// message naming one would be false. For those it is the diagnostic a user
    /// actually sees, in a signature and — for a name that reaches a layout
    /// unresolved — on a struct field too; for an unknown type name, which the
    /// type checker rejects first, it is defense-in-depth, where returning an
    /// error rather than `todo!()` keeps a malformed type from panicking the
    /// compiler.
    #[error(
        "{}unsupported type in WASM codegen: {rendered}",
        .location.map_or_else(String::new, |l| format!("{}:{}: ", l.start_line, l.start_column))
    )]
    UnsupportedType {
        rendered: String,
        /// Always `None` today: no arm that raises this variant has a source
        /// position to give. The field is the slot one would be filled into.
        ///
        /// The arms that hold a `TypeId` and keep `None` — a function type, a
        /// `::`-qualified path that resolves to no nominal type, and a bare name
        /// that names no type the backend can lower, a `spec` among them — do so
        /// on purpose, so that the messages they have always rendered are
        /// unchanged; giving them a location is a separate change with its own
        /// diagnostics to agree on (#392, #393). The one arm that did report a
        /// type node's position was the `type` alias arm, and the language no
        /// longer has aliases for it to report on. A struct field classified
        /// through `memory::classify_unlowerable_field` inherits whatever its
        /// type's own arm answers, which is what keeps a field and a signature
        /// from disagreeing about one type — including the `None` a `spec` name
        /// carries in both positions. A function type is not classified that way
        /// at all — the layout refuses it at its own arm — so the two positions
        /// render that one differently.
        ///
        /// The position is **relative to the file that declares the refused
        /// signature or struct**, which in a multi-file program need not be the
        /// file the caller is building. Locations are per-file-local in the
        /// merged arena, and this variant carries no module path, so the rendered
        /// `line:col` reads as the entry file's. Analysis solved the same problem
        /// by pairing every finding with its defining file and rendering the
        /// label through `inference_ast::nodes::file_label`; code generation's
        /// located refusals — the [`Self::UnsupportedConstruct`] arms that carry
        /// a type node's position, and this slot should it ever be filled — do
        /// not yet, and qualifying one without the others would make a
        /// bare `line:col` ambiguous rather than merely unqualified. Until they
        /// move together, a caller that reports these to a user across files has
        /// to supply the file itself.
        location: Option<Location>,
    },
    /// A spec name exceeds the byte cap that both `inference.spec_funcs`
    /// decoders enforce (the linker and the Rocq translator). Emitting it would
    /// produce a `.wasm` artifact that fails its own downstream link/translate
    /// step, so codegen refuses up front with an actionable diagnostic.
    #[error("spec name is {len} bytes, which exceeds the maximum of {max} bytes: '{name}'")]
    SpecNameTooLong {
        name: String,
        len: usize,
        max: usize,
    },
    /// Two specs in distinct files (or a distinct file/name combination)
    /// produce the same file-qualified key after the module path is joined to
    /// the spec name. Because module-path segments may themselves contain `_`,
    /// the underscore join is not injective: `lib/checks` + `S` and a file
    /// `lib_checks` + `S` both yield `lib_checks_S`. Merging them in the
    /// `inference.spec_funcs` map would silently drop one spec's proof
    /// obligations, so codegen refuses and names both originating specs.
    #[error(
        "spec name collision: '{first}' and '{second}' both map to the qualified name '{qualified}'; \
         rename one spec or its containing file to avoid the clash"
    )]
    SpecNameCollision {
        first: String,
        second: String,
        qualified: String,
    },
    /// Two of the program's own functions would be written into the WASM `name`
    /// section under one symbol, in proof mode, and an obligation applies that
    /// symbol — so the claim it carries names both functions at once.
    ///
    /// The section joins a function's defining file to its source name with
    /// `.`, and joins a struct to its method with the same `.`, so the two
    /// spellings meet: a free `helper` in `lib.inf` and a `helper` method on an
    /// entry-file struct `lib` both render `lib.helper`, as do a free `make` in
    /// `lib/mid.inf` and a `make` method on a struct `mid` in `lib.inf`.
    /// Nothing downstream can tell the two apart — an obligation applying the
    /// symbol names a string, and both functions answer to it — so rather than
    /// let one silently win, codegen names both and asks for a rename. A call that
    /// goes through a scalar adapter counts as applying its callee's symbol, which
    /// the adapter is named after.
    ///
    /// A shared symbol *no* obligation applies is left alone: the two functions
    /// still receive distinct Rocq definitions, and nothing resolves them by the
    /// shared string. Compile mode is unaffected for the same reason — there the
    /// section carries debug names only, and no obligation reads it.
    #[error(
        "proof-mode symbol collision: {first} and {second} are both recorded as \
         `{symbol}` in the verification artifact, and a proof obligation applies that \
         symbol — so the claim it carries names both. The two joins are spelled alike: \
         `.` separates a struct from its method, and equally separates a defining file \
         from the name it declares. Rename the struct, the function, or the file"
    )]
    NameSectionSymbolCollision {
        symbol: String,
        first: String,
        second: String,
    },
    /// A spec's file-qualified name is not a legal Rocq identifier, so the
    /// emitted `<module>__<spec>_specs` definition and `valid_<module>__<spec>`
    /// theorem would be rejected by the Rocq translator. The most common cause is
    /// a leading underscore in the spec name, which the module-path join turns
    /// into a `__` run (`spec _S` in `lib/geo.inf` → `lib_geo__S`). The diagnostic
    /// names the source spec (`lib::geo::_S`), not the joined internal key, so the
    /// user sees what they wrote. Caught in codegen before any artifact is
    /// written, so a rejected spec name leaves no stale `.wasm` behind.
    #[error(
        "spec name `{spec}` is not a valid name for Rocq translation ({reason}); \
         rename the spec (Rocq names must start with a letter and contain no `__` run)"
    )]
    SpecNameInvalid { spec: String, reason: String },

    /// A proof-mode spec's file-qualified name would fabricate (or carry) a `__`
    /// run, which Rocq reserves as the `<module>__<spec>` separator. The run is
    /// fabricated when a path segment (file stem) or the spec name begins or ends
    /// with `_` — the `_` that joins the segments, or that abuts the translator's
    /// own `<module>__<spec>_specs` join, lands next to the boundary `_` — or when
    /// a segment carries a `__` run in the source itself. Reported at the source
    /// level: it leads with the spec and its file as the user wrote them
    /// (`spec 'S' in file 'lib::checks'`), and shows the *generated* Rocq name only
    /// as the consequence, never as the subject. Caught before any artifact is
    /// written so a rejected name leaves no stale `.wasm`/`.v`.
    ///
    /// Deliberately a rejection rather than an auto-escape: the file-qualified
    /// name is emitted verbatim into the proof artifact (`Definition
    /// <module>__<name>_specs`, `Theorem valid_<module>__<name>`), so an escaped
    /// form like `lib_x_1U_S` would make the proof harder to read. Renaming keeps
    /// the proof names legible.
    #[error(
        "spec '{spec_name}'{in_file} has a name that collides with the reserved \
         '__' separator in generated Rocq proof names.\n\
         \n\
         In proof mode each spec is given a file-qualified name so two specs with \
         the same name in different files do not collide in the generated Rocq \
         (.v). That name joins the path segments with '_', then the translator \
         joins it with the module name to form the proof definitions:\n\
         \n    {join_lhs} -> proof name '<module>__{qualified}_specs'\n\
         \n\
         Rocq reserves '__' there as the module/spec separator, so a file-qualified \
         name that begins or ends with '_', or carries a '__' run, fabricates that \
         separator and is rejected. The {offender_kind} '{offender}' (which \
         {offender_cause}) is what creates it.\n\
         \n\
         How to fix: {fix_hint}\n\
         \n\
         note: proof-mode names appear verbatim in your generated .v, so they are \
         renamed rather than escaped into noise.",
        spec_name = .0.spec_name,
        in_file = .0.in_file_clause(),
        join_lhs = .0.join_lhs,
        qualified = .0.qualified,
        offender_kind = .0.offender_kind,
        offender = .0.offender,
        offender_cause = .0.offender_cause,
        fix_hint = .0.fix_hint,
    )]
    SpecNameReservesSeparator(Box<SpecNameSeparatorDetails>),

    /// A spec function's translated `hassert` obligation nests deeper than the
    /// `inference.hspecs` codec's decode-time depth cap. The encoder is
    /// infallible, so an over-deep tree would serialize into a section that the
    /// codec's own hardened decoder — in the linker and the Rocq translator —
    /// rejects as corrupt. Codegen refuses to write such an artifact, naming the
    /// offending spec and function. Realistic specifications never approach the
    /// cap; only a pathologically long statement chain can reach it.
    #[error(
        "the verification obligation for function '{function}' in spec '{spec}' nests deeper \
         than the maximum of {max} the inference.hspecs section supports; \
         simplify the specification"
    )]
    HspecTreeTooDeep {
        spec: String,
        function: String,
        max: usize,
    },

    /// A spec name or a spec-function symbol carried in a `hassert` obligation
    /// falls outside the `inference.hspecs` codec's name-length contract (at
    /// most `max` bytes; a non-empty minimum that source identifiers always
    /// meet). The encoder is infallible, so an out-of-range name would serialize
    /// into a section the codec's own decoder — in the linker and the Rocq
    /// translator — rejects. Codegen refuses to write such an artifact, naming
    /// the offending identifier and its spec. Only a pathologically long
    /// identifier reaches this; realistic names are far shorter.
    #[error(
        "the inference.hspecs name '{name}' in spec '{spec}' is {len} bytes, outside the \
         1..={max} bytes the section permits; shorten the identifier"
    )]
    HspecNameTooLong {
        spec: String,
        name: String,
        len: usize,
        max: usize,
    },

    /// A reachability obligation's metadata (`entry_arity`/`visible_locs`)
    /// falls outside the `inference.hspecs` codec's contract — visible locals
    /// out of strictly ascending order, or a count or slot index past the
    /// section's cap. The encoder is infallible, so such metadata would
    /// serialize into a section the codec's own decoder — in the linker and
    /// the Rocq translator — rejects as corrupt. Codegen refuses to write the
    /// artifact; the detail is the codec's own report. Reaching this indicates
    /// a compiler bug: the metadata is computed, never user-authored.
    #[error(
        "the verification obligation for function '{function}' in spec '{spec}' carries \
         reachability metadata the inference.hspecs section rejects: {detail}"
    )]
    HspecReachMetaInvalid {
        spec: String,
        function: String,
        detail: String,
    },

    /// An `exists`/`unique`-quantified specification function declares a
    /// return type or contains a `return` statement. Its obligation is
    /// discharged by running the compiled body under the verifier's vanilla
    /// reduction, which observes only a body that exits by falling off its
    /// end: a `return` instruction can never take a reduction step there, so
    /// the obligation would be silently unprovable, and a declared compound
    /// result would introduce an sret pointer parameter that shifts every
    /// slot index the obligation's payload depends on. Analysis rules A005
    /// and A007 reject both shapes with source locations when analysis runs;
    /// this error is the defense for pipelines that go straight from type
    /// checking to code generation, so a misaligned or unprovable obligation
    /// can never be emitted silently.
    #[error(
        "spec function '{function}' in spec '{spec}' is '{kind}'-quantified and {offense}; \
         an '{kind}'-quantified specification is proven by running its compiled body, whose \
         only supported exit is falling off the end — make the function void, let the body \
         end by falling through, and state the property with an `assert` inside the body"
    )]
    ReachabilitySpecReturns {
        spec: String,
        function: String,
        kind: &'static str,
        offense: &'static str,
    },

    /// A specification function's declared parameters plus the hidden choice
    /// parameters its `@`s lower to would exceed WebAssembly's implementation
    /// limit on parameter count. Refusing here names the specification function
    /// that overflowed; emitting it produces a module this compiler's own
    /// verification step reports as a malformed binary, blaming the user for a
    /// compiler limit.
    #[error(
        "specification function '{function}' in spec '{spec}' needs {base} leading parameter slot(s) \
         plus {choices} hidden choice parameter(s), which exceeds WebAssembly's limit of {max} \
         parameters per function — each `@` in a specification body becomes one parameter (one \
         per scalar leaf for an array or struct `@`), so draw fewer values or split the property \
         across several specification functions"
    )]
    ChoiceSuffixTooLarge {
        spec: String,
        function: String,
        /// Parameter slots already registered when the choice suffix is
        /// appended. This is the observed frame position, not the source
        /// arity: a method's receiver and a compound return's `sret` pointer
        /// occupy slots here without being declared parameters.
        base: u32,
        choices: usize,
        max: usize,
    },

    /// One or more specification functions could not be translated into a
    /// `hassert` verification obligation: a construct with no assertion
    /// encoding (`loop`, `break`, a `unique` block, `**`, memory access), an
    /// `exists`/`unique`/`assume`-quantified body, a reassignment, a non-scalar
    /// term or `@`, an untranslatable call, or a quantified spec method. In
    /// proof mode the obligation is a required deliverable, so codegen refuses
    /// to emit a module whose specifications are silently unverifiable. The
    /// message is the newline-joined `P0xx` diagnostics, each in the same
    /// `[file:]line:col: error[P00x]: message` shape analysis diagnostics use.
    #[error("{0}")]
    UntranslatableSpec(String),

    /// A value of `i128` or `u128` reached one of the uses of it that code
    /// generation does not lower yet.
    ///
    /// Unlike [`Self::UnsupportedConstruct`] this names no rule: the program
    /// is well-typed and passes analysis, so the refusal here is the
    /// diagnostic its author sees. A 128-bit value is lowered as two `i64`
    /// words everywhere a value can be — a local, a parameter, a result, a
    /// field or element, a constant, an `@` — and under every operator the
    /// language has for it, and [`WideIntegerSite`] names the uses that are
    /// still refused.
    #[error(
        "{}:{}: {}",
        .location.start_line,
        .location.start_column,
        .site.refusal(ty)
    )]
    WideIntegerNotLowered {
        ty: &'static str,
        site: WideIntegerSite,
        location: Location,
    },

    /// A function of the program is named with the prefix of the routines code
    /// generation synthesizes (`__inf_mul128_u`, …), so the two could share a
    /// name in the `name` section, which a proof reads functions by.
    ///
    /// Refused whether or not the module carries any routine, so that whether
    /// a program builds does not depend on whether it multiplies.
    #[error(
        "{}:{}: the function `{name}` is named with the prefix `{prefix}`, which is reserved \
         for the routines the compiler generates; rename the function",
        .location.start_line,
        .location.start_column,
        prefix = inference_fn_key::RESERVED_ROUTINE_PREFIX
    )]
    ReservedFunctionName { name: String, location: Location },
}

/// A use of a 128-bit integer that code generation refuses, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WideIntegerSite {
    /// An `external fn` parameter or result holding one, directly or as an
    /// array element or a struct field.
    ExternSignature,
}

impl WideIntegerSite {
    /// The refusal of `ty` at this site, after its position.
    fn refusal(self, ty: &str) -> String {
        match self {
            WideIntegerSite::ExternSignature => format!(
                "`{ty}` cannot appear in an `external fn` signature yet, directly or inside an \
                 array or a struct: how its two 64-bit words cross the boundary is not settled \
                 — tracked under issue #565, a follow-up of #559"
            ),
        }
    }
}

/// The boxed payload of [`CodegenError::SpecNameReservesSeparator`]. Boxed so the
/// diagnostic strings do not enlarge `CodegenError` (and every
/// `Result<_, CodegenError>` it flows through) — the variant is rare and only ever
/// rendered, so the indirection costs nothing on the hot path.
#[derive(Debug)]
pub(crate) struct SpecNameSeparatorDetails {
    /// The source spec name as the user wrote it (`Invariant_`), for the lead line.
    pub(crate) spec_name: String,
    /// The `::`-joined source path of the declaring file (`lib::checks`), or `None`
    /// for the entry file (which has no path prefix). Rendered as ` in file 'X'`.
    pub(crate) file_label: Option<String>,
    /// The `dir / stem / spec` rendering of the join inputs.
    pub(crate) join_lhs: String,
    /// The flattened file-qualified name, shown only as the generated consequence.
    pub(crate) qualified: String,
    /// Whether the offender is a `file stem` or a `spec name`.
    pub(crate) offender_kind: String,
    /// The offending segment text.
    pub(crate) offender: String,
    /// The phrasing of why it offends — "ends with `_`", and so on.
    pub(crate) offender_cause: String,
    /// An imperative fix, e.g. `rename the spec 'Invariant_' to 'Invariant' (drop
    /// the trailing '_')`.
    pub(crate) fix_hint: String,
}

impl SpecNameSeparatorDetails {
    /// The ` in file 'lib::checks'` clause for an imported file, or the empty
    /// string for an entry-file spec (which has no file path to name).
    fn in_file_clause(&self) -> String {
        match &self.file_label {
            Some(label) => format!(" in file '{label}'"),
            None => String::new(),
        }
    }
}

/// Every analysis rule id a [`CodegenError`] message names.
///
/// A backstop diagnostic points the reader at the rule that owns the located
/// version of the same complaint, so each id here is a claim that the rule
/// exists. `inference-tests` checks the list against
/// `inference_analysis::rules::all_rules`, which is what turns a renamed or
/// retired rule into a failing test rather than a message pointing at nothing.
///
/// Kept honest in the other direction by `every_named_rule_id_is_listed` below:
/// an id written into a `rule:` field but missing here fails that test.
pub const NAMED_ANALYSIS_RULES: &[&str] = &[
    "A012", "A014", "A015", "A016", "A017", "A018", "A022", "A025", "A027", "A038", "A039",
    "A040", "A048", "A049", "A050", "A051",
];

#[cfg(test)]
mod named_rule_tests {
    use super::NAMED_ANALYSIS_RULES;

    /// The sources whose `rule:` fields the list above summarizes. Every
    /// `CodegenError::UnsupportedConstruct` in the crate is built in one of
    /// these two files.
    const RULE_BEARING_SOURCES: &[(&str, &str)] = &[
        ("compiler.rs", include_str!("compiler.rs")),
        ("memory.rs", include_str!("memory.rs")),
    ];

    /// Collects every `A0xx` token appearing inside a `rule: "…"` field, across
    /// the sources above. A rule field may name a family in prose
    /// (`the uzumaki-position family (A014, A038, A039, A040)`), so the scan
    /// reads the whole literal rather than expecting the id to be the whole of it.
    fn ids_written_in_rule_fields() -> Vec<String> {
        const OPENER: &str = "rule: \"";
        let mut found = Vec::new();
        for (_name, source) in RULE_BEARING_SOURCES {
            for (at, _) in source.match_indices(OPENER) {
                let rest = &source[at + OPENER.len()..];
                let Some(end) = rest.find('"') else { continue };
                let literal: Vec<char> = rest[..end].chars().collect();
                for start in 0..literal.len() {
                    if literal[start] == 'A'
                        && literal.len() >= start + 4
                        && literal[start + 1..start + 4]
                            .iter()
                            .all(char::is_ascii_digit)
                    {
                        found.push(literal[start..start + 4].iter().collect::<String>());
                    }
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Anti-vacuity: the scan must actually find the literals it exists to read.
    /// A pattern that stopped matching would otherwise leave the completeness
    /// test below trivially satisfied.
    #[test]
    fn the_rule_field_scan_finds_the_literals_it_reads() {
        let ids = ids_written_in_rule_fields();
        assert!(
            ids.len() >= 8,
            "the scan should find every rule id the crate's diagnostics name, found only {ids:?}"
        );
        for expected in ["A048", "A049", "A050", "A014", "A016"] {
            assert!(
                ids.contains(&expected.to_string()),
                "the scan missed `{expected}`, which a diagnostic in this crate names: {ids:?}"
            );
        }
    }

    /// Completeness in both directions, so the exported list cannot drift from
    /// the messages it summarizes.
    #[test]
    fn every_named_rule_id_is_listed() {
        let written = ids_written_in_rule_fields();
        let mut listed: Vec<String> = NAMED_ANALYSIS_RULES.iter().map(|s| (*s).to_string()).collect();
        listed.sort_unstable();
        assert_eq!(
            written, listed,
            "NAMED_ANALYSIS_RULES must list exactly the rule ids the crate's diagnostics name"
        );
    }
}
