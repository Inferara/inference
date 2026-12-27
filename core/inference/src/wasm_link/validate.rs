//! Compile-time validation of an `external fn` declaration against the real
//! `.wasm` module that is expected to provide it.
//!
//! After a logical module reference is [resolved](super::resolve), the compiler
//! must confirm two things about the resolved binary before trusting the binding:
//!
//! 1. the named `export_field` is actually an **exported function**, and
//! 2. that function's WASM signature **matches** the lowering of the
//!    `external fn` declaration (parameter and result value types, in order).
//!
//! The two failure modes carry **distinct** error variants
//! ([`ValidateError::ExportNotFound`] vs [`ValidateError::SignatureMismatch`]) so
//! callers can report precisely what went wrong.
//!
//! ## Signature lowering
//!
//! Inference primitive types lower to WASM value types as `wasm-codegen` does:
//! `bool`, `i8`/`u8`, `i16`/`u16`, `i32`/`u32`, arrays, structs and enums become
//! `i32` — an address for an array or a struct, a tag for an enum, however the
//! struct or enum is named; `i64`/`u64` become `i64`; the unit type `()`
//! produces no value. Keeping this in lock-step with codegen is what makes
//! validation meaningful — a mismatch here is a real mismatch at link time, and
//! since a host import's declared signature is compared against the one codegen
//! emitted for it, a divergence is a refusal of a program in which nothing is
//! wrong.
//!
//! A `::`-qualified type (`geo::Point`) is where the two could most easily part,
//! because its path means something only against the imports of the file it is
//! written in. It is therefore resolved rather than lowered on sight: by the
//! query codegen asks, `TypedContext::qualified_type_is_nominal`, and from the
//! declaring file codegen asks it from, so the two cannot answer differently for
//! one declaration. This module once refused the form outright, which stayed
//! invisible only while the type checker refused it first — together they left
//! an `external fn` unable to name another file's type at all
//! ([#425](https://github.com/Inferara/inference/issues/425),
//! [#481](https://github.com/Inferara/inference/issues/481)).
//!
//! The mirror is still not exact for a bare type name or an array. Codegen
//! resolves a bare name and refuses one that names no struct or enum — a `spec`
//! written as a type, say — and refuses an array whose innermost element has no
//! value type; this module lowers both to `i32` on sight. Both differences run
//! the harmless way: this module accepts what codegen then refuses, so a program
//! they touch is refused one stage later, by codegen, and never refused in
//! error.

use inf_wasmparser::{
    CompositeInnerType, Export, ExternalKind, FuncType, Parser, Payload, RecGroup, ValType,
};

use inference_ast::ids::TypeId;
use inference_ast::nodes::{ArgKind, SimpleTypeKind, TypeNode};
use inference_type_checker::typed_context::TypedContext;

/// Maximum number of exported function names listed in an
/// [`ValidateError::ExportNotFound`] hint before the rest are summarized as a
/// count. Bounds the diagnostic against a module exporting thousands of names.
const MAX_LISTED_EXPORTS: usize = 20;

/// A WASM value type, restricted to the kinds Inference codegen emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmValType {
    I32,
    I64,
}

impl WasmValType {
    /// The Inference-modelled counterpart of a decoded WASM value type, or
    /// `None` for one no `external fn` declaration can name (a float, `v128`,
    /// or a reference type).
    pub(super) fn from_parser(val: ValType) -> Option<Self> {
        match val {
            ValType::I32 => Some(WasmValType::I32),
            ValType::I64 => Some(WasmValType::I64),
            _ => None,
        }
    }
}

impl std::fmt::Display for WasmValType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WasmValType::I32 => write!(f, "i32"),
            WasmValType::I64 => write!(f, "i64"),
        }
    }
}

/// The lowered WASM signature of an `external fn` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredSignature {
    pub params: Vec<WasmValType>,
    pub results: Vec<WasmValType>,
}

/// Renders as `(i32, i32) -> (i64)`, the spelling every signature-mismatch
/// diagnostic in this crate already uses.
///
/// Deliberately the *lowered* form rather than the source one: `u32` and `i32`
/// are one WASM value type, and a diagnostic that echoed the source text would
/// invite a reader to hunt for a difference the compiler cannot see.
impl std::fmt::Display for DeclaredSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", render_signature(&self.params, &self.results))
    }
}

/// Reason an `external fn` type could not be lowered to a WASM value type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LowerSignatureError {
    /// A parameter was declared `()`, which has no WASM value representation.
    UnitParameter,
    /// A type form this lowering does not map to a scalar value type
    /// (e.g. a generic or function type) appeared in the signature.
    UnsupportedType { rendered: String },
    /// A 128-bit integer appeared in the signature. It has no WebAssembly
    /// value type, and an `external fn` declaration has no way to say how its
    /// two 64-bit halves are laid out across the boundary.
    WideInteger { ty: &'static str },
}

impl std::fmt::Display for LowerSignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LowerSignatureError::UnitParameter => {
                write!(
                    f,
                    "the unit type `()` has no value representation and cannot appear as an \
                     external function parameter"
                )
            }
            LowerSignatureError::UnsupportedType { rendered } => {
                write!(f, "unsupported type in external function signature: {rendered}")
            }
            LowerSignatureError::WideInteger { ty } => {
                let article = if ty.starts_with('i') { "an" } else { "a" };
                write!(
                    f,
                    "{article} `{ty}` parameter or result cannot appear in an `external fn` \
                     signature: WebAssembly has no 128-bit value type, so the value would cross \
                     the boundary as two `i64` words, and the declaration cannot state which \
                     half comes first (#565); pass it as two 64-bit halves and combine them with \
                     `as` on the Inference side"
                )
            }
        }
    }
}

impl std::error::Error for LowerSignatureError {}

/// Lowers an Inference type to its WASM value type, mirroring
/// `wasm-codegen`'s `wasm_values_from_type_id`. The unit type `()` lowers to
/// `None` (no value); a struct or enum lowers to an `i32`, whether it is named
/// bare or by a `::`-qualified path. `module_path` is the declaring file's, the
/// scope a qualified path is resolved from, as it is for codegen. The mirror is
/// not exact for a bare name or an array; see the module documentation for how,
/// and why neither difference can refuse a program codegen compiles.
fn lower_value_type(
    typed_context: &TypedContext,
    module_path: &[String],
    ty: TypeId,
) -> Result<Option<WasmValType>, LowerSignatureError> {
    let arena = typed_context.arena();
    match &arena[ty].kind {
        TypeNode::Simple(SimpleTypeKind::Unit) => Ok(None),
        TypeNode::Simple(
            SimpleTypeKind::Bool
            | SimpleTypeKind::I8
            | SimpleTypeKind::U8
            | SimpleTypeKind::I16
            | SimpleTypeKind::U16
            | SimpleTypeKind::I32
            | SimpleTypeKind::U32,
        )
        | TypeNode::Array { .. }
        // A struct is an address into linear memory and an enum a tag, both an
        // `i32`, matching codegen.
        | TypeNode::Custom(_) => Ok(Some(WasmValType::I32)),
        TypeNode::Simple(SimpleTypeKind::I64 | SimpleTypeKind::U64) => Ok(Some(WasmValType::I64)),
        TypeNode::Simple(kind @ (SimpleTypeKind::I128 | SimpleTypeKind::U128)) => {
            Err(LowerSignatureError::WideInteger { ty: kind.as_str() })
        }
        // A `::`-qualified struct or enum is an `i32` exactly as its bare
        // spelling is. The path is resolved rather than lowered on sight, by the
        // query codegen asks and from the file codegen asks it from, so the two
        // cannot answer differently for one declaration. The type checker has
        // already bound the path, so the refusal is defense in depth, and it
        // names the path as written rather than the node it was parsed into.
        TypeNode::Qualified { .. } => {
            let path = arena[ty].kind.qualified_segments(arena).unwrap_or_default();
            if typed_context.qualified_type_is_nominal(&path, module_path) {
                Ok(Some(WasmValType::I32))
            } else {
                Err(LowerSignatureError::UnsupportedType {
                    rendered: path.join("::"),
                })
            }
        }
        // What remains: `Generic` and `Function`, which codegen refuses as well —
        // a type application as the construct A051 owns, a function type as an
        // unsupported type — and `QualifiedName`, the dead AST variant codegen
        // also rejects. Erroring beats guessing a representation.
        other => Err(LowerSignatureError::UnsupportedType {
            rendered: format!("{other:?}"),
        }),
    }
}

/// An `external fn` declaration, lowered into the WASM parameter space.
///
/// The signature and the write set are produced by **one walk over one argument
/// slice**, which is what makes the parameter indices in `mut_params` mean the
/// same thing as the positions in `signature.params`. Deriving them separately
/// would put two walks in the tree that agree only by inspection, and the whole
/// value of the write set is that its coordinates are the linker's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredExtern {
    /// The declared signature, compared against the resolved library's export.
    pub signature: DeclaredSignature,
    /// WASM parameter indices declared `mut`: the write set the merged body is
    /// held to. Only a named argument can carry `mut`; the unnamed forms occupy
    /// a parameter slot and contribute nothing.
    pub mut_params: Vec<u32>,
    /// Declared parameter names, positionally. `None` for an argument written in
    /// an unnamed form, which the linker quotes to teach the name-it-first fix.
    pub param_names: Vec<Option<String>>,
    /// The memory each parameter's declared type grants the foreign body,
    /// positionally: the laid-out byte size of an array or struct, `None` for a
    /// scalar. The linker's containment analysis holds the merged body to these
    /// regions, so they are produced by the same walk as the indices above.
    pub param_regions: Vec<Option<u32>>,
}

/// Lowers an `external fn`'s declared arguments and return type into WASM value
/// types, together with the write set its `mut` annotations declare.
///
/// Every argument form but `self` occupies one WASM parameter slot, in
/// declaration order, so the index of an argument in `args` is the index of its
/// parameter — the correspondence codegen's `import_param_types` also relies on.
/// `self` is unreachable here: the type checker rejects a receiver on an
/// `external fn`, so no `self` can shift the indices apart. That is asserted
/// rather than assumed, because if it ever became reachable the write set would
/// silently name the wrong parameters.
///
/// `args` and `returns` are read from `typed_context`'s arena, and
/// `module_path` is the module path of the file that declares them — empty for
/// the entry file. A type in the signature is resolved from that file, the scope
/// it is written in and the one codegen's `import_param_types` resolves it
/// from: a declaration in `lib/io.inf` naming `geo::Point` is read against
/// `lib/io.inf`'s own `use geo;`, never against the entry file's imports.
///
/// # Errors
///
/// Returns [`LowerSignatureError`] if a parameter is `()` or a type form is
/// not lowerable to a scalar value type. A `()` return is valid and yields an
/// empty `results` list.
pub fn lower_extern_signature(
    typed_context: &TypedContext,
    module_path: &[String],
    args: &[inference_ast::nodes::ArgData],
    returns: Option<TypeId>,
) -> Result<LoweredExtern, LowerSignatureError> {
    let arena = typed_context.arena();
    let mut params = Vec::with_capacity(args.len());
    let mut mut_params = Vec::new();
    let mut param_names = Vec::with_capacity(args.len());
    let mut param_regions = Vec::with_capacity(args.len());
    for arg in args {
        let (ty, is_mut, name) = match arg.kind {
            ArgKind::Named { ty, is_mut, name } => (ty, is_mut, Some(arena[name].name.clone())),
            // The unnamed forms occupy a real parameter slot but carry no
            // mutability field, and the grammar has no slot for one — so an
            // external that writes through such a parameter cannot express it,
            // and the linker's rejection has to say so.
            ArgKind::Ignored { ty } | ArgKind::TypeOnly(ty) => (ty, false, None),
            // `external fn` declarations have no receiver; the type-checker now
            // rejects a `self` here (H7). Drop it with no param so this validator
            // genuinely agrees with codegen — which also emits no receiver — and
            // a mismatching export is reported as a `SignatureMismatch` rather
            // than silently validating against an extra i32 the call never pushes.
            ArgKind::SelfRef { .. } => {
                debug_assert!(
                    false,
                    "an `external fn` cannot declare a receiver, so no `self` may shift the \
                     parameter indices the write set is phrased in"
                );
                continue;
            }
        };
        match lower_value_type(typed_context, module_path, ty)? {
            Some(val) => {
                if is_mut {
                    mut_params.push(u32::try_from(params.len()).unwrap_or(u32::MAX));
                }
                params.push(val);
                param_names.push(name);
                param_regions.push(inference_wasm_codegen::extern_param_pointee_size(
                    typed_context,
                    module_path,
                    ty,
                ));
            }
            None => return Err(LowerSignatureError::UnitParameter),
        }
    }

    let results = match returns {
        Some(ty) => lower_value_type(typed_context, module_path, ty)?
            .into_iter()
            .collect(),
        None => Vec::new(),
    };

    Ok(LoweredExtern {
        signature: DeclaredSignature { params, results },
        mut_params,
        param_names,
        param_regions,
    })
}

/// A WASM signature mismatch, rendered for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureMismatch {
    pub declared: DeclaredSignature,
    pub found_params: Vec<WasmValType>,
    pub found_results: Vec<WasmValType>,
}

/// Failure of [`validate_extern`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidateError {
    /// The `.wasm` bytes could not be parsed.
    Parse(String),
    /// No exported **function** named `export_field` exists in the module.
    ExportNotFound {
        export_field: String,
        /// Names of the functions the module *does* export, for a helpful hint.
        available_functions: Vec<String>,
    },
    /// The export exists and is a function, but its signature differs from the
    /// lowered `external fn` declaration.
    SignatureMismatch {
        export_field: String,
        mismatch: SignatureMismatch,
    },
    /// The exported function's signature uses a WASM value type Inference does
    /// not model (e.g. `f64`), so it cannot back an `external fn`.
    UnsupportedExportType { export_field: String },
}

impl std::fmt::Display for ValidateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValidateError::Parse(msg) => write!(f, "failed to parse external `.wasm`: {msg}"),
            ValidateError::ExportNotFound {
                export_field,
                available_functions,
            } => {
                write!(
                    f,
                    "external module has no exported function `{export_field}`"
                )?;
                if !available_functions.is_empty() {
                    // Cap the hint so an adversarial module exporting thousands of
                    // functions cannot flood stderr; the count covers the rest.
                    let shown = available_functions
                        .iter()
                        .take(MAX_LISTED_EXPORTS)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(f, " (exported functions: {shown}")?;
                    let hidden = available_functions.len().saturating_sub(MAX_LISTED_EXPORTS);
                    if hidden > 0 {
                        write!(f, ", ... and {hidden} more")?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
            ValidateError::SignatureMismatch {
                export_field,
                mismatch,
            } => {
                write!(
                    f,
                    "signature mismatch for external function `{export_field}`: declared {}, found {}",
                    render_signature(&mismatch.declared.params, &mismatch.declared.results),
                    render_signature(&mismatch.found_params, &mismatch.found_results),
                )
            }
            ValidateError::UnsupportedExportType { export_field } => write!(
                f,
                "exported function `{export_field}` uses a WASM value type Inference does not model"
            ),
        }
    }
}

impl std::error::Error for ValidateError {}

fn render_signature(params: &[WasmValType], results: &[WasmValType]) -> String {
    let p = params
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let r = results
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("({p}) -> ({r})")
}

/// Validates that `wasm_bytes` exports a function named `export_field` whose
/// signature equals `declared_sig`.
///
/// # Errors
///
/// - [`ValidateError::Parse`] if the bytes are not a valid WASM module.
/// - [`ValidateError::ExportNotFound`] if no exported *function* of that name
///   exists (a non-function export of the same name is treated as "not found").
/// - [`ValidateError::SignatureMismatch`] if the function exists but its
///   parameters or results differ from `declared_sig`.
/// - [`ValidateError::UnsupportedExportType`] if the export uses a value type
///   Inference does not model.
pub fn validate_extern(
    wasm_bytes: &[u8],
    export_field: &str,
    declared_sig: &DeclaredSignature,
) -> Result<(), ValidateError> {
    let module = ParsedModule::parse(wasm_bytes)?;

    let Some(func_index) = module.exported_function_index(export_field) else {
        return Err(ValidateError::ExportNotFound {
            export_field: export_field.to_string(),
            available_functions: module.exported_function_names(),
        });
    };

    let func_type = module
        .function_type(func_index)
        .ok_or_else(|| ValidateError::Parse(format!(
            "export `{export_field}` references function index {func_index} with no type"
        )))?;

    let found_params = to_val_types(func_type.params(), export_field)?;
    let found_results = to_val_types(func_type.results(), export_field)?;

    if found_params == declared_sig.params && found_results == declared_sig.results {
        Ok(())
    } else {
        Err(ValidateError::SignatureMismatch {
            export_field: export_field.to_string(),
            mismatch: SignatureMismatch {
                declared: declared_sig.clone(),
                found_params,
                found_results,
            },
        })
    }
}

fn to_val_types(
    types: &[ValType],
    export_field: &str,
) -> Result<Vec<WasmValType>, ValidateError> {
    types
        .iter()
        .map(|&v| {
            WasmValType::from_parser(v).ok_or_else(|| ValidateError::UnsupportedExportType {
                export_field: export_field.to_string(),
            })
        })
        .collect()
}

/// The subset of a parsed WASM module needed for export-signature validation:
/// the function-type table, the per-function type indices (imports first, then
/// locally-defined functions), and the function exports.
struct ParsedModule {
    /// Types indexed by their position in the module's type section. Non-function
    /// composite types occupy a `None` slot so that every function-section type
    /// index stays aligned with the section it came from.
    types: Vec<Option<FuncType>>,
    /// Type index for each function, ordered by function index. Imported
    /// functions occupy the lowest indices, then locally-defined functions.
    func_type_indices: Vec<u32>,
    /// `export name → function index` for every function export.
    function_exports: Vec<(String, u32)>,
}

impl ParsedModule {
    fn parse(wasm_bytes: &[u8]) -> Result<Self, ValidateError> {
        let mut types = Vec::new();
        let mut func_type_indices = Vec::new();
        let mut function_exports = Vec::new();

        for payload in Parser::new(0).parse_all(wasm_bytes) {
            let payload = payload.map_err(|e| ValidateError::Parse(e.to_string()))?;
            match payload {
                Payload::TypeSection(reader) => {
                    for group in reader {
                        let group = group.map_err(|e| ValidateError::Parse(e.to_string()))?;
                        collect_types(&group, &mut types);
                    }
                }
                Payload::ImportSection(reader) => {
                    for import in reader {
                        let import = import.map_err(|e| ValidateError::Parse(e.to_string()))?;
                        if let inf_wasmparser::TypeRef::Func(type_idx) = import.ty {
                            func_type_indices.push(type_idx);
                        }
                    }
                }
                Payload::FunctionSection(reader) => {
                    for type_idx in reader {
                        let type_idx = type_idx.map_err(|e| ValidateError::Parse(e.to_string()))?;
                        func_type_indices.push(type_idx);
                    }
                }
                Payload::ExportSection(reader) => {
                    for export in reader {
                        let export = export.map_err(|e| ValidateError::Parse(e.to_string()))?;
                        let Export { name, kind, index } = export;
                        if kind == ExternalKind::Func {
                            function_exports.push((name.to_string(), index));
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(ParsedModule {
            types,
            func_type_indices,
            function_exports,
        })
    }

    fn exported_function_index(&self, name: &str) -> Option<u32> {
        self.function_exports
            .iter()
            .find(|(export_name, _)| export_name == name)
            .map(|(_, index)| *index)
    }

    fn exported_function_names(&self) -> Vec<String> {
        self.function_exports
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn function_type(&self, func_index: u32) -> Option<&FuncType> {
        let type_index = *self.func_type_indices.get(func_index as usize)?;
        self.types.get(type_index as usize)?.as_ref()
    }
}

/// Appends each type in a `RecGroup` to `out` in type-section order, keeping a
/// `None` slot for non-function composite types so that function-section type
/// indices remain aligned with the type section they reference.
fn collect_types(group: &RecGroup, out: &mut Vec<Option<FuncType>>) {
    for sub_type in group.types() {
        match &sub_type.composite_type.inner {
            CompositeInnerType::Func(func_type) => out.push(Some(func_type.clone())),
            _ => out.push(None),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests for signature lowering, the diagnostic `Display` impls, and the
    //! `f64`-export rejection — the parts the integration suite drives only for
    //! the happy path.

    use super::*;
    use crate::parse;
    use inference_ast::nodes::Def;

    /// Lowers the first `external fn` found in `source` (descending into specs).
    ///
    /// The source is type-checked first, because lowering reads the program's
    /// types through the [`TypedContext`] rather than the bare arena. It is one
    /// file, so the declaration is the entry file's and lowers from the empty
    /// module path.
    fn lower_first_extern(source: &str) -> Result<DeclaredSignature, LowerSignatureError> {
        let typed_context =
            crate::type_check(parse(source).expect("source parses")).expect("source type-checks");
        lower_first_extern_of(&typed_context, &[])
    }

    /// Lowers the first `external fn` of a type-checked program (descending into
    /// specs), resolving its types from the file at `module_path`.
    fn lower_first_extern_of(
        typed_context: &TypedContext,
        module_path: &[String],
    ) -> Result<DeclaredSignature, LowerSignatureError> {
        let arena = typed_context.arena();
        let extern_def = arena
            .source_files()
            .flat_map(|file| file.defs.iter().copied())
            .find_map(|def_id| find_extern(arena, def_id))
            .expect("an external fn");
        let Def::ExternFunction { args, returns, .. } = &arena[extern_def].kind else {
            unreachable!("find_extern only yields externs");
        };
        lower_extern_signature(typed_context, module_path, args, *returns)
            .map(|lowered| lowered.signature)
    }

    /// Type-checks a program of `(module_path, source)` files, given entry first
    /// and then in module-path order — the canonical order the project front end
    /// folds a source tree into.
    fn typed_program(files: &[(&[&str], &str)]) -> TypedContext {
        let mut arena = inference_ast::arena::AstArena::default();
        for (module_path, source) in files {
            let module_path = module_path.iter().map(ToString::to_string).collect();
            let parsed = inference_parser::parse_into(arena, source, module_path);
            assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
            arena = parsed.arena;
        }
        crate::type_check(arena).expect("program type-checks")
    }

    fn find_extern(
        arena: &inference_ast::arena::AstArena,
        def_id: inference_ast::ids::DefId,
    ) -> Option<inference_ast::ids::DefId> {
        match &arena[def_id].kind {
            Def::ExternFunction { .. } => Some(def_id),
            Def::Spec { defs, .. } => defs.iter().find_map(|&inner| find_extern(arena, inner)),
            _ => None,
        }
    }

    #[test]
    fn lowers_scalar_and_pointer_types_to_value_types() {
        // bool/i16/u32/array/struct-name all lower to i32; i64/u64 to i64.
        let sig = lower_first_extern(
            "struct P { x: i32; }\n\
             external fn f(a: bool, b: u32, c: i64, d: [i32; 4], e: P) -> u64;",
        )
        .expect("lowers");
        assert_eq!(
            sig.params,
            vec![
                WasmValType::I32,
                WasmValType::I32,
                WasmValType::I64,
                WasmValType::I32,
                WasmValType::I32,
            ],
            "bool/u32/array/struct lower to i32; i64 stays i64"
        );
        assert_eq!(sig.results, vec![WasmValType::I64]);
    }

    #[test]
    fn unit_return_lowers_to_no_results() {
        // The unit type is written `()`; a unit return produces no WASM result.
        let sig = lower_first_extern("external fn f(a: i32) -> ();").expect("lowers");
        assert_eq!(sig.params, vec![WasmValType::I32]);
        assert!(sig.results.is_empty(), "a unit return yields no result value");
    }

    #[test]
    fn unit_parameter_is_rejected() {
        let err = lower_first_extern("external fn f(a: ()) -> i32;")
            .expect_err("unit parameter must be rejected");
        assert_eq!(err, LowerSignatureError::UnitParameter);
    }

    /// `unit` never reaches this lowering as a name, at either position: the
    /// parser refuses the word wherever a type is written, so the only named
    /// type left for the pointer arm below is one a user declared. Were the
    /// word to arrive, that arm would read it as a struct and answer `i32` — a
    /// result the emitted import does not have, and a parameter code generation
    /// would drop.
    #[test]
    fn unit_is_refused_before_it_can_reach_signature_lowering() {
        for source in [
            "external fn f(a: i32) -> unit;",
            "external fn f(a: unit) -> i32;",
        ] {
            let err = parse(source).expect_err("`unit` is a reserved word, not a type");
            assert!(
                err.to_string().contains("the unit type is spelled `()`"),
                "{source}: {err}"
            );
        }
    }

    /// A named type is an `i32` pointer whatever it resembles: this lowering
    /// reserves no name, so a struct whose name starts like the unit type's old
    /// spelling is an ordinary pointer.
    #[test]
    fn a_name_that_is_not_unit_still_lowers_to_a_pointer() {
        let sig = lower_first_extern(
            "struct Unitary { x: i32; }\n\
             external fn f(a: Unitary) -> Unitary;",
        )
        .expect("lowers");
        assert_eq!(sig.params, vec![WasmValType::I32]);
        assert_eq!(
            sig.results,
            vec![WasmValType::I32],
            "a struct name that merely resembles the reserved one is an ordinary pointer"
        );
    }

    /// A struct or enum named by a `::`-qualified path lowers to the `i32` its
    /// bare spelling does, at a parameter and at the return alike — resolved
    /// from the file that declares it.
    ///
    /// The declaration lives in `side`, which imports `geo`; the entry file does
    /// not. Lowered from `side`, the file codegen emits the import's signature
    /// from, every position is an `i32`. Lowered from the entry file, the same
    /// path names nothing that file can reach, and the refusal quotes the path as
    /// written rather than the AST node it was parsed into. That second half is
    /// what gives the first its meaning: a lowering that answered `i32` for any
    /// path it was handed would pass the first half too.
    #[test]
    fn a_qualified_type_lowers_from_the_file_that_declares_it() {
        let typed_context = typed_program(&[
            (&[], "use side;\npub fn run() -> i32 { return 0; }"),
            (&["geo"], "pub struct Point { x: i32; }\npub enum Level { Low, High }"),
            (
                &["side"],
                "use geo;\nexternal fn f(p: geo::Point, l: geo::Level) -> geo::Point;",
            ),
        ]);

        let sig = lower_first_extern_of(&typed_context, &["side".to_string()])
            .expect("the declaring file imports `geo`");
        assert_eq!(sig.params, vec![WasmValType::I32, WasmValType::I32]);
        assert_eq!(sig.results, vec![WasmValType::I32]);

        let err = lower_first_extern_of(&typed_context, &[])
            .expect_err("the entry file never imported `geo`");
        assert_eq!(
            err,
            LowerSignatureError::UnsupportedType {
                rendered: "geo::Point".into(),
            }
        );
    }

    #[test]
    fn f64_export_is_an_unsupported_export_type() {
        // The module exports a function taking `f64` — a value type Inference does
        // not model — so validation must reject it as unsupported, not as a
        // signature mismatch.
        let mut module = wasm_encoder::Module::new();
        let mut types = wasm_encoder::TypeSection::new();
        types
            .ty()
            .function([wasm_encoder::ValType::F64], [wasm_encoder::ValType::F64]);
        module.section(&types);
        let mut funcs = wasm_encoder::FunctionSection::new();
        funcs.function(0);
        module.section(&funcs);
        let mut exports = wasm_encoder::ExportSection::new();
        exports.export("f", wasm_encoder::ExportKind::Func, 0);
        module.section(&exports);
        let mut code = wasm_encoder::CodeSection::new();
        let mut func = wasm_encoder::Function::new([]);
        func.instruction(&wasm_encoder::Instruction::LocalGet(0));
        func.instruction(&wasm_encoder::Instruction::End);
        code.function(&func);
        module.section(&code);
        let bytes = module.finish();

        let declared = DeclaredSignature {
            params: vec![WasmValType::I64],
            results: vec![WasmValType::I64],
        };
        let err = validate_extern(&bytes, "f", &declared).unwrap_err();
        match err {
            ValidateError::UnsupportedExportType { export_field } => {
                assert_eq!(export_field, "f");
            }
            other => panic!("expected UnsupportedExportType, got {other:?}"),
        }
    }

    /// A 128-bit integer is refused in an `external fn` signature, as a
    /// parameter in any position and as a result, naming the type (#559).
    #[test]
    fn a_128_bit_integer_is_refused_in_an_extern_signature() {
        for ty in ["u128", "i128"] {
            for source in [
                format!("external fn f(a: {ty}) -> i32;"),
                format!("external fn f(a: i32, b: {ty}, c: u64) -> i32;"),
                format!("external fn f(a: i32) -> {ty};"),
                format!("external fn f(a: {ty}) -> {ty};"),
            ] {
                let err = lower_first_extern(&source).expect_err("a 128-bit integer is refused");
                let expected = if ty == "u128" { "u128" } else { "i128" };
                assert_eq!(err, LowerSignatureError::WideInteger { ty: expected }, "{source}");
            }
        }
    }

    /// The refusal's text, pinned once per type: the article agrees with the
    /// type's name, and the message says how to pass such a value instead.
    #[test]
    fn the_128_bit_extern_refusal_names_the_type_and_the_way_around_it() {
        let tail = "parameter or result cannot appear in an `external fn` signature: \
                    WebAssembly has no 128-bit value type, so the value would cross the \
                    boundary as two `i64` words, and the declaration cannot state which half \
                    comes first (#565); pass it as two 64-bit halves and combine them with \
                    `as` on the Inference side";
        assert_eq!(
            LowerSignatureError::WideInteger { ty: "u128" }.to_string(),
            format!("a `u128` {tail}")
        );
        assert_eq!(
            LowerSignatureError::WideInteger { ty: "i128" }.to_string(),
            format!("an `i128` {tail}")
        );
    }

    /// An array of 128-bit integers is an address here, an `i32`, the same as
    /// every array: this lowering reads only the value that crosses the
    /// boundary. Code generation is what refuses the element, before a module
    /// reaches the linker; the pipeline tests pin that refusal.
    #[test]
    fn an_array_of_128_bit_integers_lowers_as_its_address() {
        let sig = lower_first_extern("external fn f(a: [u128; 2], b: [i128; 1]) -> i32;")
            .expect("an array is an address");
        assert_eq!(sig.params, vec![WasmValType::I32, WasmValType::I32]);
    }

    #[test]
    fn value_type_display_renders_keywords() {
        assert_eq!(WasmValType::I32.to_string(), "i32");
        assert_eq!(WasmValType::I64.to_string(), "i64");
    }

    #[test]
    fn lower_signature_error_display_is_descriptive() {
        assert!(LowerSignatureError::UnitParameter
            .to_string()
            .contains("the unit type `()`"));
        assert!(LowerSignatureError::UnsupportedType {
            rendered: "Generic".into(),
        }
        .to_string()
        .contains("Generic"));
    }

    #[test]
    fn export_not_found_display_lists_available_functions() {
        let rendered = ValidateError::ExportNotFound {
            export_field: "product".into(),
            available_functions: vec!["sum".into(), "diff".into()],
        }
        .to_string();
        assert!(rendered.contains("product"), "names the missing export");
        assert!(rendered.contains("sum, diff"), "lists what is available");

        // With nothing exported, the hint is omitted.
        let bare = ValidateError::ExportNotFound {
            export_field: "x".into(),
            available_functions: Vec::new(),
        }
        .to_string();
        assert!(!bare.contains("exported functions:"), "no hint when empty");
    }

    #[test]
    fn export_not_found_caps_the_listed_functions() {
        // L2: an adversarial module exporting thousands of functions must not
        // flood the diagnostic. At most MAX_LISTED_EXPORTS names appear, the rest
        // summarized as a count.
        let available: Vec<String> = (0..1000).map(|i| format!("f{i}")).collect();
        let rendered = ValidateError::ExportNotFound {
            export_field: "target".into(),
            available_functions: available,
        }
        .to_string();

        assert!(rendered.contains("f0"), "lists the first names: {rendered}");
        assert!(
            rendered.contains(&format!("... and {} more", 1000 - MAX_LISTED_EXPORTS)),
            "summarizes the remainder: {rendered}"
        );
        // The last name must NOT appear in full — it is past the cap.
        assert!(!rendered.contains("f999"), "caps the listing: {rendered}");

        // Exactly the cap many names: every name shown, no "more" suffix.
        let exact: Vec<String> = (0..MAX_LISTED_EXPORTS).map(|i| format!("g{i}")).collect();
        let rendered_exact = ValidateError::ExportNotFound {
            export_field: "x".into(),
            available_functions: exact,
        }
        .to_string();
        assert!(
            !rendered_exact.contains("more"),
            "no remainder suffix when nothing is hidden: {rendered_exact}"
        );
    }

    #[test]
    fn signature_mismatch_display_shows_both_signatures() {
        let rendered = ValidateError::SignatureMismatch {
            export_field: "sum".into(),
            mismatch: SignatureMismatch {
                declared: DeclaredSignature {
                    params: vec![WasmValType::I32],
                    results: vec![WasmValType::I32],
                },
                found_params: vec![WasmValType::I32, WasmValType::I32],
                found_results: vec![WasmValType::I64],
            },
        }
        .to_string();
        assert!(rendered.contains("declared (i32) -> (i32)"), "{rendered}");
        assert!(rendered.contains("found (i32, i32) -> (i64)"), "{rendered}");
    }

    #[test]
    fn other_validate_error_displays_render() {
        assert!(ValidateError::Parse("boom".into())
            .to_string()
            .contains("boom"));
        assert!(ValidateError::UnsupportedExportType {
            export_field: "g".into(),
        }
        .to_string()
        .contains('g'));
    }
}
