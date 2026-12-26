//! WebAssembly code generation via wasm-encoder.
//!
//! This module implements the core compiler that translates Inference's typed AST
//! into WebAssembly binary format using `wasm-encoder`. It handles standard
//! WASM instructions as well as custom non-deterministic operations (uzumaki, forall,
//! exists, assume, unique).
//!
//! # Prerequisites
//!
//! Before reading this documentation, you should be familiar with:
//! - WebAssembly binary format and module structure
//! - WebAssembly execution model (stack machine, locals, structured control flow)
//! - Inference language syntax and semantics (see language specification)
//! - The concept of non-deterministic computation in formal verification
//!
//! # Architecture
//!
//! The compiler operates in several stages:
//!
//! 1. **Function lowering** - Convert AST function definitions to WASM function bodies;
//!    emit `unreachable` before function `end` for non-void functions so that WASM
//!    validators accept functions whose all paths exit via explicit `return`
//! 2. **Statement lowering** - Translate control flow (if/else), non-deterministic blocks,
//!    variable and constant definitions, assignment statements, return, and expression statements
//! 3. **Expression lowering** - Generate WASM instructions for expressions and literals
//! 4. **Non-det emission** - Emit custom 0xfc-prefixed instructions for non-deterministic ops
//! 5. **Module assembly** - Combine all sections into a valid WASM binary
//!
//! # Type Mapping
//!
//! Inference types are mapped to WebAssembly types:
//!
//! | Inference Type | WASM Type |
//! |----------------|-----------|
//! | `()`           | (none)    |
//! | `bool`         | i32       |
//! | `i8`, `u8`     | i32       |
//! | `i16`, `u16`   | i32       |
//! | `i32`, `u32`   | i32       |
//! | `i64`, `u64`   | i64       |
//!
//! Note: WebAssembly only supports i32, i64, f32, and f64 as value types. Smaller integer
//! types use i32 with appropriate truncation/extension.
//!
//! # Non-Deterministic Operations
//!
//! The compiler emits custom WASM instructions with binary encoding in the 0xfc prefix
//! space. Ground truth opcodes from `tools/inf-wasmparser/src/binary_reader.rs`:
//!
//! - `i32.uzumaki` - 0xfc 0x31 (standalone)
//! - `i64.uzumaki` - 0xfc 0x32 (standalone)
//! - `forall { ... }` - 0xfc 0x3a + blocktype(0x40) + body + end(0x0b)
//! - `exists { ... }` - 0xfc 0x3b + blocktype(0x40) + body + end(0x0b)
//! - `assume { ... }` - 0xfc 0x3c + blocktype(0x40) + body + end(0x0b)
//! - `unique { ... }` - 0xfc 0x3d + blocktype(0x40) + body + end(0x0b)
//!
//! Non-det blocks are structured blocks (like `block`/`loop`/`if`), terminated by a
//! regular `end` instruction (0x0b).
//!
//! None of these opcodes appears in a **specification** function's body. Every
//! `spec`-inner function — free function or method, whatever its quantifier —
//! is choice-lowered (see [`crate::choice`]): its `@`s arrive as hidden trailing
//! parameters, its non-deterministic blocks lower inline without a wrapper, and
//! its body is therefore vanilla WebAssembly that standard tooling can load. The
//! quantifier is carried by the function's verification obligation, which the
//! obligation pass builds from the typed AST and never from emitted output. The
//! opcodes above are emitted only outside a `spec` block — which analysis rule
//! A042 rejects in any real program, and which only the analysis-free code
//! generation test pipelines can produce.

use crate::choice::{ChoiceClass, ChoiceCursor, ChoicePlan, ChoiceRun, FrameContract};
use crate::errors::{CodegenError, WideIntegerSite};
use crate::hassert::adapter::AdapterDemand;
use crate::output::{AbiParam, AbiReturn, AbiType, ExportSignature};
use crate::spec_adapter;
use crate::wide::{self, WideScratch};
use crate::wide_runtime::{WideRoutine, WideRoutines};
use crate::overflow_guard::{
    self, GuardKind, GuardScratchDemand, GuardScratchPool, ModeSource, guard_kind,
};
use crate::target::{EmitFeatures, MemoryImport, MemoryLayout};
use rustc_hash::{FxHashMap, FxHashSet};

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, DefId, ExprId, IdentId, NodeId, StmtId, TypeId};
use inference_ast::nodes::{
    ArgData, ArgKind, ArithMode, BlockKind, Def, Expr, Location, OperatorKind, SimpleTypeKind, Stmt,
    TypeNode, UnaryOperatorKind, Visibility,
};
use inference_hassert::HSpecMap;
use inference_type_checker::{
    EnumInfo, ExternIndex,
    module_consts::ConstValue,
    type_info::{CastKind, NumberType, TypeInfo, TypeInfoKind},
    typed_context::{DeclarationScope, TypedContext},
};
use wasm_encoder::{
    BlockType as WasmBlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind,
    ExportSection, Function, FunctionSection, GlobalSection, GlobalType, ImportSection,
    IndirectNameMap, Instruction, MemorySection, MemoryType, Module, NameMap, NameSection,
    TypeSection, ValType,
};

use crate::memory::{
    self, ArraySlot, CompoundFieldLayout, FrameLayout, MemAddr, RegionEmit, StructSlot, align_to,
    align_to_frame, compute_struct_field_layout, emit_array_param_copy, emit_memcpy_via_locals,
    emit_memcpy_via_stack, emit_ptr_offset_addr, emit_sret_copy, emit_stack_epilogue,
    emit_stack_prologue, emit_struct_param_copy, natural_alignment_for_type, type_byte_size,
};

/// Origin of a function definition being lowered.
///
/// Distinguishes top-level definitions from those nested inside a `spec`
/// block. Used to gate WASM `export` emission so that `pub fn` inside a spec
/// does not become an exported entry point (no spec-inner export site is
/// reachable from outside the module). `SpecInner` carries the owning **bare**
/// spec name (not file-folded); call lowering combines it with the spec's
/// defining file (`current_module_path`) to build the injective spec [`FnKey`]
/// for intra-spec resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FunctionOrigin {
    TopLevel,
    SpecInner(String),
}

/// How a scalar value is represented in WebAssembly: one `i32`, one `i64`, or
/// the two `i64` words of a 128-bit integer (see [`crate::wide`]).
///
/// The one classification every lowering site that picks an instruction width
/// asks. It is a three-way answer rather than an "is it 64 bits" test so that
/// a site cannot reach a 128-bit value through the `else` of a narrower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarRepr {
    /// One `i32`: the integers narrower than 64 bits, `bool`, an enum tag, and
    /// the address of a struct or an array.
    I32,
    /// One `i64`: `i64` and `u64`.
    I64,
    /// Two `i64` words, low word first: `i128` and `u128`.
    Wide,
}

impl ScalarRepr {
    /// The representation of a value of `number`.
    pub(crate) fn of_number(number: NumberType) -> Self {
        match number {
            NumberType::I8
            | NumberType::I16
            | NumberType::I32
            | NumberType::U8
            | NumberType::U16
            | NumberType::U32 => ScalarRepr::I32,
            NumberType::I64 | NumberType::U64 => ScalarRepr::I64,
            NumberType::I128 | NumberType::U128 => ScalarRepr::Wide,
        }
    }

    /// The representation of a value of `kind`. Every kind that is not an
    /// integer and lowers at all lowers to one `i32`.
    pub(crate) fn of(kind: &TypeInfoKind) -> Self {
        match kind {
            TypeInfoKind::Number(number) => Self::of_number(*number),
            TypeInfoKind::Unit
            | TypeInfoKind::Bool
            | TypeInfoKind::String
            | TypeInfoKind::Custom(_)
            | TypeInfoKind::Array(_, _)
            | TypeInfoKind::Generic(_)
            | TypeInfoKind::QualifiedName(_)
            | TypeInfoKind::Qualified(_)
            | TypeInfoKind::Function(_)
            | TypeInfoKind::Struct(_, _)
            | TypeInfoKind::Enum(_, _)
            | TypeInfoKind::Spec(_) => ScalarRepr::I32,
        }
    }
}

/// The WebAssembly local, or the pair of them, a named binding or parameter
/// lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalSlot {
    /// A value of one WebAssembly value type.
    One(u32, ValType),
    /// A 128-bit integer: its low word in `lo` and its high word in `hi`, the
    /// next local.
    Wide { lo: u32, hi: u32 },
}

impl LocalSlot {
    /// The slot of a binding of representation `repr` starting at `index`.
    fn starting_at(index: u32, repr: ScalarRepr) -> Self {
        match repr {
            ScalarRepr::I32 => LocalSlot::One(index, ValType::I32),
            ScalarRepr::I64 => LocalSlot::One(index, ValType::I64),
            ScalarRepr::Wide => LocalSlot::Wide {
                lo: index,
                hi: index + 1,
            },
        }
    }

    /// The number of WebAssembly locals the slot occupies.
    fn len(self) -> u32 {
        match self {
            LocalSlot::One(..) => 1,
            LocalSlot::Wide { .. } => 2,
        }
    }

    /// The locals the slot occupies, with their value types, in index order.
    fn locals(self) -> impl Iterator<Item = (u32, ValType)> {
        let (first, second) = match self {
            LocalSlot::One(index, val_type) => ((index, val_type), None),
            LocalSlot::Wide { lo, hi } => ((lo, ValType::I64), Some((hi, ValType::I64))),
        };
        std::iter::once(first).chain(second)
    }

    /// The one local a binding that is not a 128-bit integer lives in — an
    /// address for every compound one.
    ///
    /// # Panics
    ///
    /// On a 128-bit slot. No site that asks for one local can reach one: a
    /// 128-bit integer is a scalar, never a compound's address, never `self`,
    /// and never the `sret` pointer.
    fn single(self) -> u32 {
        match self {
            LocalSlot::One(index, _) => index,
            LocalSlot::Wide { .. } => {
                unreachable!("a 128-bit binding is two locals, never one address or tag")
            }
        }
    }

    /// The name-section entries of a binding called `name` in this slot: the
    /// name itself, or `name.lo` and `name.hi` for the two words of a 128-bit
    /// integer. A source name cannot contain a `.`, so neither collides with
    /// another binding's entry.
    fn name_entries(self, name: &str) -> Vec<(u32, String)> {
        match self {
            LocalSlot::One(index, _) => vec![(index, name.to_string())],
            LocalSlot::Wide { lo, hi } => {
                vec![(lo, format!("{name}.lo")), (hi, format!("{name}.hi"))]
            }
        }
    }
}

/// The WebAssembly values a written type occupies as a parameter or a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WasmValues {
    /// None: the unit type.
    Empty,
    /// One value of the given type.
    One(ValType),
    /// The two `i64` words of a 128-bit integer, low word first.
    Wide,
}

impl WasmValues {
    /// The number of WebAssembly values, which is the number of parameter
    /// slots a parameter of this type takes.
    pub(crate) fn len(self) -> u32 {
        match self {
            WasmValues::Empty => 0,
            WasmValues::One(_) => 1,
            WasmValues::Wide => 2,
        }
    }

    /// The value types, in order: zero, one or two of them.
    pub(crate) fn val_types(self) -> Vec<ValType> {
        match self {
            WasmValues::Empty => vec![],
            WasmValues::One(val_type) => vec![val_type],
            WasmValues::Wide => vec![ValType::I64, ValType::I64],
        }
    }
}

/// The triple yielded by [`Compiler::finish_and_take`]: the assembled WASM
/// binary, the per-spec function indices, and the per-function shadow-stack
/// frame sizes (canonical [`FnKey`] → bytes).
type FinishedModule = (Vec<u8>, FxHashMap<String, Vec<u32>>, FxHashMap<FnKey, u32>);

/// Structured key identifying every WASM function, shared with the analysis
/// passes so codegen and the call-graph agree on identity by construction.
///
/// Re-exported from [`inference_fn_key`] for the in-crate references that use
/// the bare `FnKey` name; see that crate for the variant and `Display`
/// documentation.
pub(crate) use inference_fn_key::FnKey;

/// RAII guard that saves and restores `Compiler::current_spec`.
///
/// `enter` swaps in a new value and stashes the prior one; `Drop` writes
/// the prior value back. This is the canonical save/restore RAII pattern
/// (same shape as `MutexGuard`), so nested guards compose correctly: an
/// inner guard's drop restores the outer's spec rather than clearing it.
///
/// `Deref`/`DerefMut` forward to the wrapped compiler so the guard is used
/// in place of `&mut self` for the duration of the visit. This avoids the
/// borrow conflict that arises from a slot-shaped guard
/// (`&mut self.current_spec`) coexisting with `self.<method>()` calls.
struct SpecScopeGuard<'a> {
    compiler: &'a mut Compiler,
    previous: Option<String>,
}

impl<'a> SpecScopeGuard<'a> {
    fn enter(compiler: &'a mut Compiler, spec: Option<String>) -> Self {
        let previous = std::mem::replace(&mut compiler.current_spec, spec);
        Self { compiler, previous }
    }
}

impl std::ops::Deref for SpecScopeGuard<'_> {
    type Target = Compiler;
    fn deref(&self) -> &Compiler {
        self.compiler
    }
}

impl std::ops::DerefMut for SpecScopeGuard<'_> {
    fn deref_mut(&mut self) -> &mut Compiler {
        self.compiler
    }
}

impl Drop for SpecScopeGuard<'_> {
    fn drop(&mut self) {
        self.compiler.current_spec = self.previous.take();
    }
}

// Custom opcode constants for non-deterministic operations.
// Ground truth: tools/inf-wasmparser/src/binary_reader.rs lines 1372-1388.
const OPCODE_PREFIX: u8 = 0xfc;
pub(crate) const UZUMAKI_I32_OPCODE: u8 = 0x31;
pub(crate) const UZUMAKI_I64_OPCODE: u8 = 0x32;
const FORALL_OPCODE: u8 = 0x3a;
const EXISTS_OPCODE: u8 = 0x3b;
const ASSUME_OPCODE: u8 = 0x3c;
const UNIQUE_OPCODE: u8 = 0x3d;
const BLOCK_TYPE_VOID: u8 = 0x40;
const END_OPCODE: u8 = 0x0b;

/// Maximum number of scalar elements that uzumaki unrolling will emit
/// instructions for. Each element produces ~5 WASM instructions (load
/// frame pointer, compute offset, add, uzumaki, store), so 65 536
/// elements = 327 680 instructions -- a reasonable upper bound before
/// instruction explosion becomes a concern.
pub(crate) const MAX_UZUMAKI_UNROLL_ELEMENTS: u32 = 65_536;

/// WebAssembly's implementation limit on a function's parameter count. Every
/// decoder enforces it, this compiler's own verification step included, so a
/// choice suffix that would cross it is refused with a diagnostic naming the
/// specification function rather than emitted as an unparseable module.
pub(crate) const MAX_WASM_PARAMS: usize = 1000;

/// Recurses through `Array(elem, _)` until it finds the leaf (non-array) scalar type.
pub(crate) fn leaf_scalar_type(kind: &TypeInfoKind) -> &TypeInfoKind {
    match kind {
        TypeInfoKind::Array(inner, _) => leaf_scalar_type(&inner.kind),
        other => other,
    }
}

/// Multiplies all dimension lengths together to get the total number of leaf scalars.
///
/// For `[[[i32; 2]; 3]; 4]` this returns `2 * 3 * 4 = 24`.
pub(crate) fn total_leaf_count(kind: &TypeInfoKind, length: u32) -> u32 {
    match kind {
        TypeInfoKind::Array(inner, inner_len) => {
            let sub_count = total_leaf_count(&inner.kind, *inner_len);
            length.checked_mul(sub_count).expect(
                "total_leaf_count overflow: product of all dimension lengths exceeds u32::MAX",
            )
        }
        _ => length,
    }
}

#[derive(Default)]
struct LoopContext {
    wasm_block_depth: u32,
    loop_exit_depths: Vec<u32>,
}

/// A single WASM function import emitted for an `external fn`.
///
/// `module` / `field` are the two-level WASM import name. `module` is the
/// logical, platform-independent module reference (`ExternOrigin::logical_module`,
/// `::`-joined), and `field` is the export field the linker satisfies. `type_idx`
/// indexes the shared [`Compiler::types`] table; identical signatures dedup onto
/// the same entry. Imports occupy WASM function indices `0..N`, ahead of every
/// locally defined function (see [`Compiler::register_imports`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ImportEntry {
    module: String,
    field: String,
    type_idx: u32,
}

/// How a function hands its result back to its caller.
///
/// The two pointer classes share the hidden leading `i32` parameter that
/// addresses the caller's memory, and nothing else: a compound result is
/// built in place in a destination slot the caller names, while a 128-bit
/// result is a scalar the caller reads back from its staging region at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultClass {
    /// No result: the empty result list.
    None,
    /// One WebAssembly result of this type.
    One(ValType),
    /// A 128-bit integer, stored through the result pointer: the low word at
    /// `+0`, the high word at `+8`.
    WideSret,
    /// An array or a struct, built through the result pointer.
    CompoundSret,
}

impl ResultClass {
    /// Whether the function takes the hidden leading result pointer.
    pub(crate) fn has_result_pointer(self) -> bool {
        matches!(self, ResultClass::WideSret | ResultClass::CompoundSret)
    }

    /// Whether every path out of the function returns a value, so the body ends
    /// in explicit `return`s rather than falling off its end.
    fn returns_value(self) -> bool {
        self != ResultClass::None
    }

    /// The function type's result list.
    fn wasm_results(self) -> Vec<ValType> {
        match self {
            ResultClass::One(val_type) => vec![val_type],
            ResultClass::None | ResultClass::WideSret | ResultClass::CompoundSret => vec![],
        }
    }
}

/// What a call to a 128-bit-returning function does with the two words its
/// callee stored in the staging region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WideResult {
    /// Loads them onto the operand stack: the call stands for a value.
    Load,
    /// Leaves them there: the call is a statement of its own, and its value is
    /// discarded.
    Discard,
}

/// Metadata about a function that returns an array type.
///
/// Populated during `build_func_name_to_idx` so that callers and callees
/// know the sret calling convention parameters at code generation time.
#[derive(Debug, Clone)]
struct ArrayReturnInfo {
    elem_kind: TypeInfoKind,
    elem_size: u32,
    length: u32,
}

/// Metadata about a function that returns a struct type.
///
/// Populated during `build_func_name_to_idx` so that callers and callees
/// know the sret calling convention parameters at code generation time.
#[derive(Debug, Clone)]
struct StructReturnInfo {
    total_size: u32,
    field_slots: Vec<memory::StructFieldSlot>,
    /// Name of the struct type being returned. Carried purely for diagnostic
    /// messages (e.g., field-not-found panics) so we don't misattribute the
    /// failure to the enclosing function name.
    struct_name: String,
}

/// Result of resolving a struct field's offset and type during member access.
///
/// Produced by [`Compiler::resolve_struct_field_offset`] to provide
/// self-documenting field access at call sites.
struct ResolvedField {
    offset: u32,
    type_kind: TypeInfoKind,
    layout: memory::CompoundFieldLayout,
}

/// Resolved callee of a `FunctionCall` expression.
///
/// Produced by [`Compiler::resolve_function_callee`] to consolidate the
/// three-way callee pattern (`Identifier`, `TypeMemberAccess`, `MemberAccess`)
/// that appears across multiple codegen methods.
///
/// For `Function`, the callee is a bare free-function name; the compiler
/// applies spec-aware preference (try `SpecFree` then `Free`) at the lookup
/// site. For the method variants, the [`FnKey`] is already resolved by the
/// method-name lookup helpers, which encode the spec-vs-top-level decision.
pub(crate) enum ResolvedCallee {
    /// Plain same-file (or spec-local) function call via `Expr::Identifier`.
    /// Resolved with spec-aware preference against the current file's module
    /// path at the lookup site.
    Function(String),
    /// A call whose target the type checker resolved to a specific function in
    /// a (possibly different) file — an item-imported bare call
    /// (`use lib::arith::{add}; add()`) or a qualified path
    /// (`math::arith::add(...)`). The [`FnKey`] is already file-qualified by the
    /// callee's defining file, so it resolves directly with no spec preference
    /// (the callee is a top-level function elsewhere).
    QualifiedFunction(FnKey),
    /// Associated function call via `Expr::TypeMemberAccess` (e.g., `Point::new()`).
    AssociatedFunction { key: FnKey },
    /// Instance method call via `Expr::MemberAccess` (e.g., `p.translate()`).
    InstanceMethod {
        key: FnKey,
        receiver_expr_id: ExprId,
        method_name_id: IdentId,
    },
}

/// The identity a call resolves against: the file the calling body lives in and
/// the specification enclosing it, when there is one.
///
/// Code generation rebinds this for every function it compiles, and that
/// rebinding is what makes a bare name inside a `spec` block find the
/// specification's own definition before a top-level one, and the same bare name
/// in another file find that file's. Any pass that must answer "which function
/// does this call reach" resolves against one of these rather than against
/// whichever function it started from — a walk that followed calls while holding
/// its first scope fixed would resolve hop two's bare names in hop zero's file.
#[derive(Clone, Copy)]
pub(crate) struct CalleeScope<'a> {
    pub(crate) module_path: &'a [String],
    pub(crate) spec_name: Option<&'a str>,
}

impl ResolvedCallee {
    /// Display form of the resolved callee for use in diagnostic messages
    /// and panic descriptions. Returns the bare name for free functions and
    /// the mangled display of the [`FnKey`] for methods.
    fn display_name(&self) -> String {
        match self {
            Self::Function(name) => name.clone(),
            Self::QualifiedFunction(key)
            | Self::AssociatedFunction { key, .. }
            | Self::InstanceMethod { key, .. } => key.to_string(),
        }
    }
}

/// WASM compiler for generating WebAssembly binary from typed AST.
///
/// The compiler builds a complete WASM module in-process using `wasm-encoder`. Each function
/// definition from the AST is compiled into a WASM function body with proper
/// type signatures, exports, and debug names.
///
/// # Variable Storage
///
/// Local variables, constants, and function parameters are stored as WASM locals mapped by name
/// to (`local_index`, `ValType`) pairs. Parameters occupy indices `0..param_count`; regular
/// locals follow at `param_count`.. Function bodies pre-scan for local declarations before
/// emitting instructions, since WASM requires all locals to be declared at the start of a
/// function body.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Compiler {
    types: Vec<(Vec<ValType>, Vec<ValType>)>,
    functions: Vec<u32>,
    exports: Vec<(String, ExportKind, u32)>,
    /// The source-level signature of each exported function, recorded in the
    /// order the exports are pushed above, which is the order the function
    /// exports reach the export section. The section carries more than those:
    /// `memory` and `__stack_pointer` are appended after them at assembly.
    ///
    /// Written only by the registration that pushes the export beside it, and
    /// read by nothing that emits: the descriptor exists for consumers of the
    /// finished module, and a module's bytes are the same whether or not
    /// anybody asks for it.
    export_signatures: Vec<ExportSignature>,
    bodies: Vec<Function>,
    func_names: Vec<(u32, String)>,
    local_names: Vec<(u32, Vec<(u32, String)>)>,
    func_idx: u32,
    has_main: bool,
    module_name: String,
    /// Maps function keys to their WASM function section indices.
    func_name_to_idx: FxHashMap<FnKey, u32>,
    /// Function imports emitted for `external fn` declarations, in
    /// registration order. Each occupies WASM function index `i` for its
    /// position `i` in this vector (imports come before all local functions).
    imports: Vec<ImportEntry>,
    /// Maps an `external fn` *declaration* to its WASM import function index
    /// (`0..N`). Calls to a bound extern lower to `call <this index>` rather
    /// than a local function index. Populated alongside [`Self::imports`]
    /// during Stage 1.
    ///
    /// Keyed by the declaring [`DefId`], never by the extern's name, because a
    /// name is not an identity: two files may each declare an `external fn` of
    /// that name bound to different modules, and a name-keyed map holds exactly
    /// one of them program-wide. It would then route the other file's calls —
    /// and any same-named *local* call anywhere in the program — into an import
    /// the calling file cannot see. A call site resolves its bare name to a
    /// declaration through [`TypedContext::extern_index`] first, so what it
    /// looks up here is already a declaration that call can name. Declarations
    /// binding the same `(module, field)` share one import index.
    extern_import_idx: FxHashMap<DefId, u32>,
    /// Sticky flag: set to `true` when any function requires linear memory.
    has_memory: bool,
    /// Maps function keys to their array return type metadata.
    func_array_returns: FxHashMap<FnKey, ArrayReturnInfo>,
    /// Maps function keys to their struct return type metadata.
    func_struct_returns: FxHashMap<FnKey, StructReturnInfo>,
    /// The functions returning a 128-bit integer, through a hidden result
    /// pointer. A set of their own rather than a third compound map: the two
    /// compound maps carry compound-only invariants (no standalone call, a
    /// destination slot at every call), and a 128-bit result is a scalar a
    /// call may stand anywhere for.
    func_wide_returns: FxHashSet<FnKey>,
    /// Structured key for the function currently being compiled. Set to
    /// `Some(_)` while entering [`Self::visit_function_definition`] and used
    /// as the lookup key for sret return-emission so we don't have to
    /// recompute the variant from `current_spec` + the function name at every
    /// call site.
    current_fn_key: Option<FnKey>,
    /// Name of the spec that owns the function currently being compiled, if
    /// any. Set by `visit_function_definition` for spec-inner functions and
    /// methods so that intra-spec call resolution can prefer the mangled
    /// `"<spec>.<callee>"` key before falling back to the bare name.
    current_spec: Option<String>,
    /// Source-root-relative module path of the file whose function is currently
    /// being compiled (empty for the entry file). Set per function alongside
    /// `current_fn_key`. Lowering reads it to resolve a bare
    /// struct/enum name in this file to its file-qualified canonical layout key
    /// so two files defining a same-named type get distinct layouts.
    current_module_path: Vec<String>,
    // Per-function state (set in visit_function_definition, used by lowering methods)
    /// The choice lowering plan of the specification function currently being
    /// compiled; `None` for every other function. This is the per-function
    /// "choice-lowered" flag: it gates the body-wrapper suppression, the
    /// nested-block wrapper suppression, and the `@`-to-choice-parameter seam.
    /// Deliberately not derived from `current_spec`: the plan set is built once
    /// ahead of code generation and is the only authority on which `@` becomes
    /// which parameter. Set unconditionally on entry to
    /// [`Self::visit_function_definition_body`] and cleared with the rest of
    /// the per-function state.
    current_choices: Option<ChoicePlan>,
    /// WASM local index of the first choice parameter of the function being
    /// compiled, observed where the suffix is appended. It already counts an
    /// sret pointer and a method receiver, so a run's ordinal `k` names local
    /// `choice_suffix_base + k`. Meaningless (and unread) while
    /// `current_choices` is `None`.
    choice_suffix_base: u32,
    /// Non-deterministic block wrappers (`0xfc 0x3a`..`0x3d`) emitted in the
    /// function being compiled.
    nondet_block_opcodes: u32,
    /// Uzumaki draws (`0xfc 0x31`/`0x32`) emitted in the function being
    /// compiled.
    uzumaki_draw_opcodes: u32,
    func: Option<Function>,
    locals_map: FxHashMap<String, LocalSlot>,
    frame_layout: Option<FrameLayout>,
    loop_ctx: LoopContext,
    parent_blocks_stack: Vec<BlockKind>,
    /// When true, zero-valued stores into frame memory can be elided because
    /// the function prologue's zero fill guarantees all slots start at zero.
    /// Set only during variable initialization (`Stmt::VarDef`), never during
    /// assignment where slots may hold non-zero data.
    init_zero_elision: bool,
    /// WASM function indices for functions that originated in `spec` blocks,
    /// keyed by spec name. Populated during Stage 1 registration in proof mode;
    /// consumed (moved out) by [`Self::finish_and_take`] so the Rocq translator
    /// can emit per-spec `Definition <mod>__<SpecName>_specs : list N`
    /// definitions.
    spec_func_indices_by_spec: FxHashMap<String, Vec<u32>>,
    /// Real shadow-stack frame size in bytes for each function, keyed by its
    /// structured [`FnKey`] (not its lossy `Display` string). Recorded in
    /// [`Self::visit_function_definition`] right after the frame layout is
    /// computed; frameless functions record 0. Moved out by
    /// [`Self::finish_and_take`] so the analysis↔codegen frame-size soundness
    /// invariant (A036's estimate ≥ this) can be checked cross-crate.
    ///
    /// Keyed by the structured key so the cross-crate parity test cannot
    /// collapse two distinct functions whose keys render to the same string
    /// into one slot.
    frame_sizes: FxHashMap<FnKey, u32>,
    /// Every function whose body carries an overflow guard, by the key it was
    /// registered under.
    ///
    /// Recorded where the guard scratch is reserved rather than derived by a
    /// later scan: the reservation is keyed on the same classifier the emitter
    /// branches on, so a function appears here exactly when its body contains
    /// an operator that traps on overflow. The key rather than the index,
    /// because that is the identity an obligation's `T_app`/`HA_app_ok` names
    /// its callee by.
    guarded_functions: FxHashSet<FnKey>,
    /// The WASM function index of every function whose body carries an overflow
    /// guard, in the instantiated space (imports first).
    ///
    /// The same fact as [`Self::guarded_functions`], under the other identity.
    /// The key is what an obligation names a callee by, and the index is what a
    /// custom section can carry across a module boundary — a `FnKey` says
    /// nothing to a linker holding only bytes. Both are recorded at the one site
    /// that decides a body is guarded, so neither can drift from the other.
    guarded_func_indices: Vec<u32>,
    /// When true, dynamic (runtime-index) array accesses are preceded by a
    /// bounds-check guard (`index >= length → unreachable`). Default `false`;
    /// see [`Self::set_emit_bounds_checks`] for who enables it and why.
    emit_bounds_checks: bool,
    /// WASM local index of the scratch i32 used to single-evaluate a dynamic
    /// array index for the bounds-check guard. Reserved per-function in
    /// [`Self::visit_function_definition`] only when `emit_bounds_checks` is set
    /// and the body actually contains a dynamic array index (the only case that
    /// emits a guard); `None` otherwise — including for constant-index-only and
    /// frameless functions. Reset per function alongside the rest of the
    /// per-function state.
    bounds_check_scratch_local: Option<u32>,
    /// The array accesses analysis proved in bounds (rule A056), keyed by the
    /// `ArrayIndexAccess` expression. Such an access's index lies within
    /// `0..length` on every run that reaches it, so its guard could never fire
    /// and is omitted. Empty unless a build under `BoundsChecks::OmitProven`
    /// hands in the set a passing analysis proved
    /// ([`Self::set_proven_in_bounds`]), so a default build, and one that
    /// skipped analysis, keeps every guard. Read through [`Self::guard_elided`].
    proven_in_bounds: FxHashSet<ExprId>,
    /// The WASM function index of every function in which an array access was
    /// emitted without its bounds guard, in the instantiated space, once per
    /// omitted guard. Recorded at the one site that omits a guard, in
    /// [`Self::emit_index_offset`], so a function appears here exactly when its
    /// body lost one; carried as the `inference.bounds_elided` section.
    elided_bounds_func_indices: Vec<u32>,
    /// WASM local index of the scratch i32 used to single-evaluate the promoted
    /// quotient of a narrow (i8/i16) signed division for the overflow guard.
    /// Reserved per-function in [`Self::visit_function_definition`] only when the
    /// body actually contains a narrow signed division (the only case that emits
    /// the guard), so functions without one stay byte-identical; `None`
    /// otherwise. A dedicated local — not shared with the bounds-check scratch —
    /// preserves each guard's single-owner invariant. Reservation differs from
    /// the bounds scratch in one way only: this one asks nothing but the body,
    /// while that one is additionally gated on `emit_bounds_checks`. Neither
    /// guard is mode-gated — both emit in Compile and Proof modes alike.
    /// Reset per function alongside the rest of the per-function state.
    narrow_div_scratch_local: Option<u32>,
    /// The arithmetic mode every operator this compiler lowers falls back to
    /// when no annotation encloses it.
    ///
    /// Always [`ArithMode::DEFAULT`] in a production build — which operator
    /// `a + b` denotes is a property of the language rather than a setting, so
    /// it is absent from [`CodegenOptions`](crate::CodegenOptions), the CLI, the
    /// manifest and the ABI. It is equally not gated on [`CompilationMode`]: the
    /// invariant [`EmitFeatures`](crate::EmitFeatures) states applies to
    /// arithmetic just as it does to the region lowerings, because a proof about
    /// the emitted `.v` has to be a proof about the module that ships.
    ///
    /// Writable only through [`Compiler::set_default_arith_mode`], which exists
    /// in test builds alone so one source can be compiled under both polarities.
    default_arith_mode: ArithMode,
    /// The `checked(…)`/`wrapping(…)` annotations enclosing the expression being
    /// lowered, innermost last; empty outside any annotation.
    ///
    /// [`Self::effective_arith_mode`] reads the top of it — or
    /// [`Self::default_arith_mode`] when it is empty — for each `+`, `-`, `*` and
    /// unary `-` it lowers. A stack rather than a single mode because the
    /// annotations nest and the innermost one wins, and because an annotation
    /// ends where its parentheses do rather than at the end of the statement.
    /// Reset per function alongside the rest of the per-function state.
    arith_mode: Vec<ArithMode>,
    /// The scratch locals this function's overflow guards write.
    ///
    /// Reserved before the body is emitted, because a guard at `i64` needs an
    /// `i64` local and [`RegionEmit`] hands out only `i32` ones. Empty in a
    /// function with no effectively-checked arithmetic — one whose governed
    /// operators are all written inside a `wrapping(...)`, or that has none at
    /// all. Reset per function alongside the rest of the per-function state.
    overflow_guard_pool: GuardScratchPool,
    /// The scratch locals this function's 128-bit sequences write, or `None`
    /// in a function that lowers no 128-bit value.
    ///
    /// Reserved before the body is emitted, by the same reasoning as
    /// [`Self::overflow_guard_pool`]: it holds `i64` locals. One is enough for
    /// the whole function — see [`crate::wide`] for why the live ranges of two
    /// 128-bit sequences never overlap. Reset per function alongside the rest
    /// of the per-function state.
    wide_scratch: Option<WideScratch>,
    /// The synthesized 128-bit routines the module carries, and their function
    /// indices once registration has placed them after every function derived
    /// from the source.
    wide_routines: WideRoutines,
    /// Names of the compound (array or struct) parameters of the function
    /// currently being compiled, including a `self` receiver.
    ///
    /// Recorded while the parameters are walked, where each parameter's resolved
    /// type is already in hand, so that assignment lowering can recognize one
    /// without re-deriving compound-ness. Its only consumer is
    /// [`Self::assert_assign_target_has_slot`]: a compound parameter that has no
    /// frame slot was proved unwritten by [`Self::param_is_written`], so an
    /// assignment reaching it means that scan and lowering disagree. Reset per
    /// function alongside the rest of the per-function state.
    compound_params: FxHashSet<String>,
    /// Local declarations for the function currently being compiled: the named
    /// locals plus the eagerly reserved frame-pointer, bounds-check and
    /// narrow-division temporaries.
    ///
    /// The declarations are held here rather than handed to `Function::new`
    /// because the region fill and copy lowerings allocate further scratch locals
    /// while the body is being emitted (see [`RegionEmit`]). The body is built
    /// in a `Function` with an empty locals vector and re-prefixed with the
    /// complete declarations once the emission is finished. Reset per function.
    local_declarations: Vec<(u32, ValType)>,
    /// Which post-MVP instruction families the region fill and copy emitters may
    /// use. Set once by [`crate::codegen`] for the whole module and copied into
    /// each function's [`RegionEmit`]; `Compiler::new` call sites keep the
    /// WebAssembly 1.0 default.
    emit_features: EmitFeatures,
    /// The linear memory the module declares and the share of it the shadow
    /// stack occupies. Set once by [`crate::codegen`] for the whole module and
    /// read by the memory section, the `__stack_pointer` initializer, and the
    /// per-frame size check; `Compiler::new` call sites keep the default
    /// one-page layout. Set with the program's static data already placed, so
    /// its stack is the one the module declares and its data base is where the
    /// data segment lands.
    memory_layout: MemoryLayout,
    /// The bytes of the static data region: every compound module constant a
    /// body reads, at its offset from [`MemoryLayout::data_base`]. Emitted as
    /// one active data segment at that base; empty for a program with none,
    /// which then gets no data section at all.
    static_data: Vec<u8>,
    /// The region fill and copy state for the function being compiled: the
    /// permitted features plus the lazily allocated scratch locals, numbered from
    /// one past the last eagerly declared local. Rebuilt per function alongside
    /// `func`, whose local indices it hands out.
    region_emit: RegionEmit,
    /// The first refusal raised by a lowering arm that has no way to report one,
    /// because the body-lowering recursion is infallible. Set through
    /// [`Self::poison`] (first error wins) and returned by
    /// [`Self::visit_function_definition_body`] as soon as the body walk unwinds.
    ///
    /// # Invariant
    ///
    /// A poisoning arm emits nothing further, and no later arm observes
    /// half-built state: the four lowering entry points every other path funnels
    /// through — [`Self::lower_statement`], [`Self::lower_block`],
    /// [`Self::lower_expression`] and [`Self::lower_assign_statement`] — return
    /// immediately while this is set. Some arms poison an error a *callee* raised
    /// after that callee had already emitted (an sret return, a call lowering, an
    /// indexed access), so the body can hold a partial sequence; and the
    /// *enclosing* helpers still run their tails, so
    /// [`Self::lower_named_binding_init`] still emits its `LocalSet` and a loop
    /// lowering still closes its block.
    ///
    /// Both leave the body operand-stack-inconsistent, which is harmless and
    /// deliberately not guarded against a second time: `wasm_encoder::Function`
    /// does not validate, and the early `Err` return sits ahead of both the
    /// epilogue and [`Self::take_completed_function`], so the truncated body is
    /// discarded rather than assembled.
    ///
    /// Reset per function alongside the rest of the per-function state.
    poisoned: Option<CodegenError>,
    /// How the function being compiled hands back its result. Read by the
    /// `return` lowering, which stores through the result pointer for the two
    /// pointer classes, and which refuses a unit expression in a function that
    /// returns a value — a shape the type checker reports as a type mismatch and
    /// which would otherwise emit `return` on an empty stack. Reset per function.
    current_result: ResultClass,
    /// The `(slot, declared type)` of each parameter written `_: T` in the
    /// function being compiled, in declaration order.
    ///
    /// An unnamed parameter takes no `locals_map` entry — nothing can read it, so
    /// no synthetic name is invented for it and A041's one-name-one-local
    /// invariant keeps exactly the names the source wrote. The export prologue
    /// still has to reach it, because the WebAssembly ABI contract is a property
    /// of the slot rather than of the binding, so the slot is recorded here
    /// instead. Reset per function.
    unnamed_params: Vec<(u32, TypeId)>,
}

/// The nested blocks a statement introduces, classified by how a frame-layout
/// pass must combine allocations discovered inside them.
///
/// This is the shape produced by [`Compiler::nested_blocks`] — the single place
/// that knows which statement kinds carry sub-blocks. Every pass that walks a
/// function body (local discovery, frame-slot collection, dynamic-index
/// detection) descends through that classifier, so a newly added block-bearing
/// statement kind is taught to the compiler exactly once and can never be
/// handled by one pass but missed by another. That divergence is the
/// frame-layout corruption hazard behind issue #167: an array seen by the
/// slot-collection pass but not the local-numbering pass (or vice versa)
/// silently mislays the frame.
enum NestedBlocks {
    /// The statement introduces no nested block.
    None,
    /// A single nested block whose allocations accumulate into the enclosing
    /// frame — a bare `{ … }` block or a `loop` body.
    Sequential(BlockId),
    /// The mutually-exclusive arms of an `if`. Because at most one arm executes,
    /// a frame-layout pass may overlay the arms in the same region so that only
    /// the largest arm counts toward the enclosing frame; a local-numbering
    /// pass, by contrast, still gives every arm distinct WASM locals.
    Alternatives {
        then_block: BlockId,
        else_block: Option<BlockId>,
    },
}

/// Everything [`Compiler::compute_frame_layout`] needs to know about the
/// function whose frame it is laying out.
///
/// The fields travel together through the layout pass and the per-parameter
/// decisions it takes, so they are bundled rather than passed as a widening
/// positional argument list.
struct FrameLayoutInput<'a> {
    arena: &'a AstArena,
    /// The function's body block: the layout pass both collects the body's own
    /// compound bindings from it and scans it for the facts that decide whether
    /// a parameter needs a slot.
    block_id: BlockId,
    ctx: &'a TypedContext,
    /// WASM local index reserved for `__frame_ptr`.
    frame_ptr_local_idx: u32,
    /// The function's declared parameters, in order and *including* the `self`
    /// receiver as an `ArgKind::SelfRef`. The receiver's presence here is what
    /// gives it a frame slot when it is not by reference, so a caller that
    /// stripped it would silently drop the receiver's entry copy.
    args: &'a [ArgData],
    /// `Some("TypeName")` when laying out a method body, so an
    /// `ArgKind::SelfRef` needing its own copy can resolve the struct layout.
    method_struct_name: Option<&'a str>,
    /// Module path of the file the function is defined in, used to resolve type
    /// names against their defining file.
    module_path: &'a [String],
    /// Which `external fn` a bare callee name in this body denotes, and whether
    /// that declaration registered an import.
    extern_scope: ExternCallScope<'a>,
}

/// The point in the program a bare callee name is being resolved from, paired
/// with the import registration [`Compiler::register_imports`] produced.
///
/// An `external fn`'s identity is its declaration, and the only thing that
/// picks a declaration out of a bare name is where the name is written: the
/// declaring file, and the `spec` block within it. Two passes ask the same
/// question of that scope — [`Compiler::lower_function_call`], which emits the
/// call, and [`Compiler::param_extern_reach`], which decides whether a compound
/// parameter may be passed by reference. They must answer identically: a gate
/// narrower than emission drops an entry copy and lets a foreign store land in
/// the caller's memory. Routing both through one scope and one
/// [`ExternCallScope::import_decl`] makes that agreement structural rather than
/// a coincidence between two separate walks.
#[derive(Clone, Copy)]
struct ExternCallScope<'a> {
    index: &'a ExternIndex,
    /// Module path of the file the point of use sits in.
    module_path: &'a [String],
    /// The `spec` block the point of use sits in, `None` at a file's top level.
    spec: Option<&'a str>,
    imports: &'a FxHashMap<DefId, u32>,
}

/// What the `external fn` declarations a compound parameter reaches say
/// about writing through it.
///
/// The strongest outcome wins: [`Compiler::param_extern_reach`] reports
/// `MayWrite` as soon as one call site produces it, however many read-only
/// calls sit beside it.
///
/// A compound `external fn` parameter is lowered to a raw `i32` pointer and
/// the call site passes the argument's address through unchanged, while a
/// linked external shares the program's single linear memory. A foreign body
/// can therefore store through that pointer, and a parameter passed by
/// reference would have those stores land in the *caller's* memory. What
/// separates the two outcomes is the declaration: `mut` on an `external fn`
/// parameter declares that the foreign body may store through the address it
/// denotes, and the linker admits a merged body only against that
/// declaration.
///
/// The classification is whole-declaration rather than per-argument-position
/// on purpose. What the link proves is which declared parameter a store's
/// *address derives from*, as an affine form — never which bytes the store
/// reaches. A body admitted for `writer(mut a, b)` may store at `a + 8`,
/// outside `a`'s region entirely, so a position-wise rule would hand `b`'s
/// caller storage to a body free to land in it. Only the empty write set
/// closes without a containment premise: a declaration marking nothing `mut`
/// links only if the merged body records no store outside its own stack
/// frames, and those lie below the stack pointer the caller calls with, where
/// nothing it elided a copy of can be. Lifting this to the mixed declaration
/// needs a containment analysis the linker does not have (#420).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ExternReach {
    /// No call to a bound `external fn` takes an argument rooted at the
    /// parameter.
    None,
    /// Every such call names a declaration that marks no parameter `mut`.
    ReadOnly,
    /// Some such call names a declaration that marks a parameter `mut`.
    MayWrite,
}

impl ExternCallScope<'_> {
    /// The `external fn` declaration a call to `callee_name` reaches here, or
    /// `None` when the name is not a bound `external fn` at this point — either
    /// because no declaration of that name is in scope, or because the one that
    /// is has no binding `use … from` clause and so registered no import.
    ///
    /// The declaration, not the import index, is what carries the contract a
    /// caller is compiled against: its `mut` markers are the write set the
    /// linker holds the merged body to. A consumer that needs to read them
    /// resolves through here so that it reads the very declaration whose
    /// signature was lowered into that contract.
    ///
    /// Two declarations in different files may bind the same `(module, field)`
    /// and fold onto one import, in which case the linker performs one check
    /// while this resolves each caller against its own declaration. That is safe
    /// only because external resolution rejects two such declarations whose
    /// `mut` markers disagree; without it a file declaring nothing `mut` would
    /// elide copies against a contract only the other file satisfied.
    fn import_decl(&self, callee_name: &str) -> Option<DefId> {
        let decl = self
            .index
            .lookup(self.module_path, self.spec, callee_name)?;
        self.imports.contains_key(&decl).then_some(decl)
    }

    /// The WASM import index a call to `callee_name` lowers to here, or `None`
    /// under exactly the conditions [`Self::import_decl`] returns `None`.
    ///
    /// Defined in terms of [`Self::import_decl`] rather than repeating the
    /// lookup: emission asks this question and the by-reference gate asks the
    /// other one, and a scope in which only one of them recognizes a call is a
    /// dropped entry copy.
    fn import_target(&self, callee_name: &str) -> Option<u32> {
        let decl = self.import_decl(callee_name)?;
        self.imports.get(&decl).copied()
    }

    /// Whether the program registered any import at all. A program with none
    /// has nothing for a call to reach, so scans that only look for extern
    /// calls can skip their body walk outright.
    fn has_imports(&self) -> bool {
        !self.imports.is_empty()
    }
}

impl Compiler {
    /// Creates a new compiler instance for building a WASM module.
    pub(crate) fn new(module_name: &str) -> Self {
        Self {
            types: Vec::new(),
            functions: Vec::new(),
            exports: Vec::new(),
            export_signatures: Vec::new(),
            bodies: Vec::new(),
            func_names: Vec::new(),
            local_names: Vec::new(),
            func_idx: 0,
            has_main: false,
            module_name: module_name.to_string(),
            func_name_to_idx: FxHashMap::default(),
            imports: Vec::new(),
            extern_import_idx: FxHashMap::default(),
            has_memory: false,
            func_array_returns: FxHashMap::default(),
            func_struct_returns: FxHashMap::default(),
            func_wide_returns: FxHashSet::default(),
            current_fn_key: None,
            current_spec: None,
            current_module_path: Vec::new(),
            current_choices: None,
            choice_suffix_base: 0,
            nondet_block_opcodes: 0,
            uzumaki_draw_opcodes: 0,
            func: None,
            locals_map: FxHashMap::default(),
            frame_layout: None,
            loop_ctx: LoopContext::default(),
            parent_blocks_stack: Vec::new(),
            init_zero_elision: false,
            spec_func_indices_by_spec: FxHashMap::default(),
            frame_sizes: FxHashMap::default(),
            guarded_functions: FxHashSet::default(),
            guarded_func_indices: Vec::new(),
            emit_bounds_checks: false,
            bounds_check_scratch_local: None,
            proven_in_bounds: FxHashSet::default(),
            elided_bounds_func_indices: Vec::new(),
            narrow_div_scratch_local: None,
            default_arith_mode: ArithMode::DEFAULT,
            arith_mode: Vec::new(),
            overflow_guard_pool: GuardScratchPool::default(),
            wide_scratch: None,
            wide_routines: WideRoutines::default(),
            compound_params: FxHashSet::default(),
            local_declarations: Vec::new(),
            emit_features: EmitFeatures::default(),
            memory_layout: MemoryLayout::default(),
            static_data: Vec::new(),
            region_emit: RegionEmit::new(0, EmitFeatures::default()),
            poisoned: None,
            current_result: ResultClass::None,
            unnamed_params: Vec::new(),
        }
    }

    /// Records the refusal of `**`, written at `location`, at any width.
    ///
    /// There is no WebAssembly instruction for exponentiation and no expansion
    /// of one either, so this operator has never had a lowering. The type
    /// checker refuses every use of it (`PowOperatorNotSupported`) with a
    /// source location, so this is a backstop.
    fn refuse_pow_operator(&mut self, location: Location) {
        cov_mark::hit!(wasm_codegen_pow_operator_rejected);
        self.poison(CodegenError::UnsupportedConstruct {
            construct: "the `**` operator".to_string(),
            rule: "the type checker",
            location: Some(location),
        });
    }

    /// The scratch the function's 128-bit sequences write.
    ///
    /// # Panics
    ///
    /// When the function reserved none, which means the reservation scan and
    /// the emitter disagree about whether the body lowers a 128-bit value.
    fn wide_scratch(&self) -> WideScratch {
        self.wide_scratch.expect(
            "a 128-bit sequence is emitted only in a body the reservation scan saw lower a \
             128-bit value",
        )
    }

    /// `[addr, value] -> []`: stores a scalar of `kind` at `addr`, in one
    /// instruction or, for a 128-bit integer, word by word.
    fn emit_scalar_store(&mut self, kind: &TypeInfoKind) {
        match ScalarRepr::of(kind) {
            ScalarRepr::I32 | ScalarRepr::I64 => {
                self.func().instruction(&memory::store_instruction(kind));
            }
            ScalarRepr::Wide => {
                let scratch = self.wide_scratch();
                wide::emit_store(self.func(), scratch);
            }
        }
    }

    /// `[addr] -> [value]`: loads a scalar of `kind` from `addr`, in one
    /// instruction or, for a 128-bit integer, word by word.
    fn emit_scalar_load(&mut self, kind: &TypeInfoKind) {
        match ScalarRepr::of(kind) {
            ScalarRepr::I32 | ScalarRepr::I64 => {
                self.func().instruction(&memory::load_instruction(kind));
            }
            ScalarRepr::Wide => {
                let scratch = self.wide_scratch();
                wide::emit_load(self.func(), scratch);
            }
        }
    }

    /// `[value] -> []`: discards a value of `kind`, which is one operand-stack
    /// entry or, for a 128-bit integer, two; a unit value is none.
    fn emit_drop(&mut self, kind: &TypeInfoKind) {
        if matches!(kind, TypeInfoKind::Unit) {
            return;
        }
        match ScalarRepr::of(kind) {
            ScalarRepr::I32 | ScalarRepr::I64 => {
                self.func().instruction(&Instruction::Drop);
            }
            ScalarRepr::Wide => {
                self.func().instruction(&Instruction::Drop);
                self.func().instruction(&Instruction::Drop);
            }
        }
    }

    /// `[value] -> []`: writes a value into the binding `slot`.
    fn emit_local_set(&mut self, slot: LocalSlot) {
        match slot {
            LocalSlot::One(index, _) => {
                self.func().instruction(&Instruction::LocalSet(index));
            }
            LocalSlot::Wide { lo, hi } => {
                self.func().instruction(&Instruction::LocalSet(hi));
                self.func().instruction(&Instruction::LocalSet(lo));
            }
        }
    }

    /// `[] -> [value]`: reads the binding `slot`.
    fn emit_local_get(&mut self, slot: LocalSlot) {
        match slot {
            LocalSlot::One(index, _) => {
                self.func().instruction(&Instruction::LocalGet(index));
            }
            LocalSlot::Wide { lo, hi } => {
                self.func().instruction(&Instruction::LocalGet(lo));
                self.func().instruction(&Instruction::LocalGet(hi));
            }
        }
    }

    /// Records a refusal raised where the lowering recursion cannot return one.
    ///
    /// The first error wins: once set, every lowering entry point returns without
    /// emitting, so a later arm reporting a consequence of the first refusal
    /// cannot displace the cause. See [`Self::poisoned`] for the invariant that
    /// makes continuing safe.
    fn poison(&mut self, error: CodegenError) {
        let _ = self.poisoned.get_or_insert(error);
    }

    /// The arithmetic mode in force at the point being lowered: the innermost
    /// enclosing `checked(…)`/`wrapping(…)`, or [`Self::default_arith_mode`]
    /// outside every annotation.
    ///
    /// Only `+`, `-`, `*`, unary `-` and an `as` conversion that can lose a
    /// value, written in the source, ask for it. Division, remainder, the
    /// shifts and the bitwise operators are never governed by an annotation,
    /// and neither is any of the frame, offset and index arithmetic this
    /// compiler generates for itself.
    fn effective_arith_mode(&self) -> ArithMode {
        self.arith_mode.last().copied().unwrap_or(self.default_arith_mode)
    }

    /// The arithmetic mode in force *inside* `expr_id`, given the mode
    /// `incoming` in force at it.
    ///
    /// The whole rule of the annotation in one place: a `checked(…)` /
    /// `wrapping(…)` node replaces the mode for its own subtree and every other
    /// node inherits, so the innermost annotation wins. Lowering applies it by
    /// pushing the answer onto [`Self::arith_mode`]; the pre-body scratch scan
    /// applies it by carrying the answer down its own descent. The two have to
    /// reach the same verdict about every operator — one decides what scratch
    /// exists and the other decides what reads it — so both ask here rather than
    /// each restating the rule.
    fn mode_at(arena: &AstArena, expr_id: ExprId, incoming: ArithMode) -> ArithMode {
        Self::mode_set_by(arena, expr_id).unwrap_or(incoming)
    }

    /// The mode `expr_id` puts in force inside itself, or `None` when it is not
    /// an annotation and the mode in force at it carries through unchanged.
    ///
    /// The one place a node is matched against the annotation form. Two
    /// questions are asked of it — what mode governs an operator, and whether an
    /// author wrote that mode or the module's default supplied it — and a
    /// diagnostic that answered the second from a match of its own could come to
    /// call an operator unmarked that is written `checked(...)`.
    fn mode_set_by(arena: &AstArena, expr_id: ExprId) -> Option<ArithMode> {
        match &arena[expr_id].kind {
            Expr::ArithMode { mode, .. } => Some(*mode),
            _ => None,
        }
    }

    /// Every function whose body carries an overflow guard, by registered key,
    /// in a deterministic order.
    ///
    /// Read before the module is finished, because finishing consumes the
    /// compiler.
    pub(crate) fn guarded_functions(&self) -> Vec<FnKey> {
        let mut keys: Vec<FnKey> = self.guarded_functions.iter().cloned().collect();
        keys.sort_unstable_by_key(ToString::to_string);
        keys
    }

    /// The source-level signature of every exported function, in the order of
    /// the function exports in the export section. That is not the order of the
    /// export section itself, which also carries `memory` and
    /// `__stack_pointer` for a module with memory; those are appended at
    /// assembly and never enter the `exports` list.
    ///
    /// Read out before [`Self::finish_and_take`] consumes the compiler, the way
    /// [`Self::guarded_functions`] is, so the descriptor travels to the output
    /// without the assembly of the module knowing about it.
    ///
    /// # An export with no entry is a compiler bug, not a shape
    ///
    /// [`Self::export_signature`] declines fail-closed when a parameter or
    /// return has no source-type description, and every export is registered by
    /// the same code that records the descriptor, so the two counts agree for
    /// every input the compiler accepts today. They are nevertheless produced by
    /// two walks over two different representations — the descriptor over
    /// [`TypeInfoKind`], the value types over [`TypeNode`] — whose acceptance
    /// sets nothing but this check ties together. A nominal form taught to one
    /// walk and not the other would otherwise emit an export the descriptor is
    /// silent about, code generation would return `Ok`, and the first thing to
    /// notice would be a consumer refusing a module the compiler was happy to
    /// build. Trip here instead, where the divergence is.
    pub(crate) fn export_signatures(&self) -> Vec<ExportSignature> {
        debug_assert_eq!(
            self.export_signatures.len(),
            self.exports
                .iter()
                .filter(|(_, kind, _)| matches!(kind, ExportKind::Func))
                .count(),
            "every exported function must have a source-type descriptor; a \
             missing one means the descriptor walk and the value-type walk \
             disagree about which types an export may carry"
        );
        self.export_signatures.clone()
    }

    /// The arithmetic mode this module's unannotated operators are compiled at.
    ///
    /// The specification-translation pass reads it so its diagnostics describe
    /// the arithmetic the emitted module actually has, rather than the one the
    /// language ships by default — the two differ only under the test-only
    /// override below, and a diagnostic that ignored it would name a guard the
    /// bytes do not carry.
    pub(crate) fn default_arith_mode(&self) -> ArithMode {
        self.default_arith_mode
    }

    /// Compiles the rest of this module as though the language's default
    /// arithmetic mode were `mode`.
    ///
    /// Test-only, and gated so no production path can reach it: the default is a
    /// property of the language rather than of a build, and a caller able to set
    /// it would make one source compile to two different programs. What it buys
    /// a test is the ability to observe an unannotated operator under the
    /// polarity the language does not currently ship.
    #[cfg(test)]
    pub(crate) fn set_default_arith_mode(&mut self, mode: ArithMode) {
        self.default_arith_mode = mode;
    }

    /// Attaches `location` to a refusal that was raised against a type rather
    /// than a node, leaving one that already carries a position alone.
    ///
    /// The layout and signature helpers are handed a type and have no source
    /// position to report, but their callers usually do — a parameter knows where
    /// it was written. Filling it in at the call site is what makes
    /// `pub fn f(s: string)` report a line and column instead of a bare sentence.
    fn at(error: CodegenError, location: Location) -> CodegenError {
        match error {
            CodegenError::UnsupportedConstruct {
                construct,
                rule,
                location: None,
            } => CodegenError::UnsupportedConstruct {
                construct,
                rule,
                location: Some(location),
            },
            other => other,
        }
    }

    /// Permits the post-MVP instruction families in `features` for every function
    /// this compiler emits.
    ///
    /// [`crate::codegen`] sets what the build requested; [`Self::new`] call sites
    /// keep the default, so their emitted bytes stay within WebAssembly 1.0.
    pub(crate) fn set_emit_features(&mut self, features: EmitFeatures) {
        self.emit_features = features;
    }

    /// Lays out linear memory as `layout` describes for every function this
    /// compiler emits.
    ///
    /// [`crate::codegen`] sets what the build requested, after validating it;
    /// [`Self::new`] call sites keep the default, so their emitted bytes stay
    /// those of a single all-stack page.
    pub(crate) fn set_memory_layout(&mut self, layout: MemoryLayout) {
        self.memory_layout = layout;
    }

    /// Sets the static data region's bytes, which the module writes into its
    /// memory at [`MemoryLayout::data_base`] with one active data segment. A
    /// non-empty region needs a memory to live in whether or not any function
    /// has a frame, so it declares one.
    pub(crate) fn set_static_data(&mut self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.has_memory = true;
        }
        self.static_data = bytes;
    }

    /// Enables or disables runtime array bounds-check emission.
    ///
    /// [`crate::codegen`] enables it for every build it drives, at every target
    /// — Compile and Proof, Debug and Release alike, and nothing on the emission
    /// path reads a target. A dynamic out-of-range access therefore traps
    /// cleanly instead of corrupting adjacent frame slots, and the artifact a
    /// proof is written about is byte-for-byte the artifact that ships. A build
    /// that chose `BoundsChecks::OmitProven` names the accesses analysis proved
    /// in bounds, which then carry no guard ([`Self::set_proven_in_bounds`]);
    /// this flag does not change that.
    ///
    /// Proof mode used to be the one unguarded build, which made its `.v` weaker
    /// than the deployed module on exactly the property the language exists to
    /// establish: a dynamic `arr[i]` lowered to a bare load or store carrying no
    /// side condition, leaving the emitted `.v` nothing to be *about*. The guard
    /// supplies that trap site, and the obligation forcing `index <u length` is
    /// one the contract already carries — the `HA_app_ok` / `T_app` realization
    /// claim, whose meaning runs through `interp_realized` to `fun_computes`, a
    /// total-correctness judgment no trapping reduction satisfies. The narrow
    /// signed-division overflow guard has always been emitted in both modes; a
    /// bounds guard was the outlier.
    ///
    /// The parameter survives rather than being folded away, but not because
    /// the elision of proven guards flips it. That elision is decided per
    /// *access*, inside [`Self::emit_index_offset`], which stays the single seam
    /// every guarded access passes through (see [`Self::set_proven_in_bounds`]);
    /// a whole-compilation boolean cannot express it, and is still `true` for
    /// every module under it. What keeps the parameter is that [`Compiler`] is
    /// a library type whose in-crate tests exercise both settings — test call
    /// sites of [`Self::new`] keep the default `false`, so their emitted bytes
    /// stay unguarded.
    pub(crate) fn set_emit_bounds_checks(&mut self, enabled: bool) {
        self.emit_bounds_checks = enabled;
    }

    /// Records the array accesses whose guard [`Self::emit_index_offset`]
    /// omits: the ones analysis proved in bounds, in a build that chose
    /// `BoundsChecks::OmitProven`, and none in any other.
    ///
    /// The guard of such an access is dead: analysis rule A056 bounded its
    /// index within `0..length` on every run that reaches it, from the code the
    /// program itself contains, and a program with any dynamic access it could
    /// not bound does not compile. What omitting it trades is the fallback — an
    /// analysis bug would no longer trap there — which is why omission is a
    /// policy the build opts into rather than a consequence of holding a
    /// proof, and why the set is only ever read positively: an access absent
    /// from it keeps its guard, so a build that skipped analysis, a body
    /// analysis does not examine (a `forall` body in a proof build), and an
    /// access A056 accepts only because no run reaches it are all still
    /// guarded.
    ///
    /// The decision reads the source and this set and nothing else — never the
    /// mode or the target — so a Proof build and a Compile build of one
    /// program under one policy still agree byte for byte, and a proof is
    /// still written about the artifact that ships.
    pub(crate) fn set_proven_in_bounds(&mut self, proven_in_bounds: FxHashSet<ExprId>) {
        self.proven_in_bounds = proven_in_bounds;
    }

    /// Whether the guard of the array access `access` is omitted because
    /// analysis proved its index in bounds.
    ///
    /// The one place the proven set is read: guard emission in
    /// [`Self::emit_index_offset`] and the scratch reservation in
    /// [`Self::body_has_guarded_array_index`] both ask it, so no guard can
    /// be emitted in a body that reserved no scratch for it.
    fn guard_elided(&self, access: ExprId) -> bool {
        self.proven_in_bounds.contains(&access)
    }

    /// Records a single WASM function index as belonging to `spec_name`.
    pub(crate) fn record_spec_index(&mut self, spec_name: &str, idx: u32) {
        self.spec_func_indices_by_spec
            .entry(spec_name.to_string())
            .or_default()
            .push(idx);
    }

    /// Ensures `spec_name` has an entry in `spec_func_indices_by_spec`,
    /// inserting an empty index list if absent. Called for every visited
    /// `spec` block in proof mode so user-authored `spec MySpec { }` (with
    /// zero inner emittable defs) still produces a per-spec `.v` definition
    /// and theorem downstream.
    pub(crate) fn ensure_spec_registered(&mut self, spec_name: &str) {
        self.spec_func_indices_by_spec
            .entry(spec_name.to_string())
            .or_default();
    }

    /// Borrows the recorded `(spec_name -> [func_idx])` map so a caller can
    /// validate it before [`Self::finish_and_take`] consumes the compiler and
    /// emits the `inference.spec_funcs` section.
    pub(crate) fn spec_func_indices(&self) -> &FxHashMap<String, Vec<u32>> {
        &self.spec_func_indices_by_spec
    }

    fn func(&mut self) -> &mut Function {
        self.func
            .as_mut()
            .expect("func() called outside function compilation")
    }

    /// The function body under construction together with its scratch-local
    /// allocator.
    ///
    /// The memory lowering helpers need both, and taking them through one
    /// accessor keeps the split borrow of the two `Compiler` fields at a single
    /// place instead of at every call site.
    fn func_and_region(&mut self) -> (&mut Function, &mut RegionEmit) {
        let func = self
            .func
            .as_mut()
            .expect("func_and_region() called outside function compilation");
        (func, &mut self.region_emit)
    }

    /// Finishes the function under construction, prefixing the body with the
    /// complete local declarations.
    ///
    /// The body was emitted into a `Function` carrying an empty locals vector so
    /// that the fill and copy lowerings could allocate scratch locals as they
    /// went. Rebuilding the function with the named declarations plus one entry
    /// per allocated scratch slot, then replaying the raw body past its
    /// (one-byte, empty) locals vector, yields the encoding those emitters
    /// assumed. A function that allocated no scratch is byte-identical to one
    /// built with the declarations up front.
    fn take_completed_function(&mut self) -> Function {
        let body = self
            .func
            .take()
            .expect("func must be Some after compilation")
            .into_raw_body();
        assert_eq!(
            body.first(),
            Some(&0x00),
            "function body must start with the empty locals vector it was created with"
        );

        let mut declarations = std::mem::take(&mut self.local_declarations);
        declarations.extend(self.region_emit.declarations());
        let mut completed = Function::new(declarations);
        completed.raw(body[1..].iter().copied());
        completed
    }

    /// Returns the WASM function index that the first method will occupy,
    /// given the number of top-level functions that precede it.
    pub(crate) fn func_idx_after_toplevel(&self, toplevel_count: u32) -> u32 {
        self.func_idx + toplevel_count
    }

    /// Returns the number of registered function/method name-to-index mappings.
    ///
    /// Used by traversal code to verify Stage 1 registration produced the expected
    /// number of entries before any body compilation begins.
    pub(crate) fn registered_function_count(&self) -> usize {
        self.func_name_to_idx.len()
    }

    /// Every key this module assigned a function index to.
    ///
    /// Test-facing, and the reason it exists is that this map is not the only
    /// registry of the module's own functions: the specification pass builds a
    /// second one, from the same buckets, to decide which calls it can follow.
    /// The two are built by different code from different inputs and are only
    /// useful while they agree, so one test compares them.
    #[cfg(test)]
    pub(crate) fn registered_function_keys(&self) -> Vec<FnKey> {
        self.func_name_to_idx.keys().cloned().collect()
    }

    /// Registers the result-pointer metadata of a function whose result travels
    /// through a hidden leading pointer parameter.
    ///
    /// If the return type is an array, inserts into `func_array_returns`.
    /// If the return type is a custom (struct), computes the field layout and inserts
    /// into `func_struct_returns`. A 128-bit integer return joins
    /// `func_wide_returns`, and every other return type does nothing.
    fn register_pointer_return(
        &mut self,
        key: FnKey,
        return_ty_id: TypeId,
        arena: &AstArena,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<(), CodegenError> {
        let return_type_info = TypeInfo::from_type_id(arena, return_ty_id);
        match &return_type_info.kind {
            TypeInfoKind::Array(elem_type, length) => {
                let elem_sz = type_byte_size(&elem_type.kind, ctx, module_path)?;
                self.func_array_returns.insert(
                    key,
                    ArrayReturnInfo {
                        elem_kind: elem_type.kind.clone(),
                        elem_size: elem_sz,
                        length: *length,
                    },
                );
            }
            TypeInfoKind::Custom(custom_name) => {
                if let Some(struct_info) = ctx.lookup_struct_in(custom_name, module_path) {
                    let (total_size, field_slots) =
                        compute_struct_field_layout(&struct_info, ctx, module_path)?;
                    self.func_struct_returns.insert(
                        key,
                        StructReturnInfo {
                            total_size,
                            field_slots,
                            struct_name: custom_name.clone(),
                        },
                    );
                }
            }
            // A `::`-qualified return type names a cross-file struct by its path
            // rather than a bare name. Resolving it here recovers the same
            // `StructInfo` a bare return would, so a function returning a qualified
            // struct uses the sret convention instead of falling through to the
            // non-sret path (which would panic on the returned struct literal).
            TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => {
                let segments: Vec<String> = path.split("::").map(ToString::to_string).collect();
                if let Some(struct_info) =
                    ctx.lookup_struct_by_qualified_path(&segments, module_path)
                {
                    let (total_size, field_slots) =
                        compute_struct_field_layout(&struct_info, ctx, module_path)?;
                    self.func_struct_returns.insert(
                        key,
                        StructReturnInfo {
                            total_size,
                            field_slots,
                            struct_name: struct_info.name,
                        },
                    );
                }
            }
            // A 128-bit result is two words and WebAssembly 1.0 returns at
            // most one value, so the callee stores both through a hidden
            // result pointer, in the parameter slot a compound result uses.
            TypeInfoKind::Number(NumberType::I128 | NumberType::U128) => {
                self.func_wide_returns.insert(key);
            }
            _ => {}
        }
        Ok(())
    }

    /// How the function registered as `key`, declaring the return type
    /// `returns`, hands back its result.
    ///
    /// The two pointer classes are read from the registration its callers read
    /// too, so a callee and its callers cannot disagree about whether a hidden
    /// pointer comes first; every other result is the declared type's own
    /// value list.
    fn result_class(
        &self,
        key: &FnKey,
        returns: Option<TypeId>,
        arena: &AstArena,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<ResultClass, CodegenError> {
        if self.func_array_returns.contains_key(key) || self.func_struct_returns.contains_key(key) {
            return Ok(ResultClass::CompoundSret);
        }
        if self.func_wide_returns.contains(key) {
            return Ok(ResultClass::WideSret);
        }
        let Some(ty_id) = returns else {
            return Ok(ResultClass::None);
        };
        let class = match Self::wasm_values_from_type_id(arena, ty_id, ctx, module_path)? {
            WasmValues::Empty => ResultClass::None,
            WasmValues::One(val_type) => ResultClass::One(val_type),
            WasmValues::Wide => unreachable!(
                "`{key}` returns a 128-bit integer but was not registered as returning one \
                 through a result pointer; registration and body compilation key the function \
                 differently"
            ),
        };
        Ok(class)
    }

    /// Registers a function import for every `external fn` reachable from the
    /// program, assigning each WASM function index `0..N` ahead of all local
    /// functions.
    ///
    /// For each extern this:
    /// 1. lowers its declared signature to a WASM `(params, results)` type and
    ///    dedups it into [`Self::types`] (identical signatures share one entry).
    ///    A struct or enum named in that signature is resolved from the file the
    ///    declaration is written in — the name is spelled in that file's scope,
    ///    and a type only that file can see would not resolve from the entry
    ///    file's;
    /// 2. interns an [`ImportEntry`] carrying the logical module / export field
    ///    from the declaration's provenance
    ///    ([`TypedContext::extern_origin_by_decl`]), sharing one import with any
    ///    declaration that already named the same foreign function;
    /// 3. maps the *declaration* to its import function index, so call lowering
    ///    can emit `call <import_idx>` for the calls that can name it.
    ///
    /// Externs without provenance (a bare `external fn` with no binding `use`) are
    /// skipped: they cannot be emitted as a well-formed two-level import, and
    /// analysis rule A024 already gates *calling* an unlinked extern. Returns the
    /// number of imports registered, which is the base index for local functions.
    ///
    /// Must run before [`Self::build_func_name_to_idx`] so local indices follow
    /// the imports.
    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn register_imports(
        &mut self,
        arena: &AstArena,
        externs: &[crate::EmittableExtern],
        ctx: &TypedContext,
    ) -> Result<u32, CodegenError> {
        for entry in externs {
            let Def::ExternFunction { args, returns, .. } = &arena[entry.def_id].kind else {
                continue;
            };
            // Resolve provenance by the declaring `DefId`, not by name. Two
            // same-named externs can coexist (a bound top-level `f` and an
            // unbound spec-inner `f`); a name-keyed lookup cannot tell them apart
            // and would bind the unbound declaration to the bound one's origin,
            // registering a spurious/duplicate import. The decl-keyed query
            // returns `None` for the unbound one, so it is correctly skipped.
            let Some(origin) = ctx.extern_origin_by_decl(entry.def_id) else {
                continue;
            };

            let params = Self::import_param_types(arena, args, ctx, &entry.module_path)?;
            let results = match returns {
                Some(ty_id) => {
                    Self::refuse_wide_integer_in_extern(arena, *ty_id, ctx, &entry.module_path)?;
                    Self::wasm_values_from_type_id(arena, *ty_id, ctx, &entry.module_path)?
                        .val_types()
                }
                None => Vec::new(),
            };
            let type_idx = self.intern_type(params, results);

            let import_idx = self.intern_import(ImportEntry {
                module: origin.logical_module,
                field: origin.export_field,
                type_idx,
            });
            self.extern_import_idx.insert(entry.def_id, import_idx);
        }

        Ok(self.imports.len() as u32)
    }

    /// Interns `entry` into [`Self::imports`], returning the WASM function index
    /// it occupies.
    ///
    /// Declarations that bind the same `(module, field)` at the same signature
    /// name one foreign function, so they share one import. Emitting a second
    /// import of an identical pair would give that one function two function
    /// indices, obliging a host or a linker to satisfy it twice.
    #[allow(clippy::cast_possible_truncation)]
    fn intern_import(&mut self, entry: ImportEntry) -> u32 {
        if let Some(existing) = self.imports.iter().position(|e| *e == entry) {
            return existing as u32;
        }
        let idx = self.imports.len() as u32;
        self.imports.push(entry);
        idx
    }

    /// Lowers an extern's declared parameter types to WASM value types. An
    /// ignored parameter (`external fn f(_: i32)`) still occupies an ABI slot:
    /// the call site pushes the argument and the real `.wasm` export declares
    /// that parameter, so it is lowered as a real param just like a named or
    /// type-only one. This keeps the import signature in lock-step with the
    /// validator's `lower_extern_signature`. A `()` parameter cannot reach
    /// this point: the validator rejects it (`LowerSignatureError::UnitParameter`)
    /// earlier in the pipeline. `module_path` is the declaring file's, which is
    /// the scope every named type in the signature is written in.
    fn import_param_types(
        arena: &AstArena,
        args: &[ArgData],
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<Vec<ValType>, CodegenError> {
        let mut params = Vec::with_capacity(args.len());
        for arg in args {
            let ty = match &arg.kind {
                ArgKind::Named { ty, .. }
                | ArgKind::TypeOnly(ty)
                | ArgKind::Ignored { ty } => *ty,
                // The type-checker now rejects `self` on an extern, so this is
                // unreachable from valid source; drop it to match codegen, which
                // emits no receiver param for an import.
                ArgKind::SelfRef { .. } => continue,
            };
            Self::refuse_wide_integer_in_extern(arena, ty, ctx, module_path)?;
            params.extend(Self::wasm_values_from_type_id(arena, ty, ctx, module_path)?.val_types());
        }
        Ok(params)
    }

    /// Refuses an `external fn` parameter or result of type `ty_id` that holds
    /// a 128-bit integer: as itself, as an array element at any depth, or as a
    /// field of a struct passed by address.
    ///
    /// Such a value would cross as two `i64` words, or be read from memory by
    /// a foreign body under a layout nobody has agreed with it on, and the
    /// declaration has no way to state either. The refusal is positioned at
    /// the array's innermost element, which is where the 128-bit type is
    /// written in that case, and at the type itself otherwise.
    fn refuse_wide_integer_in_extern(
        arena: &AstArena,
        ty_id: TypeId,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<(), CodegenError> {
        let element = Self::innermost_array_element(arena, ty_id);
        let kind = TypeInfo::from_type_id(arena, element).kind;
        match Self::wide_integer_held_by(&kind, ctx, module_path, &mut FxHashSet::default()) {
            Some(number) => {
                cov_mark::hit!(wasm_codegen_wide_extern_signature_rejected);
                Err(CodegenError::WideIntegerNotLowered {
                    ty: number.as_str(),
                    site: WideIntegerSite::ExternSignature,
                    location: arena[element].location,
                })
            }
            None => Ok(()),
        }
    }

    /// The 128-bit integer type a value of `kind` holds — as itself, as an
    /// array element at any depth, or as a field, at any depth, of a struct
    /// `ctx` resolves — or `None` when it holds none.
    ///
    /// `visited` holds the structs already entered, by their defining file and
    /// name, so a layout cycle the type checker let through ends the walk
    /// instead of recursing forever.
    fn wide_integer_held_by(
        kind: &TypeInfoKind,
        ctx: &TypedContext,
        module_path: &[String],
        visited: &mut FxHashSet<String>,
    ) -> Option<NumberType> {
        match kind {
            TypeInfoKind::Number(number) => {
                (ScalarRepr::of_number(*number) == ScalarRepr::Wide).then_some(*number)
            }
            TypeInfoKind::Array(element, _) => {
                Self::wide_integer_held_by(&element.kind, ctx, module_path, visited)
            }
            TypeInfoKind::Struct(_, _)
            | TypeInfoKind::Custom(_)
            | TypeInfoKind::Qualified(_)
            | TypeInfoKind::QualifiedName(_) => {
                let (info, defining_path) =
                    memory::resolve_struct_with_defining_path(kind, ctx, module_path)?;
                if !visited.insert(format!("{}::{}", defining_path.join("::"), info.name)) {
                    return None;
                }
                info.fields.iter().find_map(|field| {
                    Self::wide_integer_held_by(&field.type_info.kind, ctx, &defining_path, visited)
                })
            }
            TypeInfoKind::Unit
            | TypeInfoKind::Bool
            | TypeInfoKind::String
            | TypeInfoKind::Generic(_)
            | TypeInfoKind::Function(_)
            | TypeInfoKind::Enum(_, _)
            | TypeInfoKind::Spec(_) => None,
        }
    }

    /// Returns the index of `(params, results)` in [`Self::types`], appending a
    /// new entry only when no identical signature is already present. Used so an
    /// import and a local function (or two imports) with the same signature share
    /// one type entry.
    fn intern_type(&mut self, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        if let Some(idx) = self
            .types
            .iter()
            .position(|(p, r)| p == &params && r == &results)
        {
            #[allow(clippy::cast_possible_truncation)]
            return idx as u32;
        }
        #[allow(clippy::cast_possible_truncation)]
        let idx = self.types.len() as u32;
        self.types.push((params, results));
        idx
    }

    /// Sets the WASM function index at which body compilation begins. Imports
    /// occupy `0..base`, so the first locally defined function body is index
    /// `base`. Called once after [`Self::register_imports`], before any body is
    /// compiled.
    pub(crate) fn set_local_func_base(&mut self, base: u32) {
        self.func_idx = base;
    }

    /// Records the routines the module's bodies call and places them at
    /// consecutive function indices from `first_index`, which follows every
    /// function derived from the source. Called once, before any body is
    /// compiled, so a call site can name its routine's index.
    pub(crate) fn place_wide_routines(&mut self, mut routines: WideRoutines, first_index: u32) {
        routines.place_at(first_index);
        self.wide_routines = routines;
    }

    /// Appends the routines placed by [`Self::place_wide_routines`] to the
    /// module, once every body derived from the source is compiled: their
    /// types, their bodies and their names, nothing else. A routine has no
    /// shadow-stack frame, no export and no source identity, so it appears in
    /// none of the maps keyed by one, and it carries no overflow guard of its
    /// own.
    pub(crate) fn append_wide_routines(&mut self) {
        for routine in self.wide_routines.iter() {
            assert_eq!(
                self.func_idx,
                self.wide_routines.index(routine),
                "`{}` lands at the index registration placed it at",
                routine.name()
            );
            cov_mark::hit!(wasm_codegen_wide_routine_appended);
            #[allow(clippy::cast_possible_truncation)]
            let type_idx = self.types.len() as u32;
            self.types.push((WideRoutine::params(), routine.results()));
            self.functions.push(type_idx);
            self.bodies.push(routine.body());
            self.func_names.push((self.func_idx, routine.name().to_string()));
            self.func_idx += 1;
        }
        if self.wide_routines.count() > 0 {
            // A routine stores through its address parameter.
            self.has_memory = true;
        }
    }

    /// Appends the scalar adapters of `demand` whose symbols are in `applied`,
    /// after every other function of the module: their types, their bodies, and the
    /// names of the functions and of their locals. An adapter has a frame but no
    /// source identity, no export and no obligation of its own, so, as with a
    /// 128-bit routine, the maps keyed by any of those leave it out.
    ///
    /// They come in the order of their callees' indices, and by result word within
    /// one callee, so the module does not depend on the order in which the
    /// specifications ask.
    ///
    /// # Errors
    ///
    /// [`CodegenError::SpecAdapterMismatch`] when an adapter's signature is not the
    /// one the obligations apply it at, and whatever [`spec_adapter::build`]
    /// refuses.
    pub(crate) fn append_spec_adapters(
        &mut self,
        ctx: &TypedContext,
        demand: &AdapterDemand,
        applied: &FxHashSet<String>,
    ) -> Result<(), CodegenError> {
        let arena = ctx.arena();
        let mut needed: Vec<_> = demand
            .applied(applied)
            .map(|(callee, word, request)| {
                let index = *self.func_name_to_idx.get(callee).unwrap_or_else(|| {
                    panic!("`{callee}` is applied by an obligation but was never registered")
                });
                (index, word, callee, request)
            })
            .collect();
        needed.sort_unstable_by_key(|&(index, word, ..)| (index, word));

        for (callee_index, word, callee, request) in needed {
            let Def::Function { returns, .. } = &arena[request.callee_def].kind else {
                unreachable!("an adapter calls a function");
            };
            let mismatch = || CodegenError::SpecAdapterMismatch {
                symbol: request.symbol.clone(),
            };
            let module_path = callee.module_path();
            let class = self.result_class(callee, *returns, arena, ctx, module_path)?;
            if !word.is_of(class) {
                return Err(mismatch());
            }
            let adapter = spec_adapter::build(
                ctx,
                request.callee_def,
                module_path,
                callee_index,
                class,
                word,
                self.memory_layout.stack_size(),
            )?;
            if !request.describes(&adapter.params, &adapter.results) {
                return Err(mismatch());
            }

            cov_mark::hit!(wasm_codegen_spec_adapter_appended);
            #[allow(clippy::cast_possible_truncation)]
            let frame_ptr = adapter.params.len() as u32;
            let mut local_names: Vec<_> = (0..).zip(adapter.param_names).collect();
            local_names.push((frame_ptr, "__frame_ptr".to_string()));
            self.local_names.push((self.func_idx, local_names));
            self.func_names.push((self.func_idx, request.symbol.clone()));
            let type_idx = self.intern_type(adapter.params, adapter.results);
            self.functions.push(type_idx);
            self.bodies.push(adapter.body);
            self.func_idx += 1;
            // The adapter's frame is in linear memory. A specification that has an
            // aggregate to pass has brought the memory already; this says it for
            // the adapter itself.
            self.has_memory = true;
        }
        Ok(())
    }

    /// Builds the function name-to-WASM-index map from the source file's function definitions.
    ///
    /// `base_idx` is the WASM function index assigned to `func_def_ids[0]`. Top-level
    /// functions pass the import count `N` (so locals follow the imports); spec-originated
    /// functions are routed through
    /// [`Self::build_func_name_to_idx_with_spec_names`] instead.
    ///
    /// Must be called before `visit_function_definition` so that forward references
    /// resolve correctly during call lowering.
    pub(crate) fn build_func_name_to_idx(
        &mut self,
        arena: &AstArena,
        funcs: &[crate::EmittableFn],
        ctx: &TypedContext,
        base_idx: u32,
    ) -> Result<(), CodegenError> {
        #[allow(clippy::cast_possible_truncation)]
        for (idx, entry) in funcs.iter().enumerate() {
            let fn_name = arena.def_name(entry.def_id);
            let key = FnKey::free_in(entry.module_path.clone(), fn_name);
            assert!(
                !self.func_name_to_idx.contains_key(&key),
                "Top-level function '{key}' collides with an existing \
                 top-level function. The type-checker should have rejected \
                 the duplicate at the source level."
            );
            self.func_name_to_idx
                .insert(key.clone(), idx as u32 + base_idx);

            if let Def::Function { returns, .. } = &arena[entry.def_id].kind
                && let Some(return_ty_id) = returns
            {
                self.register_pointer_return(
                    key,
                    *return_ty_id,
                    arena,
                    ctx,
                    &entry.module_path,
                )?;
            }
        }
        Ok(())
    }

    /// Variant of [`Self::build_func_name_to_idx`] for spec-inner functions that
    /// carries the per-function spec name. Each `(spec_name, def_id)` entry is
    /// registered under the mangled internal key `"{spec_name}.{fn_name}"`.
    ///
    /// Returns the WASM function index assigned to each entry, parallel to the
    /// input slice. The caller threads these indices into [`Self::record_spec_index`]
    /// so the recorded per-spec list stays in lockstep with registration.
    pub(crate) fn build_func_name_to_idx_with_spec_names(
        &mut self,
        arena: &AstArena,
        spec_funcs: &[crate::EmittableSpecFn],
        ctx: &TypedContext,
        base_idx: u32,
    ) -> Result<Vec<u32>, CodegenError> {
        let mut assigned = Vec::with_capacity(spec_funcs.len());
        #[allow(clippy::cast_possible_truncation)]
        for (idx, entry) in spec_funcs.iter().enumerate() {
            let fn_name = arena.def_name(entry.def_id);
            let key = FnKey::spec_free_folded(&entry.module_path, &entry.spec_name, fn_name);
            assert!(
                !self.func_name_to_idx.contains_key(&key),
                "Spec-inner function '{key}' collides with an \
                 existing spec-inner function. The type-checker should have \
                 rejected the duplicate at the source level."
            );
            let assigned_idx = idx as u32 + base_idx;
            self.func_name_to_idx.insert(key.clone(), assigned_idx);
            assigned.push(assigned_idx);

            if let Def::Function { returns, .. } = &arena[entry.def_id].kind
                && let Some(return_ty_id) = returns
            {
                self.register_pointer_return(
                    key,
                    *return_ty_id,
                    arena,
                    ctx,
                    &entry.module_path,
                )?;
            }
        }
        Ok(assigned)
    }

    /// Builds the method name-to-WASM-index map from struct definitions.
    ///
    /// For each struct that has methods, this function:
    /// 1. Computes a mangled name `"{struct_name}.{method_name}"` for each method
    /// 2. Inserts the mangled name into `func_name_to_idx` with the next available index
    /// 3. Records the `(struct_name, method_name) -> mangled_name` mapping
    /// 4. Detects result-pointer return types and populates `func_array_returns`,
    ///    `func_struct_returns` and `func_wide_returns`
    ///
    /// Must be called after `build_func_name_to_idx` so that method indices follow
    /// top-level function indices. Must be called before any body compilation so that
    /// forward references (methods calling functions and vice versa) resolve correctly.
    pub(crate) fn build_method_name_to_idx(
        &mut self,
        arena: &AstArena,
        methods: &[crate::EmittableMethod],
        ctx: &TypedContext,
        base_idx: u32,
    ) -> Result<(), CodegenError> {
        #[allow(clippy::cast_possible_truncation)]
        for (i, entry) in methods.iter().enumerate() {
            let method_name = arena.def_name(entry.def_id).to_string();
            let key = FnKey::method_in(
                entry.module_path.clone(),
                &entry.struct_name,
                &method_name,
            );

            assert!(
                !self.func_name_to_idx.contains_key(&key),
                "Method '{key}' collides with an \
                 existing top-level method on the same struct."
            );
            self.func_name_to_idx
                .insert(key.clone(), base_idx + i as u32);

            if let Def::Function { returns, .. } = &arena[entry.def_id].kind
                && let Some(return_ty_id) = returns
            {
                self.register_pointer_return(
                    key,
                    *return_ty_id,
                    arena,
                    ctx,
                    &entry.module_path,
                )?;
            }
        }
        Ok(())
    }

    /// Variant of [`Self::build_method_name_to_idx`] for spec-inner struct
    /// methods. Each `(spec_name, struct_name, def_id)` entry registers under
    /// the mangled internal key `"{spec_name}.{StructName}.{method_name}"`.
    ///
    /// Returns the WASM function index assigned to each entry, parallel to the
    /// input slice (mirrors [`Self::build_func_name_to_idx_with_spec_names`]).
    pub(crate) fn build_method_name_to_idx_with_spec_names(
        &mut self,
        arena: &AstArena,
        spec_methods: &[crate::EmittableSpecMethod],
        ctx: &TypedContext,
        base_idx: u32,
    ) -> Result<Vec<u32>, CodegenError> {
        let mut assigned = Vec::with_capacity(spec_methods.len());
        #[allow(clippy::cast_possible_truncation)]
        for (i, entry) in spec_methods.iter().enumerate() {
            let method_name = arena.def_name(entry.def_id).to_string();
            let key = FnKey::spec_method_folded(
                &entry.module_path,
                &entry.spec_name,
                &entry.struct_name,
                &method_name,
            );

            assert!(
                !self.func_name_to_idx.contains_key(&key),
                "Spec-inner method '{key}' \
                 collides with an existing spec-inner method on the same struct."
            );
            let assigned_idx = base_idx + i as u32;
            self.func_name_to_idx.insert(key.clone(), assigned_idx);
            assigned.push(assigned_idx);

            if let Def::Function { returns, .. } = &arena[entry.def_id].kind
                && let Some(return_ty_id) = returns
            {
                self.register_pointer_return(
                    key,
                    *return_ty_id,
                    arena,
                    ctx,
                    &entry.module_path,
                )?;
            }
        }
        Ok(assigned)
    }

    /// Maps an Inference type to the corresponding WASM `ValType`, and refuses
    /// the types that have none.
    ///
    /// This is the crate's one classification of a written type. Every signature
    /// it lowers answers from it, and so does [`crate::memory`]'s layout walk for
    /// a nominal name that reaches a layout unresolved — a `spec` block's name is
    /// one, since it denotes neither a struct nor an enum and the type checker
    /// canonicalizes it into nothing. The layout walk is handed a `TypeInfoKind`,
    /// which is the type checker's erasure of a type node and carries neither a
    /// source position nor the scope its bare names were read in, so such a name
    /// can only be reported there as one the walk failed to find. Recovering the
    /// field's own `TypeId` and asking here instead is what lets a struct field
    /// earn the same refusal that the type earns spelled in a signature — rather
    /// than a second message that disagrees with the first.
    ///
    /// The other unlowerable field types do not come back here: `string`, `()`, a
    /// type application, a function type and a `spec` *type* carrier are refused
    /// by the layout's own arms, which name the owning rule where there is one. A
    /// function type is the one written type a field and a signature therefore
    /// still render differently — `fn() -> i32` against `a function type` — and
    /// closing that starts in the parser, which never lowers a `fn(…)` type's
    /// parameter list at all.
    ///
    /// [`WasmValues::Empty`] means different things at the two positions this
    /// is asked about. A unit **return** is the empty result list, which is what
    /// a void function declares. A unit **parameter** has no argument slot at
    /// all, and there is no such thing as a WebAssembly parameter that occupies
    /// none — so the parameter loop turns `Empty` into a refusal rather than
    /// skipping the slot, which would silently renumber every later parameter.
    ///
    /// A 128-bit integer is [`WasmValues::Wide`]: two `i64` parameters, low word
    /// first, so a parameter after one sits two Wasm parameters further on. As
    /// a result it is not a result list at all: the function takes a hidden
    /// result pointer instead, which [`Self::result_class`] decides.
    ///
    /// Struct and enum types are named the same two ways — by `TypeNode::Custom`
    /// or by a `::`-qualified path, each resolved against `TypedContext` — and
    /// both answer `ValType::I32`, but for different reasons. A struct is an
    /// address into linear memory. An enum is a bare tag value with no memory
    /// footprint at all, which is why an exported enum parameter is validated by
    /// range-checking the value it arrives as rather than by reading through it,
    /// and why [`Self::param_type_is_compound`] calls only the struct case
    /// compound.
    pub(crate) fn wasm_values_from_type_id(
        arena: &AstArena,
        ty_id: TypeId,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<WasmValues, CodegenError> {
        match &arena[ty_id].kind {
            TypeNode::Simple(SimpleTypeKind::Unit) => Ok(WasmValues::Empty),
            TypeNode::Simple(
                SimpleTypeKind::Bool
                | SimpleTypeKind::I8
                | SimpleTypeKind::U8
                | SimpleTypeKind::I16
                | SimpleTypeKind::U16
                | SimpleTypeKind::I32
                | SimpleTypeKind::U32,
            ) => Ok(WasmValues::One(ValType::I32)),
            // An array is an I32 pointer to its first element, but only when the
            // element it holds has a value type of its own. Asking the element
            // itself, rather than listing the kinds that have no layout, keeps
            // every kind covered by construction, so a type that gains no
            // lowering later cannot reopen the hole: `[Q i32'; 2]` and
            // `[fn(i32) -> i32; 2]` would otherwise pass a pointer to bytes
            // nothing can size, and the export would look like an ordinary
            // `(param i32)`. The element's own refusal is what travels out, so
            // an array reports the same reason, at the same position, as the
            // element spelled on its own.
            TypeNode::Array { .. } => {
                let element = Self::innermost_array_element(arena, ty_id);
                match Self::wasm_values_from_type_id(arena, element, ctx, module_path)? {
                    WasmValues::One(_) | WasmValues::Wide => Ok(WasmValues::One(ValType::I32)),
                    // A unit element is the one shape that answers `Empty`
                    // instead of an error: it is not a refusal on its own, since
                    // `-> ()` is how a function says it returns nothing. As an
                    // array element it occupies no bytes, leaving the array no
                    // element size to stride by.
                    WasmValues::Empty => Err(CodegenError::UnsupportedConstruct {
                        construct: "an array whose element type is the unit type".to_string(),
                        rule: "A049",
                        location: Some(arena[element].location),
                    }),
                }
            }
            TypeNode::Simple(SimpleTypeKind::I64 | SimpleTypeKind::U64) => {
                Ok(WasmValues::One(ValType::I64))
            }
            TypeNode::Simple(SimpleTypeKind::I128 | SimpleTypeKind::U128) => Ok(WasmValues::Wide),
            TypeNode::Generic { base, params } => {
                Err(Self::refuse_type_application(arena, ty_id, *base, params))
            }
            // A function type has no value representation — there are no
            // first-class functions in the language.
            TypeNode::Function { .. } => Err(CodegenError::UnsupportedType {
                rendered: "a function type".to_string(),
                location: None,
            }),
            // `TypeQualifiedName` is the dead AST variant; the parser produces
            // `Qualified` for every `::`-qualified type. It stays an error rather
            // than a panic for defense-in-depth.
            TypeNode::QualifiedName { .. } => Err(CodegenError::UnsupportedType {
                rendered: arena[ty_id].kind.qualified_path(arena).unwrap_or_default(),
                location: None,
            }),
            TypeNode::Qualified { .. } => {
                // A `::`-qualified type that resolves to a struct or enum is an I32
                // pointer, like a bare struct/enum reference. The type-checker has
                // already validated and bound the path; re-resolving here mirrors
                // the `Custom` arm's defense-in-depth so a malformed path errors at
                // the codegen boundary instead of emitting plausible WASM.
                let path = arena[ty_id].kind.qualified_segments(arena).unwrap_or_default();
                if ctx.qualified_type_is_nominal(&path, module_path) {
                    Ok(WasmValues::One(ValType::I32))
                } else {
                    Err(CodegenError::UnsupportedType {
                        rendered: path.join("::"),
                        location: None,
                    })
                }
            }
            TypeNode::Custom(ident_id) => {
                let name = &arena[*ident_id].name;
                // `string` and `String` are spelled as ordinary type *names*, so
                // the parser hands them over as `Custom` rather than as a
                // `Simple` kind. They are resolved ahead of the struct/enum
                // lookup because they are the type checker's own reserved names
                // — nothing a user declares can carry one — and falling through
                // would report a builtin as an unknown type. `bool` and the unit
                // type `()` always arrive as a `Simple` kind, so they need no arm
                // here even though the type checker lists `bool` beside these two.
                if matches!(name.as_str(), "string" | "String") {
                    return Err(CodegenError::UnsupportedConstruct {
                        construct: "a `string` value".to_string(),
                        rule: "A048",
                        location: None,
                    });
                }
                if ctx.lookup_struct_in(name, module_path).is_some()
                    || ctx.lookup_enum_in(name, module_path).is_some()
                {
                    Ok(WasmValues::One(ValType::I32))
                } else {
                    // A bare name reaches here three ways, and one of them is a
                    // program the whole pipeline accepts: a `spec` block's name
                    // written as a type. A spec names a proof-only item, so it
                    // binds no values and no rule claims it, and this is the
                    // message its author reads. The other two are defense: the
                    // type checker rejects a genuinely undeclared name before
                    // codegen, and a declared type *parameter* is refused with
                    // its declaration ahead of the signature that spells it —
                    // this helper is handed a `TypeId` with no enclosing binder
                    // list, so it could not tell a type parameter from an
                    // undeclared name on its own. Returning an error rather than
                    // `todo!()` keeps a malformed type from panicking the
                    // compiler.
                    Err(CodegenError::UnsupportedType {
                        rendered: name.clone(),
                        location: None,
                    })
                }
            }
        }
    }

    /// The element type an array type ultimately holds, or `ty_id` itself when
    /// it names no array. `[[Q i32'; 2]; 3]` reaches the `Q i32'` node.
    fn innermost_array_element(arena: &AstArena, ty_id: TypeId) -> TypeId {
        let mut current = ty_id;
        while let TypeNode::Array { element, .. } = &arena[current].kind {
            current = *element;
        }
        current
    }

    /// The source-level signature of an exported function, or `None` when one of
    /// its parameters or its return type has no source-type description.
    ///
    /// The `sret` pointer of a compound or 128-bit return is deliberately not a
    /// parameter here: it is a lowering artifact, and the caller of an exported
    /// function asks what the source declared. It is the return that records the
    /// convention, as [`AbiReturn::Sret`].
    ///
    /// Declining is the fail-closed answer. Every type that reaches this point
    /// has already been lowered by [`Self::wasm_values_from_type_id`], so a type
    /// with no description here means the two disagree about what lowers — and a
    /// consumer that finds no entry for an export has to treat that export as
    /// one it does not understand, which is the safe reading, rather than
    /// receive a signature that describes it wrongly.
    fn export_signature(
        arena: &AstArena,
        ctx: &TypedContext,
        module_path: &[String],
        name: &str,
        args: &[ArgData],
        returns: Option<TypeId>,
        is_sret: bool,
    ) -> Option<ExportSignature> {
        let params = args
            .iter()
            .map(|arg| match &arg.kind {
                ArgKind::Named { name: param, ty, .. } => {
                    Self::abi_type_from_type_id(arena, *ty, ctx, module_path)
                        .map(|ty| AbiParam::named(arena[*param].name.clone(), ty))
                }
                // `_: T` binds no name, so the descriptor records the slot as
                // unnamed rather than inventing a name for it.
                ArgKind::Ignored { ty } => {
                    Self::abi_type_from_type_id(arena, *ty, ctx, module_path).map(AbiParam::unnamed)
                }
                // A receiver is declared by the keyword `self` alone, so it
                // names no type node to describe. The arm is unreachable: the
                // export gate requires a non-method, and only a method has a
                // receiver. Declining is therefore the conservative answer to a
                // question no input asks, and not a mechanism — making methods
                // exportable must resolve the receiver to its struct here, or
                // every method export loses its descriptor silently and the
                // count check in `export_signatures` is what fires.
                //
                // A parameter declared by its type alone, the `external fn`
                // shape, declines for a reason of its own and is unreachable
                // too. It is refused as A050 before this descriptor is built:
                // `visit_function_definition_body`, the only caller, returns
                // that error first (`wasm_codegen_bare_type_param_rejected`),
                // whether or not analysis ran, so no test can exercise it
                // here. Declining is the conservative answer for it as well,
                // and it keeps an unnamed entry meaning exactly `_: T`.
                ArgKind::SelfRef { .. } | ArgKind::TypeOnly(_) => None,
            })
            .collect::<Option<Vec<AbiParam>>>()?;
        let ret = match returns {
            None => AbiReturn::Unit,
            Some(ty_id) => {
                // `-> ()` says what an omitted return type says, and it
                // normalizes to the unit kind here, so the empty result list is
                // described once for both.
                let kind = TypeInfo::from_type_id(arena, ty_id).kind;
                if matches!(kind, TypeInfoKind::Unit) {
                    AbiReturn::Unit
                } else {
                    let returned = Self::abi_type_from_kind(&kind, ctx, module_path)?;
                    if is_sret {
                        AbiReturn::Sret(returned)
                    } else {
                        AbiReturn::Scalar(returned)
                    }
                }
            }
        };
        Some(ExportSignature {
            name: name.to_string(),
            params,
            ret,
        })
    }

    /// The source type an annotation names, as an exported signature records it.
    ///
    /// The companion of [`Self::wasm_values_from_type_id`] and the reason the
    /// descriptor exists: that function answers `i32` for `bool`, for every
    /// integer narrower than 64 bits, for an enum tag, for a struct pointer and
    /// for an array pointer alike, and this one keeps the distinction those five
    /// lose. The two must agree on what a type *is* — every annotation that
    /// lowers to a value type has a description here — but not on how much they
    /// say about it.
    fn abi_type_from_type_id(
        arena: &AstArena,
        ty_id: TypeId,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Option<AbiType> {
        Self::abi_type_from_kind(
            &TypeInfo::from_type_id(arena, ty_id).kind,
            ctx,
            module_path,
        )
    }

    /// [`Self::abi_type_from_type_id`] over an already-derived type kind.
    ///
    /// Exhaustive over [`TypeInfoKind`] rather than closed with a wildcard, so a
    /// kind added to the type checker fails to compile here instead of silently
    /// becoming a type no export can describe. A bare name and a `::`-qualified
    /// path are pre-resolution carriers of a struct or an enum, which is the
    /// distinction the tag guard and the frame layout resolve the same way; the
    /// name recorded is the one the annotation spells.
    fn abi_type_from_kind(
        kind: &TypeInfoKind,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Option<AbiType> {
        match kind {
            TypeInfoKind::Bool => Some(AbiType::Bool),
            TypeInfoKind::Number(number) => Some(match number {
                NumberType::I8 => AbiType::I8,
                NumberType::U8 => AbiType::U8,
                NumberType::I16 => AbiType::I16,
                NumberType::U16 => AbiType::U16,
                NumberType::I32 => AbiType::I32,
                NumberType::U32 => AbiType::U32,
                NumberType::I64 => AbiType::I64,
                NumberType::U64 => AbiType::U64,
                NumberType::I128 => AbiType::I128,
                NumberType::U128 => AbiType::U128,
            }),
            TypeInfoKind::Array(element, len) => Some(AbiType::Array {
                elem: Box::new(Self::abi_type_from_kind(&element.kind, ctx, module_path)?),
                len: *len,
            }),
            TypeInfoKind::Struct(name, _) => Some(AbiType::Struct { name: name.clone() }),
            TypeInfoKind::Enum(name, _) => Some(AbiType::Enum { name: name.clone() }),
            TypeInfoKind::Custom(name) => {
                if ctx.lookup_struct_in(name, module_path).is_some() {
                    Some(AbiType::Struct { name: name.clone() })
                } else if ctx.lookup_enum_in(name, module_path).is_some() {
                    Some(AbiType::Enum { name: name.clone() })
                } else {
                    None
                }
            }
            TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => {
                let segments: Vec<String> = path.split("::").map(ToString::to_string).collect();
                if ctx
                    .lookup_struct_by_qualified_path(&segments, module_path)
                    .is_some()
                {
                    Some(AbiType::Struct { name: path.clone() })
                } else if ctx
                    .lookup_enum_by_qualified_path(&segments, module_path)
                    .is_some()
                {
                    Some(AbiType::Enum { name: path.clone() })
                } else {
                    None
                }
            }
            // Neither the unit type nor any of these lowers to a value an export
            // can pass: unit occupies no slot, and the rest are refused where the
            // signature is lowered.
            TypeInfoKind::Unit
            | TypeInfoKind::String
            | TypeInfoKind::Generic(_)
            | TypeInfoKind::Function(_)
            | TypeInfoKind::Spec(_) => None,
        }
    }

    /// The definitions the scope `site` contains: a named `spec` block's own when
    /// `site` names one, and the file's top-level definitions otherwise.
    ///
    /// This is the arena half of a resolution the type checker already made — a
    /// scope came back from it, and this finds the declarations that scope holds
    /// so a consumer can read the type nodes the type checker's tables do not
    /// keep. The rule it encodes is how a [`DeclarationScope`] names a set of
    /// definitions: a named `spec` block's own items when it names one, the
    /// file's top level otherwise, and in neither case descending into a nested
    /// `spec`. A struct field's declared type is read back out of the arena this
    /// way, in [`crate::memory`], because the classification there is asked of a
    /// `TypeId` and the field's declaration is the only place one still exists
    /// after the type checker's erasure.
    pub(crate) fn defs_in_scope<'a>(
        arena: &'a AstArena,
        ctx: &'a TypedContext,
        site: &DeclarationScope,
    ) -> Option<&'a [DefId]> {
        let file = ctx
            .source_files()
            .find(|sf| sf.module_path == site.module_path)?;
        let Some(spec) = &site.spec_name else {
            return Some(&file.defs);
        };
        file.defs.iter().find_map(|def_id| match &arena[*def_id].kind {
            Def::Spec {
                name: spec_name,
                defs,
                ..
            } if arena[*spec_name].name == *spec => Some(defs.as_slice()),
            _ => None,
        })
    }

    /// The refusal a type application earns wherever it is declared.
    ///
    /// No type declaration in the language takes type arguments, so `Q i32'`
    /// names nothing the backend can lay out: no byte size for a frame slot, no
    /// value type for a signature. The message renders the application the way
    /// the source spells it, and names the rule that owns the located version.
    fn refuse_type_application(
        arena: &AstArena,
        ty_id: TypeId,
        base: IdentId,
        params: &[IdentId],
    ) -> CodegenError {
        let rendered = std::iter::once(arena[base].name.clone())
            .chain(params.iter().map(|p| format!("{}'", arena[*p].name)))
            .collect::<Vec<_>>()
            .join(" ");
        CodegenError::UnsupportedConstruct {
            construct: format!(
                "the type `{rendered}`, which gives type arguments to a declaration that accepts none"
            ),
            rule: "A051",
            location: Some(arena[ty_id].location),
        }
    }

    /// Translates an AST function definition to a WASM function body.
    ///
    /// Wraps [`Self::visit_function_definition_body`] in a [`SpecScopeGuard`]
    /// so that `current_spec` resets to `None` on every exit path, including
    /// the `?` early return from `compute_frame_layout`. The guard wraps
    /// `&mut self` and forwards via `Deref`/`DerefMut`, which avoids the
    /// partial-borrow conflict that a `&mut self.current_spec` slot guard
    /// would have with `self.<method>(...)` calls inside the body.
    #[allow(clippy::too_many_arguments)] // mirrors visit_function_definition_body's context set
    pub(crate) fn visit_function_definition(
        &mut self,
        def_id: DefId,
        arena: &AstArena,
        ctx: &TypedContext,
        method_struct_name: Option<&str>,
        module_path: &[String],
        origin: &FunctionOrigin,
        choice_plan: Option<&ChoicePlan>,
    ) -> Result<(), CodegenError> {
        let spec = match origin {
            FunctionOrigin::SpecInner(name) => Some(name.clone()),
            FunctionOrigin::TopLevel => None,
        };
        let mut guard = SpecScopeGuard::enter(self, spec);
        guard.visit_function_definition_body(
            def_id,
            arena,
            ctx,
            method_struct_name,
            module_path,
            origin,
            choice_plan,
        )
    }

    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    fn visit_function_definition_body(
        &mut self,
        def_id: DefId,
        arena: &AstArena,
        ctx: &TypedContext,
        method_struct_name: Option<&str>,
        module_path: &[String],
        origin: &FunctionOrigin,
        choice_plan: Option<&ChoicePlan>,
    ) -> Result<(), CodegenError> {
        let (fn_name_id, vis, args, returns, body_id, is_generic) = match &arena[def_id].kind {
            Def::Function {
                name,
                vis,
                args,
                returns,
                body,
                type_params,
                ..
            } => (
                *name,
                vis.clone(),
                args.clone(),
                *returns,
                *body,
                !type_params.is_empty(),
            ),
            _ => return Ok(()),
        };

        // The per-function choice-lowering flag: `Some` for every
        // specification function in proof mode. Assigned unconditionally so a
        // previous function's plan can never leak into this one, and paired
        // with a reset of the custom-opcode counters the end-of-body vanilla
        // check reads.
        self.current_choices = choice_plan.cloned();
        self.choice_suffix_base = 0;
        self.nondet_block_opcodes = 0;
        self.uzumaki_draw_opcodes = 0;
        self.poisoned = None;
        self.current_result = ResultClass::None;
        self.unnamed_params.clear();

        // A function declared with type parameters has no code generation:
        // nothing substitutes a type argument, so a binder reaches lowering
        // still standing for no type — no layout to size a frame slot with and
        // no value type to pass an argument in. It is refused here, before the
        // signature is lowered, because the type helper is handed one `TypeId`
        // at a time and cannot tell a binder from an undeclared name. A refusal
        // rather than a poison, because signature lowering returns through `?`
        // long before the poison slot is read. A051 owns the located version.
        if is_generic {
            cov_mark::hit!(wasm_codegen_generic_function_rejected);
            return Err(CodegenError::UnsupportedConstruct {
                construct: "a function declared with type parameters".to_string(),
                rule: "A051",
                location: Some(arena[def_id].location),
            });
        }

        let raw_name = arena[fn_name_id].name.clone();
        // Record which file this function belongs to so struct/enum metadata
        // lookups during lowering resolve bare type names relative to this file
        // (two files may each define a same-named struct).
        self.current_module_path = module_path.to_vec();
        // Compute the structured key for this function so sret lookups
        // and call-site resolution stay in lockstep with the registration
        // variant chosen by `build_*_name_to_idx{,_with_spec_names}`. Every key —
        // including spec items — is qualified by its defining file: `current_spec`
        // is the bare spec name, combined with the spec's defining file
        // (`current_module_path`, set above) into the injective spec key.
        let current_spec = self.current_spec.clone();
        let current_fn_key = match (current_spec.as_deref(), method_struct_name) {
            (Some(spec), Some(struct_name)) => {
                FnKey::spec_method_folded(module_path, spec, struct_name, &raw_name)
            }
            (Some(spec), None) => FnKey::spec_free_folded(module_path, spec, &raw_name),
            (None, Some(struct_name)) => {
                FnKey::method_in(module_path.to_vec(), struct_name, &raw_name)
            }
            (None, None) => FnKey::free_in(module_path.to_vec(), &raw_name),
        };
        // The source-level name of this function: the mangled-string form
        // (`Struct.method` / bare name), never file-qualified. It names the
        // function the way the user wrote it, which is what the export section,
        // the `main` entry check and the diagnostics below all need.
        // Spec-inner-ness is implicit via `current_spec` for any consumer that
        // needs it. The `.` here is the method-name separator, the same one
        // `FnKey::Display` uses.
        let fn_name = if let Some(struct_name) = method_struct_name {
            format!("{struct_name}.{raw_name}")
        } else {
            raw_name
        };
        // The debug name written into the WASM `name` section is a *different*
        // rendering of the same function. That section is one namespace shared
        // with the static-merge linker's spliced-in external bodies, and the
        // proof translation resolves an obligation's function symbol against it
        // by string equality — so what goes in answers to that namespace's
        // rules, not to what reads best in a diagnostic. `FnKey` owns both
        // renderings so the rules live in one place.
        let name_section_symbol = current_fn_key.name_section_symbol();
        self.current_fn_key = Some(current_fn_key.clone());

        let result = self.result_class(&current_fn_key, returns, arena, ctx, module_path)?;
        let is_sret = result.has_result_pointer();
        let results = result.wasm_results();

        let mut params: Vec<ValType> = vec![];
        self.locals_map.clear();
        self.loop_ctx = LoopContext::default();
        self.parent_blocks_stack.clear();
        let mut local_idx: u32 = 0;

        if is_sret {
            params.push(ValType::I32);
            self.locals_map
                .insert("sret".to_string(), LocalSlot::One(0, ValType::I32));
            local_idx = 1;
        }

        self.compound_params.clear();
        for arg in &args {
            match &arg.kind {
                ArgKind::Named { name, ty, .. } => {
                    cov_mark::hit!(wasm_codegen_emit_function_params);
                    let arg_name = arena[*name].name.clone();
                    let values = Self::wasm_values_from_type_id(arena, *ty, ctx, module_path)
                        .map_err(|e| Self::at(e, arg.location))?;
                    let slot = match values {
                        WasmValues::Empty => {
                            cov_mark::hit!(wasm_codegen_unit_parameter_rejected);
                            return Err(CodegenError::UnsupportedConstruct {
                                construct: format!("the unit-typed parameter `{arg_name}`"),
                                rule: "A049",
                                location: Some(arg.location),
                            });
                        }
                        WasmValues::One(val_type) => LocalSlot::One(local_idx, val_type),
                        WasmValues::Wide => {
                            cov_mark::hit!(wasm_codegen_emit_wide_param);
                            LocalSlot::starting_at(local_idx, ScalarRepr::Wide)
                        }
                    };
                    params.extend(slot.locals().map(|(_, val_type)| val_type));
                    let prev = self.locals_map.insert(arg_name.clone(), slot);
                    assert!(
                        prev.is_none(),
                        "parameter `{arg_name}` collides with an existing entry in locals_map; \
                         the type-checker should have rejected duplicate parameter names",
                    );
                    // A parameter that owns a region of linear memory is recorded
                    // twice over. It joins `compound_params` so that assignment
                    // lowering can recognize it without re-deriving compound-ness,
                    // and it forces a memory section and a `__stack_pointer`
                    // global whether or not it earns a frame slot: deriving that
                    // from the frame would tie it to the slot, and a parameter
                    // passed by reference has none — a module whose only memory
                    // user was such a parameter would then emit loads with no
                    // memory to load from.
                    if Self::param_type_is_compound(
                        &TypeInfo::from_type_id(arena, *ty).kind,
                        ctx,
                        module_path,
                    )
                    .map_err(|e| Self::at(e, arg.location))?
                    {
                        self.compound_params.insert(arg_name);
                        self.has_memory = true;
                    }
                    local_idx += values.len();
                }
                ArgKind::SelfRef { .. } => {
                    cov_mark::hit!(wasm_codegen_emit_self_param);
                    params.push(ValType::I32);
                    let prev = self
                        .locals_map
                        .insert("self".to_string(), LocalSlot::One(local_idx, ValType::I32));
                    assert!(
                        prev.is_none(),
                        "parameter `self` collides with an existing entry in locals_map; \
                         the type-checker should have rejected duplicate parameter names",
                    );
                    // Ordered after the collision check so that a second receiver
                    // is reported as the duplicate it is, rather than as the
                    // misplacement its slot index also looks like.
                    assert_eq!(
                        local_idx,
                        u32::from(is_sret),
                        "parameter `self` does not occupy the first parameter slot; a call pushes \
                         the receiver ahead of the user arguments, so a receiver declared later \
                         would bind an argument's value; the type-checker should have rejected a \
                         method whose `self` is not its first parameter",
                    );
                    local_idx += 1;
                    // self is a struct pointer; method body will use memory loads/stores
                    self.compound_params.insert("self".to_string());
                    self.has_memory = true;
                }
                // A parameter written `_: T` still occupies an ABI slot: the call
                // site pushes an argument for it and the declared signature
                // counts it. So it takes a WebAssembly parameter and advances the
                // slot counter, keeping every later parameter's index where
                // declaration order puts it.
                //
                // It takes no `locals_map` entry, because nothing can read it and
                // inventing a key would put a name in the map the source never
                // wrote. It earns no frame slot either: a compound parameter's
                // copy-on-entry exists so the body can read its own data, and an
                // unnamed one has no reads, so `compound_param_is_by_reference`
                // classifies it as by reference. For the same reason it does not
                // set `has_memory`: a module whose only would-be memory user is a
                // parameter nothing loads from needs no memory.
                ArgKind::Ignored { ty } => {
                    cov_mark::hit!(wasm_codegen_emit_unnamed_param);
                    let values = Self::wasm_values_from_type_id(arena, *ty, ctx, module_path)
                        .map_err(|e| Self::at(e, arg.location))?;
                    if values == WasmValues::Empty {
                        cov_mark::hit!(wasm_codegen_unit_ignored_parameter_rejected);
                        return Err(CodegenError::UnsupportedConstruct {
                            construct: "a unit-typed parameter written `_`".to_string(),
                            rule: "A049",
                            location: Some(arg.location),
                        });
                    }
                    self.unnamed_params.push((local_idx, *ty));
                    local_idx += values.len();
                    params.extend(values.val_types());
                }
                // A parameter declared by its type alone binds no name and labels
                // no argument, and `_: T` already says everything it says. A050
                // rejects the form on a defined function with a source location;
                // an `external fn` keeps it, and takes a different registration
                // path that never reaches here.
                ArgKind::TypeOnly(ty) => {
                    cov_mark::hit!(wasm_codegen_bare_type_param_rejected);
                    return Err(CodegenError::UnsupportedConstruct {
                        construct: format!(
                            "a parameter declared by its type alone (`{}`)",
                            TypeInfo::from_type_id(arena, *ty)
                        ),
                        rule: "A050",
                        location: Some(arg.location),
                    });
                }
            }
        }

        // Choice lowering: append one hidden trailing parameter per planned
        // choice, after the declared parameters and before `param_count` is
        // captured, so everything downstream that derives from `local_idx` —
        // local declarations, scratch numbering, name entries — shifts with
        // the suffix automatically. `local_idx` here is the suffix base: it
        // already counts an sret pointer and a method receiver, so ordinal `k`
        // lands at `choice_suffix_base + k`, the index the `@` lowering reads
        // back. An anonymous choice gets a `__choice{k}` name-section entry
        // (debuggability only); a named one takes its `let` binding's own name
        // via `locals_map` (see [`Self::pre_scan_locals`]).
        let mut choice_name_entries: Vec<(u32, String)> = Vec::new();
        if let Some(plan) = choice_plan {
            self.choice_suffix_base = local_idx;
            // The obligation of an `exists`/`unique` free function denotes
            // against the real activation frame, so there — and only there —
            // the suffix must begin exactly at the declared arity. The
            // no-return rule is what forbids the sret pointer that would
            // otherwise shift it.
            if plan.contract == FrameContract::Bound {
                assert_eq!(
                    local_idx, plan.entry_arity,
                    "the choice plan and parameter registration disagree about the entry \
                     arity of `{fn_name}`; the appended choice parameters would be misaligned \
                     with the obligation payload's recorded slot indices",
                );
            }
            let total = local_idx as usize + plan.params.len();
            if total > MAX_WASM_PARAMS {
                cov_mark::hit!(wasm_codegen_choice_suffix_too_large);
                return Err(CodegenError::ChoiceSuffixTooLarge {
                    spec: self.current_spec.clone().unwrap_or_default(),
                    function: fn_name.clone(),
                    base: local_idx,
                    choices: plan.params.len(),
                    max: MAX_WASM_PARAMS,
                });
            }
            if !plan.params.is_empty() {
                cov_mark::hit!(wasm_codegen_choice_suffix);
            }
            for (k, choice) in plan.params.iter().enumerate() {
                let vt = match choice.class {
                    ChoiceClass::I32 => ValType::I32,
                    ChoiceClass::I64 => ValType::I64,
                };
                params.push(vt);
                if !choice.named {
                    choice_name_entries.push((local_idx, format!("__choice{k}")));
                }
                local_idx += 1;
            }
        }

        let param_count = local_idx;
        let has_return_value = result.returns_value();
        self.current_result = result;

        #[allow(clippy::cast_possible_truncation)]
        let type_idx = self.types.len() as u32;
        self.types.push((params, results));
        self.functions.push(type_idx);

        if is_sret {
            self.has_memory = true;
        }

        let is_method = method_struct_name.is_some();
        let is_main = fn_name == "main";
        let is_top_level = matches!(*origin, FunctionOrigin::TopLevel);
        // The program's WASM ABI is the entry file's public surface: only an
        // entry-file (empty module path) top-level `pub fn` is exported. A `pub
        // fn` in an imported file is intra-project visibility, not an export, so
        // imported internals don't leak into the export section. Methods and
        // spec-inner functions are never exported. A future `export` keyword
        // will control exports explicitly.
        let is_entry_file = module_path.is_empty();
        let is_exportable_position =
            vis == Visibility::Public && !is_method && is_top_level && is_entry_file;
        let should_export = is_exportable_position && !is_main;
        if should_export {
            self.exports
                .push((fn_name.clone(), ExportKind::Func, self.func_idx));
        }
        if is_main && is_exportable_position {
            self.has_main = true;
            self.exports
                .push((fn_name.clone(), ExportKind::Func, self.func_idx));
        }
        if is_exportable_position
            && let Some(signature) =
                Self::export_signature(arena, ctx, module_path, &fn_name, &args, returns, is_sret)
        {
            self.export_signatures.push(signature);
        }

        let choice_suffix_base = self.choice_suffix_base;
        Self::pre_scan_locals(
            arena,
            body_id,
            ctx,
            &mut self.locals_map,
            &mut local_idx,
            choice_plan,
            choice_suffix_base,
        );

        // The layout gate must read the very scope call lowering will read, so
        // the input borrows `self`; the result lands in `self.frame_layout`
        // only once that borrow has ended.
        let frame_layout = Self::compute_frame_layout(
            &FrameLayoutInput {
                arena,
                block_id: body_id,
                ctx,
                frame_ptr_local_idx: local_idx,
                args: &args,
                method_struct_name,
                module_path,
                extern_scope: self.extern_call_scope(ctx),
            },
            self.memory_layout.stack_size(),
        )?;
        self.frame_layout = frame_layout;

        // Record the real frame size (0 for frameless functions) keyed by the
        // structured `FnKey` itself, not its lossy `Display` rendering: two
        // distinct keys can render to the same string, so keying on the string
        // would let one function's frame overwrite another's. This map is the
        // interchange format the cross-crate A036 frame-size parity test reads.
        // The key was set above and is always present here.
        let frame_size = self.frame_layout.as_ref().map_or(0, |l| l.total_size);
        self.frame_sizes.insert(
            self.current_fn_key
                .as_ref()
                .expect("current_fn_key is set at the top of visit_function_definition")
                .clone(),
            frame_size,
        );

        if self.frame_layout.is_some() {
            self.has_memory = true;
        }

        let mut local_declarations: Vec<(u32, ValType)> = {
            let mut sorted_locals: Vec<(u32, ValType)> = self
                .locals_map
                .values()
                .flat_map(|slot| slot.locals())
                .filter(|(idx, _)| *idx >= param_count)
                .collect();
            sorted_locals.sort_by_key(|(idx, _)| *idx);
            sorted_locals.into_iter().map(|(_, vt)| (1, vt)).collect()
        };

        let has_frame = self.frame_layout.is_some();
        if has_frame {
            local_declarations.push((1, ValType::I32));
        }

        // Reserve an i32 scratch local for the bounds-check guard so a dynamic
        // array index can be single-evaluated via `local.tee`. It is reserved
        // iff the function actually contains a guarded index — a dynamic one
        // analysis did not prove in bounds, the only case that emits a guard —
        // independent of whether a frame exists: an immutable-`self` method
        // like `self.arr[idx]` needs no frame slot yet still emits the guard.
        // Tying the reservation to guard emission keeps constant-index-only
        // functions, and functions whose every dynamic index was proven,
        // byte-identical to an unchecked build. The scratch sits at the next
        // free local after the named locals and the optional frame-pointer temp,
        // so its index and its push order agree.
        if self.emit_bounds_checks && self.body_has_guarded_array_index(arena, body_id, ctx) {
            local_declarations.push((1, ValType::I32));
            self.bounds_check_scratch_local = Some(local_idx + u32::from(has_frame));
        }

        // Reserve an i32 scratch local for the narrow signed division overflow
        // guard so the promoted quotient can be single-evaluated via `local.tee`
        // before the width check. It is reserved iff the body contains a narrow
        // signed division (the only case that emits the guard — see
        // `body_has_narrow_signed_div`, which mirrors that emission condition),
        // so functions without one stay byte-identical. A dedicated local, not
        // shared with the bounds scratch, preserves each guard's single-owner
        // invariant. The scratch sits at the next free local after the named
        // locals, the optional frame-pointer temp, and the optional bounds
        // scratch, so its index and its push order agree. Unlike the bounds
        // scratch this is not gated on `emit_bounds_checks`, the switch a module
        // whose bounds are discharged statically may one day flip: division
        // overflow must trap in every build, and no static argument retires it.
        if Self::body_has_narrow_signed_div(arena, body_id, ctx) {
            local_declarations.push((1, ValType::I32));
            self.narrow_div_scratch_local = Some(
                local_idx
                    + u32::from(has_frame)
                    + u32::from(self.bounds_check_scratch_local.is_some()),
            );
        }

        // Reserve the overflow-guard scratch pool. Which width classes it holds
        // is decided by scanning the body with the same classifier every
        // governed lowering site asks, so the pool holds slots for exactly the
        // guards that will be emitted -- a body whose arithmetic is all
        // effectively wrapping reserves nothing and stays byte-identical to an
        // unguarded build. `RegionEmit` cannot supply these: it hands out i32
        // locals only, and a guard at i64 needs i64 ones.
        //
        // The pool sits after the named locals, the optional frame-pointer temp
        // and both existing scratches, so every index those already handed out
        // -- and every `T_local` an obligation names -- is where it was.
        // The scan seeds its descent with the fallback mode, which is the mode
        // emission is in at the body root only while no annotation is open. That
        // holds because a function body is never lowered from inside one — the
        // stack is cleared per function — and the two must agree about every
        // operator, so the precondition is stated rather than assumed.
        debug_assert!(
            self.arith_mode.is_empty(),
            "a body's guard scratch is reserved outside every annotation"
        );
        let guard_demand = self.body_guard_scratch_demand(arena, body_id, ctx);
        let guard_pool = GuardScratchPool::reserve(
            guard_demand,
            local_idx
                + u32::from(has_frame)
                + u32::from(self.bounds_check_scratch_local.is_some())
                + u32::from(self.narrow_div_scratch_local.is_some()),
        );
        local_declarations.extend(guard_pool.declarations());
        if guard_demand.guards_any() {
            self.guarded_func_indices.push(self.func_idx);
            if let Some(key) = &self.current_fn_key {
                self.guarded_functions.insert(key.clone());
            }
        }
        self.overflow_guard_pool = guard_pool;

        // Reserve the 128-bit scratch iff the body lowers a 128-bit value: every
        // sequence that writes it — a store, a load, an operator, a conversion
        // to or from 128 bits — lowers an expression of a 128-bit type, so the
        // scan asks exactly that of every expression. It sits after every other
        // reservation, so a body that lowers none stays byte-identical. The
        // guards of 128-bit arithmetic borrow it too; each guards an expression
        // of a 128-bit type, so the first scan already answers yes for them,
        // and asking the guard demand as well keeps the reservation tied to the
        // classifier the guards are emitted by.
        let wide_scratch_base = local_idx
            + u32::from(has_frame)
            + u32::from(self.bounds_check_scratch_local.is_some())
            + u32::from(self.narrow_div_scratch_local.is_some())
            + guard_pool.len();
        let lowers_wide_value = guard_demand.borrows_wide_scratch()
            || Self::body_lowers_wide_value(arena, body_id, ctx);
        self.wide_scratch = lowers_wide_value.then(|| WideScratch::at(wide_scratch_base));
        let wide_scratch_locals = self.wide_scratch.map_or(0, |_| {
            local_declarations.extend(WideScratch::declarations());
            WideScratch::LOCALS
        });

        // The body is emitted into a function with an empty locals vector: the
        // region fill and copy lowerings allocate scratch locals on demand while
        // it is being built, so the complete declaration list is not known until
        // the body is finished. The declarations are re-attached at that point,
        // and a function that allocates nothing gets exactly the list built above.
        self.region_emit =
            RegionEmit::new(wide_scratch_base + wide_scratch_locals, self.emit_features);
        self.local_declarations = local_declarations;
        self.func = Some(Function::new([]));

        // Exported functions are the module's WebAssembly ABI boundary; canonicalize
        // every narrow scalar parameter before anything else executes so the body
        // only ever sees in-domain values. See memory::emit_entry_param_normalization.
        if is_exportable_position {
            // The unnamed parameters, in the same declaration order the loop
            // below walks, so each one is matched with the slot it was given.
            let mut unnamed_slots = std::mem::take(&mut self.unnamed_params).into_iter();
            for arg in &args {
                let (param_local, ty) = match &arg.kind {
                    ArgKind::Named { name, ty, .. } => {
                        let arg_name = &arena[*name].name;
                        match self
                            .locals_map
                            .get(arg_name)
                            .expect("named parameter was inserted into locals_map above")
                        {
                            LocalSlot::One(param_local, _) => (*param_local, *ty),
                            // Both words of a 128-bit integer are full-width,
                            // so every pair a host passes is in its domain.
                            LocalSlot::Wide { .. } => continue,
                        }
                    }
                    // An unnamed parameter is canonicalized and tag-guarded
                    // exactly like a named one: the ABI contract is a property of
                    // the slot, so a host passing an out-of-domain value for
                    // `pub fn f(_: Color)` is refused as it would be for
                    // `pub fn f(c: Color)`. It has no `locals_map` entry to key
                    // on, so it is found by the slot recorded above.
                    ArgKind::Ignored { .. } => unnamed_slots
                        .next()
                        .expect("one slot was recorded per unnamed parameter above"),
                    // A receiver is never at an export boundary — a method is not
                    // exportable — and a bare-type parameter was refused above.
                    ArgKind::SelfRef { .. } | ArgKind::TypeOnly(_) => continue,
                };
                let ti = TypeInfo::from_type_id(arena, ty);
                if memory::emit_entry_param_normalization(self.func(), &ti.kind, param_local) {
                    cov_mark::hit!(wasm_codegen_entry_param_normalization);
                } else if let Some(enum_info) = Self::resolve_param_enum(ctx, &ti.kind, module_path)
                {
                    self.emit_entry_enum_tag_guard(param_local, enum_info.variants.len());
                }
            }
        }

        if let (Some(layout), Some(func)) = (&self.frame_layout, &mut self.func) {
            let region = &mut self.region_emit;
            emit_stack_prologue(func, layout, region);

            // Copy-on-entry: every parameter `compute_frame_layout` gave a frame
            // slot to is copied out of the caller's memory into that slot, so the
            // callee reads and writes its own data (value semantics). A compound
            // parameter with no slot is by reference — nothing in the body writes
            // it and it reaches no `external fn` declared to write through it —
            // and is read straight through the caller's pointer.
            //
            // Every arm keys on slot presence and nothing else. Slot presence is
            // the single source of truth for this decision, so an allocated slot
            // that is never copied into — leaving the parameter still aliasing the
            // caller's memory — is unrepresentable rather than merely forbidden.
            for arg in &args {
                match &arg.kind {
                    ArgKind::Named { name, ty, .. } => {
                        let arg_name = arena[*name].name.clone();
                        let arg_type_info = TypeInfo::from_type_id(arena, *ty);
                        match &arg_type_info.kind {
                            TypeInfoKind::Array(elem_type, _length) => {
                                if let Some(slot) = layout.array_offsets.get(&arg_name) {
                                    let param_local = self
                                        .locals_map
                                        .get(&arg_name)
                                        .expect("Compound parameter must be in locals_map")
                                        .single();
                                    emit_array_param_copy(
                                        func,
                                        layout,
                                        slot,
                                        param_local,
                                        &elem_type.kind,
                                        region,
                                    );
                                }
                            }
                            // A struct parameter names its type as a bare `Custom`
                            // name or a `::`-qualified path; the slot is keyed by
                            // the parameter name, so both forms share the copy.
                            TypeInfoKind::Custom(_)
                            | TypeInfoKind::Qualified(_)
                            | TypeInfoKind::QualifiedName(_) => {
                                if let Some(slot) = layout.struct_offsets.get(&arg_name) {
                                    let param_local = self
                                        .locals_map
                                        .get(&arg_name)
                                        .expect("Compound parameter must be in locals_map")
                                        .single();
                                    emit_struct_param_copy(func, layout, slot, param_local, region);
                                }
                            }
                            _ => {}
                        }
                    }
                    ArgKind::SelfRef { .. } => {
                        if let Some(slot) = layout.struct_offsets.get("self") {
                            cov_mark::hit!(wasm_codegen_emit_self_copy_on_entry);
                            let self_local = self
                                .locals_map
                                .get("self")
                                .expect("`self` parameter must be in locals_map")
                                .single();
                            emit_struct_param_copy(func, layout, slot, self_local, region);
                        }
                    }
                    ArgKind::Ignored { .. } | ArgKind::TypeOnly(_) => {}
                }
            }
        }

        // Lower the function body. A function-body non-deterministic modifier
        // (`fn f() forall { … }`) is recorded as the body block's `block_kind`
        // rather than as a nested block, so — unlike an inline `forall { … }`
        // statement, which flows through `lower_block` — it would otherwise be
        // flattened away here.
        let block = &arena[body_id];
        let body_kind = block.block_kind;
        // A choice-lowered body compiles to vanilla WASM. No consumer reads a
        // specification body's bytes as a non-deterministic program: the
        // universal judgment reads the obligation, which the obligation pass
        // builds from the typed AST, and the reachability judgment reduces the
        // compiled body under the plain WebAssembly semantics, where a `0xfc`
        // wrapper has no reduction rule at all. So the wrapper would encode
        // nothing while making the whole module unloadable by standard
        // WebAssembly tooling. The wrapper survives only for an unplanned body
        // — a nondet construct outside a `spec` block, which analysis rule
        // A042 rejects in any real program and which only the analysis-free
        // codegen test pipelines can produce.
        let body_nondet_op = if self.current_choices.is_some() {
            cov_mark::hit!(wasm_codegen_choice_body_wrapper_suppressed);
            None
        } else {
            match body_kind {
                BlockKind::Forall => Some(FORALL_OPCODE),
                BlockKind::Exists => Some(EXISTS_OPCODE),
                BlockKind::Assume => Some(ASSUME_OPCODE),
                BlockKind::Unique => Some(UNIQUE_OPCODE),
                BlockKind::Regular => None,
            }
        };
        let body_stmts: Vec<StmtId> = block.stmts.clone();
        if let Some(op) = body_nondet_op {
            // Mirror `lower_block`: fire the same per-kind cov_mark so the
            // body-modifier path is observable to the test harness exactly like
            // the inline-block path (the mark means "this nondet wrapper was
            // emitted", regardless of which surface syntax produced it).
            match body_kind {
                BlockKind::Forall => cov_mark::hit!(wasm_codegen_emit_forall_block),
                BlockKind::Exists => cov_mark::hit!(wasm_codegen_emit_exists_block),
                BlockKind::Assume => cov_mark::hit!(wasm_codegen_emit_assume_block),
                BlockKind::Unique => cov_mark::hit!(wasm_codegen_emit_unique_block),
                BlockKind::Regular => unreachable!(),
            }
            self.emit_nondet_block_start(op);
            self.loop_ctx.wasm_block_depth += 1;
        }
        for stmt_id in body_stmts {
            self.lower_statement(arena, stmt_id, ctx, &fn_name);
        }
        if body_nondet_op.is_some() {
            self.loop_ctx.wasm_block_depth -= 1;
            self.emit_nondet_block_end();
        }

        // A lowering arm that had no way to report a refusal recorded it here
        // instead. Returning it now — ahead of the epilogue, the trailing `End`,
        // the vanilla-contract assertion and the body's assembly — is what makes
        // the truncated body harmless: nothing reads it after this point.
        if let Some(error) = self.poisoned.take() {
            return Err(error);
        }

        if has_return_value {
            // All non-void paths exit via explicit `return` which emits its own epilogue.
            // The trailing epilogue would be dead code. Keep only `unreachable` so that WASM
            // validators accept the implicit `end` (unreachable is polymorphic on the stack).
            // Precondition: analysis rule A007 guarantees all non-void functions return on
            // every path. Without that guarantee, this site could be the only stack-pointer
            // restoration on a missing-return path.
            self.func().instruction(&Instruction::Unreachable);
        } else if let (Some(layout), Some(func)) = (&self.frame_layout, &mut self.func) {
            emit_stack_epilogue(func, layout);
        }

        self.func().instruction(&Instruction::End);

        // The vanilla contract, in release builds too: a body whose every `@`
        // the plan covers must have written no custom opcode at all. The two
        // counters are bumped at the crate's only two `0xfc` write sites, so a
        // planner/emitter divergence fails here rather than shipping an
        // artifact standard tooling cannot load. A plan that deliberately left
        // a `@` alone is exempt — that body is rejected downstream by the
        // obligation pass and never reaches an artifact.
        if let Some(plan) = &self.current_choices
            && plan.covers_every_uzumaki
        {
            assert_eq!(
                (self.nondet_block_opcodes, self.uzumaki_draw_opcodes),
                (0, 0),
                "specification function `{fn_name}` was choice-lowered but still emitted \
                 {} non-deterministic block wrapper(s) and {} uzumaki draw(s); the plan and the \
                 emitter disagree about which `@`s and blocks the lowering covers",
                self.nondet_block_opcodes,
                self.uzumaki_draw_opcodes,
            );
        }

        self.func_names.push((self.func_idx, name_section_symbol));
        let mut local_name_entries: Vec<(u32, String)> = self
            .locals_map
            .iter()
            .flat_map(|(name, slot)| slot.name_entries(name))
            .collect();
        if let Some(ref layout) = self.frame_layout {
            local_name_entries.push((layout.frame_ptr_local, "__frame_ptr".to_string()));
        }
        // Anonymous choice parameters get their `__choice{k}` entries here; a
        // named choice already appears under its `let` binding's name via
        // `locals_map` (the two sets are disjoint by construction, so no
        // index is named twice).
        local_name_entries.extend(choice_name_entries);
        local_name_entries.sort_by_key(|(idx, _)| *idx);
        if !local_name_entries.is_empty() {
            self.local_names.push((self.func_idx, local_name_entries));
        }

        let completed_func = self.take_completed_function();
        self.bodies.push(completed_func);
        self.frame_layout = None;
        self.current_choices = None;
        self.choice_suffix_base = 0;
        self.locals_map.clear();
        self.bounds_check_scratch_local = None;
        self.narrow_div_scratch_local = None;
        self.arith_mode.clear();
        self.overflow_guard_pool = GuardScratchPool::default();
        self.wide_scratch = None;
        self.compound_params.clear();
        self.unnamed_params.clear();
        self.loop_ctx = LoopContext::default();
        self.parent_blocks_stack.clear();
        // `current_spec` is reset by `SpecScopeGuard` in the caller.
        self.func_idx += 1;
        Ok(())
    }

    /// Classifies the nested blocks a statement introduces.
    ///
    /// `Block`, `Loop`, and `If` are the only statement kinds that carry
    /// sub-blocks today, and this is the one match that names them. When a
    /// future block-bearing statement kind is added (e.g. `match` arms),
    /// extending it here updates every function-body walker at once — see
    /// [`NestedBlocks`].
    fn nested_blocks(stmt: &Stmt) -> NestedBlocks {
        match stmt {
            Stmt::Block(inner) => NestedBlocks::Sequential(*inner),
            Stmt::Loop { body, .. } => NestedBlocks::Sequential(*body),
            Stmt::If {
                then_block,
                else_block,
                ..
            } => NestedBlocks::Alternatives {
                then_block: *then_block,
                else_block: *else_block,
            },
            _ => NestedBlocks::None,
        }
    }

    /// Visits every statement in `block_id` and its nested blocks in traversal
    /// order (each statement before its children; `if` arms in `then`/`else`
    /// order), invoking `visit` on each.
    ///
    /// Descent is driven entirely by [`Self::nested_blocks`], so this walker
    /// enumerates exactly the statements every other body pass sees. It is a
    /// pure enumeration: the arms of an `if` are visited in sequence like any
    /// other block, so it fits passes whose per-statement state is monotonic
    /// (local numbering, dynamic-index detection). A pass that must treat the
    /// arms specially — overlaying their frame slots — drives
    /// [`Self::nested_blocks`] directly instead; see
    /// [`Self::collect_compound_slots`].
    fn walk_statements(
        arena: &AstArena,
        block_id: BlockId,
        visit: &mut impl FnMut(&AstArena, StmtId),
    ) {
        for &stmt_id in &arena[block_id].stmts {
            visit(arena, stmt_id);
            match Self::nested_blocks(&arena[stmt_id].kind) {
                NestedBlocks::None => {}
                NestedBlocks::Sequential(block) => Self::walk_statements(arena, block, visit),
                NestedBlocks::Alternatives {
                    then_block,
                    else_block,
                } => {
                    Self::walk_statements(arena, then_block, visit);
                    if let Some(else_block) = else_block {
                        Self::walk_statements(arena, else_block, visit);
                    }
                }
            }
        }
    }

    /// Pre-scans the function body to discover all local variable declarations.
    ///
    /// Each declaration is assigned the next monotonically increasing WASM local
    /// index — the next two, `(lo, hi)`, for a 128-bit integer; the arms of an
    /// `if` do not reuse indices, so the pure enumeration of
    /// [`Self::walk_statements`] reproduces the intended numbering directly.
    ///
    /// In a choice-lowered body (`choice_plan` is `Some`), a `let x: T = @;`
    /// whose `@` the plan covers as a *scalar* binds `x` to its appended choice
    /// parameter instead of a fresh local: the parameter slot IS the binding —
    /// the initializer lowering normalizes it in place — so the source name,
    /// the name-section entry, and the value the activation frame holds all
    /// coincide on one index. An aggregate `@` still takes a fresh local: its
    /// value is a pointer into the frame, not a parameter.
    fn pre_scan_locals(
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
        locals_map: &mut FxHashMap<String, LocalSlot>,
        local_idx: &mut u32,
        choice_plan: Option<&ChoicePlan>,
        choice_suffix_base: u32,
    ) {
        Self::walk_statements(arena, block_id, &mut |arena, stmt_id| {
            match &arena[stmt_id].kind {
                Stmt::ConstDef(const_def_id) => {
                    if let Def::Constant { name, .. } = &arena[*const_def_id].kind {
                        let const_name = arena[*name].name.clone();
                        let kind = ctx
                            .get_node_typeinfo(NodeId::Def(*const_def_id))
                            .expect("Constant definition must have a type info")
                            .kind;
                        let slot = LocalSlot::starting_at(*local_idx, ScalarRepr::of(&kind));
                        let prev = locals_map.insert(const_name.clone(), slot);
                        assert!(
                            prev.is_none(),
                            "local `{const_name}` collides with an existing entry in locals_map; \
                             analysis rule A041 rejects duplicate function-local names before codegen \
                             (each name maps to exactly one WebAssembly local)",
                        );
                        *local_idx += slot.len();
                    }
                }
                Stmt::VarDef { name, value, .. } => {
                    let var_name = arena[*name].name.clone();
                    let kind = ctx
                        .get_node_typeinfo(NodeId::Stmt(stmt_id))
                        .expect("Variable definition must have type info")
                        .kind;
                    let repr = ScalarRepr::of(&kind);
                    // A named scalar choice aliases its appended choice
                    // parameter; no fresh local is allocated and the index
                    // counter does not advance. An aggregate `@` is excluded on
                    // its run *kind*, never on a count: its `let` binds a frame
                    // pointer, which `ScalarRepr::of` also classifies as one
                    // `i32`, so nothing else here would tell a one-leaf
                    // aggregate from a scalar. A 128-bit `@` is planned as a
                    // two-parameter run, so it never takes this path either: it
                    // binds a fresh pair of locals the run is read into.
                    if let Some(plan) = choice_plan
                        && let Some(value) = *value
                        && matches!(arena[value].kind, Expr::Uzumaki)
                        && let Some(ChoiceRun::Scalar(ordinal)) = plan.run(value)
                    {
                        cov_mark::hit!(wasm_codegen_choice_named_binding);
                        let choice_local = choice_suffix_base + ordinal;
                        let slot = LocalSlot::starting_at(choice_local, repr);
                        assert_eq!(
                            slot.len(),
                            1,
                            "a named choice is a scalar of one WebAssembly value; the planner \
                             supplies no 128-bit integer as a choice",
                        );
                        let prev = locals_map.insert(var_name.clone(), slot);
                        assert!(
                            prev.is_none(),
                            "local `{var_name}` collides with an existing entry in locals_map; \
                             analysis rule A041 rejects duplicate function-local names before \
                             codegen (each name maps to exactly one WebAssembly local)",
                        );
                        return;
                    }
                    let slot = LocalSlot::starting_at(*local_idx, repr);
                    let prev = locals_map.insert(var_name.clone(), slot);
                    assert!(
                        prev.is_none(),
                        "local `{var_name}` collides with an existing entry in locals_map; \
                         analysis rule A041 rejects duplicate function-local names before codegen \
                         (each name maps to exactly one WebAssembly local)",
                    );
                    *local_idx += slot.len();
                }
                _ => {}
            }
        });
    }

    /// Applies `visit` to every expression a statement of `block_id` holds
    /// directly, descending into nested blocks through
    /// [`Self::walk_statements`].
    ///
    /// This is the compiler's single enumeration of the *expression positions* a
    /// statement has. One walk means the facts codegen derives from a body — does
    /// it index dynamically, does it divide narrow signed values, does a
    /// parameter reach an `external fn`, what guard scratch does it need — are
    /// read off exactly the same set of nodes, so no such scan can miss a shape
    /// its siblings see.
    ///
    /// A `const` binding's initializer is one of those positions: it lowers
    /// through the same `lower_named_binding_init` → `lower_expression` path as a
    /// `let`, so an expression there is as real as one anywhere else.
    ///
    /// Two body-level scans deliberately sit outside it, because neither is a
    /// question about an expression. [`Self::param_is_written`] matches on
    /// *statement* shape (`Stmt::Assign`), and [`Self::scan_self_ref_scratch`]
    /// matches on statement shape and then accumulates a size rather than
    /// answering `bool`. Both still descend through the same block classifier,
    /// [`Self::nested_blocks`] — the first via [`Self::walk_statements`], the
    /// second driving it directly — so a new block-bearing statement kind is
    /// still taught to the compiler once.
    fn body_root_expressions(arena: &AstArena, block_id: BlockId, visit: &mut impl FnMut(ExprId)) {
        Self::walk_statements(arena, block_id, &mut |arena, stmt_id| {
            match &arena[stmt_id].kind {
                Stmt::Expr(e) | Stmt::Return { expr: e } | Stmt::Assert { expr: e } => {
                    visit(*e);
                }
                Stmt::Assign { left, right } => {
                    visit(*left);
                    visit(*right);
                }
                Stmt::VarDef { value, .. } => {
                    if let Some(value) = value {
                        visit(*value);
                    }
                }
                Stmt::If { condition, .. } => visit(*condition),
                Stmt::Loop { condition, .. } => {
                    if let Some(condition) = condition {
                        visit(*condition);
                    }
                }
                Stmt::ConstDef(def_id) => {
                    if let Def::Constant { value, .. } = &arena[*def_id].kind {
                        visit(*value);
                    }
                }
                Stmt::Block(_) | Stmt::Break => {}
            }
        });
    }

    /// Applies `visit` to every expression a body contains, in pre-order,
    /// visiting all of them.
    ///
    /// [`Self::body_has_expr`]'s exhaustive twin, for a scan that reports a
    /// finding per node rather than a yes/no answer about the body. It reaches
    /// the same nodes through the same two enumerations, so a scan cannot be
    /// exhaustive here and short of a shape there.
    pub(crate) fn visit_body_expressions(
        arena: &AstArena,
        block_id: BlockId,
        visit: &mut impl FnMut(&AstArena, ExprId),
    ) {
        Self::body_root_expressions(arena, block_id, &mut |expr_id| {
            Self::visit_expr_tree(arena, expr_id, visit);
        });
    }

    /// Applies `visit` to `expr_id` and every expression underneath it.
    fn visit_expr_tree(
        arena: &AstArena,
        expr_id: ExprId,
        visit: &mut impl FnMut(&AstArena, ExprId),
    ) {
        visit(arena, expr_id);
        Self::expr_children(arena, expr_id, &mut |child| {
            Self::visit_expr_tree(arena, child, visit);
        });
    }

    /// Reports whether any expression reachable from `block_id`'s statements
    /// satisfies `pred`.
    ///
    /// The shared shape of every body-level scan that asks a yes/no question
    /// about the expressions a body contains: [`Self::body_root_expressions`]
    /// for the positions, [`Self::expr_any`] for the descent into each one.
    /// Whatever extra context a scan needs is captured by `pred`'s closure.
    ///
    /// The walk short-circuits: once `pred` answers `true` no further node is
    /// visited.
    fn body_has_expr(
        arena: &AstArena,
        block_id: BlockId,
        pred: &mut impl FnMut(&AstArena, ExprId) -> bool,
    ) -> bool {
        let mut found = false;
        Self::body_root_expressions(arena, block_id, &mut |expr_id| {
            found = found || Self::expr_any(arena, expr_id, pred);
        });
        found
    }

    /// Applies `visit` to every direct sub-expression of `expr_id`, left to
    /// right.
    ///
    /// This is the compiler's single *exhaustive* enumeration of expression
    /// children: every variant carrying sub-expressions names all of them here,
    /// and every leaf is listed explicitly rather than swept by a wildcard, so a
    /// new `Expr` variant has to be classified instead of silently becoming a node
    /// no scan can reach. [`Self::expr_any`], the predicates in
    /// [`Self::body_has_expr`]'s family, the alias test in
    /// [`Self::expr_reads_var`] and the guard-scratch scan all descend through
    /// this one match.
    ///
    /// Other descents over expression children exist, and each is partial by
    /// design rather than a second general walk: [`Self::lower_expression`] and
    /// its helpers follow only the shapes they emit code for,
    /// [`Self::expr_root_is`] follows a projection to its base and deliberately
    /// never enters an `ArrayIndexAccess`'s index, [`Self::is_syntactic_zero`]
    /// stops at a wildcard arm, and the `hassert` translator re-walks the same
    /// nodes into its own term language. A scan that must not miss a node belongs
    /// here.
    fn expr_children(arena: &AstArena, expr_id: ExprId, visit: &mut impl FnMut(ExprId)) {
        match &arena[expr_id].kind {
            Expr::Binary { left, right, .. } => {
                visit(*left);
                visit(*right);
            }
            Expr::ArrayIndexAccess { array, index } => {
                visit(*array);
                visit(*index);
            }
            Expr::PrefixUnary { expr, .. }
            | Expr::Parenthesized { expr }
            | Expr::ArithMode { expr, .. }
            | Expr::Cast { expr, .. }
            | Expr::MemberAccess { expr, .. }
            | Expr::TypeMemberAccess { expr, .. } => visit(*expr),
            Expr::FunctionCall { function, args, .. } => {
                visit(*function);
                for (_, arg) in args {
                    visit(*arg);
                }
            }
            Expr::StructLiteral { fields, .. } => {
                for (_, value) in fields {
                    visit(*value);
                }
            }
            Expr::ArrayLiteral { elements } => {
                for &element in elements {
                    visit(element);
                }
            }
            // The count is the array's length, never lowered or evaluated, so it
            // is not a child any scan can learn something from.
            Expr::ArrayRepeat { value, .. } => visit(*value),
            Expr::Identifier(_)
            | Expr::NumberLiteral { .. }
            | Expr::BoolLiteral { .. }
            | Expr::StringLiteral { .. }
            | Expr::UnitLiteral
            | Expr::Uzumaki
            | Expr::Type(_) => {}
        }
    }

    /// Reports whether `expr_id` itself or any of its sub-expressions satisfies
    /// `pred`, in pre-order and short-circuiting on the first `true`.
    ///
    /// The descent is [`Self::expr_children`]'s, so this and every other general
    /// scan reach exactly the same nodes.
    fn expr_any(
        arena: &AstArena,
        expr_id: ExprId,
        pred: &mut impl FnMut(&AstArena, ExprId) -> bool,
    ) -> bool {
        if pred(arena, expr_id) {
            return true;
        }
        let mut found = false;
        Self::expr_children(arena, expr_id, &mut |child| {
            found = found || Self::expr_any(arena, child, pred);
        });
        found
    }

    /// Returns `true` if the function body contains at least one array index
    /// that [`Self::emit_index_offset`] lowers *dynamically* and whose guard is
    /// not elided — exactly the set of accesses that emit a bounds-check guard.
    ///
    /// The bounds-check scratch local is reserved iff this returns `true` (and
    /// `emit_bounds_checks` is set), so functions that only index by constants,
    /// or whose every dynamic index analysis proved in bounds, reserve no
    /// scratch and stay byte-identical to an unchecked build, while a guarded
    /// index — even through an immutable-`self` method like `self.arr[idx]`
    /// that needs no frame slot — still gets its scratch. Whether a guard is
    /// elided is [`Self::guard_elided`]'s answer, the one emission reads.
    ///
    /// What counts as dynamic is not restated here: the scan asks
    /// [`try_const_index_byte_offset`], the function emission itself branches
    /// on, against the element size emission itself uses. Paraphrasing it as
    /// "the index is not a number literal" is subtly wrong, and wrong in the
    /// direction that aborts code generation — a literal that does not parse as
    /// `i32`, or whose byte offset overflows one, folds to nothing and takes the
    /// dynamic branch, so a body holding only such an index would reserve no
    /// scratch and then hit the guard's `expect`. Analysis rule A037 rejects
    /// those indices, but it is a separate pass that codegen entry points can
    /// skip, so the two decisions have to agree on their own.
    ///
    /// An access whose element size is unavailable answers `false`: every way
    /// the size can go missing is one emission resolves with an `expect` that
    /// fires *before* the guard, so no unreserved guard can follow from it.
    fn body_has_guarded_array_index(
        &self,
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
    ) -> bool {
        Self::body_has_expr(arena, block_id, &mut |arena, expr_id| {
            let Expr::ArrayIndexAccess { index, .. } = &arena[expr_id].kind else {
                return false;
            };
            let Some(elem_type_info) = ctx.get_node_typeinfo(NodeId::Expr(expr_id)) else {
                return false;
            };
            let Ok(elem_sz) = self.array_index_elem_size(&elem_type_info.kind, ctx) else {
                return false;
            };
            try_const_index_byte_offset(arena, *index, elem_sz).is_none()
                && !self.guard_elided(expr_id)
        })
    }

    /// Returns `true` if the function body contains at least one narrow (i8/i16)
    /// *signed* division — the only case [`Self::emit_narrow_div_overflow_guard`]
    /// emits an overflow guard for, so the narrow-div scratch local is reserved
    /// iff this returns `true`. Functions with no such division reserve no
    /// scratch and stay byte-identical to an unguarded build.
    ///
    /// A node is a narrow signed division when it is `Expr::Binary { op: Div, .. }`
    /// whose left operand's type info is `Number(I8 | I16)` — the exact predicate
    /// [`Self::emit_narrow_div_overflow_guard`] gates on (unsigned narrow and
    /// full-width divisions no-op there). Missing type info yields `false`.
    fn body_has_narrow_signed_div(arena: &AstArena, block_id: BlockId, ctx: &TypedContext) -> bool {
        Self::body_has_expr(arena, block_id, &mut |arena, expr_id| {
            let Expr::Binary {
                op: OperatorKind::Div,
                left,
                ..
            } = &arena[expr_id].kind
            else {
                return false;
            };
            matches!(
                ctx.get_node_typeinfo(NodeId::Expr(*left))
                    .as_ref()
                    .map(|ti| &ti.kind),
                Some(TypeInfoKind::Number(NumberType::I8 | NumberType::I16))
            )
        })
    }

    /// Whether any expression in the body has a 128-bit integer type — the
    /// condition for reserving the function's [`WideScratch`].
    fn body_lowers_wide_value(arena: &AstArena, block_id: BlockId, ctx: &TypedContext) -> bool {
        Self::body_has_expr(arena, block_id, &mut |_, expr_id| {
            ctx.get_node_typeinfo(NodeId::Expr(expr_id))
                .is_some_and(|info| ScalarRepr::of(&info.kind) == ScalarRepr::Wide)
        })
    }

    /// The bytes of the frame's 128-bit result staging region,
    /// [`FrameLayout::wide_ret_offset`]: 16 in a body that calls a function
    /// returning a 128-bit integer or multiplies two, 32 in one that divides
    /// two or takes a remainder, and none in any other.
    ///
    /// A call has its callee's return type, so a call typed as a 128-bit
    /// integer is exactly a call to such a function, whichever of the four
    /// call shapes names it; a `*`, `/` or `%` calls the routine
    /// [`WideRoutine::called_by`] names, which writes
    /// [`WideRoutine::result_bytes`]. Analysis rule A036 charges the region by
    /// the same questions, and its frame estimate stays an upper bound of this
    /// frame only while the two agree.
    fn body_wide_staging_bytes(arena: &AstArena, block_id: BlockId, ctx: &TypedContext) -> u32 {
        let mut bytes = 0;
        Self::visit_body_expressions(arena, block_id, &mut |arena, expr_id| {
            let calls_wide_returning = matches!(arena[expr_id].kind, Expr::FunctionCall { .. })
                && ctx
                    .get_node_typeinfo(NodeId::Expr(expr_id))
                    .is_some_and(|info| ScalarRepr::of(&info.kind) == ScalarRepr::Wide);
            if calls_wide_returning {
                bytes = bytes.max(wide::BYTES);
            }
            if let Some(routine) = WideRoutine::called_by(arena, ctx, expr_id) {
                bytes = bytes.max(routine.result_bytes());
            }
        });
        bytes
    }

    /// The overflow-guard scratch this body needs.
    ///
    /// The scan carries the arithmetic mode down the expression tree exactly as
    /// lowering does — an annotation replaces the mode for its own subtree and
    /// the innermost one wins — and asks [`overflow_guard::guard_kind`], the
    /// function every governed lowering site itself branches on, about every
    /// governed operator it reaches. Restating the guard condition here instead
    /// would be the one way the reservation and the emission could come to
    /// different answers, and a disagreement in the direction of "no scratch"
    /// aborts code generation at the guard's `expect`.
    ///
    /// A body whose arithmetic is all effectively wrapping demands nothing and
    /// declares no locals, which is why annotating no program leaves every
    /// emitted module exactly as it was.
    fn body_guard_scratch_demand(
        &self,
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
    ) -> GuardScratchDemand {
        let mut demand = GuardScratchDemand::default();
        Self::visit_body_guarded_operators(
            arena,
            ctx,
            block_id,
            self.default_arith_mode,
            &mut |_, kind, _| demand.add(kind),
        );
        demand
    }

    /// Applies `visit` to every operator in `block_id`'s body that carries an
    /// overflow guard, with the guard it carries and where its mode came from.
    ///
    /// `default_mode` is the mode an operator outside every annotation has, so a
    /// caller compiling under one polarity and a caller asking about the other
    /// read the same set of operators through one descent.
    ///
    /// The specification-translation pass asks this the two questions it needs
    /// about a compiled body — does an operator inside a reachability body trap,
    /// and does a function a reachability body calls contain one — so what the
    /// rules reject and what the emitter emits are decided by the same walk over
    /// the same classifier. It reads the [`ModeSource`] as well, because the
    /// operator it names in a refusal is unmarked or explicitly `checked(...)`
    /// and the two need different sentences.
    pub(crate) fn visit_body_guarded_operators(
        arena: &AstArena,
        ctx: &TypedContext,
        block_id: BlockId,
        default_mode: ArithMode,
        visit: &mut impl FnMut(ExprId, GuardKind, ModeSource),
    ) {
        Self::body_root_expressions(arena, block_id, &mut |expr_id| {
            Self::visit_guarded_operators(
                arena,
                ctx,
                expr_id,
                default_mode,
                ModeSource::TheDefault,
                visit,
            );
        });
    }

    /// Applies `visit` to every guarded operator in one expression tree, `mode`
    /// being the arithmetic mode in force at its root and `source` where that
    /// mode came from.
    ///
    /// The mode is carried down exactly as lowering carries it: an annotation
    /// replaces it for its own subtree, and the innermost one wins. Its source
    /// is carried down beside it and read from the same match, so the two cannot
    /// disagree about which annotation, if any, governs an operator.
    fn visit_guarded_operators(
        arena: &AstArena,
        ctx: &TypedContext,
        expr_id: ExprId,
        mode: ArithMode,
        source: ModeSource,
        visit: &mut impl FnMut(ExprId, GuardKind, ModeSource),
    ) {
        let (mode, source) = match Self::mode_set_by(arena, expr_id) {
            Some(written) => (written, ModeSource::AnAnnotation),
            None => (mode, source),
        };
        if let Some(kind) = Self::node_guard_kind(ctx, expr_id, mode) {
            visit(expr_id, kind, source);
        }
        Self::expr_children(arena, expr_id, &mut |child| {
            Self::visit_guarded_operators(arena, ctx, child, mode, source, visit);
        });
    }

    /// The guard this node's operator needs under `mode`, or `None` when the
    /// node is not a governed operator or needs no guard at its type.
    ///
    /// Every emission site asks this, and so does the pre-body scan, so the
    /// classification — the typed context's, which the analysis rules read as
    /// well — is made from the same fact in all of them. A node with no
    /// recorded type answers `None` and reserves nothing, which is safe because
    /// emission resolves that same type with an `expect` that fires first.
    fn node_guard_kind(ctx: &TypedContext, expr_id: ExprId, mode: ArithMode) -> Option<GuardKind> {
        guard_kind(ctx.governed_operator(expr_id)?, mode)
    }

    /// Reports what the parameter `param_name` — or a projection of it — reaches
    /// when the function body hands it to an `external fn`.
    ///
    /// [`ExternReach::MayWrite`] is what earns the parameter a frame slot and an
    /// entry copy in [`Self::compute_frame_layout`], redirecting the foreign
    /// stores into it. [`ExternReach::ReadOnly`] does not: every declaration the
    /// parameter reaches marks no parameter `mut`, which the linker admits only
    /// for a merged body that records no store outside its own stack frames, so the
    /// copy would be unobservable.
    ///
    /// The scan is deliberately type-blind about the *argument*: any argument
    /// whose root is `param_name` counts, whether or not that argument is
    /// compound. Refining it by type would require a second predicate that must
    /// agree with `lower_expression`'s treatment of the argument, and a
    /// disagreement there fails in the unsafe direction — a missing copy. A
    /// false positive only costs one extra copy. The `mut` markers are read off
    /// the declaration instead, where they are a stated contract rather than an
    /// inference about lowering.
    ///
    /// Callee resolution mirrors emission because it *is* emission's: this scan
    /// and [`Self::lower_function_call`] ask [`ExternCallScope`] about the same
    /// name in the same scope, so neither can recognize a call the other does
    /// not. `register_imports` fills that scope's import map before any body is
    /// compiled, so the answer is already final when a frame is laid out.
    ///
    /// That a bare identifier is the only callee shape worth checking is not an
    /// approximation but a consequence of the grammar and of how an extern call
    /// is lowered. An `external fn` may not be `pub` — the parser reports that
    /// as an error — and the type checker deliberately records no call target
    /// for a call to one, so the qualified and item-imported callee arms that
    /// preempt the bare-identifier arm in [`Self::lower_function_call`] can
    /// never resolve to an extern. Should externs ever become exportable, this
    /// gate silently starts missing them and must be widened with the arm that
    /// lowers them.
    fn param_extern_reach(
        arena: &AstArena,
        block_id: BlockId,
        extern_scope: ExternCallScope<'_>,
        param_name: &str,
    ) -> ExternReach {
        let mut reached_read_only = false;
        let may_write = Self::body_has_expr(arena, block_id, &mut |arena, expr_id| {
            let Expr::FunctionCall { function, args, .. } = &arena[expr_id].kind else {
                return false;
            };
            let Expr::Identifier(ident_id) = &arena[*function].kind else {
                return false;
            };
            let Some(decl) = extern_scope.import_decl(&arena[*ident_id].name) else {
                return false;
            };
            if !args
                .iter()
                .any(|(_, arg)| Self::expr_root_is(arena, *arg, param_name))
            {
                return false;
            }
            if Self::extern_declares_a_mut_param(arena, decl) {
                return true;
            }
            reached_read_only = true;
            false
        });
        if may_write {
            ExternReach::MayWrite
        } else if reached_read_only {
            ExternReach::ReadOnly
        } else {
            ExternReach::None
        }
    }

    /// Whether an `external fn` declaration marks any parameter `mut`, and so
    /// declares a non-empty write set for the foreign body bound to it.
    ///
    /// Only the forms that name a binding carry the marker. The unnamed forms
    /// occupy a real parameter slot but have no `mut` slot in the grammar, so a
    /// declaration written with them declares the empty write set — which is
    /// what the linker then holds the merged body to.
    ///
    /// This must agree with the write set the driver lowers out of the same
    /// declaration and hands the linker, in one direction at least: answering
    /// `false` where the linker's set is non-empty would elide a copy the
    /// foreign body may write into. It cannot, because the linker's set is
    /// populated from the same `is_mut` test and is only ever narrower — a `mut`
    /// parameter whose type does not lower fails the link outright rather than
    /// dropping out of the set.
    ///
    /// Every arm is enumerated rather than swept by a wildcard, so a new
    /// argument form must be classified here instead of defaulting to "declares
    /// nothing" — the direction that drops a copy.
    fn extern_declares_a_mut_param(arena: &AstArena, decl: DefId) -> bool {
        match &arena[decl].kind {
            Def::ExternFunction { args, .. } => args.iter().any(|arg| match arg.kind {
                // A receiver on an `external fn` is rejected by the type checker
                // and asserted unreachable where the linker's write set is
                // lowered; it is read here anyway, so that becoming reachable
                // would cost a copy rather than lose one.
                ArgKind::Named { is_mut, .. } | ArgKind::SelfRef { is_mut } => is_mut,
                ArgKind::Ignored { .. } | ArgKind::TypeOnly(_) => false,
            }),
            // `ExternIndex` records nothing but `external fn` declarations, so
            // this is unreachable. Answering "may write" keeps the entry copy,
            // which is the harmless direction should that ever stop holding.
            _ => true,
        }
    }

    /// Returns `true` if any assignment in the function body is rooted at the
    /// parameter `param_name`.
    ///
    /// `Stmt::Assign` is the language's only write statement — there is no
    /// compound-assignment form and no `+=` family — so this is the complete set
    /// of writes a body can perform on its own frame. It covers writes *through*
    /// the parameter (`p.x = 9`, `arr[0] = 9`, `g.cells[1].y = 9`) as well as
    /// whole-binding reassignment (`p = P { .. }`, `p = @`): all of them reduce
    /// to the same root test. Together with [`Self::param_extern_reach`] this
    /// decides whether a compound parameter needs a private copy at all.
    ///
    /// Root extraction goes through [`Self::expr_root_is`], which additionally
    /// peels the grouping forms — parentheses and the arithmetic-mode
    /// annotations — where the type checker's own `extract_root_variable_name`
    /// does not. That asymmetry is deliberate and
    /// safe in one direction only: peeling more shapes makes *more* assignments
    /// count as writes, which keeps a copy the type checker's shorter list would
    /// have dropped. The reverse — codegen concluding "not written" where the
    /// type checker concluded "written" — is the unsound direction and cannot
    /// arise from peeling more.
    fn param_is_written(arena: &AstArena, block_id: BlockId, param_name: &str) -> bool {
        let mut written = false;
        Self::walk_statements(arena, block_id, &mut |arena, stmt_id| {
            if written {
                return;
            }
            if let Stmt::Assign { left, .. } = &arena[stmt_id].kind {
                written = Self::expr_root_is(arena, *left, param_name);
            }
        });
        written
    }

    /// Reports whether `expr_id` denotes the binding `name` or a projection of it
    /// — `p`, `p.f`, `p.arr[i]`, `(p)`, and any nesting of those.
    ///
    /// These are exactly the shapes that lower to an address inside the binding's
    /// region, so a callee writing through such an address — or an assignment
    /// targeting one — writes into the binding. `Parenthesized` is peeled
    /// although the type checker's own root extraction does not: `(p)` is legal
    /// in a read position and lowers identically to `p`. Every remaining shape is
    /// enumerated rather than swept by a wildcard so that a new projection form
    /// must be classified here instead of silently defaulting to "not this
    /// binding" — the direction that would drop a copy. An arithmetic-mode
    /// annotation peels with the parentheses, because it groups an expression
    /// the same way and contributes no value of its own.
    fn expr_root_is(arena: &AstArena, expr_id: ExprId, name: &str) -> bool {
        // The grouping forms come off through the shared arena query, so
        // `(p).x` and `wrapping(p).x` cannot be classified differently.
        if let Some(inner) = arena.transparent_inner(expr_id) {
            return Self::expr_root_is(arena, inner, name);
        }
        match &arena[expr_id].kind {
            Expr::Identifier(ident_id) => arena[*ident_id].name == name,
            Expr::MemberAccess { expr, .. } | Expr::ArrayIndexAccess { array: expr, .. } => {
                Self::expr_root_is(arena, *expr, name)
            }
            // The two grouping forms are handled above and reach this arm only
            // if the shared query stops recognizing one of them; answering
            // `false` there would silently drop a copy, so they are listed here
            // rather than swept, and the test matrix walks both spellings.
            Expr::Parenthesized { .. }
            | Expr::ArithMode { .. }
            | Expr::Binary { .. }
            | Expr::PrefixUnary { .. }
            | Expr::Cast { .. }
            | Expr::FunctionCall { .. }
            | Expr::TypeMemberAccess { .. }
            | Expr::StructLiteral { .. }
            | Expr::ArrayLiteral { .. }
            | Expr::ArrayRepeat { .. }
            | Expr::NumberLiteral { .. }
            | Expr::BoolLiteral { .. }
            | Expr::StringLiteral { .. }
            | Expr::UnitLiteral
            | Expr::Uzumaki
            | Expr::Type(_) => false,
        }
    }

    /// Reports whether a parameter of this type occupies a *non-empty* region of
    /// linear memory.
    ///
    /// Two things disqualify a parameter. `Custom`/`Qualified`/`QualifiedName`
    /// name either a struct or an enum, and only the struct case is compound: an
    /// enum lowers to a bare `i32` tag with no memory footprint. And a struct
    /// whose fields lay out to zero bytes owns no region at all, so there is
    /// nothing to copy, alias, or write through.
    ///
    /// Both conditions are decided by the shared resolver and the shared layout
    /// computation that [`Self::compute_frame_layout`]'s struct arm uses, and
    /// both are pure functions of the struct definition. The zero-size test is
    /// the one that has to be restated here rather than inherited: that arm
    /// allocates a slot only when `total_size > 0`, so without it a field-less
    /// struct parameter would be called compound while getting no slot —
    /// [`Self::assert_assign_target_has_slot`] would then read its missing slot
    /// as a failed write scan and abort a program that compiles, and
    /// `has_memory` would be set for a parameter with nothing to load.
    fn param_type_is_compound(
        type_kind: &TypeInfoKind,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<bool, CodegenError> {
        match type_kind {
            TypeInfoKind::Array(_, _) => Ok(true),
            TypeInfoKind::Custom(_)
            | TypeInfoKind::Qualified(_)
            | TypeInfoKind::QualifiedName(_) => {
                let Some((struct_info, _defining_path)) =
                    memory::resolve_struct_with_defining_path(type_kind, ctx, module_path)
                else {
                    return Ok(false);
                };
                let (total_size, _field_slots) =
                    compute_struct_field_layout(&struct_info, ctx, module_path)?;
                Ok(total_size > 0)
            }
            _ => Ok(false),
        }
    }

    /// Reports whether a compound parameter can be read straight through the
    /// caller's pointer, needing neither a frame slot nor an entry copy.
    ///
    /// A compound parameter arrives as an address into the caller's memory.
    /// Copying it into the callee's own frame on entry is what gives the language
    /// its value semantics — but only a parameter something can *write* needs
    /// that copy, and a callee's region can be written in exactly two ways: an
    /// assignment rooted at the parameter, and the parameter reaching an
    /// argument of an `external fn` **whose declaration marks a parameter
    /// `mut`**, whose foreign body shares the same linear memory and may store
    /// through the pointer it is handed. A parameter that does neither is
    /// observationally identical whether it is copied or not, so the copy, the
    /// slot and — when nothing else in the function needs a frame — the whole
    /// prologue, epilogue and `__stack_pointer` mutation are dropped.
    ///
    /// A parameter with no name is by reference without asking either question:
    /// nothing can read it, so nothing can write it either, and there is no name
    /// a slot could be keyed by. Answering that here rather than leaving it to
    /// the slot collector is what keeps this function the single authority — the
    /// caller's `continue` and the collector's silence must not be two different
    /// ways of arriving at "no slot".
    ///
    /// The declaration is what makes the second clause decidable here. Reaching
    /// an external is not by itself a write: a declaration marking nothing `mut`
    /// links only against a merged body that records no store outside its own stack
    /// frames, so nothing it is handed can be disturbed. Reaching one that marks *any* parameter
    /// `mut` keeps the copy for *every* parameter it is handed — see
    /// [`ExternReach`] for why the position the argument occupies cannot narrow
    /// that.
    ///
    /// The write test is a body scan rather than the `mut` marker. Keying on
    /// `mut` would attach a performance cliff to the annotation whose job is to
    /// state a guarantee: deleting `mut` markers would then make programs faster
    /// wherever the parameter is not actually written, which is the opposite of
    /// what the annotation is for. The scan is also strictly more powerful, since
    /// it elides `mut` parameters that are never written.
    ///
    /// The scan is complete only because the language has no references: no
    /// address-of, no pointer type, no aliasing local binding (every compound
    /// local copies its initializer). It must be revisited before any such
    /// feature lands.
    fn compound_param_is_by_reference(
        input: &FrameLayoutInput<'_>,
        arg: &ArgData,
    ) -> Result<bool, CodegenError> {
        let (param_name, is_mut) = match &arg.kind {
            ArgKind::Named { name, ty, is_mut } => {
                let type_info = TypeInfo::from_type_id(input.arena, *ty);
                if !Self::param_type_is_compound(&type_info.kind, input.ctx, input.module_path)? {
                    return Ok(false);
                }
                (input.arena[*name].name.as_str(), *is_mut)
            }
            ArgKind::SelfRef { is_mut } => ("self", *is_mut),
            // An unnamed parameter is by reference by construction: nothing can
            // read it, so the callee never needs a copy of its own, and it earns
            // no frame slot. Answering `true` — rather than `false` and relying on
            // the collector below having no arm for it — is what keeps this
            // function the single authority on slot presence.
            ArgKind::Ignored { .. } | ArgKind::TypeOnly(_) => return Ok(true),
        };

        let written = Self::param_is_written(input.arena, input.block_id, param_name);
        // The type checker rejects an assignment rooted at a non-`mut` parameter
        // or a non-`mut` receiver (`AssignToImmutable`), so a write found on one
        // here is not a program that should have reached codegen: this scan and
        // the type checker's root extraction have drifted apart. It cannot catch
        // the dangerous direction — a *missed* write is invisible to it — but it
        // pins the half where the two must agree, which is where a
        // root-extraction drift surfaces first.
        debug_assert!(
            !written || is_mut,
            "parameter `{param_name}` is not declared `mut` yet an assignment rooted at it was \
             found; the type checker rejects that program, so codegen's write scan and \
             `extract_root_variable_name` disagree about assignment roots",
        );
        if written {
            cov_mark::hit!(wasm_codegen_param_written_in_body);
            return Ok(false);
        }

        // The gate costs a full body walk, so a program that registered no
        // imports skips it outright: there is nothing for the parameter to reach,
        // and the common case pays nothing. The short-circuit stays at "any
        // import" rather than "any import declaring `mut`" so that a parameter
        // reaching a wholly read-only external is still classified, and the
        // decision to elide is recorded rather than merely defaulted into.
        if input.extern_scope.has_imports() {
            match Self::param_extern_reach(
                input.arena,
                input.block_id,
                input.extern_scope,
                param_name,
            ) {
                ExternReach::MayWrite => {
                    cov_mark::hit!(wasm_codegen_param_escapes_to_extern);
                    if matches!(arg.kind, ArgKind::SelfRef { is_mut: false }) {
                        cov_mark::hit!(wasm_codegen_self_escapes_to_extern);
                    }
                    return Ok(false);
                }
                ExternReach::ReadOnly => {
                    cov_mark::hit!(wasm_codegen_param_reaches_read_only_extern);
                }
                ExternReach::None => {}
            }
        }

        cov_mark::hit!(wasm_codegen_param_by_reference);
        Ok(true)
    }

    /// Computes the stack frame layout for a function.
    ///
    /// Parameter slots are laid out first, from offset 0, then the body's own
    /// compound bindings, then the self-referential staging region, then the
    /// staging region of a call to a 128-bit-returning function. A compound
    /// parameter earns a slot exactly when it is *not* by reference — see
    /// [`Self::compound_param_is_by_reference`], which is evaluated here and
    /// nowhere else. Slot presence is therefore the single source of truth for
    /// the entry copy: the copy loop emits a copy iff a slot exists, so the two
    /// decisions cannot diverge.
    ///
    /// [`FrameLayoutInput::method_struct_name`] should be `Some("TypeName")` when
    /// compiling a method body, so that an `ArgKind::SelfRef` needing its own copy
    /// can look up the struct layout and allocate a frame slot for it.
    ///
    /// A function whose parameters and body bindings all turn out to need no
    /// memory gets `Ok(None)` and is frameless: no `__frame_ptr`, no prologue, no
    /// epilogue, and no `__stack_pointer` mutation.
    ///
    /// `stack_size` is the module-wide shadow-stack size the resulting frame must
    /// fit in. It is a parameter rather than a [`FrameLayoutInput`] field because
    /// it is a property of the module's memory, not of the function being laid
    /// out, and no per-parameter decision consults it.
    #[allow(clippy::too_many_lines)]
    fn compute_frame_layout(
        input: &FrameLayoutInput<'_>,
        stack_size: u32,
    ) -> Result<Option<FrameLayout>, CodegenError> {
        let FrameLayoutInput {
            arena,
            block_id,
            ctx,
            args,
            method_struct_name,
            module_path,
            ..
        } = *input;
        let mut array_offsets = FxHashMap::default();
        let mut struct_offsets = FxHashMap::default();
        let mut current_offset: u32 = 0;

        for arg in args {
            if Self::compound_param_is_by_reference(input, arg)? {
                continue;
            }
            match &arg.kind {
                ArgKind::Named { name, ty, .. } => {
                    let type_info = TypeInfo::from_type_id(arena, *ty);
                    match &type_info.kind {
                        TypeInfoKind::Array(elem_type, length) => {
                            let elem_sz = type_byte_size(&elem_type.kind, ctx, module_path)?;
                            let byte_count = elem_sz.checked_mul(*length).expect(
                                "Array byte count overflow: element size * length exceeds u32::MAX",
                            );
                            let align =
                                natural_alignment_for_type(&elem_type.kind, ctx, module_path)?;
                            let aligned_offset = align_to(current_offset, align);
                            let element_layout = compute_element_layout_if_struct(
                                &elem_type.kind,
                                ctx,
                                module_path,
                            )?;
                            let slot = ArraySlot {
                                offset: aligned_offset,
                                elem_size: elem_sz,
                                length: *length,
                                element_layout,
                            };
                            let arg_name = arena[*name].name.clone();
                            array_offsets.insert(arg_name, slot);
                            current_offset = aligned_offset.checked_add(byte_count).expect(
                                "Frame offset overflow: total array allocation exceeds u32::MAX",
                            );
                        }
                        // A struct parameter reaches here only when it is *not* by
                        // reference — it is assigned somewhere in the body, or it
                        // reaches an `external fn` whose declaration marks a
                        // parameter `mut`, so its foreign body may store through
                        // the address it is handed — and the callee must work on
                        // its own copy and needs a slot to hold it.
                        // `Custom` carries a bare name and `Qualified`/`QualifiedName`
                        // a `::`-joined path; both name a struct that must be
                        // resolved relative to the defining file (a same-named
                        // struct in another file has a different layout), so the
                        // shared resolver is used rather than a bare-name lookup.
                        TypeInfoKind::Custom(_)
                        | TypeInfoKind::Qualified(_)
                        | TypeInfoKind::QualifiedName(_) => {
                            if let Some((struct_info, _defining_path)) =
                                memory::resolve_struct_with_defining_path(
                                    &type_info.kind,
                                    ctx,
                                    module_path,
                                )
                            {
                                let (total_size, field_slots) =
                                    compute_struct_field_layout(&struct_info, ctx, module_path)?;
                                if total_size > 0 {
                                    let max_field_align =
                                        memory::max_struct_alignment(&field_slots);
                                    let aligned_offset = align_to(current_offset, max_field_align);
                                    let slot = StructSlot {
                                        offset: aligned_offset,
                                        total_size,
                                        fields: field_slots,
                                    };
                                    let arg_name = arena[*name].name.clone();
                                    struct_offsets.insert(arg_name, slot);
                                    current_offset = aligned_offset.checked_add(total_size).expect(
                                        "Frame offset overflow: struct allocation exceeds u32::MAX",
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // The receiver reaches here only when it is *not* by reference —
                // it is assigned somewhere in the body, or it reaches an
                // `external fn` whose declaration marks a parameter `mut`, so its
                // foreign body may store through the address it is handed. Either
                // way the callee must not write through the caller's pointer, so
                // it gets a slot of its own.
                ArgKind::SelfRef { .. } => {
                    let struct_name = method_struct_name.expect(
                        "ArgKind::SelfRef encountered but no method_struct_name provided; \
                         this indicates a bug in traverse_t_ast_with_compiler",
                    );
                    if let Some(struct_info) = ctx.lookup_struct_in(struct_name, module_path) {
                        let (total_size, field_slots) =
                            compute_struct_field_layout(&struct_info, ctx, module_path)?;
                        if total_size > 0 {
                            let max_field_align = memory::max_struct_alignment(&field_slots);
                            let aligned_offset = align_to(current_offset, max_field_align);
                            let slot = StructSlot {
                                offset: aligned_offset,
                                total_size,
                                fields: field_slots,
                            };
                            struct_offsets.insert("self".to_string(), slot);
                            current_offset = aligned_offset.checked_add(total_size).expect(
                                "Frame offset overflow: struct allocation exceeds u32::MAX",
                            );
                        }
                    }
                }
                // Scalar parameters and non-parameter argument forms: no frame slot
                ArgKind::Ignored { .. } | ArgKind::TypeOnly(_) => {}
            }
        }

        Self::collect_compound_slots(
            arena,
            block_id,
            ctx,
            &mut array_offsets,
            &mut struct_offsets,
            &mut current_offset,
            module_path,
        )?;

        // Reserve one shared staging region, appended after every named slot, for
        // self-referential compound reassignments. Existing slot offsets are
        // unchanged, so functions without such an assignment stay byte-identical:
        // the region is present (and `total_size` grows) only when the scan finds
        // one. Alignment is at most 8, keeping real padding within A036's per-slot
        // model.
        let mut scratch_size: u32 = 0;
        let mut scratch_align: u32 = 1;
        Self::scan_self_ref_scratch(
            arena,
            block_id,
            ctx,
            &struct_offsets,
            &array_offsets,
            module_path,
            &mut scratch_size,
            &mut scratch_align,
        )?;
        let scratch_offset = if scratch_size > 0 {
            let aligned = align_to(current_offset, scratch_align);
            current_offset = aligned.checked_add(scratch_size).expect(
                "Frame offset overflow: scratch allocation exceeds u32::MAX",
            );
            Some(aligned)
        } else {
            None
        };

        // The result staging region of a call to a 128-bit-returning function
        // or to a 128-bit routine, appended last for the same reason: a body
        // that makes no such call keeps every offset and its total size.
        let staging_bytes = Self::body_wide_staging_bytes(arena, block_id, ctx);
        let wide_ret_offset = if staging_bytes > 0 {
            let aligned = align_to(current_offset, wide::ALIGN);
            current_offset = aligned.checked_add(staging_bytes).expect(
                "Frame offset overflow: 128-bit result staging exceeds u32::MAX",
            );
            Some(aligned)
        } else {
            None
        };

        if current_offset == 0 {
            return Ok(None);
        }

        let total_size = align_to_frame(current_offset);
        // One frame larger than the whole stack can never be allocated: its
        // prologue's zero-fill would store below address 0 and trap on entry.
        // A036 rejects it with a source location, because a one-function chain
        // is a chain; this is the refusal for a caller that skipped analysis.
        if total_size > stack_size {
            cov_mark::hit!(wasm_codegen_frame_exceeds_stack);
            return Err(CodegenError::FrameExceedsStack {
                frame_bytes: total_size,
                stack_bytes: stack_size,
                location: arena[block_id].location,
            });
        }

        Ok(Some(FrameLayout {
            total_size,
            array_offsets,
            struct_offsets,
            frame_ptr_local: input.frame_ptr_local_idx,
            scratch_offset,
            wide_ret_offset,
        }))
    }

    /// Allocates a single frame slot for a named binding (either a `let` or
    /// `const`) whose declared type is compound (array or struct).
    ///
    /// Scalar bindings (including enum tags) produce no frame slot and are
    /// intentionally no-ops here — they are tracked by `pre_scan_locals` as
    /// WASM locals instead. Zero-sized structs also produce no slot.
    #[allow(clippy::too_many_arguments)]
    fn collect_compound_slot_for_type(
        arena: &AstArena,
        name_id: IdentId,
        type_kind: &TypeInfoKind,
        ctx: &TypedContext,
        array_offsets: &mut FxHashMap<String, ArraySlot>,
        struct_offsets: &mut FxHashMap<String, StructSlot>,
        current_offset: &mut u32,
        module_path: &[String],
    ) -> Result<(), CodegenError> {
        match type_kind {
            TypeInfoKind::Array(elem_type, length) => {
                let elem_sz = type_byte_size(&elem_type.kind, ctx, module_path)?;
                let byte_count = elem_sz.checked_mul(*length).expect(
                    "Array byte count overflow: element size * length exceeds u32::MAX",
                );
                let align = natural_alignment_for_type(&elem_type.kind, ctx, module_path)?;
                let aligned_offset = align_to(*current_offset, align);
                let element_layout =
                    compute_element_layout_if_struct(&elem_type.kind, ctx, module_path)?;
                let slot = ArraySlot {
                    offset: aligned_offset,
                    elem_size: elem_sz,
                    length: *length,
                    element_layout,
                };
                let binding_name = arena[name_id].name.clone();
                let prev = array_offsets.insert(binding_name.clone(), slot);
                assert!(
                    prev.is_none(),
                    "array local `{binding_name}` collides with an existing frame slot; \
                     analysis rule A041 rejects duplicate function-local names before codegen \
                     (each name maps to exactly one frame slot)",
                );
                *current_offset = aligned_offset.checked_add(byte_count).expect(
                    "Frame offset overflow: total array allocation exceeds u32::MAX",
                );
            }
            TypeInfoKind::Struct(struct_name, _) | TypeInfoKind::Custom(struct_name) => {
                // A `Struct` carries the defining-file canonical key; prefer it.
                // The bare name alone is not enough when the binding's type was
                // reached by a `::`-qualifier (`let p: lib::geom::Point`): the leaf
                // `Point` is not bound by name in the accessing file, so resolving
                // the bare name against `module_path` would miss the layout. The
                // canonical key identifies the struct by its defining file (#63).
                let struct_info = match type_kind {
                    TypeInfoKind::Struct(_, key) => ctx
                        .lookup_struct(key)
                        .or_else(|| ctx.lookup_struct_in(struct_name, module_path)),
                    _ => ctx.lookup_struct_in(struct_name, module_path),
                };
                debug_assert!(
                    struct_info.is_some()
                        || matches!(type_kind, TypeInfoKind::Custom(_))
                            && ctx.lookup_enum_in(struct_name, module_path).is_some(),
                    "collect_compound_slot_for_type: unresolved Struct/Custom type '{struct_name}' — \
                     type checker should reject unresolved names before codegen",
                );
                if let Some(struct_info) = struct_info {
                    let (total_size, field_slots) =
                        compute_struct_field_layout(&struct_info, ctx, module_path)?;
                    if total_size > 0 {
                        let max_field_align = memory::max_struct_alignment(&field_slots);
                        let aligned_offset = align_to(*current_offset, max_field_align);
                        let slot = StructSlot {
                            offset: aligned_offset,
                            total_size,
                            fields: field_slots,
                        };
                        let binding_name = arena[name_id].name.clone();
                        let prev = struct_offsets.insert(binding_name.clone(), slot);
                        assert!(
                            prev.is_none(),
                            "struct local `{binding_name}` collides with an existing frame slot; \
                             analysis rule A041 rejects duplicate function-local names before codegen \
                             (each name maps to exactly one frame slot)",
                        );
                        *current_offset = aligned_offset.checked_add(total_size).expect(
                            "Frame offset overflow: struct allocation exceeds u32::MAX",
                        );
                    }
                }
            }
            // Scalars (incl. enum tags) and zero-sized structs: no frame slot needed.
            _ => {}
        }
        Ok(())
    }

    /// Recursively walks a block collecting array and struct variable declarations.
    ///
    /// Enum types are intentionally excluded — they are pure i32 scalars with no
    /// linear memory footprint, so they do not need frame slots.
    ///
    /// Block descent is shared with the other body passes through
    /// [`Self::nested_blocks`]; only the frame-offset accounting is specific to
    /// this pass, so it cannot be expressed by the pure enumeration of
    /// [`Self::walk_statements`]. Sequential blocks accumulate their allocations
    /// into the enclosing frame. The arms of an `if` are mutually exclusive, so
    /// the `else` arm reuses the region the `then` arm occupied and the
    /// enclosing frame grows by only the larger of the two.
    fn collect_compound_slots(
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
        array_offsets: &mut FxHashMap<String, ArraySlot>,
        struct_offsets: &mut FxHashMap<String, StructSlot>,
        current_offset: &mut u32,
        module_path: &[String],
    ) -> Result<(), CodegenError> {
        for &stmt_id in &arena[block_id].stmts {
            match &arena[stmt_id].kind {
                Stmt::VarDef { name, .. } => {
                    let type_info = ctx
                        .get_node_typeinfo(NodeId::Stmt(stmt_id))
                        .expect("Variable definition must have type info");
                    Self::collect_compound_slot_for_type(
                        arena,
                        *name,
                        &type_info.kind,
                        ctx,
                        array_offsets,
                        struct_offsets,
                        current_offset,
                        module_path,
                    )
                    .map_err(|error| Self::at(error, arena[stmt_id].location))?;
                }
                Stmt::ConstDef(const_def_id) => {
                    if let Def::Constant { name, .. } = &arena[*const_def_id].kind {
                        let type_info = ctx
                            .get_node_typeinfo(NodeId::Stmt(stmt_id))
                            .expect("Constant definition must have type info");
                        Self::collect_compound_slot_for_type(
                            arena,
                            *name,
                            &type_info.kind,
                            ctx,
                            array_offsets,
                            struct_offsets,
                            current_offset,
                            module_path,
                        )
                        .map_err(|error| Self::at(error, arena[*const_def_id].location))?;
                    }
                }
                other => match Self::nested_blocks(other) {
                    NestedBlocks::None => {}
                    NestedBlocks::Sequential(block) => {
                        Self::collect_compound_slots(
                            arena,
                            block,
                            ctx,
                            array_offsets,
                            struct_offsets,
                            current_offset,
                            module_path,
                        )?;
                    }
                    NestedBlocks::Alternatives {
                        then_block,
                        else_block,
                    } => {
                        let saved_offset = *current_offset;
                        Self::collect_compound_slots(
                            arena,
                            then_block,
                            ctx,
                            array_offsets,
                            struct_offsets,
                            current_offset,
                            module_path,
                        )?;
                        let then_end = *current_offset;
                        if let Some(else_block) = else_block {
                            *current_offset = saved_offset;
                            Self::collect_compound_slots(
                                arena,
                                else_block,
                                ctx,
                                array_offsets,
                                struct_offsets,
                                current_offset,
                                module_path,
                            )?;
                            *current_offset = (*current_offset).max(then_end);
                        }
                    }
                },
            }
        }
        Ok(())
    }

    /// Scans `block_id` (and its nested blocks) for self-referential compound
    /// reassignments — `dest = StructLiteral { .. }` / `dest = ArrayLiteral { .. }`
    /// where a field value or element reads `dest` — accumulating the maximum size
    /// and alignment of the scratch region needed to stage such a literal before
    /// copying it into the destination slot.
    ///
    /// Descent mirrors [`Self::collect_compound_slots`] (including `if`/`loop`
    /// bodies) so no reassignment is missed. A single shared region is sound: each
    /// build-then-copy is sequential and the region is dead after each copy, so the
    /// per-assignment max (not the sum) is charged.
    #[allow(clippy::too_many_arguments)]
    fn scan_self_ref_scratch(
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
        struct_offsets: &FxHashMap<String, StructSlot>,
        array_offsets: &FxHashMap<String, ArraySlot>,
        module_path: &[String],
        max_size: &mut u32,
        max_align: &mut u32,
    ) -> Result<(), CodegenError> {
        for &stmt_id in &arena[block_id].stmts {
            if let Stmt::Assign { left, right } = &arena[stmt_id].kind
                && let Expr::Identifier(ident_id) = &arena[*left].kind
            {
                let dest = &arena[*ident_id].name;
                match &arena[*right].kind {
                    Expr::StructLiteral { fields, .. }
                        if fields
                            .iter()
                            .any(|(_, fe)| Self::expr_reads_var(arena, *fe, dest)) =>
                    {
                        if let Some(slot) = struct_offsets.get(dest) {
                            *max_size = (*max_size).max(slot.total_size);
                            *max_align =
                                (*max_align).max(memory::max_struct_alignment(&slot.fields));
                        }
                    }
                    Expr::ArrayLiteral { .. } | Expr::ArrayRepeat { .. }
                        if Self::array_value_reads_var(arena, *right, dest) =>
                    {
                        if let Some(slot) = array_offsets.get(dest) {
                            let size = slot.elem_size.checked_mul(slot.length).expect(
                                "Array byte size overflow: elem_size * length exceeds u32::MAX",
                            );
                            // Element natural alignment (at most 8) drives the scratch
                            // region's alignment. Derive it from the element type; the
                            // 8-byte fallback is a sound over-alignment for the
                            // unreachable case of missing type info.
                            let elem_align = match ctx
                                .get_node_typeinfo(NodeId::Expr(*right))
                                .map(|info| info.kind)
                            {
                                Some(TypeInfoKind::Array(elem, _)) => {
                                    natural_alignment_for_type(&elem.kind, ctx, module_path)?
                                }
                                _ => 8,
                            };
                            *max_size = (*max_size).max(size);
                            *max_align = (*max_align).max(elem_align);
                        }
                    }
                    _ => {}
                }
            }

            match Self::nested_blocks(&arena[stmt_id].kind) {
                NestedBlocks::None => {}
                NestedBlocks::Sequential(block) => Self::scan_self_ref_scratch(
                    arena,
                    block,
                    ctx,
                    struct_offsets,
                    array_offsets,
                    module_path,
                    max_size,
                    max_align,
                )?,
                NestedBlocks::Alternatives {
                    then_block,
                    else_block,
                } => {
                    Self::scan_self_ref_scratch(
                        arena,
                        then_block,
                        ctx,
                        struct_offsets,
                        array_offsets,
                        module_path,
                        max_size,
                        max_align,
                    )?;
                    if let Some(else_block) = else_block {
                        Self::scan_self_ref_scratch(
                            arena,
                            else_block,
                            ctx,
                            struct_offsets,
                            array_offsets,
                            module_path,
                            max_size,
                            max_align,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Lowers an AST statement to WASM instructions.
    #[allow(clippy::too_many_lines)]
    fn lower_statement(
        &mut self,
        arena: &AstArena,
        stmt_id: StmtId,
        ctx: &TypedContext,
        fn_name: &str,
    ) {
        if self.poisoned.is_some() {
            return;
        }
        let stmt_kind = arena[stmt_id].kind.clone();
        match stmt_kind {
            Stmt::Block(block_id) => {
                self.lower_block(arena, block_id, ctx, fn_name);
            }
            Stmt::Expr(expr_id) => {
                // The type checker rejects standalone calls to compound-returning
                // functions/methods, so these paths should be unreachable.
                if let Expr::FunctionCall { function, args, .. } = &arena[expr_id].kind
                    && let Some(resolved) = self.resolve_function_callee(arena, *function, ctx)
                {
                    let name = resolved.display_name();
                    assert!(
                        !self.callee_is_sret(&resolved),
                        "standalone call to compound-returning function/method '{name}' \
                         should have been rejected by the type checker",
                    );
                    // A discarded 128-bit result is left where the callee stored
                    // it: there is nothing to load and then drop.
                    if self.callee_returns_wide(&resolved, ctx) {
                        cov_mark::hit!(wasm_codegen_discarded_wide_result_call);
                        let args: Vec<_> = args.iter().map(|(l, e)| (*l, *e)).collect();
                        self.lower_call(arena, expr_id, *function, &args, ctx, WideResult::Discard);
                        return;
                    }
                }
                self.lower_expression(arena, expr_id, ctx, None);
                if let Some(ti) = ctx.get_node_typeinfo(NodeId::Expr(expr_id)) {
                    self.emit_drop(&ti.kind);
                }
            }
            Stmt::Assign { left, right } => {
                self.lower_assign_statement(arena, left, right, ctx);
            }
            Stmt::Return { expr } => {
                // A unit expression produces nothing, so returning one from a
                // function that declares a result would emit `return` on an empty
                // operand stack — a malformed body rather than a diagnostic. The
                // type checker reports the shape as a type mismatch; this is the
                // defense for a caller that ignored it.
                if self.current_result.returns_value()
                    && matches!(
                        arena[arena.peel_transparent(expr)].kind,
                        Expr::UnitLiteral
                    )
                {
                    cov_mark::hit!(wasm_codegen_unit_return_from_value_fn_rejected);
                    self.poison(CodegenError::UnsupportedConstruct {
                        construct: "a unit value returned from a function that declares a result"
                            .to_string(),
                        rule: "the type checker",
                        location: Some(arena[stmt_id].location),
                    });
                    return;
                }
                match self.current_result {
                    ResultClass::CompoundSret => {
                        let sret_idx = self.result_pointer_local();
                        if let Err(e) = self.lower_sret_return(arena, expr, sret_idx, ctx, fn_name)
                        {
                            self.poison(e);
                            return;
                        }
                    }
                    // Any 128-bit expression is returned the same way: both
                    // words go through the result pointer, low word first.
                    ResultClass::WideSret => {
                        cov_mark::hit!(wasm_codegen_emit_wide_result_return);
                        let sret_idx = self.result_pointer_local();
                        self.func().instruction(&Instruction::LocalGet(sret_idx));
                        self.lower_expression(arena, expr, ctx, None);
                        let scratch = self.wide_scratch();
                        wide::emit_store(self.func(), scratch);
                    }
                    ResultClass::None | ResultClass::One(_) => {
                        self.lower_expression(arena, expr, ctx, None);
                    }
                }
                if let (Some(layout), Some(func)) = (&self.frame_layout, &mut self.func) {
                    emit_stack_epilogue(func, layout);
                }
                self.func().instruction(&Instruction::Return);
            }
            Stmt::Loop { condition, body } => {
                self.lower_loop_statement(arena, condition, body, ctx, fn_name);
            }
            Stmt::Break => {
                cov_mark::hit!(wasm_codegen_emit_break);
                let exit_depth = self
                    .loop_ctx
                    .loop_exit_depths
                    .last()
                    .copied()
                    .expect("break outside loop -- should be caught by analysis pass");
                let br_depth = self.loop_ctx.wasm_block_depth - exit_depth - 1;
                self.func().instruction(&Instruction::Br(br_depth));
            }
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => {
                self.lower_if_statement(arena, condition, then_block, else_block, ctx, fn_name);
            }
            Stmt::VarDef { name, value, .. } => {
                cov_mark::hit!(wasm_codegen_emit_variable_definition);
                let var_name = arena[name].name.clone();
                match value {
                    None => {
                        cov_mark::hit!(wasm_codegen_uninitialized_binding_rejected);
                        self.poison(CodegenError::UnsupportedConstruct {
                            construct: format!("the uninitialized binding `{var_name}`"),
                            rule: "A025",
                            location: Some(arena[stmt_id].location),
                        });
                    }
                    Some(val_expr_id) => {
                        self.lower_named_binding_init(
                            arena,
                            &var_name,
                            val_expr_id,
                            stmt_id,
                            ctx,
                        );
                    }
                }
            }
            Stmt::Assert { expr } => {
                self.lower_assert_statement(arena, expr, ctx);
            }
            Stmt::ConstDef(const_def_id) => {
                cov_mark::hit!(wasm_codegen_emit_constant_definition);
                if let Def::Constant { name, value, .. } = &arena[const_def_id].kind {
                    let const_name = arena[*name].name.clone();
                    self.lower_named_binding_init(arena, &const_name, *value, stmt_id, ctx);
                }
            }
        }
    }

    /// The local holding the hidden result pointer of the function being
    /// compiled, which only a function of a pointer result class has.
    fn result_pointer_local(&self) -> u32 {
        self.locals_map
            .get("sret")
            .expect("a function returning through a result pointer binds it as `sret`")
            .single()
    }

    /// Lowers the initializer of a `let`/`const` binding, dispatching among the
    /// sret, array-copy, struct-copy, and scalar/literal paths. Function-scoped
    /// `const` and the equivalent immutable `let` commit to byte-identical WASM
    /// emission; this helper is the single dispatch site that both arms route
    /// through.
    fn lower_named_binding_init(
        &mut self,
        arena: &AstArena,
        name: &str,
        value_expr_id: ExprId,
        stmt_id: StmtId,
        ctx: &TypedContext,
    ) {
        let slot = *self
            .locals_map
            .get(name)
            .expect("Binding local not found in pre-scan");

        cov_mark::hit!(wasm_codegen_const_typeinfo_lookup);
        let type_info = ctx.get_node_typeinfo(NodeId::Stmt(stmt_id));

        // A unit-typed binding has nothing to store: the initializer leaves the
        // operand stack empty, so the `LocalSet` below would consume a value that
        // was never pushed. `pre_scan_locals` gives every non-i64 binding an i32
        // local through its catch-all, so the local exists and the malformed body
        // would assemble silently. Refuse instead.
        if matches!(
            type_info.as_ref().map(|ti| &ti.kind),
            Some(TypeInfoKind::Unit)
        ) {
            cov_mark::hit!(wasm_codegen_unit_binding_rejected);
            self.poison(CodegenError::UnsupportedConstruct {
                construct: format!("the unit-typed binding `{name}`"),
                rule: "A049",
                location: Some(arena[stmt_id].location),
            });
            return;
        }

        let is_array_type = matches!(
            type_info.as_ref().map(|ti| &ti.kind),
            Some(TypeInfoKind::Array(_, _))
        );
        let is_struct_type = matches!(
            type_info.as_ref().map(|ti| &ti.kind),
            Some(TypeInfoKind::Struct(_, _) | TypeInfoKind::Custom(_))
        ) && self
            .frame_layout
            .as_ref()
            .is_some_and(|layout| layout.struct_offsets.contains_key(name));
        let is_compound_type = is_array_type || is_struct_type;

        let is_sret_call =
            is_compound_type && self.is_sret_function_call(arena, value_expr_id, ctx);

        let reads_a_place = Self::reads_compound_place(arena, value_expr_id, ctx);
        let is_array_copy = is_array_type && reads_a_place;
        let is_struct_copy = is_struct_type && reads_a_place;

        if is_sret_call {
            self.lower_sret_var_init(arena, value_expr_id, slot.single(), name, ctx);
        } else if is_array_copy {
            cov_mark::hit!(wasm_codegen_emit_array_copy);
            self.lower_array_copy_var_init(arena, value_expr_id, slot.single(), name, ctx);
        } else if is_struct_copy {
            cov_mark::hit!(wasm_codegen_emit_struct_copy);
            self.lower_struct_copy_var_init(arena, value_expr_id, slot.single(), name, ctx);
        } else {
            // Elide syntactic-zero leaf stores only when this binding is not inside a loop.
            // The prologue zeroes the frame once per call, so a loop-scoped compound
            // literal must emit explicit zero stores to re-initialize each iteration;
            // loop_exit_depths is non-empty exactly while lowering inside a loop. Reset before
            // LocalSet so the flag never leaks past lower_expression.
            self.init_zero_elision = self.loop_ctx.loop_exit_depths.is_empty();
            self.lower_expression(arena, value_expr_id, ctx, Some(name));
            self.init_zero_elision = false;
            self.emit_local_set(slot);
        }
    }

    /// Checks whether an expression is a function call to an sret function (array or struct return).
    fn is_sret_function_call(&self, arena: &AstArena, expr_id: ExprId, ctx: &TypedContext) -> bool {
        if let Expr::FunctionCall { function, .. } = &arena[expr_id].kind
            && let Some(resolved) = self.resolve_function_callee(arena, *function, ctx)
        {
            return self.callee_is_sret(&resolved);
        }
        false
    }

    /// Lowers sret function call initialization for a variable definition.
    ///
    /// Works for both array-returning and struct-returning function calls.
    /// Looks up the destination offset from either `array_offsets` or `struct_offsets`
    /// in the frame layout.
    fn lower_sret_var_init(
        &mut self,
        arena: &AstArena,
        val_expr_id: ExprId,
        local_idx: u32,
        var_name: &str,
        ctx: &TypedContext,
    ) {
        let layout = self
            .frame_layout
            .as_ref()
            .expect("Compound variable requires frame layout");
        let dest_offset = if let Some(array_slot) = layout.array_offsets.get(var_name) {
            array_slot.offset
        } else if let Some(struct_slot) = layout.struct_offsets.get(var_name) {
            struct_slot.offset
        } else {
            panic!(
                "Destination variable '{var_name}' not found in array_offsets or struct_offsets"
            );
        };
        let frame_ptr_local = layout.frame_ptr_local;

        if let Expr::FunctionCall { function, args, .. } = &arena[val_expr_id].kind {
            let function = *function;
            let args: Vec<_> = args.iter().map(|(l, e)| (*l, *e)).collect();
            // Push sret pointer: frame_ptr + dest_slot.offset
            self.func()
                .instruction(&Instruction::LocalGet(frame_ptr_local));
            if dest_offset > 0 {
                #[allow(clippy::cast_possible_wrap)]
                self.func()
                    .instruction(&Instruction::I32Const(dest_offset as i32));
                self.func().instruction(&Instruction::I32Add);
            }

            let resolved = self
                .resolve_function_callee(arena, function, ctx)
                .expect("sret callee must be an identifier, TypeMemberAccess, or MemberAccess");

            let receiver_expr = match &resolved {
                ResolvedCallee::InstanceMethod {
                    receiver_expr_id, ..
                } => Some(*receiver_expr_id),
                _ => None,
            };

            // The receiver precedes the written arguments so that it lands in the
            // callee's first parameter slot (here the second, behind the sret
            // pointer). The frontend reserves that slot for the receiver and the
            // callee's parameter emission asserts it.
            if let Some(receiver) = receiver_expr {
                self.lower_expression(arena, receiver, ctx, None);
            }

            // Push regular arguments
            for (_label, arg_expr_id) in &args {
                self.lower_expression(arena, *arg_expr_id, ctx, None);
            }
            let func_idx = self
                .resolve_callee(&resolved)
                .expect("sret callee must be in func_name_to_idx");
            self.func().instruction(&Instruction::Call(func_idx));
        } else {
            unreachable!("lower_sret_var_init called with non-FunctionCall expression");
        }

        // Set local to point to destination slot
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if dest_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(dest_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        self.func().instruction(&Instruction::LocalSet(local_idx));
    }

    /// Whether a compound initializer reads an existing value in place — a
    /// binding, a field or element of one, or a module constant — so that the
    /// binding has to receive a copy of its bytes rather than its address.
    ///
    /// Parentheses and arithmetic-mode annotations are seen through: `(a)` is
    /// the same place as `a`, and taking its address instead of copying would
    /// make the new binding an alias, through which a write would change the
    /// source — a module constant's bytes in the static data region included.
    fn reads_compound_place(arena: &AstArena, expr_id: ExprId, ctx: &TypedContext) -> bool {
        if let Some(inner) = arena.transparent_inner(expr_id) {
            return Self::reads_compound_place(arena, inner, ctx);
        }
        ctx.module_const_ref(expr_id).is_some()
            || matches!(
                arena[expr_id].kind,
                Expr::Identifier(_) | Expr::ArrayIndexAccess { .. } | Expr::MemberAccess { .. }
            )
    }

    /// Lowers a read of a module-scope constant.
    ///
    /// A scalar constant is its value, emitted as an immediate in the
    /// representation every scalar of its type has on the operand stack. An
    /// array or struct constant is the address of its bytes in the static data
    /// region — exactly what a compound binding's local holds for its frame
    /// slot — so indexing, field access, copying and passing it as an argument
    /// all lower unchanged. Nothing ever writes through that address: the type
    /// checker refuses an assignment rooted at a constant, a callee copies a
    /// parameter it writes into its own frame, a binding initialized from one
    /// copies it (see [`Self::reads_compound_place`]), and A047 refuses a
    /// constant at a `mut` parameter of an `external fn`.
    fn lower_module_const(&mut self, arena: &AstArena, expr_id: ExprId, ctx: &TypedContext) {
        let location = Some(arena[expr_id].location);
        let Some(def_id) = ctx.module_const_ref(expr_id) else {
            return;
        };
        let Some(value) = ctx.module_const_value(def_id) else {
            cov_mark::hit!(wasm_codegen_module_const_without_value);
            self.poison(CodegenError::UnsupportedConstruct {
                construct: format!(
                    "the module constant `{}`, whose initializer has no value",
                    arena.def_name(def_id)
                ),
                rule: "the type checker",
                location,
            });
            return;
        };
        if value.is_compound() {
            let Some(entry) = ctx.static_data().entry(def_id) else {
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: format!(
                        "the module constant `{}`, which a body reads but the static data \
                         region does not hold",
                        arena.def_name(def_id)
                    ),
                    rule: "the type checker",
                    location,
                });
                return;
            };
            cov_mark::hit!(wasm_codegen_module_const_compound_read);
            // The read is an address into linear memory, so the module declares
            // one even if the region it points into holds no bytes.
            self.has_memory = true;
            // The layout placed the region below the end of a 32-bit memory, so
            // every address in it fits an `i32.const`.
            let address = u64::from(self.memory_layout.data_base()) + entry.offset;
            #[allow(clippy::cast_possible_truncation)]
            let address = (address as u32).cast_signed();
            self.func().instruction(&Instruction::I32Const(address));
        } else {
            cov_mark::hit!(wasm_codegen_module_const_scalar_read);
            for instruction in Self::scalar_const_instructions(value) {
                self.func().instruction(&instruction);
            }
        }
    }

    /// The immediates a scalar constant value is emitted as: the low 32 or 64
    /// bits of its two's-complement representation, which is sign-extended for
    /// a signed sub-word type and zero-extended for an unsigned one because the
    /// value is in its type's range — or, for a 128-bit constant, its low and
    /// then its high 64-bit word.
    #[allow(clippy::cast_possible_truncation)]
    fn scalar_const_instructions(value: &ConstValue) -> Vec<Instruction<'static>> {
        match value {
            ConstValue::Int { value, number } => {
                let bits = value.twos_complement();
                match ScalarRepr::of_number(*number) {
                    ScalarRepr::I32 => vec![Instruction::I32Const((bits as u32).cast_signed())],
                    ScalarRepr::I64 => vec![Instruction::I64Const((bits as u64).cast_signed())],
                    ScalarRepr::Wide => wide::const_words(bits).to_vec(),
                }
            }
            ConstValue::Bool(value) => vec![Instruction::I32Const(i32::from(*value))],
            ConstValue::Enum { tag } => vec![Instruction::I32Const(tag.cast_signed())],
            ConstValue::Array(_) | ConstValue::Repeat { .. } | ConstValue::Struct(_) => {
                unreachable!("a compound constant is read through its address")
            }
        }
    }

    /// Lowers array copy initialization for a variable definition.
    fn lower_array_copy_var_init(
        &mut self,
        arena: &AstArena,
        val_expr_id: ExprId,
        local_idx: u32,
        var_name: &str,
        ctx: &TypedContext,
    ) {
        let layout = self
            .frame_layout
            .as_ref()
            .expect("Array variable requires frame layout");
        let dest_slot = layout
            .array_offsets
            .get(var_name)
            .expect("Destination array not in frame layout");
        let byte_size = dest_slot
            .elem_size
            .checked_mul(dest_slot.length)
            .expect("Array byte size overflow: elem_size * length exceeds u32::MAX");
        let dest_offset = dest_slot.offset;
        let frame_ptr_local = layout.frame_ptr_local;

        // dest = frame_ptr + dest_slot.offset
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if dest_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(dest_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        // src = lower_expression(identifier) -> source pointer
        self.lower_expression(arena, val_expr_id, ctx, None);
        self.emit_memory_copy(byte_size);

        // Set local to point to destination slot
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if dest_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(dest_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        self.func().instruction(&Instruction::LocalSet(local_idx));
    }

    /// Lowers struct copy initialization for a variable definition.
    ///
    /// Copies the source struct's bytes into the destination frame slot (see
    /// [`Self::emit_memory_copy`]), then sets the local to point to the
    /// destination. This preserves value semantics: modifying the copy does not
    /// affect the original.
    fn lower_struct_copy_var_init(
        &mut self,
        arena: &AstArena,
        val_expr_id: ExprId,
        local_idx: u32,
        var_name: &str,
        ctx: &TypedContext,
    ) {
        let layout = self
            .frame_layout
            .as_ref()
            .expect("Struct variable requires frame layout");
        let dest_slot = layout
            .struct_offsets
            .get(var_name)
            .expect("Destination struct not in frame layout");
        let byte_size = dest_slot.total_size;
        let dest_offset = dest_slot.offset;
        let frame_ptr_local = layout.frame_ptr_local;

        // dest = frame_ptr + dest_slot.offset
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if dest_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(dest_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        // src = lower_expression(identifier) -> source pointer
        self.lower_expression(arena, val_expr_id, ctx, None);
        self.emit_memory_copy(byte_size);

        // Set local to point to destination slot
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if dest_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(dest_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        self.func().instruction(&Instruction::LocalSet(local_idx));
    }

    /// Lowers a block (regular or non-det) to WASM instructions.
    fn lower_block(
        &mut self,
        arena: &AstArena,
        block_id: BlockId,
        ctx: &TypedContext,
        fn_name: &str,
    ) {
        if self.poisoned.is_some() {
            return;
        }
        let block = &arena[block_id];
        let mut opcode = match block.block_kind {
            BlockKind::Forall => Some(FORALL_OPCODE),
            BlockKind::Exists => Some(EXISTS_OPCODE),
            BlockKind::Assume => Some(ASSUME_OPCODE),
            BlockKind::Unique => Some(UNIQUE_OPCODE),
            BlockKind::Regular => None,
        };

        // Every nested non-deterministic block inside a choice-lowered body
        // lowers inline, whatever its kind: its statements are emitted in
        // source order and its wrapper is not. The quantifier is carried by the
        // obligation, which the obligation pass builds from the typed AST — a
        // nested `forall` becomes an alternation, a nested `exists` a witness,
        // a nested `assume` the antecedent of an implication — so the wrapper
        // encodes nothing any consumer reads. Suppressing every kind rather
        // than a chosen pair is also what lets the end-of-body vanilla check be
        // an equality against zero instead of an exception list.
        if self.current_choices.is_some() {
            cov_mark::hit!(wasm_codegen_choice_nested_block_inlined);
            opcode = None;
        }

        if let Some(op) = opcode {
            match block.block_kind {
                BlockKind::Forall => cov_mark::hit!(wasm_codegen_emit_forall_block),
                BlockKind::Exists => cov_mark::hit!(wasm_codegen_emit_exists_block),
                BlockKind::Assume => cov_mark::hit!(wasm_codegen_emit_assume_block),
                BlockKind::Unique => cov_mark::hit!(wasm_codegen_emit_unique_block),
                BlockKind::Regular => unreachable!(),
            }
            self.emit_nondet_block_start(op);
            self.loop_ctx.wasm_block_depth += 1;
        }

        let stmts = block.stmts.clone();
        for stmt_id in stmts {
            self.lower_statement(arena, stmt_id, ctx, fn_name);
        }

        if opcode.is_some() {
            self.loop_ctx.wasm_block_depth -= 1;
            self.emit_nondet_block_end();
        }
    }

    /// Lowers an AST expression to WASM instructions on the operand stack.
    #[allow(clippy::too_many_lines)]
    fn lower_expression(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        ctx: &TypedContext,
        enclosing_var_name: Option<&str>,
    ) {
        if self.poisoned.is_some() {
            return;
        }
        let expr_kind = arena[expr_id].kind.clone();
        match expr_kind {
            Expr::ArrayIndexAccess { array, index } => {
                self.lower_array_index_access(arena, expr_id, array, index, ctx);
            }
            Expr::Binary { left, right, op } => {
                self.lower_binary_expression(arena, expr_id, left, right, op, ctx);
            }
            Expr::MemberAccess { expr, name } => {
                self.lower_member_access(arena, expr_id, expr, name, ctx);
            }
            // A module constant, bare or qualified. A qualified one
            // (`lib::t::TABLE`) has the shape of an enum variant and a bare one
            // that of a local; the type checker has recorded which it is, and a
            // local of the same name shadows it by having no such record.
            Expr::Identifier(_) | Expr::TypeMemberAccess { .. }
                if ctx.module_const_ref(expr_id).is_some() =>
            {
                self.lower_module_const(arena, expr_id, ctx);
            }
            Expr::TypeMemberAccess {
                expr: type_expr,
                name: variant_name_id,
            } => {
                let variant_name = &arena[variant_name_id].name;
                // The type checker keyed this node's enum type by the enum's
                // defining file. For a namespace-qualified variant
                // (`geo::Color::Blue`) the type expression is itself a `::` path the
                // bare-name extractor cannot read, so resolve the enum by its
                // canonical key first; fall back to the bare type name for a local
                // `Enum::Variant`, keeping single-file output identical.
                let enum_info = match ctx.get_node_typeinfo(NodeId::Expr(expr_id)).map(|t| t.kind) {
                    Some(TypeInfoKind::Enum(_, key)) => ctx.lookup_enum(&key),
                    _ => None,
                }
                .or_else(|| {
                    let type_name = Self::extract_type_name_from_type_expr(arena, type_expr)?;
                    ctx.lookup_enum_in(&type_name, &self.current_module_path)
                });

                if let Some(enum_info) = enum_info {
                    let tag = enum_info
                        .variant_index(variant_name)
                        .expect("TypeMemberAccess: unknown enum variant");
                    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                    let tag_i32 = tag as i32;
                    self.func().instruction(&Instruction::I32Const(tag_i32));
                } else {
                    let type_name = Self::extract_type_name_from_type_expr(arena, type_expr)
                        .unwrap_or_else(|| "<qualified>".to_string());
                    cov_mark::hit!(wasm_codegen_non_enum_type_member_rejected);
                    self.poison(CodegenError::UnsupportedConstruct {
                        construct: format!("`{type_name}::{variant_name}` on a non-enum type"),
                        rule: "the type checker",
                        location: Some(arena[expr_id].location),
                    });
                }
            }
            Expr::FunctionCall { function, args, .. } => {
                let args: Vec<_> = args.iter().map(|(l, e)| (*l, *e)).collect();
                self.lower_call(arena, expr_id, function, &args, ctx, WideResult::Load);
            }
            Expr::StructLiteral { name: _, fields } => {
                cov_mark::hit!(wasm_codegen_emit_struct_literal);
                // A struct literal is written into a frame slot field by field,
                // and the slot is keyed by the binding that owns it, so there is
                // nothing to write where no binding names one. A012 rejects the
                // argument position and A015 every other unsupported one, both
                // with a source location.
                let Some(var_name) = enclosing_var_name else {
                    cov_mark::hit!(wasm_codegen_slotless_struct_literal_rejected);
                    self.poison(CodegenError::UnsupportedConstruct {
                        construct: "a struct literal in a position that binds no variable"
                            .to_string(),
                        rule: "the compound-literal-position family (A012, A015)",
                        location: Some(arena[expr_id].location),
                    });
                    return;
                };
                let fields: Vec<_> = fields.iter().map(|(id, expr)| (*id, *expr)).collect();
                self.lower_struct_literal(arena, &fields, var_name, ctx);
            }
            Expr::PrefixUnary { expr, op } => {
                self.lower_prefix_unary_expression(arena, expr_id, expr, op, ctx);
            }
            Expr::Parenthesized { expr } => {
                cov_mark::hit!(wasm_codegen_emit_parenthesized_expression);
                self.lower_expression(arena, expr, ctx, enclosing_var_name);
            }
            Expr::ArithMode { expr, .. } => {
                cov_mark::hit!(wasm_codegen_emit_arith_mode_expression);
                // The annotation emits nothing of its own: it only decides how
                // the arithmetic underneath it lowers, so a `wrapping(…)` build
                // is byte-identical to the same source without it. The depth is
                // recorded and restored rather than popped, so a nested lowering
                // that left the stack deeper cannot leak its mode outward.
                let inner = Self::mode_at(arena, expr_id, self.effective_arith_mode());
                let depth = self.arith_mode.len();
                self.arith_mode.push(inner);
                self.lower_expression(arena, expr, ctx, enclosing_var_name);
                self.arith_mode.truncate(depth);
            }
            Expr::ArrayLiteral { ref elements } => {
                cov_mark::hit!(wasm_codegen_emit_array_literal);
                // The same slot argument as the struct literal above: elements
                // are stored into the owning binding's frame slot, so a position
                // that names no binding has no destination. A012 and A015 own
                // the located rejections.
                let Some(var_name) = enclosing_var_name else {
                    cov_mark::hit!(wasm_codegen_slotless_array_literal_rejected);
                    self.poison(CodegenError::UnsupportedConstruct {
                        construct: "an array literal in a position that binds no variable"
                            .to_string(),
                        rule: "the compound-literal-position family (A012, A015)",
                        location: Some(arena[expr_id].location),
                    });
                    return;
                };
                let elements = elements.clone();
                self.lower_array_literal(arena, expr_id, &elements, var_name, ctx);
            }
            Expr::ArrayRepeat { value, .. } => {
                cov_mark::hit!(wasm_codegen_emit_array_repeat);
                // A repeat is an array literal and is stored the same way: into
                // the owning binding's frame slot, which a position that names
                // no binding does not have.
                let Some(var_name) = enclosing_var_name else {
                    self.poison(CodegenError::UnsupportedConstruct {
                        construct: "an array literal in a position that binds no variable"
                            .to_string(),
                        rule: "the compound-literal-position family (A012, A015)",
                        location: Some(arena[expr_id].location),
                    });
                    return;
                };
                self.lower_array_repeat(arena, expr_id, value, var_name, ctx);
            }
            Expr::BoolLiteral { value } => {
                self.func()
                    .instruction(&Instruction::I32Const(i32::from(value)));
            }
            Expr::Cast { expr: operand, .. } => {
                self.lower_cast_expression(arena, expr_id, operand, ctx);
            }
            Expr::StringLiteral { .. } => {
                cov_mark::hit!(wasm_codegen_string_literal_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: "a string literal".to_string(),
                    rule: "A048",
                    location: Some(arena[expr_id].location),
                });
            }
            Expr::NumberLiteral { ref value } => {
                let value = value.clone();
                self.lower_number_literal(arena, expr_id, &value, ctx);
            }
            // The unit value occupies no operand stack slot, so producing it is
            // producing nothing. The parser allocates this node for a bare
            // `return;` and for a literal `()`; both consuming positions take a
            // value of unit type, which is the empty operand sequence. `return`
            // emits the epilogue and `Return` on an empty stack, valid for a
            // function with no results, and an expression statement of unit type
            // emits no `Drop`.
            //
            // Every position where a unit value would have to be *stored* fails
            // earlier instead: a unit-typed binding in `lower_named_binding_init`,
            // a unit parameter and a unit field or array element in the frame
            // layout.
            Expr::UnitLiteral => {
                cov_mark::hit!(wasm_codegen_emit_unit_literal);
            }
            Expr::Identifier(ident_id) => {
                let name = &arena[ident_id].name;
                let slot = *self.locals_map.get(name).expect("Variable not found");
                self.emit_local_get(slot);
            }
            // A type application (`Q i32'`) standing in expression position. No
            // type declaration in the language takes type arguments, so this
            // names no definition to emit a call or a value for.
            Expr::Type(_) => {
                cov_mark::hit!(wasm_codegen_generic_type_expression_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: "a generic type in expression position".to_string(),
                    rule: "A051",
                    location: Some(arena[expr_id].location),
                });
            }
            Expr::Uzumaki => {
                let node_id = NodeId::Expr(expr_id);
                let type_info = ctx
                    .get_node_typeinfo(node_id)
                    .expect("Uzumaki expression must have type info");
                // A planned choice reads its parameter instead of drawing
                // through the `0xfc` opcode. For a scalar the parameter *is*
                // the value, so the domain normalization that follows is the
                // exact sequence a draw performs (sub-word wrap, bool `&1`,
                // enum `rem_u N`; a no-op for the full-width classes) and the
                // value the body observes stays inside the declared type's
                // value set. An aggregate keeps the whole aggregate lowering
                // below — frame slot, per-leaf offsets, store widths, domain
                // constraints and the trailing frame-pointer push are all
                // unchanged — and only swaps each leaf's draw for a read,
                // through the cursor threaded into the emitters.
                //
                // The two are told apart by the run's *kind*. A one-leaf
                // aggregate (`[i32; 1]`, a single-field struct) reserves
                // exactly one parameter, so a count test would take the scalar
                // path, skip the frame store, and bind a raw i32 where every
                // later access expects a pointer — in a module that still
                // validates.
                let mut cursor = match self
                    .current_choices
                    .as_ref()
                    .and_then(|plan| plan.run(expr_id))
                {
                    Some(ChoiceRun::Scalar(ordinal)) => {
                        cov_mark::hit!(wasm_codegen_choice_param_load);
                        let choice_local = self.choice_suffix_base + ordinal;
                        self.func()
                            .instruction(&Instruction::LocalGet(choice_local));
                        self.emit_uzumaki_domain_constraint(&type_info.kind, ctx);
                        return;
                    }
                    Some(ChoiceRun::Leaves { first, len }) => {
                        cov_mark::hit!(wasm_codegen_choice_leaf_cursor);
                        let plan = self
                            .current_choices
                            .as_ref()
                            .expect("the run was read from this plan");
                        Some(ChoiceCursor::open(
                            plan,
                            first,
                            len,
                            self.choice_suffix_base,
                        ))
                    }
                    None => None,
                };
                match &type_info.kind {
                    TypeInfoKind::Bool
                    | TypeInfoKind::Number(
                        NumberType::I8
                        | NumberType::U8
                        | NumberType::I16
                        | NumberType::U16
                        | NumberType::I32
                        | NumberType::U32,
                    )
                    | TypeInfoKind::Enum(_, _) => {
                        cov_mark::hit!(wasm_codegen_emit_uzumaki_i32);
                        self.emit_uzumaki(UZUMAKI_I32_OPCODE);
                        self.emit_uzumaki_domain_constraint(&type_info.kind, ctx);
                    }
                    TypeInfoKind::Number(NumberType::I64 | NumberType::U64) => {
                        cov_mark::hit!(wasm_codegen_emit_uzumaki_i64);
                        self.emit_uzumaki(UZUMAKI_I64_OPCODE);
                    }
                    // Two full-width draws, low word first: every pair of words
                    // is a 128-bit value of either signedness, so neither needs
                    // a domain constraint.
                    // In a `forall` body the plan supplies the pair as a
                    // two-parameter run, read through the cursor like the
                    // leaves of an aggregate.
                    TypeInfoKind::Number(NumberType::I128 | NumberType::U128) => {
                        cov_mark::hit!(wasm_codegen_emit_uzumaki_wide);
                        self.emit_choice_or_draw(&mut cursor, UZUMAKI_I64_OPCODE);
                        self.emit_choice_or_draw(&mut cursor, UZUMAKI_I64_OPCODE);
                    }
                    TypeInfoKind::Array(elem_type, length) => {
                        cov_mark::hit!(wasm_codegen_emit_array_uzumaki);
                        let length = *length;
                        let elem_type = elem_type.clone();
                        // A compound draw fills a frame slot leaf by leaf, and the
                        // slot is keyed by the binding that owns it, so there is
                        // nothing to fill where no binding names one. The rules
                        // below reject every such position with a source location.
                        let Some(var_name) = enclosing_var_name else {
                            cov_mark::hit!(wasm_codegen_slotless_array_uzumaki_rejected);
                            self.poison(CodegenError::UnsupportedConstruct {
                                construct: "an array `@` in a position that binds no variable"
                                    .to_string(),
                                rule: "the uzumaki-position family (A014, A038, A039, A040)",
                                location: Some(arena[expr_id].location),
                            });
                            return;
                        };
                        if let Err(e) = self.lower_array_uzumaki(
                            arena,
                            &elem_type,
                            length,
                            var_name,
                            ctx,
                            &mut cursor,
                        ) {
                            self.poison(e);
                            return;
                        }
                    }
                    TypeInfoKind::Struct(name, _) | TypeInfoKind::Custom(name) => {
                        cov_mark::hit!(wasm_codegen_emit_struct_uzumaki);
                        let name = name.clone();
                        let Some(var_name) = enclosing_var_name else {
                            cov_mark::hit!(wasm_codegen_slotless_struct_uzumaki_rejected);
                            self.poison(CodegenError::UnsupportedConstruct {
                                construct: "a struct `@` in a position that binds no variable"
                                    .to_string(),
                                rule: "the uzumaki-position family (A014, A038, A039, A040)",
                                location: Some(arena[expr_id].location),
                            });
                            return;
                        };
                        if let Err(e) = self.lower_struct_uzumaki(ctx, &name, var_name, &mut cursor)
                        {
                            self.poison(e);
                            return;
                        }
                    }
                    // The remaining kinds have no value a draw could produce:
                    // `string` and `()` have no representation in memory at all,
                    // and a generic, function or spec type names no layout. A048
                    // and A049 reject the first two with a source location; the
                    // type checker rejects a draw at any of the rest.
                    ref other => {
                        cov_mark::hit!(wasm_codegen_undrawable_uzumaki_rejected);
                        let rule = match other {
                            TypeInfoKind::String => "A048",
                            TypeInfoKind::Unit => "A049",
                            _ => "the type checker",
                        };
                        self.poison(CodegenError::UnsupportedConstruct {
                            construct: format!(
                                "an `@` over `{other}`, a type with no value representation"
                            ),
                            rule,
                            location: Some(arena[expr_id].location),
                        });
                        return;
                    }
                }
                if let Some(cursor) = cursor {
                    cursor.finish();
                }
            }
        }
    }

    /// Lowers the call `call_expr_id`, whose callee expression is `function`.
    ///
    /// A callee returning a 128-bit integer takes the frame's staging region as
    /// its hidden result pointer, pushed ahead of the receiver and the written
    /// arguments, and the two words it stored there are loaded back onto the
    /// operand stack straight after the call, unless `wide_result` discards
    /// them. Loading at once is what lets one region serve every such call in
    /// the body: no other call runs between the store and the load.
    fn lower_call(
        &mut self,
        arena: &AstArena,
        call_expr_id: ExprId,
        function: ExprId,
        args: &[(Option<IdentId>, ExprId)],
        ctx: &TypedContext,
        wide_result: WideResult,
    ) {
        let resolved = self.resolve_function_callee(arena, function, ctx);
        let staging = resolved
            .as_ref()
            .is_some_and(|callee| self.callee_returns_wide(callee, ctx))
            .then(|| self.wide_result_staging());
        if let Some((frame_ptr_local, offset)) = staging {
            cov_mark::hit!(wasm_codegen_emit_wide_result_call);
            self.func().instruction(&Instruction::LocalGet(frame_ptr_local));
            if offset > 0 {
                #[allow(clippy::cast_possible_wrap)]
                self.func().instruction(&Instruction::I32Const(offset as i32));
                self.func().instruction(&Instruction::I32Add);
            }
        }
        match resolved {
            Some(ResolvedCallee::InstanceMethod {
                receiver_expr_id,
                method_name_id,
                ..
            }) => {
                self.lower_instance_method_call(
                    arena,
                    receiver_expr_id,
                    method_name_id,
                    args,
                    ctx,
                    None,
                );
            }
            Some(ResolvedCallee::AssociatedFunction { key, .. }) => {
                self.lower_associated_function_call(arena, &key, args, ctx, None);
            }
            // Call lowering already reports its failures as typed errors,
            // each naming the type-checker guarantee it rests on, so the
            // error value itself is what gets recorded — folding them into
            // one message would lose the distinctions they draw.
            Some(ResolvedCallee::Function(ref name)) => {
                if let Err(e) = self.lower_function_call(arena, call_expr_id, name, args, ctx) {
                    self.poison(e);
                }
            }
            Some(ResolvedCallee::QualifiedFunction(ref key)) => {
                if let Err(e) = self.lower_qualified_function_call(arena, key, args, ctx) {
                    self.poison(e);
                }
            }
            None => {
                // The callee did not resolve to any known call form. The
                // only way to reach here is a call the type-checker should
                // have rejected — notably a qualified path to a proof-only
                // `spec`-inner function or `spec`-inner-struct associated
                // function, which has no executable index. Higher-order
                // calls are not a language feature, so this is never valid
                // input; refuse rather than emit a malformed module.
                cov_mark::hit!(wasm_codegen_unresolved_callee_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: "a call whose callee resolves to no lowerable form (a \
                                qualified path to a proof-only specification function \
                                has no executable index)"
                        .to_string(),
                    rule: "the type checker",
                    location: Some(arena[call_expr_id].location),
                });
            }
        }

        if let (Some((frame_ptr_local, offset)), WideResult::Load) = (staging, wide_result) {
            wide::emit_load_at(self.func(), frame_ptr_local, u64::from(offset));
        }
    }

    /// The frame-pointer local and the frame offset of the staging region a
    /// call to a 128-bit-returning function, or to a 128-bit routine, passes
    /// as its result pointer.
    ///
    /// # Panics
    ///
    /// When the function has no such region, which means the frame scan and
    /// call lowering disagree about whether the body makes such a call.
    fn wide_result_staging(&self) -> (u32, u32) {
        let layout = self.frame_layout.as_ref().expect(
            "a body calling a 128-bit-returning function or routine has a frame for its result \
             staging",
        );
        let offset = layout.wide_ret_offset.expect(
            "the frame scan reserves result staging in every body calling a 128-bit-returning \
             function or routine",
        );
        (layout.frame_ptr_local, offset)
    }

    /// Resolves the callee of a `FunctionCall` expression into a [`ResolvedCallee`].
    ///
    /// Given the `function` expression of a `FunctionCall` AST node, determines
    /// which of the three call patterns it represents and resolves the corresponding
    /// WASM function name. Returns `None` if the expression does not match any
    /// known callee pattern (e.g., higher-order calls).
    fn resolve_function_callee(
        &self,
        arena: &AstArena,
        function_expr_id: ExprId,
        ctx: &TypedContext,
    ) -> Option<ResolvedCallee> {
        Self::resolve_function_callee_in(arena, ctx, function_expr_id, self.scope(), &|key| {
            self.func_name_to_idx.contains_key(key)
        })
    }

    /// The scope the function currently being compiled resolves its calls in.
    fn scope(&self) -> CalleeScope<'_> {
        CalleeScope {
            module_path: &self.current_module_path,
            spec_name: self.current_spec.as_deref(),
        }
    }

    /// [`Self::resolve_function_callee`] against an explicit scope and an
    /// explicit registry of the keys that name a compiled function.
    ///
    /// The two parameters are exactly the state the `&self` form reads, lifted
    /// out so a caller other than the emitter — one walking a call chain, whose
    /// scope changes at every hop and whose registry is the specification
    /// pass's own index — resolves a call the same way the emitter does instead
    /// of re-deriving the rule and drifting from it.
    pub(crate) fn resolve_function_callee_in(
        arena: &AstArena,
        ctx: &TypedContext,
        function_expr_id: ExprId,
        scope: CalleeScope<'_>,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> Option<ResolvedCallee> {
        // The type checker resolved every cross-file call — including paths that
        // cross `pub use` re-exports — to the callee's defining file. When the
        // callee lives in a *different* file than the one being compiled, trust
        // that recorded target: it names the file the registration pass keyed
        // the function under, which the call site's own bare-name resolution
        // cannot reach (an item import binds a name whose definition is
        // elsewhere; a qualified path crosses re-exports). A same-file call is
        // left to the normal resolution below so its lowering — and byte
        // output — is identical to a single-file program. Trusting the recorded
        // target for a `TypeMemberAccess` chain also distinguishes a qualified
        // function path (`math::arith::add`) from a struct associated function
        // (`Point::new`), which share that expression shape.
        // A namespace-qualified associated call (`geo::Point::new(...)`) was
        // resolved by the type checker to a struct method whose mangled name is
        // keyed by the struct's defining file. Its `TypeMemberAccess` expression
        // (`geo::Point::new`) is not a plain type the bare-name resolution can
        // read, so the recorded target — carrying the struct name and defining
        // file — is the source of truth.
        // A cross-file associated call — a namespace-qualified `geo::Point::new`,
        // an item-imported `A::make()` whose `A` is defined elsewhere, or an
        // entry-file assoc reached via `root::Type::m()`. The recorded target
        // names the struct's defining file, which the call site's bare-name
        // resolution cannot reach. A *same-file* associated call (`module_path ==
        // current`) is left to the `TypeMemberAccess` arm below so its spec-aware
        // lookup still finds a spec-inner struct's associated function (registered
        // as a `SpecMethod`, not a top-level `Method`); routing it by a plain
        // `method_in` key here would miss that registration.
        if let Some(target) = ctx.call_target(function_expr_id)
            && let Some(struct_name) = &target.receiver_struct
            && target.module_path != scope.module_path
            && matches!(&arena[function_expr_id].kind, Expr::TypeMemberAccess { .. })
        {
            let key = FnKey::method_in(
                target.module_path.clone(),
                struct_name.clone(),
                target.name.clone(),
            );
            return Some(ResolvedCallee::AssociatedFunction { key });
        }
        // A cross-file *free* function reached by item import or bare path. An
        // instance-method call (`recv.method()`) also records a cross-file target
        // now that dispatch is canonical-key-driven, but it carries a receiver
        // struct and must lower as a method (via the `MemberAccess` arm below),
        // not a free function — so this free-function branch excludes it.
        if let Some(target) = ctx.call_target(function_expr_id)
            && target.receiver_struct.is_none()
            && target.module_path != scope.module_path
        {
            let key = FnKey::free_in(target.module_path.clone(), target.name.clone());
            return Some(ResolvedCallee::QualifiedFunction(key));
        }
        // A same-file free function reached through a `::` namespace path —
        // `root::helper()` for an entry item imported via `use root;` (#63). The
        // recorded target is a free function (no receiver struct) whose defining
        // file is the one being compiled, so the cross-file branch above did not
        // fire. Its `TypeMemberAccess` expression (`root::helper`) is not a struct
        // associated function, so route it by key rather than letting the
        // `TypeMemberAccess` arm below mis-resolve it as a method and return
        // `None`. The key equals the one a bare `helper()` call resolves to, so
        // the lowering is identical.
        if let Some(target) = ctx.call_target(function_expr_id)
            && target.receiver_struct.is_none()
            && matches!(&arena[function_expr_id].kind, Expr::TypeMemberAccess { .. })
        {
            let key = FnKey::free_in(target.module_path.clone(), target.name.clone());
            return Some(ResolvedCallee::QualifiedFunction(key));
        }
        match &arena[function_expr_id].kind {
            Expr::Identifier(ident_id) => {
                Some(ResolvedCallee::Function(arena[*ident_id].name.clone()))
            }
            Expr::TypeMemberAccess {
                expr: type_expr,
                name: method_name,
            } => {
                let key = Self::associated_fn_key_in(
                    arena,
                    ctx,
                    *type_expr,
                    *method_name,
                    scope,
                    registered,
                )?;
                Some(ResolvedCallee::AssociatedFunction { key })
            }
            Expr::MemberAccess {
                expr: receiver,
                name: method_name,
            } => {
                let key =
                    Self::method_fn_key_in(arena, ctx, *receiver, *method_name, scope, registered)?;
                Some(ResolvedCallee::InstanceMethod {
                    key,
                    receiver_expr_id: *receiver,
                    method_name_id: *method_name,
                })
            }
            _ => None,
        }
    }

    /// Lowers a plain function call to a WASM `call` instruction.
    ///
    /// When called from within a spec-inner function the lookup tries the
    /// mangled `"<spec>.<callee>"` key first so sibling calls resolve to the
    /// spec's own definition before falling back to a top-level fn of the
    /// same bare name.
    ///
    /// `call_expr_id` is the call expression itself, whose recorded type is the
    /// callee's result type.
    fn lower_function_call(
        &mut self,
        arena: &AstArena,
        call_expr_id: ExprId,
        callee_name: &str,
        call_args: &[(Option<IdentId>, ExprId)],
        ctx: &TypedContext,
    ) -> Result<(), CodegenError> {
        cov_mark::hit!(wasm_codegen_emit_function_call);

        for (_label, arg_expr_id) in call_args {
            self.lower_expression(arena, *arg_expr_id, ctx, None);
        }

        // An `external fn` call targets its import index (0..N) rather than a
        // local function index. Imports never participate in spec-mangled
        // lookup, so this probe precedes the free-callee resolution.
        match self.extern_call_scope(ctx).import_target(callee_name) {
            Some(import_idx) => {
                cov_mark::hit!(wasm_codegen_emit_extern_call);
                self.func().instruction(&Instruction::Call(import_idx));
                // The result crosses the same ABI boundary an exported
                // function's parameters do, in the other direction: the foreign
                // body may return any i32 bit pattern for a narrow integer, and
                // nothing it runs is compiled to this module's convention that a
                // narrow value is normalized where it is produced. The result is
                // canonicalized here, with the shapes the entry prologue uses, so
                // no narrow value outside its type reaches the body — which the
                // range analysis A056 relies on when it proves an index in
                // bounds by its type alone. `bool` and enum results are not
                // touched: neither can index an array, and what each should mean
                // off its domain is a separate question.
                if let Some(result) = ctx.get_node_typeinfo(NodeId::Expr(call_expr_id))
                    && memory::emit_sub_i32_narrowing(self.func(), &result.kind)
                {
                    cov_mark::hit!(wasm_codegen_extern_result_normalization);
                }
                return Ok(());
            }
            None if self.names_a_registered_import(callee_name) => {
                cov_mark::hit!(wasm_codegen_extern_out_of_scope);
            }
            None => {}
        }

        let func_idx = self
            .resolve_free_callee_idx(callee_name)
            .ok_or_else(|| CodegenError::UnknownFunction(callee_name.to_owned()))?;

        self.func().instruction(&Instruction::Call(func_idx));
        Ok(())
    }

    /// Lowers a call whose target was resolved by the type checker to a specific
    /// (possibly cross-file) function, identified by its already file-qualified
    /// [`FnKey`]. Used for item-imported bare calls and qualified paths.
    ///
    /// A missing index is an internal invariant violation: the type checker
    /// rejects every call it cannot lower (a qualified path to a proof-only spec
    /// function among them), so by the time codegen runs the key must be
    /// registered. This returns [`CodegenError::UnknownFunction`] rather than
    /// panicking on a miss, keeping codegen from crashing if a future change ever
    /// reopens a path the type checker forgot to gate.
    fn lower_qualified_function_call(
        &mut self,
        arena: &AstArena,
        key: &FnKey,
        call_args: &[(Option<IdentId>, ExprId)],
        ctx: &TypedContext,
    ) -> Result<(), CodegenError> {
        cov_mark::hit!(wasm_codegen_emit_qualified_function_call);

        for (_label, arg_expr_id) in call_args {
            self.lower_expression(arena, *arg_expr_id, ctx, None);
        }

        let func_idx = self
            .resolve_idx_by_key(key)
            .ok_or_else(|| CodegenError::UnknownFunction(key.to_string()))?;

        self.func().instruction(&Instruction::Call(func_idx));
        Ok(())
    }

    /// The scope a bare callee name in the function currently being compiled
    /// resolves against, together with the imports `register_imports` left.
    fn extern_call_scope<'a>(&'a self, ctx: &'a TypedContext) -> ExternCallScope<'a> {
        ExternCallScope {
            index: ctx.extern_index(),
            module_path: &self.current_module_path,
            spec: self.current_spec.as_deref(),
            imports: &self.extern_import_idx,
        }
    }

    /// Whether a probe by bare name over the registered imports would have
    /// matched `callee_name`.
    ///
    /// An import's field is the name of the `external fn` that bound it — a
    /// `use { f } from m;` clause matches declarations by that very name — so
    /// this is exactly the answer a whole-program name map would give. It is
    /// asked only once [`ExternCallScope::import_target`] has already decided,
    /// to record that the two disagreed: the name is a bound extern somewhere
    /// in the program, and is not one here. Nothing depends on the answer;
    /// without the mark this case is indistinguishable at compile time from an
    /// ordinary local call, and a regression that widened the scope back out
    /// would surface only as a wrong value at run time.
    fn names_a_registered_import(&self, callee_name: &str) -> bool {
        self.imports.iter().any(|entry| entry.field == callee_name)
    }

    /// Resolves a free-function bare name to its WASM function index,
    /// preferring the spec-mangled key when inside a spec scope, then the
    /// current file's qualified key. This is the fallback for a same-file call
    /// the type checker did not record a target for; cross-file targets resolve
    /// through [`ResolvedCallee::QualifiedFunction`].
    fn resolve_free_callee_idx(&self, callee_name: &str) -> Option<u32> {
        let key = Self::free_callee_key_in(self.scope(), callee_name, &|key| {
            self.func_name_to_idx.contains_key(key)
        });
        self.func_name_to_idx.get(&key).copied()
    }

    /// The [`FnKey`] a bare free-function name resolves to in `scope`: the
    /// specification-mangled sibling key when one is registered, otherwise the
    /// scope's own file-qualified free key.
    ///
    /// The fallback is returned whether or not it names anything, so the caller
    /// that owns the registry decides what a miss means — an unknown callee is
    /// an aborted lowering for the emitter and a fail-closed rejection for the
    /// reachability rule, and neither answer belongs here.
    pub(crate) fn free_callee_key_in(
        scope: CalleeScope<'_>,
        callee_name: &str,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> FnKey {
        if let Some(spec) = scope.spec_name {
            let key = FnKey::spec_free_folded(scope.module_path, spec, callee_name);
            if registered(&key) {
                return key;
            }
        }
        FnKey::free_in(scope.module_path.to_vec(), callee_name)
    }

    /// Resolves a callee `FnKey` directly to its WASM function index. Used
    /// when the key has already been determined (method calls).
    fn resolve_idx_by_key(&self, key: &FnKey) -> Option<u32> {
        self.func_name_to_idx.get(key).copied()
    }

    /// Returns `true` if a free-function bare name resolves to a function
    /// with sret (array or struct) return, accounting for the current spec
    /// scope.
    fn is_sret_free(&self, callee_name: &str) -> bool {
        if let Some(spec) = self.current_spec.as_deref() {
            let key = FnKey::spec_free_folded(&self.current_module_path, spec, callee_name);
            if self.func_array_returns.contains_key(&key)
                || self.func_struct_returns.contains_key(&key)
            {
                return true;
            }
        }
        let key = FnKey::free_in(self.current_module_path.clone(), callee_name);
        self.func_array_returns.contains_key(&key)
            || self.func_struct_returns.contains_key(&key)
    }

    /// Returns `true` if a [`FnKey`] resolves to a function with sret
    /// (array or struct) return.
    fn is_sret_by_key(&self, key: &FnKey) -> bool {
        self.func_array_returns.contains_key(key)
            || self.func_struct_returns.contains_key(key)
    }

    /// Resolves a callee for either case in [`ResolvedCallee`]: free
    /// functions take the spec-aware free-name path, methods look up by
    /// the already-determined [`FnKey`].
    fn resolve_callee(&self, resolved: &ResolvedCallee) -> Option<u32> {
        match resolved {
            ResolvedCallee::Function(name) => self.resolve_free_callee_idx(name),
            ResolvedCallee::QualifiedFunction(key)
            | ResolvedCallee::AssociatedFunction { key, .. }
            | ResolvedCallee::InstanceMethod { key, .. } => self.resolve_idx_by_key(key),
        }
    }

    /// Returns `true` if a [`ResolvedCallee`] resolves to a function with sret
    /// (array or struct) return.
    fn callee_is_sret(&self, resolved: &ResolvedCallee) -> bool {
        match resolved {
            ResolvedCallee::Function(name) => self.is_sret_free(name),
            ResolvedCallee::QualifiedFunction(key)
            | ResolvedCallee::AssociatedFunction { key, .. }
            | ResolvedCallee::InstanceMethod { key, .. } => self.is_sret_by_key(key),
        }
    }

    /// Whether a [`ResolvedCallee`] returns a 128-bit integer through a result
    /// pointer.
    ///
    /// A bare name resolves the way [`Self::lower_function_call`] resolves it:
    /// to the `external fn` it binds in this scope first — which never returns
    /// one, since an `external fn` declaring a 128-bit result is refused at
    /// registration — and to the free function otherwise.
    fn callee_returns_wide(&self, resolved: &ResolvedCallee, ctx: &TypedContext) -> bool {
        match resolved {
            ResolvedCallee::Function(name) => {
                self.extern_call_scope(ctx).import_target(name).is_none()
                    && self.func_wide_returns.contains(&Self::free_callee_key_in(
                        self.scope(),
                        name,
                        &|key| self.func_name_to_idx.contains_key(key),
                    ))
            }
            ResolvedCallee::QualifiedFunction(key)
            | ResolvedCallee::AssociatedFunction { key, .. }
            | ResolvedCallee::InstanceMethod { key, .. } => self.func_wide_returns.contains(key),
        }
    }

    /// Resolves the registered [`FnKey`] for an instance method call.
    ///
    /// Given the receiver expression and method name, determines the receiver's struct type
    /// from the type context and probes [`Self::func_name_to_idx`] via
    /// [`Self::lookup_method_fn_key`]. When the call site lives inside a spec
    /// scope, the `FnKey::SpecMethod` candidate is tried first; otherwise the
    /// top-level `FnKey::Method` candidate is used. Returns `None` if the
    /// receiver has no type info or the method is not registered.
    fn resolve_method_fn_key(
        &self,
        arena: &AstArena,
        receiver_expr_id: ExprId,
        method_name_id: IdentId,
        ctx: &TypedContext,
    ) -> Option<FnKey> {
        Self::method_fn_key_in(
            arena,
            ctx,
            receiver_expr_id,
            method_name_id,
            self.scope(),
            &|key| self.func_name_to_idx.contains_key(key),
        )
    }

    /// [`Self::resolve_method_fn_key`] against an explicit scope and registry.
    fn method_fn_key_in(
        arena: &AstArena,
        ctx: &TypedContext,
        receiver_expr_id: ExprId,
        method_name_id: IdentId,
        scope: CalleeScope<'_>,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> Option<FnKey> {
        let method_name = &arena[method_name_id].name;
        let receiver_type = ctx.get_node_typeinfo(NodeId::Expr(receiver_expr_id))?;
        // The receiver carries its struct's canonical identity (`Struct(bare, key)`).
        // Resolving the method by the key — rather than the bare name from the call
        // site's scope — keeps dispatch on the value's actual struct when a
        // same-named struct exists in another file. A keyless `Custom` receiver
        // (spec-inner or forward reference) has no canonical key, so it falls back to
        // the call-site bare-name path.
        match &receiver_type.kind {
            TypeInfoKind::Struct(struct_name, canonical_key) => Self::lookup_method_fn_key_by_key(
                struct_name,
                canonical_key,
                method_name,
                ctx,
                scope,
                registered,
            ),
            TypeInfoKind::Custom(struct_name) => {
                Self::lookup_method_fn_key(struct_name, method_name, ctx, scope, registered)
            }
            _ => None,
        }
    }

    /// Returns the defining-file module path of the struct named `struct_name`
    /// as seen from the file currently being compiled. A method's mangled name
    /// is qualified by the struct's defining file; if the struct can't be
    /// resolved (it should always resolve post-type-check) the current file is
    /// assumed so single-file behavior is unaffected.
    fn struct_defining_module_path(
        struct_name: &str,
        ctx: &TypedContext,
        scope: CalleeScope<'_>,
    ) -> Vec<String> {
        ctx.struct_module_path(struct_name, scope.module_path)
            .unwrap_or_else(|| scope.module_path.to_vec())
    }

    /// Spec-aware method lookup. Constructs the candidate [`FnKey`] directly
    /// (the value `FnKey` already encodes the (spec, struct, method) triple
    /// that used to live in a separate `method_mangled_names` lookup map) and
    /// probes [`Self::func_name_to_idx`] for it. When a spec is active, the
    /// `SpecMethod` candidate is tried first so an intra-spec method call
    /// resolves to the spec-inner registration; otherwise — or on miss — the
    /// top-level `Method` candidate is tried. The top-level `Method` key is
    /// qualified by the struct's defining file so a method on a struct in an
    /// imported file resolves to that file's registration.
    fn lookup_method_fn_key(
        struct_name: &str,
        method_name: &str,
        ctx: &TypedContext,
        scope: CalleeScope<'_>,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> Option<FnKey> {
        if let Some(spec) = scope.spec_name {
            let candidate =
                FnKey::spec_method_folded(scope.module_path, spec, struct_name, method_name);
            if registered(&candidate) {
                return Some(candidate);
            }
        }
        let module_path = Self::struct_defining_module_path(struct_name, ctx, scope);
        let candidate = FnKey::method_in(module_path, struct_name, method_name);
        registered(&candidate).then_some(candidate)
    }

    /// Spec-aware method lookup keyed by the receiver's **canonical struct key**.
    ///
    /// Unlike [`Self::lookup_method_fn_key`], the file-qualified `Method`
    /// candidate is tried *before* the active spec's `SpecMethod` candidate. The
    /// receiver's canonical key (`lib::ext::Helper`) names the exact struct the
    /// value has, so the method registered under that struct's own defining file
    /// is the authoritative target — even inside a spec that happens to define its
    /// own same-named struct. Probing the spec first would resolve a cross-file
    /// `lib::ext::Helper.tag` to the spec's own `Helper.tag` (a wrong callee, and
    /// an out-of-bounds field load when the layouts differ), since the spec probe
    /// keys only by the bare name.
    ///
    /// The spec probe is reached only as a fallback, when no file-qualified
    /// `Method` candidate exists for the receiver's struct: that is exactly the
    /// case of a spec-inner struct (whose methods register as `SpecMethod`, never
    /// as a top-level `Method`), so the spec's own inner-struct method still
    /// dispatches to itself with no over-correction.
    ///
    /// A key that does not resolve to a defining file (defensive: it always should
    /// post-type-check) falls back to the bare-name path so behavior is never
    /// worse than before.
    fn lookup_method_fn_key_by_key(
        struct_name: &str,
        canonical_key: &str,
        method_name: &str,
        ctx: &TypedContext,
        scope: CalleeScope<'_>,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> Option<FnKey> {
        let Some(module_path) = ctx.module_path_of_struct_key(canonical_key) else {
            // A struct receiver always carries a key that resolves post-type-check;
            // a miss means an upstream invariant broke. The bare-name path is the
            // safe degrade, but surface the violation in test/debug builds.
            debug_assert!(
                false,
                "struct receiver `{struct_name}` has canonical key `{canonical_key}` \
                 with no resolvable defining struct after type-checking"
            );
            return Self::lookup_method_fn_key(struct_name, method_name, ctx, scope, registered);
        };
        let method_candidate = FnKey::method_in(module_path, struct_name, method_name);
        if registered(&method_candidate) {
            return Some(method_candidate);
        }
        // No top-level method for this struct identity: the receiver is the active
        // spec's own inner struct (its methods register only as `SpecMethod`).
        if let Some(spec) = scope.spec_name {
            let candidate =
                FnKey::spec_method_folded(scope.module_path, spec, struct_name, method_name);
            if registered(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    /// Lowers an instance method call (`receiver.method(args)`) to WASM instructions.
    ///
    /// Resolves the receiver's struct type, looks up the mangled method name
    /// (`TypeName.method_name`), pushes the receiver as the implicit `self`
    /// argument, then pushes user arguments, and emits `call`.
    ///
    /// When the method returns a compound type (struct or array), the sret calling
    /// convention is used. If `sret_local` is `Some(local_idx)`, the local at that
    /// index holds the sret destination pointer and is pushed as the first WASM
    /// argument before the receiver. If `sret_local` is `None` and the method
    /// returns a compound type, this is a codegen limitation (expression-position
    /// compound-returning method calls require temporary frame allocation).
    fn lower_instance_method_call(
        &mut self,
        arena: &AstArena,
        receiver_expr_id: ExprId,
        method_name_id: IdentId,
        call_args: &[(Option<IdentId>, ExprId)],
        ctx: &TypedContext,
        sret_local: Option<u32>,
    ) {
        cov_mark::hit!(wasm_codegen_emit_instance_method_call);

        let Some(fn_key) =
            self.resolve_method_fn_key(arena, receiver_expr_id, method_name_id, ctx)
        else {
            let method_name = arena[method_name_id].name.clone();
            self.poison(CodegenError::UnsupportedConstruct {
                construct: format!(
                    "a call to method `{method_name}` on a receiver with no type info or a \
                     non-struct type"
                ),
                rule: "the type checker",
                location: Some(arena[receiver_expr_id].location),
            });
            return;
        };

        let is_sret = self.is_sret_by_key(&fn_key);

        let Some(func_idx) = self.resolve_idx_by_key(&fn_key) else {
            self.poison(CodegenError::UnknownFunction(fn_key.to_string()));
            return;
        };

        if is_sret {
            cov_mark::hit!(wasm_codegen_emit_instance_method_sret);
            let Some(sret_idx) = sret_local else {
                cov_mark::hit!(wasm_codegen_slotless_compound_method_call_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: format!(
                        "a call to the compound-returning method `{fn_key}` in a position with \
                         no destination to write the result into (only a variable \
                         initializer and a `return` provide one)"
                    ),
                    rule: "the compound-return position family (A016, A017, A018)",
                    location: Some(arena[receiver_expr_id].location),
                });
                return;
            };
            self.func().instruction(&Instruction::LocalGet(sret_idx));
        }

        // Push receiver as the implicit `self` argument. It lands in the callee's
        // first parameter slot (behind the sret pointer when there is one), which
        // the frontend reserves for the receiver and the callee's parameter
        // emission asserts.
        self.lower_expression(arena, receiver_expr_id, ctx, None);

        // Push user arguments
        for (_label, arg_expr_id) in call_args {
            self.lower_expression(arena, *arg_expr_id, ctx, None);
        }

        self.func().instruction(&Instruction::Call(func_idx));
    }

    /// Extracts the type name from the `expr` part of a `TypeMemberAccess` expression.
    ///
    /// Handles `Expr::Type(TypeId)` with `TypeNode::Custom(ident_id)` and
    /// `Expr::Identifier(ident_id)` patterns, matching the type-checker's resolution logic.
    /// Parentheses are peeled, because `(P)::mk()` names the callee `P::mk()` names and
    /// the type checker reads it that way: a head readable there but not here reaches the
    /// refusal for a callee with no lowerable form on a call the type checker accepted.
    /// A type application is deliberately unreadable here, so that a head naming one
    /// reaches a refusal rather than being lowered through its base.
    fn extract_type_name_from_type_expr(arena: &AstArena, type_expr_id: ExprId) -> Option<String> {
        match &arena[arena.peel_transparent(type_expr_id)].kind {
            Expr::Type(ty_id) => match &arena[*ty_id].kind {
                TypeNode::Custom(ident_id) => Some(arena[*ident_id].name.clone()),
                _ => None,
            },
            Expr::Identifier(ident_id) => Some(arena[*ident_id].name.clone()),
            _ => None,
        }
    }

    /// Resolves the registered [`FnKey`] for an associated function call (`Type::method()`).
    ///
    /// Extracts the type name from the expression, then performs the same
    /// spec-aware [`FnKey`] candidate probe as [`Self::lookup_method_fn_key`].
    /// Returns `None` if the type name cannot be extracted or the method is
    /// not registered in either scope.
    fn associated_fn_key_in(
        arena: &AstArena,
        ctx: &TypedContext,
        type_expr_id: ExprId,
        method_name_id: IdentId,
        scope: CalleeScope<'_>,
        registered: &impl Fn(&FnKey) -> bool,
    ) -> Option<FnKey> {
        let type_name = Self::extract_type_name_from_type_expr(arena, type_expr_id)?;
        let method_name = &arena[method_name_id].name;
        Self::lookup_method_fn_key(&type_name, method_name, ctx, scope, registered)
    }

    /// Lowers an associated function call (`Type::method(args)`) to WASM instructions.
    ///
    /// Associated functions have no `self` parameter. The callee is resolved via
    /// the type name and method name, probed against [`Self::func_name_to_idx`],
    /// and called with only the user-provided arguments.
    ///
    /// When the method returns a compound type (struct or array), the sret calling
    /// convention is used. If `sret_local` is `Some(local_idx)`, the local at that
    /// index holds the sret destination pointer and is pushed as the first WASM
    /// argument. If `sret_local` is `None` and the method returns a compound type,
    /// this is a codegen limitation (expression-position compound-returning method
    /// calls require temporary frame allocation).
    fn lower_associated_function_call(
        &mut self,
        arena: &AstArena,
        fn_key: &FnKey,
        call_args: &[(Option<IdentId>, ExprId)],
        ctx: &TypedContext,
        sret_local: Option<u32>,
    ) {
        cov_mark::hit!(wasm_codegen_emit_associated_function_call);

        let is_sret = self.is_sret_by_key(fn_key);

        let Some(func_idx) = self.resolve_idx_by_key(fn_key) else {
            self.poison(CodegenError::UnknownFunction(fn_key.to_string()));
            return;
        };

        if is_sret {
            cov_mark::hit!(wasm_codegen_emit_associated_function_sret);
            let Some(sret_idx) = sret_local else {
                cov_mark::hit!(wasm_codegen_slotless_compound_associated_call_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: format!(
                        "a call to the compound-returning associated function `{fn_key}` in a \
                         position with no destination to write the result into (only a \
                         variable initializer and a `return` provide one)"
                    ),
                    rule: "the compound-return position family (A016, A017, A018)",
                    location: None,
                });
                return;
            };
            self.func().instruction(&Instruction::LocalGet(sret_idx));
        }

        for (_label, arg_expr_id) in call_args {
            self.lower_expression(arena, *arg_expr_id, ctx, None);
        }

        self.func().instruction(&Instruction::Call(func_idx));
    }

    /// Aborts if `left` assigns into a compound parameter that
    /// [`Self::compute_frame_layout`] gave no frame slot.
    ///
    /// A compound parameter without a slot is one [`Self::param_is_written`]
    /// reported as never assigned, so the callee reads it straight through the
    /// caller's pointer. An assignment reaching it would store into the caller's
    /// memory — exactly the value-semantics violation the entry copy exists to
    /// prevent — and the destination gates below key on slot presence, so it
    /// would silently take the scalar `local.set` branch instead. Failing here
    /// turns a divergence between that scan and assignment lowering into a
    /// compiler abort rather than a miscompile.
    fn assert_assign_target_has_slot(&self, arena: &AstArena, left: ExprId) {
        for name in &self.compound_params {
            if !Self::expr_root_is(arena, left, name) {
                continue;
            }
            let has_slot = self.frame_layout.as_ref().is_some_and(|layout| {
                layout.struct_offsets.contains_key(name) || layout.array_offsets.contains_key(name)
            });
            assert!(
                has_slot,
                "assignment targets compound parameter `{name}`, which `param_is_written` \
                 reported as never assigned, so `compute_frame_layout` gave it no frame slot \
                 and it still points at the caller's memory",
            );
        }
    }

    /// Lowers an assignment statement.
    fn lower_assign_statement(
        &mut self,
        arena: &AstArena,
        left: ExprId,
        right: ExprId,
        ctx: &TypedContext,
    ) {
        if self.poisoned.is_some() {
            return;
        }
        self.assert_assign_target_has_slot(arena, left);
        match &arena[left].kind {
            Expr::Identifier(ident_id) => {
                cov_mark::hit!(wasm_codegen_emit_assign_identifier);
                let name = &arena[*ident_id].name;
                let slot = *self
                    .locals_map
                    .get(name)
                    .expect("Assignment target variable not found");
                let is_struct_literal = matches!(&arena[right].kind, Expr::StructLiteral { .. });
                let is_struct_type = self
                    .frame_layout
                    .as_ref()
                    .is_some_and(|layout| layout.struct_offsets.contains_key(name));
                let is_array_literal = matches!(
                    &arena[right].kind,
                    Expr::ArrayLiteral { .. } | Expr::ArrayRepeat { .. }
                );
                let is_array_type = self
                    .frame_layout
                    .as_ref()
                    .is_some_and(|layout| layout.array_offsets.contains_key(name));
                // A literal RHS that reads the destination must be evaluated against
                // the pre-assignment state: storing field-by-field into the
                // destination's own slot would let a later initializer read data an
                // earlier one already clobbered. Such literals are staged in the
                // frame's scratch region and copied over instead.
                let self_ref = match &arena[right].kind {
                    Expr::StructLiteral { fields, .. } => fields
                        .iter()
                        .any(|(_, fe)| Self::expr_reads_var(arena, *fe, name)),
                    Expr::ArrayLiteral { .. } | Expr::ArrayRepeat { .. } => {
                        Self::array_value_reads_var(arena, right, name)
                    }
                    _ => false,
                };
                if is_struct_literal && !self_ref {
                    self.lower_expression(arena, right, ctx, Some(name));
                    self.func().instruction(&Instruction::Drop);
                } else if is_struct_literal {
                    self.lower_self_ref_struct_reassign(arena, right, name, slot.single(), ctx);
                } else if is_struct_type {
                    let layout = self.frame_layout.as_ref().unwrap();
                    let dest_slot = &layout.struct_offsets[name];
                    let byte_size = dest_slot.total_size;
                    // dest = local (already points to frame slot)
                    self.func().instruction(&Instruction::LocalGet(slot.single()));
                    // src = RHS expression (struct pointer)
                    self.lower_expression(arena, right, ctx, None);
                    self.emit_memory_copy(byte_size);
                } else if is_array_literal && !self_ref {
                    self.lower_expression(arena, right, ctx, Some(name));
                    self.func().instruction(&Instruction::Drop);
                } else if is_array_literal {
                    self.lower_self_ref_array_reassign(arena, right, name, slot.single(), ctx);
                } else if is_array_type {
                    let layout = self.frame_layout.as_ref().unwrap();
                    let dest_slot = &layout.array_offsets[name];
                    let byte_size = dest_slot
                        .elem_size
                        .checked_mul(dest_slot.length)
                        .expect("Array byte size overflow: elem_size * length exceeds u32::MAX");
                    // dest = local (already points to frame slot)
                    self.func().instruction(&Instruction::LocalGet(slot.single()));
                    // src = RHS expression (array pointer)
                    self.lower_expression(arena, right, ctx, None);
                    self.emit_memory_copy(byte_size);
                } else {
                    self.lower_expression(arena, right, ctx, None);
                    self.emit_local_set(slot);
                }
            }
            Expr::ArrayIndexAccess { array, index } => {
                let array = *array;
                let index = *index;
                self.lower_array_index_write(arena, left, array, index, right, ctx);
            }
            Expr::MemberAccess { expr, name } => {
                let expr = *expr;
                let name = *name;
                self.lower_member_access_write(arena, expr, name, right, ctx);
            }
            // The type checker admits exactly an identifier, an index access and
            // a member access as assignment targets, and each has an arm above;
            // anything else is `InvalidAssignmentTarget` there.
            _ => {
                cov_mark::hit!(wasm_codegen_unsupported_assign_target_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: "an assignment to a target that is not a variable, an array \
                                element or a field"
                        .to_string(),
                    rule: "the type checker",
                    location: Some(arena[left].location),
                });
            }
        }
    }

    /// Lowers a struct-literal reassignment whose fields read the destination
    /// (`p = P { x: p.y, y: p.x }`).
    ///
    /// The literal is built into the frame's scratch region — reading the
    /// still-pristine destination — then copied over it, so every field observes
    /// the pre-assignment state (per statements.md 9.1.1). Storing field-by-field
    /// into the destination's own slot would let a later field read data an
    /// earlier one already clobbered.
    fn lower_self_ref_struct_reassign(
        &mut self,
        arena: &AstArena,
        right: ExprId,
        name: &str,
        local_idx: u32,
        ctx: &TypedContext,
    ) {
        let layout = self.frame_layout.as_ref().unwrap();
        let dest_slot = &layout.struct_offsets[name];
        let field_slots = dest_slot.fields.clone();
        let total_size = dest_slot.total_size;
        let frame_ptr_local = layout.frame_ptr_local;
        let scratch_off = layout.scratch_offset.expect(
            "self-referential struct reassignment requires a scratch region reserved \
             in compute_frame_layout",
        );
        let rhs_fields: Vec<(IdentId, ExprId)> = match &arena[right].kind {
            Expr::StructLiteral { fields, .. } => {
                fields.iter().map(|(id, expr)| (*id, *expr)).collect()
            }
            _ => unreachable!("caller guarantees a StructLiteral RHS"),
        };
        self.lower_struct_literal_fields(
            arena,
            &rhs_fields,
            &field_slots,
            frame_ptr_local,
            scratch_off,
            ctx,
            name,
            0,
            false,
        );
        self.func().instruction(&Instruction::LocalGet(local_idx));
        emit_ptr_offset_addr(self.func(), frame_ptr_local, scratch_off);
        self.emit_memory_copy(total_size);
    }

    /// Lowers an array-literal reassignment whose elements read the destination
    /// (`a = [a[1], a[0]]`).
    ///
    /// Mirrors [`Self::lower_self_ref_struct_reassign`]: the literal is built into
    /// the frame's scratch region against the pristine destination, then copied
    /// over it. Struct-element and scalar/nested-element arrays reuse the same
    /// element-store routines as the non-self-referential path, targeting scratch.
    fn lower_self_ref_array_reassign(
        &mut self,
        arena: &AstArena,
        right: ExprId,
        name: &str,
        local_idx: u32,
        ctx: &TypedContext,
    ) {
        let layout = self.frame_layout.as_ref().unwrap();
        let dest_slot = &layout.array_offsets[name];
        let elem_size = dest_slot.elem_size;
        let length = dest_slot.length;
        let element_layout = dest_slot.element_layout.clone();
        let frame_ptr_local = layout.frame_ptr_local;
        let scratch_off = layout.scratch_offset.expect(
            "self-referential array reassignment requires a scratch region reserved \
             in compute_frame_layout",
        );
        let total_size = elem_size.checked_mul(length).expect(
            "Array byte size overflow: elem_size * length exceeds u32::MAX",
        );
        let elements: Vec<ExprId> = match &arena[right].kind {
            Expr::ArrayLiteral { elements } => elements.clone(),
            // Staged like a list: the value is built into the scratch region
            // and replicated there, so it reads the destination before any of
            // the destination is written.
            Expr::ArrayRepeat { value, .. } => {
                let value = *value;
                let (elem_kind, count) = Self::repeat_shape(ctx, right);
                self.store_array_repeat(
                    arena,
                    value,
                    &elem_kind,
                    count,
                    frame_ptr_local,
                    scratch_off,
                    ctx,
                    false,
                );
                self.func().instruction(&Instruction::LocalGet(local_idx));
                emit_ptr_offset_addr(self.func(), frame_ptr_local, scratch_off);
                self.emit_memory_copy(total_size);
                return;
            }
            _ => unreachable!("caller guarantees an array literal RHS"),
        };
        if let Some(field_slots) = element_layout {
            self.lower_array_literal_struct_elements(
                arena,
                &elements,
                &field_slots,
                frame_ptr_local,
                scratch_off,
                elem_size,
                ctx,
                false,
            );
        } else {
            let elem_kind = match ctx.get_node_typeinfo(NodeId::Expr(right)).map(|info| info.kind) {
                Some(TypeInfoKind::Array(elem, _)) => elem.kind,
                other => panic!(
                    "array literal reassignment '{name}' has non-array type info: {other:?}"
                ),
            };
            self.store_array_literal_elements(
                arena,
                &elements,
                &elem_kind,
                scratch_off,
                frame_ptr_local,
                ctx,
                false,
            );
        }
        self.func().instruction(&Instruction::LocalGet(local_idx));
        emit_ptr_offset_addr(self.func(), frame_ptr_local, scratch_off);
        self.emit_memory_copy(total_size);
    }

    /// Lowers the return expression in an sret function (array or struct return).
    fn lower_sret_return(
        &mut self,
        arena: &AstArena,
        return_expr_id: ExprId,
        sret_idx: u32,
        ctx: &TypedContext,
        fn_name: &str,
    ) -> Result<(), CodegenError> {
        // sret metadata uses the structured `current_fn_key` so spec-inner
        // and top-level functions / methods with identical bare names look
        // up to the right metadata without any per-call string rebuilding.
        // `current_fn_key` is set at the top of `visit_function_definition`
        // and this method is only reachable from inside that body — so
        // `Option::expect` here documents the invariant without runtime cost.
        let self_key = self
            .current_fn_key
            .clone()
            .expect("lower_sret_return called outside `visit_function_definition`");
        if let Some(return_info) = self.func_array_returns.get(&self_key).cloned() {
            self.lower_array_sret_return(arena, return_expr_id, sret_idx, ctx, &return_info)
        } else if let Some(return_info) = self.func_struct_returns.get(&self_key).cloned() {
            self.lower_struct_sret_return(arena, return_expr_id, sret_idx, ctx, &return_info)
        } else {
            panic!("sret function '{fn_name}' has neither ArrayReturnInfo nor StructReturnInfo");
        }
    }

    /// Lowers a return expression in an array-returning sret function.
    ///
    /// For scalar-element arrays, emits per-element stores to the sret pointer.
    /// For struct-element arrays, emits per-element `lower_struct_literal_fields`
    /// or a whole-element region copy ([`Self::emit_memory_copy`]) depending on
    /// the expression form.
    fn lower_array_sret_return(
        &mut self,
        arena: &AstArena,
        return_expr_id: ExprId,
        sret_idx: u32,
        ctx: &TypedContext,
        return_info: &ArrayReturnInfo,
    ) -> Result<(), CodegenError> {
        let elem_size = return_info.elem_size;
        let byte_size = return_info
            .elem_size
            .checked_mul(return_info.length)
            .expect("sret return: array byte size overflow");
        let is_struct_element = matches!(
            &return_info.elem_kind,
            TypeInfoKind::Struct(_, _) | TypeInfoKind::Custom(_)
        );

        match &arena[return_expr_id].kind {
            // A module constant is copied from the static data region the way a
            // field or element access is copied from a frame.
            _ if ctx.module_const_ref(return_expr_id).is_some() => {
                self.func().instruction(&Instruction::LocalGet(sret_idx));
                self.lower_expression(arena, return_expr_id, ctx, None);
                self.emit_memory_copy(byte_size);
            }
            Expr::Identifier(ident_id) => {
                let name = &arena[*ident_id].name;
                let source_local = self
                    .locals_map
                    .get(name)
                    .expect("Return identifier not found in locals_map")
                    .single();
                let (func, region) = self.func_and_region();
                emit_sret_copy(func, sret_idx, source_local, byte_size, region);
            }
            Expr::ArrayLiteral { elements } => {
                let elements = elements.clone();
                if is_struct_element {
                    let field_slots = compute_element_layout_if_struct(
                        &return_info.elem_kind,
                        ctx,
                        &self.current_module_path,
                    )
                    .expect("sret return: struct layout computation failed")
                    .expect("Struct element must have field layout");
                    self.lower_array_literal_struct_elements(
                        arena,
                        &elements,
                        &field_slots,
                        sret_idx,
                        0,
                        elem_size,
                        ctx,
                        false,
                    );
                } else {
                    let elem_kind = return_info.elem_kind.clone();
                    for (i, element_id) in elements.iter().enumerate() {
                        #[allow(clippy::cast_possible_truncation)]
                        let byte_offset = (i as u32) * elem_size;
                        emit_ptr_offset_addr(self.func(), sret_idx, byte_offset);
                        self.lower_expression(arena, *element_id, ctx, None);
                        self.emit_scalar_store(&elem_kind);
                    }
                }
            }
            Expr::ArrayRepeat { value, .. } => {
                let value = *value;
                self.store_array_repeat(
                    arena,
                    value,
                    &return_info.elem_kind,
                    return_info.length,
                    sret_idx,
                    0,
                    ctx,
                    false,
                );
            }
            Expr::FunctionCall { function, args, .. } => {
                self.lower_sret_return_call_forwarding(arena, *function, args, sret_idx, ctx)?;
            }
            Expr::MemberAccess { .. } | Expr::ArrayIndexAccess { .. } => {
                self.func().instruction(&Instruction::LocalGet(sret_idx));
                self.lower_expression(arena, return_expr_id, ctx, None);
                self.emit_memory_copy(byte_size);
            }
            _ => {
                return Err(CodegenError::UnsupportedSretReturnExpression);
            }
        }

        Ok(())
    }

    /// Lowers a return expression in a struct-returning sret function.
    fn lower_struct_sret_return(
        &mut self,
        arena: &AstArena,
        return_expr_id: ExprId,
        sret_idx: u32,
        ctx: &TypedContext,
        return_info: &StructReturnInfo,
    ) -> Result<(), CodegenError> {
        match &arena[return_expr_id].kind {
            _ if ctx.module_const_ref(return_expr_id).is_some() => {
                self.func().instruction(&Instruction::LocalGet(sret_idx));
                self.lower_expression(arena, return_expr_id, ctx, None);
                self.emit_memory_copy(return_info.total_size);
            }
            Expr::Identifier(ident_id) => {
                let name = &arena[*ident_id].name;
                let source_local = self
                    .locals_map
                    .get(name)
                    .expect("Return identifier not found in locals_map")
                    .single();
                let (func, region) = self.func_and_region();
                emit_sret_copy(func, sret_idx, source_local, return_info.total_size, region);
            }
            Expr::StructLiteral { fields, .. } => {
                let fields: Vec<_> = fields.iter().map(|(id, expr)| (*id, *expr)).collect();
                let field_slots = return_info.field_slots.clone();
                self.lower_struct_literal_fields(
                    arena,
                    &fields,
                    &field_slots,
                    sret_idx,
                    0,
                    ctx,
                    &return_info.struct_name,
                    0,
                    false,
                );
            }
            Expr::FunctionCall { function, args, .. } => {
                self.lower_sret_return_call_forwarding(arena, *function, args, sret_idx, ctx)?;
            }
            Expr::MemberAccess { .. } | Expr::ArrayIndexAccess { .. } => {
                self.func().instruction(&Instruction::LocalGet(sret_idx));
                self.lower_expression(arena, return_expr_id, ctx, None);
                self.emit_memory_copy(return_info.total_size);
            }
            _ => {
                return Err(CodegenError::UnsupportedSretReturnExpression);
            }
        }

        Ok(())
    }

    /// Forwards the sret pointer to a callee that also uses sret convention.
    fn lower_sret_return_call_forwarding(
        &mut self,
        arena: &AstArena,
        function: ExprId,
        args: &[(Option<IdentId>, ExprId)],
        sret_idx: u32,
        ctx: &TypedContext,
    ) -> Result<(), CodegenError> {
        let args: Vec<_> = args.iter().map(|(l, e)| (*l, *e)).collect();

        let resolved = self
            .resolve_function_callee(arena, function, ctx)
            .ok_or(CodegenError::UnsupportedSretReturnExpression)?;

        let receiver_expr = match &resolved {
            ResolvedCallee::InstanceMethod {
                receiver_expr_id, ..
            } => Some(*receiver_expr_id),
            _ => None,
        };

        if self.callee_is_sret(&resolved) {
            self.func().instruction(&Instruction::LocalGet(sret_idx));

            // The receiver precedes the written arguments so that it lands in the
            // callee's first parameter slot (here the second, behind the sret
            // pointer). The frontend reserves that slot for the receiver and the
            // callee's parameter emission asserts it.
            if let Some(receiver) = receiver_expr {
                self.lower_expression(arena, receiver, ctx, None);
            }

            for (_label, arg_expr_id) in &args {
                self.lower_expression(arena, *arg_expr_id, ctx, None);
            }
            let func_idx = self
                .resolve_callee(&resolved)
                .expect("Forwarded sret callee must be in func_name_to_idx");
            self.func().instruction(&Instruction::Call(func_idx));
        } else {
            return Err(CodegenError::UnsupportedSretReturnExpression);
        }
        Ok(())
    }

    /// Lowers an array index write (`arr[i] = value`).
    ///
    /// For scalar elements, emits a store at `base + index * elem_size`.
    /// For struct elements, copies the source struct's bytes to
    /// `base + index * struct_size` (see [`Self::emit_memory_copy`]).
    fn lower_array_index_write(
        &mut self,
        arena: &AstArena,
        aiae_expr_id: ExprId,
        array_expr_id: ExprId,
        index_expr_id: ExprId,
        right_expr_id: ExprId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_array_index_write);

        let elem_type_info = ctx
            .get_node_typeinfo(NodeId::Expr(aiae_expr_id))
            .expect("ArrayIndexAccess must have type info (element type)");

        let is_compound_element = matches!(
            &elem_type_info.kind,
            TypeInfoKind::Struct(_, _) | TypeInfoKind::Custom(_) | TypeInfoKind::Array(_, _)
        );

        let array_len = Self::array_length(array_expr_id, ctx);
        let elem_sz = match self.array_index_elem_size(&elem_type_info.kind, ctx) {
            Ok(size) => size,
            Err(e) => {
                self.poison(e);
                return;
            }
        };

        if is_compound_element {
            // dest: array_base + index * struct_size
            self.lower_expression(arena, array_expr_id, ctx, None);
            self.emit_index_offset(arena, aiae_expr_id, index_expr_id, elem_sz, array_len, ctx);
            // src: RHS expression (struct pointer)
            self.lower_expression(arena, right_expr_id, ctx, None);
            self.emit_memory_copy(elem_sz);
        } else {
            self.lower_expression(arena, array_expr_id, ctx, None);
            self.emit_index_offset(arena, aiae_expr_id, index_expr_id, elem_sz, array_len, ctx);
            self.lower_expression(arena, right_expr_id, ctx, None);

            self.emit_scalar_store(&elem_type_info.kind);
        }
    }

    /// Lowers an `if`/`else` statement to WASM structured control flow.
    fn lower_if_statement(
        &mut self,
        arena: &AstArena,
        condition: ExprId,
        then_block: BlockId,
        else_block: Option<BlockId>,
        ctx: &TypedContext,
        fn_name: &str,
    ) {
        cov_mark::hit!(wasm_codegen_emit_if_statement);

        self.lower_expression(arena, condition, ctx, None);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;

        let then_stmts = arena[then_block].stmts.clone();
        for stmt_id in then_stmts {
            self.lower_statement(arena, stmt_id, ctx, fn_name);
        }

        if let Some(else_id) = else_block {
            cov_mark::hit!(wasm_codegen_emit_if_with_else);
            self.func().instruction(&Instruction::Else);
            let else_stmts = arena[else_id].stmts.clone();
            for stmt_id in else_stmts {
                self.lower_statement(arena, stmt_id, ctx, fn_name);
            }
        }

        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Lowers `assert(<cond>)` to a trap-on-false WASM sequence.
    ///
    /// Emits `<cond>; i32.eqz; if (empty); unreachable; end`. The asserted-true
    /// branch falls through with an empty `then`; the asserted-false branch
    /// executes `unreachable`, which every WASM host treats as a trap and which
    /// the Rocq translator already maps to `BI_unreachable`.
    fn lower_assert_statement(
        &mut self,
        arena: &AstArena,
        condition: ExprId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_assert_statement);

        self.lower_expression(arena, condition, ctx, None);
        self.func().instruction(&Instruction::I32Eqz);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;
        self.func().instruction(&Instruction::Unreachable);
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Lowers a loop statement to WASM block+loop structured control flow.
    fn lower_loop_statement(
        &mut self,
        arena: &AstArena,
        condition: Option<ExprId>,
        body: BlockId,
        ctx: &TypedContext,
        fn_name: &str,
    ) {
        cov_mark::hit!(wasm_codegen_emit_loop_statement);

        self.loop_ctx
            .loop_exit_depths
            .push(self.loop_ctx.wasm_block_depth);

        self.func()
            .instruction(&Instruction::Block(WasmBlockType::Empty));
        self.func()
            .instruction(&Instruction::Loop(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 2;

        if let Some(cond_expr_id) = condition {
            cov_mark::hit!(wasm_codegen_emit_loop_conditional);
            self.lower_expression(arena, cond_expr_id, ctx, None);
            self.func().instruction(&Instruction::I32Eqz);
            self.func().instruction(&Instruction::BrIf(1));
        } else {
            cov_mark::hit!(wasm_codegen_emit_loop_infinite);
        }

        let body_stmts = arena[body].stmts.clone();
        for stmt_id in body_stmts {
            self.lower_statement(arena, stmt_id, ctx, fn_name);
        }

        self.func().instruction(&Instruction::Br(0));

        self.loop_ctx.wasm_block_depth -= 2;
        self.func().instruction(&Instruction::End);
        self.func().instruction(&Instruction::End);

        self.loop_ctx.loop_exit_depths.pop();
    }

    /// Whether `kind` is one of the unsigned integer types, which decides the
    /// signedness of every comparison, division and shift emitted for it.
    ///
    /// Visible to the crate rather than to this module because the obligation
    /// translator keeps a second signedness predicate of its own, over its own
    /// type language, and a test holds the two to answering alike at every
    /// width. Unifying them is not available: neither type language is
    /// expressible in the other's crate.
    pub(crate) fn is_unsigned_type(kind: &TypeInfoKind) -> bool {
        matches!(
            kind,
            TypeInfoKind::Number(
                NumberType::U8
                    | NumberType::U16
                    | NumberType::U32
                    | NumberType::U64
                    | NumberType::U128
            )
        )
    }

    /// Lowers an array index access expression (`arr[i]`) to WASM instructions.
    ///
    /// For scalar elements, emits a load from `base + index * elem_size`.
    /// For struct elements, pushes a pointer (`base + index * struct_size`) without
    /// loading, enabling chained member access like `arr[0].x`.
    fn lower_array_index_access(
        &mut self,
        arena: &AstArena,
        aiae_expr_id: ExprId,
        array_expr_id: ExprId,
        index_expr_id: ExprId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_array_index_read);

        let elem_type_info = ctx
            .get_node_typeinfo(NodeId::Expr(aiae_expr_id))
            .expect("ArrayIndexAccess must have type info (element type)");

        let is_compound_element = matches!(
            &elem_type_info.kind,
            TypeInfoKind::Struct(_, _) | TypeInfoKind::Custom(_) | TypeInfoKind::Array(_, _)
        );

        let elem_sz = match self.array_index_elem_size(&elem_type_info.kind, ctx) {
            Ok(size) => size,
            Err(e) => {
                self.poison(e);
                return;
            }
        };

        let array_len = Self::array_length(array_expr_id, ctx);

        self.lower_expression(arena, array_expr_id, ctx, None);
        self.emit_index_offset(arena, aiae_expr_id, index_expr_id, elem_sz, array_len, ctx);

        if !is_compound_element {
            self.emit_scalar_load(&elem_type_info.kind);
        }
    }

    /// Returns the byte size an array index into an element of `elem_kind` is
    /// scaled by — the size [`Self::emit_index_offset`] multiplies a dynamic
    /// index by and folds a constant index against.
    ///
    /// Compound elements (a struct, a nested array) are sized by their computed
    /// layout, scalars by their storage width. The two differ, and a constant
    /// fold overflows at a different index for each, so anything that has to
    /// agree with emission about whether an index folds must ask this rather
    /// than assume a width.
    ///
    /// Returns `Err` for a compound element whose layout cannot be computed — a
    /// cycle, or a struct the type context does not hold — and for a scalar
    /// element with no representation in linear memory (`string`, `()`). Both go
    /// through the same layout wrappers the frame layout uses, so an element this
    /// accepts is one emission can store and load. A caller merely *predicting*
    /// whether a guard will be emitted may read an `Err` as "no guard", since
    /// emission refuses on it first either way.
    ///
    /// A scalar is routed through the same wrapper as a compound, rather than
    /// straight to the leaf width, so that an array parameter passed by
    /// reference — which owns no frame slot and was therefore never laid out — is
    /// held to the same element rule as one that is. The wrapper answers a
    /// scalar's width with the leaf, so accepted elements keep their sizes.
    fn array_index_elem_size(
        &self,
        elem_kind: &TypeInfoKind,
        ctx: &TypedContext,
    ) -> Result<u32, CodegenError> {
        type_byte_size(elem_kind, ctx, &self.current_module_path)
    }

    /// Returns the length of the array that `array_expr_id` evaluates to, when
    /// the type checker stamped an `Array(_, length)` type on that sub-expression.
    ///
    /// The element-type info on the `ArrayIndexAccess` node discards the length;
    /// the array sub-expression retains it. Returns `None` for any other type
    /// (e.g. an unresolved expression), in which case
    /// [`Self::emit_bounds_check_guard`] skips the guard rather than panicking —
    /// under a `debug_assert`, because a skipped guard is a silently unchecked
    /// access.
    fn array_length(array_expr_id: ExprId, ctx: &TypedContext) -> Option<u32> {
        match ctx.get_node_typeinfo(NodeId::Expr(array_expr_id)) {
            Some(TypeInfo {
                kind: TypeInfoKind::Array(_, length),
                ..
            }) => Some(length),
            _ => None,
        }
    }

    /// Emits the byte-offset computation for the array access `access_expr_id`,
    /// whose index is `index_expr_id`.
    ///
    /// On entry the array base address is already on the WASM stack. An index
    /// that folds to a static byte offset is added as an `i32.const` and carries
    /// no runtime guard: analysis rule A037 validates a constant index
    /// statically, and a guard over a statically-known index would have nothing
    /// left to decide. Every other index is lowered at runtime, guarded by
    /// [`Self::emit_bounds_check_guard`] when `emit_bounds_checks` is set,
    /// `array_len` is known and analysis did not prove the access in bounds
    /// ([`Self::guard_elided`]), and only then scaled and added.
    ///
    /// [`try_const_index_byte_offset`] is the single place that fold is decided,
    /// and [`Self::guard_elided`] the single place an elision is.
    /// [`Self::body_has_guarded_array_index`], which reserves the guard's
    /// scratch local, asks those same two functions against the same element
    /// size and the same access, so no index this function guards can find the
    /// scratch missing.
    ///
    /// The two are not equivalent, only ordered. Emission additionally requires
    /// a known `array_len`, so a body may reserve a scratch for an index whose
    /// guard is then skipped — an unused local, and byte drift against an
    /// unchecked build, but nothing that reads a stack slot that was never
    /// written. [`Self::emit_bounds_check_guard`] carries the `debug_assert`
    /// that watches for that direction; the direction that would matter, a guard
    /// with no scratch, is what the shared decisions rule out.
    fn emit_index_offset(
        &mut self,
        arena: &AstArena,
        access_expr_id: ExprId,
        index_expr_id: ExprId,
        elem_sz: u32,
        array_len: Option<u32>,
        ctx: &TypedContext,
    ) {
        if let Some(byte_offset) = try_const_index_byte_offset(arena, index_expr_id, elem_sz) {
            if byte_offset != 0 {
                self.func().instruction(&Instruction::I32Const(byte_offset));
                self.func().instruction(&Instruction::I32Add);
            }
        } else {
            self.lower_expression(arena, index_expr_id, ctx, None);
            if !self.guard_elided(access_expr_id) {
                self.emit_bounds_check_guard(array_len);
            } else if self.emit_bounds_checks {
                cov_mark::hit!(wasm_codegen_elide_bounds_check);
                self.elided_bounds_func_indices.push(self.func_idx);
            }
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(elem_sz as i32));
            self.func().instruction(&Instruction::I32Mul);
            self.func().instruction(&Instruction::I32Add);
        }
    }

    /// Emits the runtime bounds-check guard for a dynamic array index.
    ///
    /// Precondition: the stack top holds the just-lowered index, sitting above
    /// the array base address (`[base, index]`). The guard single-evaluates the
    /// index into a scratch local, then traps when `index >= length`:
    ///
    /// ```wat
    /// local.tee $scratch   ;; [base, index]; $scratch = index
    /// local.get $scratch   ;; [base, index, index]
    /// i32.const N          ;; [base, index, index, N]
    /// i32.ge_u             ;; [base, index, cond]   (unsigned: also traps negatives, which arrive as huge u32)
    /// if (empty)           ;; [base, index]
    ///   unreachable
    /// end                  ;; [base, index]
    /// ```
    ///
    /// The empty-result `if` leaves `base` and `index` untouched on the stack,
    /// so the caller's offset multiply proceeds unchanged. Nothing is emitted
    /// when `emit_bounds_checks` is unset; the offset computation stays valid.
    ///
    /// The guard is emitted in Proof mode as well as Compile mode. In an emitted
    /// `.v` it is the trap site that a realization obligation over the enclosing
    /// function — a total-correctness claim, which no trapping reduction
    /// satisfies — turns into the side condition `index <u length`. Suppressing
    /// it in one mode only would prove a different program than the one that
    /// ships. An access analysis proved in bounds carries no guard in either
    /// mode ([`Self::set_proven_in_bounds`]): its side condition is one A056
    /// already discharged, from the source, for every run that reaches it.
    ///
    /// A requested guard whose `array_len` is unknown is the one way this
    /// emission can silently fall short of what the caller asked for: the access
    /// lowers to a bare load or store carrying no side condition, which in Proof
    /// mode is precisely the gap the guard exists to close, and no diagnostic
    /// names it. No source is known to produce it — the length comes from the
    /// same type info that made the access an array access — so it is a
    /// `debug_assert` rather than a diagnostic, and the next source that does
    /// produce it fails a test instead of shipping unguarded bytes.
    fn emit_bounds_check_guard(&mut self, array_len: Option<u32>) {
        if !self.emit_bounds_checks {
            return;
        }
        debug_assert!(
            array_len.is_some(),
            "a dynamic array index was lowered with no known array length, so no bounds guard \
             could be emitted for it: the access reaches memory with no side condition, which in \
             Proof mode is the very gap the guard exists to close"
        );
        let Some(length) = array_len else {
            return;
        };
        cov_mark::hit!(wasm_codegen_emit_bounds_check);

        let scratch = self.bounds_check_scratch_local.expect(
            "bounds-check scratch local must be reserved: the reservation scan and this guard \
             classify an index through the same try_const_index_byte_offset call, so a guarded \
             access implies a reserved scratch",
        );

        #[allow(clippy::cast_possible_wrap)]
        let length = length as i32;

        self.func().instruction(&Instruction::LocalTee(scratch));
        self.func().instruction(&Instruction::LocalGet(scratch));
        self.func().instruction(&Instruction::I32Const(length));
        self.func().instruction(&Instruction::I32GeU);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;
        self.func().instruction(&Instruction::Unreachable);
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Emits the overflow guard for a narrow (i8/i16) signed division.
    ///
    /// Narrow division runs in the promoted i32 width, where the one overflowing
    /// input pair (MIN, -1) yields +128 / +32768 — representable in i32, so wasm's
    /// own `div_s` trap cannot fire, and the re-narrowing that follows would silently
    /// sign-wrap it back to MIN: a wrong answer with no failure signal. Division
    /// overflow must instead trap at every width, exactly as wasm itself traps
    /// i32/i64 MIN / -1. This is not the arithmetic-mode question: `/` and `%`
    /// are governed by neither `checked(…)` nor `wrapping(…)`, so this guard is
    /// emitted whatever encloses the expression, where the four guarded
    /// operators take [`crate::overflow_guard`]'s rows only where the source's
    /// effective mode says checked. The guard tests the promoted quotient
    /// before narrowing:
    ///
    /// ```wat
    /// local.tee $scratch    ;; [q]; $scratch = q
    /// i32.const 128         ;; [q, 128]     (32768 for i16)
    /// i32.eq                ;; [cond]
    /// if (empty)            ;; []
    ///   unreachable
    /// end
    /// local.get $scratch    ;; [q]
    /// ```
    ///
    /// A single equality is exhaustive: operands are canonical sign-extended
    /// values (ABI entry normalization, producing-instruction re-narrowing, and
    /// sign-extending loads), so |q| <= |a| <= 2^(w-1), and q = +2^(w-1) is
    /// reachable only from (MIN, -1). Running after `div_s` keeps the native
    /// divide-by-zero trap; the guard itself traps as `unreachable`, while the
    /// full widths report wasm's native integer-overflow trap — the trap-or-not
    /// contract, not the trap code, is what is width-uniform.
    fn emit_narrow_div_overflow_guard(&mut self, kind: &TypeInfoKind) {
        let bound = match kind {
            TypeInfoKind::Number(NumberType::I8) => 128,
            TypeInfoKind::Number(NumberType::I16) => 32768,
            _ => return,
        };
        cov_mark::hit!(wasm_codegen_narrow_div_overflow_guard);
        let scratch = self.narrow_div_scratch_local.expect(
            "narrow-div scratch local must be reserved: body_has_narrow_signed_div mirrors this \
             guard's emission condition",
        );
        self.func().instruction(&Instruction::LocalTee(scratch));
        self.func().instruction(&Instruction::I32Const(bound));
        self.func().instruction(&Instruction::I32Eq);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;
        self.func().instruction(&Instruction::Unreachable);
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
        self.func().instruction(&Instruction::LocalGet(scratch));
    }

    /// Emits the overflow guard for one effectively-checked operator.
    ///
    /// The scratch comes from the function's pool, reserved before the body by
    /// the same classifier that chose this guard; a 128-bit row is lent the
    /// function's 128-bit scratch by the pool, which lends it only when that
    /// scan demanded a 128-bit row. A pool with no scratch for this guard's
    /// width class is therefore not a program to keep compiling but a
    /// contradiction between the two, and it would show up as a guard writing a
    /// local belonging to something else, or as a guarded function missing
    /// from `inference.checked`.
    ///
    /// The block depth travels in and out by value because the guard needs the
    /// function and the depth at once: the sequences balance every `if` they
    /// open, so the value written back is the value read, and it is the
    /// bookkeeping *during* emission that a nested guard would depend on.
    fn emit_overflow_guard(&mut self, kind: GuardKind) {
        // Aborts rather than poisoning, and must stay that way. The poison slot
        // is for a construct the front end accepted and this phase has no
        // lowering for — an input shape, with a source location to report it
        // against. This is not one: the pool was sized by a descent that asked
        // the same classifier this guard came from, so an empty slot means those
        // two descents disagreed about the program, which no input can cause and
        // no diagnostic can help with.
        //
        // Returning quietly instead would emit the arithmetic unguarded while
        // the function stays listed in `inference.checked` — a module claiming a
        // guard it does not carry, which is the one outcome this phase exists to
        // prevent. A caller downstream would then read that claim and let a
        // reachability specification through over a body that wraps.
        let scratch = self
            .overflow_guard_pool
            .scratch(kind, self.wide_scratch)
            .expect(
                "overflow-guard scratch must be reserved: body_guard_scratch_demand asks the \
                 same classifier that chose this guard",
            );
        let mut depth = self.loop_ctx.wasm_block_depth;
        overflow_guard::emit(self.func(), &mut depth, kind, scratch);
        self.loop_ctx.wasm_block_depth = depth;
    }

    /// Resolves an exported parameter's type kind to its [`EnumInfo`], or `None`
    /// when the parameter is not an enum.
    ///
    /// `from_type_id` yields pre-resolution carriers at the prologue — a bare
    /// name (enum *or* struct) arrives as `Custom` and a `::`-qualified path as
    /// `Qualified`, never `TypeInfoKind::Enum` — so this resolves the carrier.
    /// A `Custom` name that resolves to a struct returns `None` and is correctly
    /// skipped; `lookup_enum_in` is canonical-key-safe, resolving both
    /// entry-file-local and item-imported enums. `TypeNode::QualifiedName` is the
    /// dead parser variant, matched only to mirror the qualified-path idiom used
    /// for qualified struct return types.
    fn resolve_param_enum(
        ctx: &TypedContext,
        kind: &TypeInfoKind,
        module_path: &[String],
    ) -> Option<EnumInfo> {
        match kind {
            TypeInfoKind::Custom(name) => ctx.lookup_enum_in(name, module_path),
            TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => {
                let segments: Vec<String> = path.split("::").map(ToString::to_string).collect();
                ctx.lookup_enum_by_qualified_path(&segments, module_path)
            }
            _ => None,
        }
    }

    /// Emits the exported-fn prologue guard for one enum-typed parameter:
    ///
    /// ```wat
    /// local.get $p
    /// i32.const N          ;; declared variant count
    /// i32.ge_u             ;; unsigned: also traps negative tags, which arrive as huge u32
    /// if (empty)
    ///   unreachable
    /// end
    /// ```
    ///
    /// A host may pass any i32 for an enum parameter, but only tags 0..N-1 name a
    /// variant; every other value names nothing under any convention, so unlike the
    /// narrow-int (low bits, the C ABI) and bool (truthiness) parameters — which are
    /// canonicalized because a host convention already gives every wire value a
    /// meaning — an out-of-range tag is rejected. Any mapping onto the tag range
    /// (e.g. the `rem_u N` used for uzumaki draws, which are provenance-free
    /// non-deterministic draws needing only a surjection onto the domain) would
    /// silently relabel a concrete host input as a variant the host never named.
    /// A variantless enum is uninhabited, so `p >= 0` is uniformly true and every
    /// host call traps — the correct degenerate with no special case. In-language
    /// callers always pass declaration-derived tags, so the guard never fires for
    /// them.
    fn emit_entry_enum_tag_guard(&mut self, param_local: u32, variant_count: usize) {
        if variant_count == 0 {
            cov_mark::hit!(wasm_codegen_entry_enum_tag_guard_empty);
        } else {
            cov_mark::hit!(wasm_codegen_entry_enum_tag_guard);
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let n = variant_count as i32;
        self.func().instruction(&Instruction::LocalGet(param_local));
        self.func().instruction(&Instruction::I32Const(n));
        self.func().instruction(&Instruction::I32GeU);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;
        self.func().instruction(&Instruction::Unreachable);
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Lowers an array-typed uzumaki expression to element-wise non-deterministic stores.
    ///
    /// Handles scalar arrays of any dimensionality by recursing through nested
    /// `Array(elem, len)` layers until it reaches the leaf scalar type, then
    /// emitting one uzumaki + store per leaf position. Analysis rule A028
    /// guarantees that struct-element arrays never reach this path.
    fn lower_array_uzumaki(
        &mut self,
        _arena: &AstArena,
        elem_type: &TypeInfo,
        length: u32,
        enclosing_var_name: &str,
        ctx: &TypedContext,
        cursor: &mut Option<ChoiceCursor>,
    ) -> Result<(), CodegenError> {
        let total = total_leaf_count(&elem_type.kind, length);
        if total > MAX_UZUMAKI_UNROLL_ELEMENTS {
            return Err(CodegenError::ArrayTooLargeForUzumaki {
                total_elements: total,
                max: MAX_UZUMAKI_UNROLL_ELEMENTS,
            });
        }

        let parent_var_name = enclosing_var_name;

        let layout = self
            .frame_layout
            .as_ref()
            .expect("Array uzumaki requires a frame layout (function must have arrays)");

        let slot = layout
            .array_offsets
            .get(parent_var_name)
            .unwrap_or_else(|| {
                panic!("Array variable '{parent_var_name}' not found in frame layout offsets")
            });

        let slot_offset = slot.offset;
        let frame_ptr_local = layout.frame_ptr_local;

        let leaf_kind = leaf_scalar_type(&elem_type.kind);
        let leaf_size = self.array_index_elem_size(leaf_kind, ctx)?;

        self.emit_array_uzumaki_recursive(
            &elem_type.kind,
            length,
            frame_ptr_local,
            slot_offset,
            leaf_size,
            ctx,
            cursor,
        );

        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if slot_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(slot_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        Ok(())
    }

    /// Recursively emits uzumaki + store instructions for each leaf scalar
    /// position in a potentially multi-dimensional array.
    ///
    /// For `Array(inner_elem, inner_len)` kinds, iterates over `0..count`
    /// sub-arrays and recurses into each. For scalar kinds, iterates over
    /// `0..count` elements, emitting a store at each offset.
    #[allow(clippy::too_many_arguments)]
    fn emit_array_uzumaki_recursive(
        &mut self,
        kind: &TypeInfoKind,
        count: u32,
        frame_ptr_local: u32,
        base_offset: u32,
        leaf_size: u32,
        ctx: &TypedContext,
        cursor: &mut Option<ChoiceCursor>,
    ) {
        match kind {
            TypeInfoKind::Array(inner_elem, inner_len) => {
                let inner_len = *inner_len;
                let inner_total_leaves = total_leaf_count(&inner_elem.kind, inner_len);
                let sub_array_byte_size = inner_total_leaves
                    .checked_mul(leaf_size)
                    .expect("sub-array byte size overflow in recursive uzumaki");
                for i in 0..count {
                    let sub_offset = base_offset
                        .checked_add(
                            i.checked_mul(sub_array_byte_size)
                                .expect("sub-array offset overflow in recursive uzumaki"),
                        )
                        .expect("base + sub-array offset overflow in recursive uzumaki");
                    self.emit_array_uzumaki_recursive(
                        &inner_elem.kind,
                        inner_len,
                        frame_ptr_local,
                        sub_offset,
                        leaf_size,
                        ctx,
                        cursor,
                    );
                }
            }
            _ => {
                for i in 0..count {
                    #[allow(clippy::cast_possible_wrap)]
                    let byte_offset = base_offset
                        .checked_add(
                            i.checked_mul(leaf_size)
                                .expect("leaf offset overflow in recursive uzumaki"),
                        )
                        .expect("base + leaf offset overflow in recursive uzumaki")
                        as i32;
                    self.emit_leaf_draw(frame_ptr_local, byte_offset, kind, ctx, cursor);
                }
            }
        }
    }

    /// Fills the scalar leaf of type `kind` at `frame_ptr_local + byte_offset`
    /// with a draw, or with the planned choice parameter that replaces it.
    ///
    /// A 128-bit leaf takes two full-width `i64` draws, low word first, each
    /// stored at its own word: its address is pushed once per word, so the
    /// sequence needs no scratch. A plan reserves two `i64` parameters for
    /// one, low word first, so each word is a choice or a draw like any leaf.
    fn emit_leaf_draw(
        &mut self,
        frame_ptr_local: u32,
        byte_offset: i32,
        kind: &TypeInfoKind,
        ctx: &TypedContext,
        cursor: &mut Option<ChoiceCursor>,
    ) {
        let opcode = match ScalarRepr::of(kind) {
            ScalarRepr::I32 => UZUMAKI_I32_OPCODE,
            ScalarRepr::I64 => UZUMAKI_I64_OPCODE,
            ScalarRepr::Wide => {
                cov_mark::hit!(wasm_codegen_emit_wide_leaf_uzumaki);
                for high in [false, true] {
                    self.func()
                        .instruction(&Instruction::LocalGet(frame_ptr_local));
                    self.func().instruction(&Instruction::I32Const(byte_offset));
                    self.func().instruction(&Instruction::I32Add);
                    self.emit_choice_or_draw(cursor, UZUMAKI_I64_OPCODE);
                    wide::emit_store_word(self.func(), high);
                }
                return;
            }
        };
        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        self.func().instruction(&Instruction::I32Const(byte_offset));
        self.func().instruction(&Instruction::I32Add);
        self.emit_choice_or_draw(cursor, opcode);
        self.emit_compound_uzumaki_domain_constraint(kind, ctx);
        self.func().instruction(&memory::store_instruction(kind));
    }

    /// Lowers a struct-typed uzumaki expression to field-wise non-deterministic stores.
    ///
    /// For each field in the struct layout, emits the appropriate uzumaki opcode
    /// followed by a store at the field's memory offset. The result is that every
    /// field of the struct variable is filled with a non-deterministic value.
    fn lower_struct_uzumaki(
        &mut self,
        ctx: &TypedContext,
        struct_name: &str,
        enclosing_var_name: &str,
        cursor: &mut Option<ChoiceCursor>,
    ) -> Result<(), CodegenError> {
        let layout = self
            .frame_layout
            .as_ref()
            .expect("Struct uzumaki requires a frame layout");

        let slot = layout
            .struct_offsets
            .get(enclosing_var_name)
            .unwrap_or_else(|| {
                panic!(
                    "Struct variable '{enclosing_var_name}' not found in frame layout struct_offsets"
                )
            });

        let slot_offset = slot.offset;
        let frame_ptr_local = layout.frame_ptr_local;
        let field_slots = slot.fields.clone();

        if field_slots.is_empty() {
            let struct_info = ctx
                .lookup_struct_in(struct_name, &self.current_module_path)
                .unwrap_or_else(|| panic!("Struct '{struct_name}' not found in type context"));
            if !struct_info.fields.is_empty() {
                let (_, computed_fields) =
                    compute_struct_field_layout(&struct_info, ctx, &self.current_module_path)?;
                for field in &computed_fields {
                    self.emit_struct_field_uzumaki(
                        frame_ptr_local,
                        slot_offset,
                        field,
                        ctx,
                        cursor,
                    )?;
                }
            }
        } else {
            for field in &field_slots {
                self.emit_struct_field_uzumaki(frame_ptr_local, slot_offset, field, ctx, cursor)?;
            }
        }

        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if slot_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(slot_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
        Ok(())
    }

    /// Emits uzumaki opcode(s) + store(s) for a single struct field at its memory offset.
    ///
    /// Handles both scalar fields (single uzumaki + store) and array-typed fields
    /// (one uzumaki + store per element). The element count for arrays is checked
    /// against [`MAX_UZUMAKI_UNROLL_ELEMENTS`] to prevent instruction explosion.
    /// Nested struct fields remain rejected (analysis rule A027).
    fn emit_struct_field_uzumaki(
        &mut self,
        frame_ptr_local: u32,
        struct_base_offset: u32,
        field: &memory::StructFieldSlot,
        ctx: &TypedContext,
        cursor: &mut Option<ChoiceCursor>,
    ) -> Result<(), CodegenError> {
        if let TypeInfoKind::Array(ref _elem, length) = field.type_kind
            && length > MAX_UZUMAKI_UNROLL_ELEMENTS
        {
            return Err(CodegenError::ArrayTooLargeForUzumaki {
                total_elements: length,
                max: MAX_UZUMAKI_UNROLL_ELEMENTS,
            });
        }

        match field.layout {
            CompoundFieldLayout::Scalar => {
                #[allow(clippy::cast_possible_wrap)]
                let byte_offset = struct_base_offset
                    .checked_add(field.offset)
                    .expect("byte offset overflow in struct field uzumaki")
                    as i32;
                self.emit_leaf_draw(frame_ptr_local, byte_offset, &field.type_kind, ctx, cursor);
            }
            CompoundFieldLayout::NestedArray {
                ref elem_kind,
                elem_size,
                length,
                ..
            } => {
                for i in 0..length {
                    #[allow(clippy::cast_possible_wrap)]
                    let byte_offset = struct_base_offset
                        .checked_add(field.offset)
                        .and_then(|v| i.checked_mul(elem_size).and_then(|ie| v.checked_add(ie)))
                        .expect("byte offset overflow in struct field array uzumaki")
                        as i32;
                    self.emit_leaf_draw(frame_ptr_local, byte_offset, elem_kind, ctx, cursor);
                }
            }
            // A draw fills one leaf per store, and a field that is itself a
            // struct has no single leaf to fill: it would need the whole
            // field-wise walk again, one level down. A027 rejects the draw with
            // a source location.
            CompoundFieldLayout::NestedStruct { .. } => {
                cov_mark::hit!(wasm_codegen_nested_struct_field_uzumaki_rejected);
                return Err(CodegenError::UnsupportedConstruct {
                    construct: format!(
                        "an `@` over a struct whose field `{}` is itself a struct",
                        field.name
                    ),
                    rule: "A027",
                    location: None,
                });
            }
        }
        Ok(())
    }

    /// Constrains a raw 32-bit uzumaki draw on the stack to the declared
    /// type's value set.
    ///
    /// The uzumaki opcode always draws a full-width i32. For types whose value
    /// set is narrower — sub-i32 integers, `bool`, and enums — the raw draw must
    /// be mapped onto the type's domain, otherwise the Rocq-side quantifiers
    /// (`forall`/`exists`) range over all 2^32 bit patterns instead of the
    /// declared type's values. Every mapping below is surjective onto the target
    /// domain, so quantifying over the raw draw and then mapping is equivalent to
    /// quantifying over the domain itself.
    ///
    /// - Sub-i32 integers reuse the same mask / `shl`+`shr_s` shapes as
    ///   [`memory::emit_sub_i32_narrowing`], matching the convention that narrow
    ///   values are normalized at the producing instruction.
    /// - `bool` maps onto {0, 1} via `i32.and 1`.
    /// - Enums map onto the tag range `0..N-1` via `i32.rem_u N`. Tags are
    ///   assigned by declaration position and cannot be customized, so the range
    ///   is always contiguous from zero.
    /// - A variantless enum is uninhabited; `i32.rem_u 0` would trap, so the draw
    ///   is deliberately left unconstrained for that degenerate case (the enum
    ///   definition itself already carries a diagnostic).
    /// - i32/u32/i64/u64 draws occupy every bit pattern; no-op.
    fn emit_uzumaki_domain_constraint(&mut self, kind: &TypeInfoKind, ctx: &TypedContext) {
        match kind {
            TypeInfoKind::Number(
                NumberType::I8 | NumberType::U8 | NumberType::I16 | NumberType::U16,
            ) => {
                cov_mark::hit!(wasm_codegen_uzumaki_domain_narrow_int);
                memory::emit_sub_i32_narrowing(self.func(), kind);
            }
            TypeInfoKind::Bool => {
                cov_mark::hit!(wasm_codegen_uzumaki_domain_bool);
                self.func().instruction(&Instruction::I32Const(1));
                self.func().instruction(&Instruction::I32And);
            }
            TypeInfoKind::Enum(name, key) => {
                let enum_info = ctx
                    .lookup_enum(key)
                    .or_else(|| ctx.lookup_enum_in(name, &self.current_module_path))
                    .unwrap_or_else(|| {
                        panic!("Uzumaki over unknown enum type `{name}` (key `{key}`)")
                    });
                let variant_count = enum_info.variants.len();
                if variant_count == 0 {
                    cov_mark::hit!(wasm_codegen_uzumaki_domain_enum_empty);
                } else {
                    cov_mark::hit!(wasm_codegen_uzumaki_domain_enum);
                    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                    let n = variant_count as i32;
                    self.func().instruction(&Instruction::I32Const(n));
                    self.func().instruction(&Instruction::I32RemU);
                }
            }
            _ => {}
        }
    }

    /// Domain constraint for a raw i32 uzumaki draw that is about to be stored
    /// into a compound (array/struct) leaf slot.
    ///
    /// Only `bool` and enum leaves need an explicit constraint here: the narrow
    /// integer widths are excluded because the following `store8`/`store16`
    /// truncates the value and the typed load re-extends it, so the memory
    /// round-trip already realizes those domains. Emitting the constraint before
    /// the store also normalizes the stored bytes (a `bool` slot holds only 0 or
    /// 1).
    fn emit_compound_uzumaki_domain_constraint(
        &mut self,
        kind: &TypeInfoKind,
        ctx: &TypedContext,
    ) {
        if matches!(kind, TypeInfoKind::Bool | TypeInfoKind::Enum(_, _)) {
            self.emit_uzumaki_domain_constraint(kind, ctx);
        }
    }

    /// Lowers a binary expression to WASM stack instructions.
    #[allow(clippy::too_many_lines)]
    #[allow(clippy::needless_pass_by_value)]
    fn lower_binary_expression(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        left: ExprId,
        right: ExprId,
        op: OperatorKind,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_binary_expression);

        if matches!(op, OperatorKind::And | OperatorKind::Or) {
            self.lower_short_circuit_binary(arena, left, right, op, ctx);
            return;
        }

        let (Some(left_type_info), Some(right_type_info)) = (
            ctx.get_node_typeinfo(NodeId::Expr(left)),
            ctx.get_node_typeinfo(NodeId::Expr(right)),
        ) else {
            // An operand the type checker assigned no type is one it accepted
            // without understanding, such as a call whose callee is a literal.
            // Lowering the operands lets the one at fault record its own
            // refusal, which is the more specific of the two; the refusal
            // below stands when neither does.
            cov_mark::hit!(wasm_codegen_untyped_binary_operand_rejected);
            self.lower_expression(arena, left, ctx, None);
            self.lower_expression(arena, right, ctx, None);
            self.poison(CodegenError::UnsupportedConstruct {
                construct: "a binary operator over an operand that has no type".to_string(),
                rule: "the type checker",
                location: Some(arena[expr_id].location),
            });
            return;
        };
        let right_kind = right_type_info.kind;
        // The left operand's width picks the instruction; a 128-bit operand on
        // either side takes the two-word path, so no word of one is ever read
        // by a single-word instruction.
        let is_i64 = match (ScalarRepr::of(&left_type_info.kind), ScalarRepr::of(&right_kind)) {
            (ScalarRepr::I32, ScalarRepr::I32 | ScalarRepr::I64) => false,
            (ScalarRepr::I64, ScalarRepr::I32 | ScalarRepr::I64) => true,
            (ScalarRepr::Wide, _) | (_, ScalarRepr::Wide) => {
                self.lower_wide_binary(arena, expr_id, left, right, &op, ctx);
                return;
            }
        };
        let is_unsigned = Self::is_unsigned_type(&left_type_info.kind);

        self.lower_expression(arena, left, ctx, None);
        self.lower_expression(arena, right, ctx, None);

        // A shift count is taken modulo the operand type's bit width. Wasm's own
        // shift already masks the count modulo 32/64, so only narrow types (which
        // promote to i32) need an explicit mask to their declared width.
        if matches!(op, OperatorKind::Shl | OperatorKind::Shr)
            && memory::emit_shift_count_mask(self.func(), &left_type_info.kind)
        {
            cov_mark::hit!(wasm_codegen_shift_count_mask);
        }

        // `+`, `-` and `*` are the governed binary operators: in checked mode
        // each of them trades its bare instruction for a sequence that traps on
        // a result the type cannot hold. Division, remainder, the shifts and the
        // bitwise operators are never governed, so the classifier answers `None`
        // for them whatever the mode is, and so does every operator whose
        // effective mode is wrapping.
        let guard = Self::node_guard_kind(ctx, expr_id, self.effective_arith_mode());

        let instruction = match op {
            OperatorKind::Add => {
                if is_i64 {
                    Instruction::I64Add
                } else {
                    Instruction::I32Add
                }
            }
            OperatorKind::Sub => {
                if is_i64 {
                    Instruction::I64Sub
                } else {
                    Instruction::I32Sub
                }
            }
            OperatorKind::Mul => {
                if is_i64 {
                    Instruction::I64Mul
                } else {
                    Instruction::I32Mul
                }
            }
            OperatorKind::Div => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64DivU,
                (true, false) => Instruction::I64DivS,
                (false, true) => Instruction::I32DivU,
                (false, false) => Instruction::I32DivS,
            },
            OperatorKind::Mod => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64RemU,
                (true, false) => Instruction::I64RemS,
                (false, true) => Instruction::I32RemU,
                (false, false) => Instruction::I32RemS,
            },
            OperatorKind::And | OperatorKind::Or => {
                unreachable!("`&&`/`||` lower via the short-circuit path above")
            }
            OperatorKind::Eq => {
                if is_i64 {
                    Instruction::I64Eq
                } else {
                    Instruction::I32Eq
                }
            }
            OperatorKind::Ne => {
                if is_i64 {
                    Instruction::I64Ne
                } else {
                    Instruction::I32Ne
                }
            }
            OperatorKind::Lt => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64LtU,
                (true, false) => Instruction::I64LtS,
                (false, true) => Instruction::I32LtU,
                (false, false) => Instruction::I32LtS,
            },
            OperatorKind::Le => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64LeU,
                (true, false) => Instruction::I64LeS,
                (false, true) => Instruction::I32LeU,
                (false, false) => Instruction::I32LeS,
            },
            OperatorKind::Gt => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64GtU,
                (true, false) => Instruction::I64GtS,
                (false, true) => Instruction::I32GtU,
                (false, false) => Instruction::I32GtS,
            },
            OperatorKind::Ge => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64GeU,
                (true, false) => Instruction::I64GeS,
                (false, true) => Instruction::I32GeU,
                (false, false) => Instruction::I32GeS,
            },
            OperatorKind::BitAnd => {
                if is_i64 {
                    Instruction::I64And
                } else {
                    Instruction::I32And
                }
            }
            OperatorKind::BitOr => {
                if is_i64 {
                    Instruction::I64Or
                } else {
                    Instruction::I32Or
                }
            }
            OperatorKind::BitXor => {
                if is_i64 {
                    Instruction::I64Xor
                } else {
                    Instruction::I32Xor
                }
            }
            OperatorKind::Shl => {
                if is_i64 {
                    Instruction::I64Shl
                } else {
                    Instruction::I32Shl
                }
            }
            OperatorKind::Shr => match (is_i64, is_unsigned) {
                (true, true) => Instruction::I64ShrU,
                (true, false) => Instruction::I64ShrS,
                (false, true) => Instruction::I32ShrU,
                (false, false) => Instruction::I32ShrS,
            },
            OperatorKind::Pow => {
                self.refuse_pow_operator(arena[expr_id].location);
                return;
            }
        };

        // A guard for one of the full-width binary rows emits the operation
        // itself, because its test reads operands the operation consumes and so
        // has to save them first. Every other guard is a post-check on the value
        // the operation left behind.
        match guard {
            Some(kind) if kind.replaces_the_operation() => self.emit_overflow_guard(kind),
            Some(kind) => {
                self.func().instruction(&instruction);
                self.emit_overflow_guard(kind);
            }
            None => {
                self.func().instruction(&instruction);
            }
        }

        // A narrow (i8/i16) signed division computes in the promoted i32 width,
        // where the (MIN, -1) pair yields a quotient (+128 / +32768) that the
        // following re-narrowing would silently sign-wrap back to MIN. Guard the
        // promoted quotient here — after div_s, before narrowing — so division
        // overflow traps at every width. Only `Div` is guarded: `Mod` never
        // overflows (`MIN % -1 == 0` at every width) and unsigned narrow division
        // cannot overflow (the guard method no-ops for those operand types).
        if matches!(op, OperatorKind::Div) {
            self.emit_narrow_div_overflow_guard(&left_type_info.kind);
        }

        // A narrow row's own test *is* the re-narrowing and it leaves that
        // value, so running the re-narrowing again here would recompute the
        // value from itself: same result, more bytes.
        if !matches!(
            op,
            OperatorKind::Eq
                | OperatorKind::Ne
                | OperatorKind::Lt
                | OperatorKind::Le
                | OperatorKind::Gt
                | OperatorKind::Ge
                | OperatorKind::Mod
                | OperatorKind::Shr
        ) && !guard.is_some_and(GuardKind::narrows_the_result)
        {
            memory::emit_sub_i32_narrowing(self.func(), &left_type_info.kind);
        }
    }

    /// The 128-bit integer type `kind` is, or `None` for every other kind.
    fn wide_number(kind: &TypeInfoKind) -> Option<NumberType> {
        match kind {
            TypeInfoKind::Number(number) => {
                (ScalarRepr::of_number(*number) == ScalarRepr::Wide).then_some(*number)
            }
            _ => None,
        }
    }

    /// Lowers a binary expression with a 128-bit operand: a comparison, which
    /// leaves an `i32` truth value, or an arithmetic, shift or bitwise
    /// operator, which leaves the two words of its result.
    ///
    /// A sum and a difference are governed like their narrower kin: in checked
    /// mode the overflow guard emits the two-word operation itself, with its
    /// test, and in wrapping mode the bare sequence is the operator. A product,
    /// a quotient and a remainder call a routine the module synthesizes
    /// ([`crate::wide_runtime`]); a product is governed by the overflow flag its
    /// routine returns. A shift is governed by neither mode, and takes its
    /// count modulo 128.
    ///
    /// An operator whose other operand is not of the same 128-bit type, which
    /// the type checker does not let through, is refused before either operand
    /// is lowered.
    fn lower_wide_binary(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        left: ExprId,
        right: ExprId,
        op: &OperatorKind,
        ctx: &TypedContext,
    ) {
        let kind_of = |expr: ExprId| {
            ctx.get_node_typeinfo(NodeId::Expr(expr))
                .expect("Binary expression operand must have type info")
                .kind
        };
        let (left_kind, right_kind) = (kind_of(left), kind_of(right));
        let location = arena[expr_id].location;
        match op {
            OperatorKind::Pow => {
                self.refuse_pow_operator(location);
                return;
            }
            OperatorKind::And | OperatorKind::Or => {
                unreachable!("`&&`/`||` lower via the short-circuit path")
            }
            OperatorKind::Add
            | OperatorKind::Sub
            | OperatorKind::Mul
            | OperatorKind::Div
            | OperatorKind::Mod
            | OperatorKind::Shl
            | OperatorKind::Shr
            | OperatorKind::Eq
            | OperatorKind::Ne
            | OperatorKind::Lt
            | OperatorKind::Le
            | OperatorKind::Gt
            | OperatorKind::Ge
            | OperatorKind::BitAnd
            | OperatorKind::BitOr
            | OperatorKind::BitXor => {}
        }
        if left_kind != right_kind {
            self.poison(CodegenError::UnsupportedConstruct {
                construct: format!("a binary operator between `{left_kind}` and `{right_kind}`"),
                rule: "the type checker",
                location: Some(location),
            });
            return;
        }

        self.lower_expression(arena, left, ctx, None);
        self.lower_expression(arena, right, ctx, None);
        let scratch = self.wide_scratch();
        let signed = !Self::is_unsigned_type(&left_kind);
        // The question the demand scan and the frame scan asked of this node.
        if let Some(routine) = WideRoutine::called_by(arena, ctx, expr_id) {
            if matches!(op, OperatorKind::Mul) {
                self.lower_wide_mul(ctx, expr_id, routine);
            } else {
                let remainder = matches!(op, OperatorKind::Mod);
                self.lower_wide_divmod(routine, signed && !remainder, remainder);
            }
            return;
        }
        if matches!(op, OperatorKind::Add | OperatorKind::Sub) {
            cov_mark::hit!(wasm_codegen_wide_add_sub);
            // A guard emits the sequence it checks, so a guarded operator has
            // nothing left to emit; at 128 bits every row of these two does.
            match Self::node_guard_kind(ctx, expr_id, self.effective_arith_mode()) {
                Some(kind) if kind.replaces_the_operation() => self.emit_overflow_guard(kind),
                Some(kind) => unreachable!("{kind:?} does not emit the operation it checks"),
                None if matches!(op, OperatorKind::Add) => wide::emit_add(self.func(), scratch),
                None => wide::emit_sub(self.func(), scratch),
            }
            return;
        }
        let func = self.func();
        match op {
            OperatorKind::Eq => wide::emit_equality(func, scratch, false),
            OperatorKind::Ne => wide::emit_equality(func, scratch, true),
            OperatorKind::Lt => wide::emit_ordering(func, scratch, wide::Comparison::Lt, signed),
            OperatorKind::Le => wide::emit_ordering(func, scratch, wide::Comparison::Le, signed),
            OperatorKind::Gt => wide::emit_ordering(func, scratch, wide::Comparison::Gt, signed),
            OperatorKind::Ge => wide::emit_ordering(func, scratch, wide::Comparison::Ge, signed),
            OperatorKind::BitAnd => wide::emit_bitwise(func, scratch, wide::Bitwise::And),
            OperatorKind::BitOr => wide::emit_bitwise(func, scratch, wide::Bitwise::Or),
            OperatorKind::BitXor => wide::emit_bitwise(func, scratch, wide::Bitwise::Xor),
            OperatorKind::Shl => {
                cov_mark::hit!(wasm_codegen_wide_shift);
                wide::emit_shift(func, scratch, wide::Shift::Left);
            }
            OperatorKind::Shr => {
                cov_mark::hit!(wasm_codegen_wide_shift);
                let shift = if signed {
                    wide::Shift::RightArithmetic
                } else {
                    wide::Shift::RightLogical
                };
                wide::emit_shift(func, scratch, shift);
            }
            OperatorKind::Add
            | OperatorKind::Sub
            | OperatorKind::Mul
            | OperatorKind::Div
            | OperatorKind::Mod
            | OperatorKind::Pow
            | OperatorKind::And
            | OperatorKind::Or => unreachable!("refused or dispatched above"),
        }
    }

    /// `[a.lo, a.hi, b.lo, b.hi] -> [r.lo, r.hi]`: the 128-bit product `a * b`,
    /// computed by `routine`.
    ///
    /// The routine stores the wrapped product in the frame's staging region
    /// and returns whether the exact product overflowed. Under checked
    /// arithmetic that flag is the operator's overflow guard, trapping at this
    /// site; under wrapping arithmetic it is dropped. The two words are loaded
    /// back at once: nothing that could run another call, and so write the
    /// region again, comes between the call and the load. The operands were
    /// finished before the result address is pushed, so an operand that itself
    /// multiplies or calls is done with the region before this call writes it.
    ///
    /// ```wat
    /// ;; [a.lo, a.hi, b.lo, b.hi]
    /// local.get $frame_ptr  i32.const <staging>  i32.add
    /// call $__inf_mul128_u           ;; [overflowed]
    /// if unreachable end             ;; checked; `drop` when wrapping
    /// local.get $frame_ptr  i64.load offset=<staging>
    /// local.get $frame_ptr  i64.load offset=<staging + 8>
    /// ```
    fn lower_wide_mul(&mut self, ctx: &TypedContext, expr_id: ExprId, routine: WideRoutine) {
        cov_mark::hit!(wasm_codegen_wide_mul_call);
        let (frame_ptr_local, offset) = self.wide_result_staging();
        self.emit_wide_routine_call(routine, frame_ptr_local, offset);
        match Self::node_guard_kind(ctx, expr_id, self.effective_arith_mode()) {
            Some(kind) => self.emit_overflow_guard(kind),
            None => {
                self.func().instruction(&Instruction::Drop);
            }
        }
        wide::emit_load_at(self.func(), frame_ptr_local, u64::from(offset));
    }

    /// `[n.lo, n.hi, d.lo, d.hi] -> [r.lo, r.hi]`: the 128-bit quotient
    /// `n / d`, or the remainder `n % d` when `remainder` is set, computed by
    /// `routine`.
    ///
    /// Division is governed by neither arithmetic mode, so its checks are made
    /// under both, before the call and at this site, as `if unreachable end`:
    /// a zero divisor, and for a signed quotient (`overflow_check`) the one
    /// pair whose quotient leaves the type, `i128::MIN / -1`. The signed
    /// remainder of that pair is `0`, as at every narrower width, and is not
    /// checked. The routine stores the quotient at the staging region and the
    /// remainder after it; the operator's word pair is loaded back at once, as
    /// a product's is.
    fn lower_wide_divmod(&mut self, routine: WideRoutine, overflow_check: bool, remainder: bool) {
        cov_mark::hit!(wasm_codegen_wide_divmod_call);
        let scratch = self.wide_scratch();
        cov_mark::hit!(wasm_codegen_wide_zero_divisor_check);
        wide::emit_zero_divisor_test(self.func(), scratch);
        self.emit_wide_site_trap();
        if overflow_check {
            cov_mark::hit!(wasm_codegen_wide_min_over_minus_one_check);
            wide::emit_min_over_minus_one_test(self.func(), scratch);
            self.emit_wide_site_trap();
        }
        let (frame_ptr_local, offset) = self.wide_result_staging();
        self.emit_wide_routine_call(routine, frame_ptr_local, offset);
        let result_offset = if remainder { offset + wide::BYTES } else { offset };
        wide::emit_load_at(self.func(), frame_ptr_local, u64::from(result_offset));
    }

    /// `[operands] -> [results]`: pushes the staging region's address as
    /// `routine`'s last argument and calls it.
    fn emit_wide_routine_call(&mut self, routine: WideRoutine, frame_ptr_local: u32, offset: u32) {
        let index = self.wide_routines.index(routine);
        let func = self.func();
        func.instruction(&Instruction::LocalGet(frame_ptr_local));
        if offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            func.instruction(&Instruction::I32Const(offset as i32));
            func.instruction(&Instruction::I32Add);
        }
        func.instruction(&Instruction::Call(index));
    }

    /// `[cond] -> []`: traps when the 0/1 `i32` on top of the stack is set,
    /// leaving whatever lies under it in place.
    fn emit_wide_site_trap(&mut self) {
        self.func().instruction(&Instruction::If(WasmBlockType::Empty));
        self.loop_ctx.wasm_block_depth += 1;
        self.func().instruction(&Instruction::Unreachable);
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Lowers `&&`/`||` with short-circuit evaluation.
    ///
    /// The right operand is emitted inside a valued `if (result i32)` block, so
    /// at runtime it executes only when the left operand does not already decide
    /// the result:
    ///
    /// ```wat
    /// ;; a && b                      ;; a || b
    /// <a>                            <a>
    /// if (result i32)                if (result i32)
    ///   <b>                            i32.const 1
    /// else                           else
    ///   i32.const 0                    <b>
    /// end                            end
    /// ```
    ///
    /// Correctness leans on two invariants. The type checker admits only `bool`
    /// operands here, and every bool producer emits a canonical 0/1 (comparisons,
    /// `i32.eqz`, bool literals, uzumaki domain constraints), so the constant in
    /// the decided branch is exact and the pass-through operand needs no
    /// renormalization. That canonicity holds at the ABI boundary as well:
    /// exported functions normalize narrow parameters (including `bool`, by
    /// truthiness) in their entry prologue, so an out-of-domain host argument is
    /// canonical `0`/`1` before it can reach a pass-through branch. Do not
    /// replace this shape with `select` or bitwise
    /// `i32.and`/`i32.or`: both evaluate the right operand unconditionally, which
    /// re-introduces the traps the guard idiom exists to avoid
    /// (`x != 0 && y / x > 0`, `i < len && arr[i] != 0`).
    ///
    /// Left-associative chains lower flat: `(a && b) && c` emits two sequential
    /// valued ifs, the first block's 0/1 result serving as the second `if`'s
    /// condition, so nesting depth does not grow with chain length.
    #[allow(clippy::needless_pass_by_value)]
    fn lower_short_circuit_binary(
        &mut self,
        arena: &AstArena,
        left: ExprId,
        right: ExprId,
        op: OperatorKind,
        ctx: &TypedContext,
    ) {
        self.lower_expression(arena, left, ctx, None);
        self.func()
            .instruction(&Instruction::If(WasmBlockType::Result(ValType::I32)));
        self.loop_ctx.wasm_block_depth += 1;
        match op {
            OperatorKind::And => {
                cov_mark::hit!(wasm_codegen_emit_short_circuit_and);
                self.lower_expression(arena, right, ctx, None);
                self.func().instruction(&Instruction::Else);
                self.func().instruction(&Instruction::I32Const(0));
            }
            OperatorKind::Or => {
                cov_mark::hit!(wasm_codegen_emit_short_circuit_or);
                self.func().instruction(&Instruction::I32Const(1));
                self.func().instruction(&Instruction::Else);
                self.lower_expression(arena, right, ctx, None);
            }
            _ => unreachable!("only `&&`/`||` take the short-circuit lowering"),
        }
        self.loop_ctx.wasm_block_depth -= 1;
        self.func().instruction(&Instruction::End);
    }

    /// Lowers the conversion `operand as T` at `expr_id`.
    ///
    /// A value lives in its type's machine width, canonical there: a 128-bit
    /// type in two i64 words, a 64-bit type in an i64, and every other type in
    /// an i32 holding its mathematical value — a narrow signed type
    /// sign-extended, a narrow unsigned one zero-extended. A conversion moves
    /// the operand between those representations, and the instructions depend
    /// only on the two width classes and the source's signedness:
    ///
    /// | source | target | instructions |
    /// |---|---|---|
    /// | 32 bits or fewer | 64 bits | `i64.extend_i32_s` if signed, else `i64.extend_i32_u` |
    /// | 64 bits | 32 bits or fewer | `i32.wrap_i64` |
    /// | 32 bits or fewer | 128 bits | the `i64` extension above, then the 64-bit row |
    /// | 64 bits | 128 bits | a high word of `i64.shr_s 63` if signed, else of `0` |
    /// | 128 bits | 64 bits | the high word dropped |
    /// | 128 bits | 32 bits or fewer | the high word dropped, then `i32.wrap_i64` |
    /// | same class | same class | none: the bits already are the result's |
    ///
    /// A narrow target is then re-narrowed when the value may not be canonical
    /// for it, which is exactly a conversion that can lose a value compiled
    /// under `wrapping(...)`: one that cannot lose a value produces a value the
    /// target holds, and so does a checked one, whose operand was compared
    /// against the target's bounds before any of this ran. The result is
    /// Rust's `as` on the same pair — extend by the source's signedness, keep
    /// the target's low bits, read them at the target's signedness — and it
    /// uses only WebAssembly 1.0 instructions.
    fn lower_cast_expression(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        operand: ExprId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_cast_expression);
        let kind = ctx
            .cast_kind(expr_id)
            .expect("a conversion reaching lowering type-checked, so its kind is recorded");
        let number_at = |node: ExprId| match ctx.get_node_typeinfo(NodeId::Expr(node)) {
            Some(TypeInfo {
                kind: TypeInfoKind::Number(number),
                ..
            }) => number,
            other => unreachable!(
                "a conversion with a recorded kind is between two integer types, found {other:?}"
            ),
        };
        let (from, to) = (number_at(operand), number_at(expr_id));
        let to_kind = TypeInfoKind::Number(to);

        self.lower_expression(arena, operand, ctx, None);
        // The guard reads the operand at its own width and leaves it, so it
        // runs before the conversion changes the width.
        let guard = Self::node_guard_kind(ctx, expr_id, self.effective_arith_mode());
        if let Some(row) = guard {
            self.emit_overflow_guard(row);
        }
        let extend_i32 = if from.is_signed() {
            Instruction::I64ExtendI32S
        } else {
            Instruction::I64ExtendI32U
        };
        match (ScalarRepr::of_number(from), ScalarRepr::of_number(to)) {
            (ScalarRepr::I32, ScalarRepr::I64) => {
                cov_mark::hit!(wasm_codegen_cast_extend);
                self.func().instruction(&extend_i32);
            }
            (ScalarRepr::I64, ScalarRepr::I32) => {
                cov_mark::hit!(wasm_codegen_cast_wrap);
                self.func().instruction(&Instruction::I32WrapI64);
            }
            (ScalarRepr::I32, ScalarRepr::Wide) => {
                cov_mark::hit!(wasm_codegen_cast_extend_to_wide);
                self.func().instruction(&extend_i32);
                let scratch = self.wide_scratch();
                wide::emit_extend(self.func(), scratch, from.is_signed());
            }
            (ScalarRepr::I64, ScalarRepr::Wide) => {
                cov_mark::hit!(wasm_codegen_cast_extend_to_wide);
                let scratch = self.wide_scratch();
                wide::emit_extend(self.func(), scratch, from.is_signed());
            }
            (ScalarRepr::Wide, ScalarRepr::I64) => {
                cov_mark::hit!(wasm_codegen_cast_truncate_wide);
                wide::emit_truncate(self.func());
            }
            (ScalarRepr::Wide, ScalarRepr::I32) => {
                cov_mark::hit!(wasm_codegen_cast_truncate_wide);
                wide::emit_truncate(self.func());
                self.func().instruction(&Instruction::I32WrapI64);
            }
            (ScalarRepr::I32, ScalarRepr::I32)
            | (ScalarRepr::I64, ScalarRepr::I64)
            | (ScalarRepr::Wide, ScalarRepr::Wide) => {}
        }
        if kind == CastKind::Narrowing
            && guard.is_none()
            && memory::emit_sub_i32_narrowing(self.func(), &to_kind)
        {
            cov_mark::hit!(wasm_codegen_cast_renarrow);
        }
    }

    /// Lowers a prefix unary expression to WASM stack instructions.
    #[allow(clippy::needless_pass_by_value)]
    fn lower_prefix_unary_expression(
        &mut self,
        arena: &AstArena,
        pue_expr_id: ExprId,
        inner_expr_id: ExprId,
        op: UnaryOperatorKind,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_prefix_unary_expression);

        let type_info = ctx
            .get_node_typeinfo(NodeId::Expr(pue_expr_id))
            .expect("Prefix unary expression must have type info");
        let kind = type_info.kind.clone();
        let is_i64 = match ScalarRepr::of(&kind) {
            ScalarRepr::I32 => false,
            ScalarRepr::I64 => true,
            ScalarRepr::Wide => {
                self.lower_wide_prefix_unary(arena, pue_expr_id, inner_expr_id, &op, &kind, ctx);
                return;
            }
        };

        match op {
            UnaryOperatorKind::Neg => {
                cov_mark::hit!(wasm_codegen_emit_unary_neg);
                // Negation is the one governed unary operator: at every signed
                // width `-MIN` does not fit, so in checked mode it takes a guard
                // like the governed binary operators do. `!` and `~` cannot
                // leave their type and are never governed, and neither is
                // negation at an unsigned type, which the type checker refuses.
                let guard = Self::node_guard_kind(ctx, pue_expr_id, self.effective_arith_mode());
                if is_i64 {
                    self.func().instruction(&Instruction::I64Const(0));
                } else {
                    self.func().instruction(&Instruction::I32Const(0));
                }
                self.lower_expression(arena, inner_expr_id, ctx, None);
                if is_i64 {
                    self.func().instruction(&Instruction::I64Sub);
                } else {
                    self.func().instruction(&Instruction::I32Sub);
                }
                // The guard reads the subtraction's result, so it follows the
                // subtraction. At the narrow widths its own test is the
                // re-narrowing and it leaves that value, so the re-narrowing
                // below would recompute the value from itself.
                if let Some(row) = guard {
                    self.emit_overflow_guard(row);
                }
                if !is_i64 && !guard.is_some_and(GuardKind::narrows_the_result) {
                    memory::emit_sub_i32_narrowing(self.func(), &kind);
                }
            }
            UnaryOperatorKind::Not => {
                cov_mark::hit!(wasm_codegen_emit_unary_not);
                self.lower_expression(arena, inner_expr_id, ctx, None);
                self.func().instruction(&Instruction::I32Eqz);
            }
            UnaryOperatorKind::BitNot => {
                cov_mark::hit!(wasm_codegen_emit_unary_bitnot);
                self.lower_expression(arena, inner_expr_id, ctx, None);
                if is_i64 {
                    self.func().instruction(&Instruction::I64Const(-1));
                    self.func().instruction(&Instruction::I64Xor);
                } else {
                    self.func().instruction(&Instruction::I32Const(-1));
                    self.func().instruction(&Instruction::I32Xor);
                    memory::emit_sub_i32_narrowing(self.func(), &kind);
                }
            }
        }
    }

    /// Lowers a prefix unary operator on a 128-bit operand of type `kind`: `~`
    /// complements each word, and `-` subtracts from zero across both words,
    /// followed in checked mode by its guard, a post-check like the narrower
    /// negations'.
    fn lower_wide_prefix_unary(
        &mut self,
        arena: &AstArena,
        pue_expr_id: ExprId,
        inner_expr_id: ExprId,
        op: &UnaryOperatorKind,
        kind: &TypeInfoKind,
        ctx: &TypedContext,
    ) {
        let number = Self::wide_number(kind).expect("the caller dispatches only a 128-bit type");
        match op {
            UnaryOperatorKind::Neg => {
                cov_mark::hit!(wasm_codegen_wide_negation);
                let guard = Self::node_guard_kind(ctx, pue_expr_id, self.effective_arith_mode());
                self.lower_expression(arena, inner_expr_id, ctx, None);
                let scratch = self.wide_scratch();
                wide::emit_negate(self.func(), scratch);
                if let Some(row) = guard {
                    self.emit_overflow_guard(row);
                }
            }
            UnaryOperatorKind::BitNot => {
                cov_mark::hit!(wasm_codegen_emit_unary_bitnot);
                self.lower_expression(arena, inner_expr_id, ctx, None);
                let scratch = self.wide_scratch();
                wide::emit_complement(self.func(), scratch);
            }
            // `!` produces a `bool`, never a 128-bit value.
            UnaryOperatorKind::Not => {
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: format!("the operator `!` on `{}`", number.as_str()),
                    rule: "the type checker",
                    location: Some(arena[pue_expr_id].location),
                });
            }
        }
    }

    /// Lowers a number literal to WASM constant instructions.
    ///
    /// Every refusal here rests on the same guarantee: the literal's text fits
    /// the width the type checker recorded on the node. A005's companion rule
    /// A022 reports an out-of-range literal with its source location, so a text
    /// that does not parse at its own recorded width means analysis was skipped
    /// or its diagnostics ignored.
    fn lower_number_literal(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        value: &str,
        ctx: &TypedContext,
    ) {
        let location = Some(arena[expr_id].location);
        let Some(type_info) = ctx.get_node_typeinfo(NodeId::Expr(expr_id)) else {
            self.poison(CodegenError::UnsupportedConstruct {
                construct: format!("the number literal `{value}`, which carries no recorded type"),
                rule: "the type checker",
                location,
            });
            return;
        };
        // Parses `value` at the recorded width, recording a refusal and reporting
        // `None` when the text does not fit it.
        macro_rules! parse_at_width {
            ($ty:ty, $width:literal) => {
                match value.parse::<$ty>() {
                    Ok(parsed) => Some(parsed),
                    Err(_) => {
                        cov_mark::hit!(wasm_codegen_number_literal_rejected);
                        self.poison(CodegenError::UnsupportedConstruct {
                            construct: format!(
                                "the number literal `{value}`, whose text does not fit the \
                                 {} it is typed at",
                                $width
                            ),
                            rule: "A022",
                            location,
                        });
                        None
                    }
                }
            };
        }
        match type_info.kind {
            TypeInfoKind::Number(NumberType::I8 | NumberType::I16 | NumberType::I32) => {
                let Some(val) = parse_at_width!(i32, "signed 32-bit width") else {
                    return;
                };
                self.func().instruction(&Instruction::I32Const(val));
            }
            TypeInfoKind::Number(NumberType::U8) => {
                let Some(val) = parse_at_width!(u8, "unsigned 8-bit width") else {
                    return;
                };
                self.func()
                    .instruction(&Instruction::I32Const(i32::from(val)));
            }
            TypeInfoKind::Number(NumberType::U16) => {
                let Some(val) = parse_at_width!(u16, "unsigned 16-bit width") else {
                    return;
                };
                self.func()
                    .instruction(&Instruction::I32Const(i32::from(val)));
            }
            TypeInfoKind::Number(NumberType::U32) => {
                let Some(val) = parse_at_width!(u32, "unsigned 32-bit width") else {
                    return;
                };
                self.func()
                    .instruction(&Instruction::I32Const(val.cast_signed()));
            }
            TypeInfoKind::Number(NumberType::I64) => {
                let Some(val) = parse_at_width!(i64, "signed 64-bit width") else {
                    return;
                };
                self.func().instruction(&Instruction::I64Const(val));
            }
            TypeInfoKind::Number(NumberType::U64) => {
                let Some(val) = parse_at_width!(u64, "unsigned 64-bit width") else {
                    return;
                };
                self.func()
                    .instruction(&Instruction::I64Const(val.cast_signed()));
            }
            // A 128-bit literal is its low and then its high 64-bit word.
            TypeInfoKind::Number(NumberType::I128) => {
                let Some(val) = parse_at_width!(i128, "signed 128-bit width") else {
                    return;
                };
                wide::emit_const(self.func(), val.cast_unsigned());
            }
            TypeInfoKind::Number(NumberType::U128) => {
                let Some(val) = parse_at_width!(u128, "unsigned 128-bit width") else {
                    return;
                };
                wide::emit_const(self.func(), val);
            }
            ref other => {
                cov_mark::hit!(wasm_codegen_number_literal_rejected);
                self.poison(CodegenError::UnsupportedConstruct {
                    construct: format!("the number literal `{value}`, typed as `{other}`"),
                    rule: "the type checker",
                    location,
                });
            }
        }
    }

    /// Returns `true` if the expression is a syntactic zero value that matches
    /// what the prologue's zero fill writes. Used to skip redundant stores into
    /// frame slots that were already zero-initialized by the function prologue.
    ///
    /// Recognized patterns:
    /// - `NumberLiteral { value: "0" }` or `NumberLiteral { value: "-0" }`
    /// - `BoolLiteral { value: false }` (stored as 0)
    /// - a grouping form (parentheses or an arithmetic-mode annotation)
    ///   wrapping a zero literal
    /// - `PrefixUnary { op: Neg, expr }` wrapping a zero literal
    ///
    /// This is a conservative, local check with no side effects in any matched
    /// pattern. Only false negatives are possible (e.g., `0x0`, `0_0`), which
    /// result in a redundant store -- never a missing one.
    fn is_syntactic_zero(arena: &AstArena, expr_id: ExprId) -> bool {
        if let Some(inner) = arena.transparent_inner(expr_id) {
            return Self::is_syntactic_zero(arena, inner);
        }
        match &arena[expr_id].kind {
            Expr::NumberLiteral { value } => value == "0" || value == "-0",
            Expr::BoolLiteral { value } => !value,
            Expr::PrefixUnary {
                op: UnaryOperatorKind::Neg,
                expr,
            } => Self::is_syntactic_zero(arena, *expr),
            _ => false,
        }
    }

    /// Returns `true` if `expr_id` lexically reads the variable named `dest`.
    ///
    /// A struct/array literal whose field or element initializers read the
    /// destination of the assignment they belong to (`p = P { x: p.y, y: p.x }`)
    /// must be evaluated against the pre-assignment state, so codegen builds it in
    /// a scratch region first rather than storing field-by-field into the
    /// destination's own slot. This predicate detects that self-reference.
    ///
    /// It is [`Self::expr_any`] — the compiler's one enumeration of expression
    /// children — asked for a leaf identifier equal to `dest`. Because
    /// member-access and array-index bases are themselves `Identifier` nodes, the
    /// single leaf check catches a bare read (`p`), a field read (`p.x`), and an
    /// element read (`p.arr[i]`). Inference has no references, pointers, or
    /// globals, so a lexical name read is the only way an expression can alias
    /// `dest`: a call cannot return `dest` by reference, and a call argument that
    /// reads `dest` is caught by the `FunctionCall` recursion.
    fn expr_reads_var(arena: &AstArena, expr_id: ExprId, dest: &str) -> bool {
        Self::expr_any(arena, expr_id, &mut |arena, expr_id| {
            let Expr::Identifier(ident_id) = &arena[expr_id].kind else {
                return false;
            };
            arena[*ident_id].name == dest
        })
    }

    /// Lowers an array literal expression.
    ///
    /// For scalar-element arrays, emits per-element stores. For struct-element
    /// arrays, uses `lower_struct_literal_fields` at each element's base offset
    /// to recursively emit field stores. Non-literal struct elements (identifiers,
    /// function calls) are handled by a whole-element region copy
    /// ([`Self::emit_memory_copy`]).
    ///
    /// Zero-valued elements are skipped when `init_zero_elision` is set, which is
    /// only true during variable initialization (not assignment). This is safe
    /// because the function prologue's zero fill guarantees the frame is
    /// zeroed at initialization time, but assignment may target slots with
    /// non-zero data from prior operations. Sret returns use
    /// `lower_array_sret_return` directly, which always emits stores.
    fn lower_array_literal(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        elements: &[ExprId],
        enclosing_var_name: &str,
        ctx: &TypedContext,
    ) {
        let parent_var_name = enclosing_var_name;

        let Some(ref layout) = self.frame_layout else {
            self.func().instruction(&Instruction::I32Const(0));
            return;
        };

        let slot = layout
            .array_offsets
            .get(parent_var_name)
            .unwrap_or_else(|| {
                panic!("Array variable '{parent_var_name}' not found in frame layout offsets")
            });

        let slot_length = slot.length;
        let slot_offset = slot.offset;
        let slot_elem_size = slot.elem_size;
        let element_layout = slot.element_layout.clone();
        let frame_ptr_local = layout.frame_ptr_local;

        if slot_length == 0 {
            self.func()
                .instruction(&Instruction::LocalGet(frame_ptr_local));
            if slot_offset > 0 {
                #[allow(clippy::cast_possible_wrap)]
                self.func()
                    .instruction(&Instruction::I32Const(slot_offset as i32));
                self.func().instruction(&Instruction::I32Add);
            }
            return;
        }

        if let Some(ref field_slots) = element_layout {
            self.lower_array_literal_struct_elements(
                arena,
                elements,
                field_slots,
                frame_ptr_local,
                slot_offset,
                slot_elem_size,
                ctx,
                self.init_zero_elision,
            );
        } else {
            let elem_kind = match ctx
                .get_node_typeinfo(NodeId::Expr(expr_id))
                .map(|info| info.kind)
            {
                Some(TypeInfoKind::Array(elem, _)) => elem.kind,
                other => panic!(
                    "array literal '{parent_var_name}' has non-array type info: {other:?}"
                ),
            };
            self.store_array_literal_elements(
                arena,
                elements,
                &elem_kind,
                slot_offset,
                frame_ptr_local,
                ctx,
                self.init_zero_elision,
            );
        }

        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if slot_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(slot_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
    }

    /// Lowers `[value; count]` bound to `enclosing_var_name` into that binding's
    /// frame slot and pushes the slot's address, as [`Self::lower_array_literal`]
    /// does for a list.
    fn lower_array_repeat(
        &mut self,
        arena: &AstArena,
        expr_id: ExprId,
        value: ExprId,
        enclosing_var_name: &str,
        ctx: &TypedContext,
    ) {
        let Some(ref layout) = self.frame_layout else {
            self.func().instruction(&Instruction::I32Const(0));
            return;
        };
        let slot_offset = layout
            .array_offsets
            .get(enclosing_var_name)
            .unwrap_or_else(|| {
                panic!("Array variable '{enclosing_var_name}' not found in frame layout offsets")
            })
            .offset;
        let frame_ptr_local = layout.frame_ptr_local;
        let (elem_kind, count) = Self::repeat_shape(ctx, expr_id);
        self.store_array_repeat(
            arena,
            value,
            &elem_kind,
            count,
            frame_ptr_local,
            slot_offset,
            ctx,
            self.init_zero_elision,
        );
        memory::emit_ptr_offset_addr(self.func(), frame_ptr_local, slot_offset);
    }

    /// The element type and length a repeated array literal was typed with.
    ///
    /// The type checker stamps `[T; N]` on every repeat it accepts, and only an
    /// accepted program reaches code generation.
    fn repeat_shape(ctx: &TypedContext, expr_id: ExprId) -> (TypeInfoKind, u32) {
        match ctx.get_node_typeinfo(NodeId::Expr(expr_id)).map(|info| info.kind) {
            Some(TypeInfoKind::Array(elem, count)) => (elem.kind, count),
            other => panic!("repeated array literal has non-array type info: {other:?}"),
        }
    }

    /// Stores `[value; count]` into the region at `base_local + base_offset`:
    /// `value` once into element 0, then element 0 copied into the rest.
    ///
    /// The value is evaluated once, which is the language's semantics for a
    /// repeat and also what keeps the lowering small: element 0 takes exactly
    /// the store sequence a one-element list would (a scalar, a struct
    /// literal's fields, a nested list or repeat, or a whole-element copy of a
    /// binding), whatever the count.
    ///
    /// The copies double: element 0 fills element 1, elements `[0, 2)` fill
    /// `[2, 4)`, and so on, the last copy taking only what remains. That is
    /// `ceil(log2(count))` copies, each between two disjoint regions, so each
    /// is an ordinary [`memory::emit_memcpy_via_locals`] — a single
    /// `memory.copy` under bulk memory, straight-line loads and stores for a
    /// short region, and a loop for a long one. Copying one element at a time
    /// would emit `count - 1` copies; copying the whole tail from element 0 at
    /// once would read bytes it has not written yet.
    ///
    /// Under `skip_zero_stores` a value whose every leaf is a syntactic zero
    /// emits nothing at all: the prologue has already zeroed the frame, which
    /// is the same reasoning that elides a zero element of a list.
    #[allow(clippy::too_many_arguments)]
    fn store_array_repeat(
        &mut self,
        arena: &AstArena,
        value: ExprId,
        elem_kind: &TypeInfoKind,
        count: u32,
        base_local: u32,
        base_offset: u32,
        ctx: &TypedContext,
        skip_zero_stores: bool,
    ) {
        if skip_zero_stores && Self::is_all_zero(arena, value) {
            cov_mark::hit!(wasm_codegen_array_repeat_zero_elided);
            return;
        }
        self.store_array_literal_elements(
            arena,
            &[value],
            elem_kind,
            base_offset,
            base_local,
            ctx,
            skip_zero_stores,
        );
        let elem_size = type_byte_size(elem_kind, ctx, &self.current_module_path)
            .expect("element byte size must be computable for a repeated array literal");
        let mut filled: u32 = 1;
        while filled < count {
            let copied = filled.min(count - filled);
            let dst_offset = filled
                .checked_mul(elem_size)
                .and_then(|bytes| base_offset.checked_add(bytes))
                .expect("repeated array literal element offset overflow");
            let byte_size = copied
                .checked_mul(elem_size)
                .expect("repeated array literal byte size overflow");
            let (func, region) = self.func_and_region();
            emit_memcpy_via_locals(
                func,
                MemAddr {
                    local: base_local,
                    offset: dst_offset,
                },
                MemAddr {
                    local: base_local,
                    offset: base_offset,
                },
                byte_size,
                region,
            );
            filled += copied;
        }
    }

    /// Whether every leaf `expr_id` would store is a syntactic zero — a
    /// [`Self::is_syntactic_zero`] scalar, or a list, repeat or struct literal
    /// all of whose leaves are.
    fn is_all_zero(arena: &AstArena, expr_id: ExprId) -> bool {
        if let Some(inner) = arena.transparent_inner(expr_id) {
            return Self::is_all_zero(arena, inner);
        }
        match &arena[expr_id].kind {
            Expr::ArrayLiteral { elements } => {
                elements.iter().all(|&element| Self::is_all_zero(arena, element))
            }
            Expr::ArrayRepeat { value, .. } => Self::is_all_zero(arena, *value),
            Expr::StructLiteral { fields, .. } => {
                fields.iter().all(|&(_, field)| Self::is_all_zero(arena, field))
            }
            _ => Self::is_syntactic_zero(arena, expr_id),
        }
    }

    /// Whether an array literal — a list or a repeat — reads the binding `dest`
    /// in any element, which makes assigning it to `dest` self-referential.
    fn array_value_reads_var(arena: &AstArena, expr_id: ExprId, dest: &str) -> bool {
        match &arena[expr_id].kind {
            Expr::ArrayLiteral { elements } => elements
                .iter()
                .any(|&element| Self::expr_reads_var(arena, element, dest)),
            Expr::ArrayRepeat { value, .. } => Self::expr_reads_var(arena, *value, dest),
            _ => false,
        }
    }

    /// Recursively stores the leaves of a (possibly multi-dimensional) scalar
    /// array literal into the frame slot at `dest_base_offset`.
    ///
    /// Mirrors [`Self::emit_array_uzumaki_recursive`], but stores literal values
    /// rather than non-deterministic opcodes. For an `Array(inner, _)` element
    /// kind, each sub-array literal recurses at offset `dest_base_offset + i *
    /// stride` (where `stride` is the inner sub-array's total byte size); a
    /// non-literal array element (identifier or call) is copied as a whole
    /// region ([`Self::emit_memory_copy`]). For a scalar leaf, the value is
    /// lowered and stored.
    ///
    /// The leaf store emits the **unconditional** `local.get; i32.const off;
    /// i32.add` address sequence (not [`memory::emit_ptr_offset_addr`], which
    /// elides the `i32.const 0; i32.add` at offset 0) and [`memory::store_instruction`]
    /// so that single-dimensional scalar arrays produce byte-identical output to
    /// the pre-recursion path. Scalar leaves are zero-elided through the same
    /// `skip_zero_stores` thread used by the struct-element path.
    #[allow(clippy::too_many_arguments)]
    fn store_array_literal_elements(
        &mut self,
        arena: &AstArena,
        elements: &[ExprId],
        elem_kind: &TypeInfoKind,
        dest_base_offset: u32,
        frame_ptr_local: u32,
        ctx: &TypedContext,
        skip_zero_stores: bool,
    ) {
        let stride = type_byte_size(elem_kind, ctx, &self.current_module_path)
            .expect("element byte size must be computable for array literal leaves");

        // For a struct leaf (reached only via the `Array` arm's recursion on a
        // nested array-of-structs literal), the field layout is constant for this
        // recursion level, so compute it once. Mirrors `compute_element_layout_if_struct`.
        //
        // The leaf is resolved by its canonical key, not by bare name: a
        // `::`-qualified element type (`[[lib::geom::Pt; 2]; 1]`) carries a
        // `Struct(name, key)` whose leaf name is not bound in the accessing file,
        // so a bare-name lookup against `current_module_path` would miss it (or, with
        // a same-named local struct in scope, find the wrong layout and store the
        // literal's fields at the wrong offsets — a silent miscompile). Laying out
        // by the element's defining file keeps stores and member reads in agreement.
        let struct_leaf_layout = match elem_kind {
            TypeInfoKind::Struct(name, _) | TypeInfoKind::Custom(name) => {
                memory::resolve_struct_with_defining_path(elem_kind, ctx, &self.current_module_path)
                    .map(|(struct_info, defining_path)| {
                        let (total_size, field_slots) =
                            memory::compute_struct_field_layout(&struct_info, ctx, &defining_path)
                                .expect("struct field layout must be computable for array literal leaves");
                        (name.clone(), total_size, field_slots)
                    })
            }
            _ => None,
        };

        for (i, &element_id) in elements.iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            let off = dest_base_offset
                .checked_add(
                    (i as u32)
                        .checked_mul(stride)
                        .expect("array literal element offset overflow"),
                )
                .expect("array literal base + element offset overflow");

            // Struct leaf: reached only via the `Array` arm's recursion on a nested
            // array-of-structs literal. Mirrors `lower_array_literal_struct_elements`,
            // the path single-dim AoS uses, so each element's fields land at
            // `off + field_offset`. An enum `Custom` leaf has `struct_leaf_layout == None`
            // and falls through to the scalar arm below (enums are scalar-sized).
            if let Some((ref struct_name, struct_total_size, ref field_slots)) = struct_leaf_layout {
                if let Expr::StructLiteral { fields, .. } = &arena[element_id].kind {
                    let fields: Vec<_> = fields.iter().map(|(id, expr)| (*id, *expr)).collect();
                    self.lower_struct_literal_fields(
                        arena,
                        &fields,
                        field_slots,
                        frame_ptr_local,
                        off,
                        ctx,
                        struct_name,
                        0,
                        skip_zero_stores,
                    );
                } else {
                    memory::emit_ptr_offset_addr(self.func(), frame_ptr_local, off);
                    self.lower_expression(arena, element_id, ctx, None);
                    self.emit_memory_copy(struct_total_size);
                }
                continue;
            }

            match elem_kind {
                TypeInfoKind::Array(inner, inner_len) => {
                    if let Expr::ArrayRepeat { value, .. } = &arena[element_id].kind {
                        let value = *value;
                        self.store_array_repeat(
                            arena,
                            value,
                            &inner.kind,
                            *inner_len,
                            frame_ptr_local,
                            off,
                            ctx,
                            skip_zero_stores,
                        );
                    } else if let Expr::ArrayLiteral {
                        elements: inner_elements,
                    } = &arena[element_id].kind
                    {
                        let inner_elements = inner_elements.clone();
                        self.store_array_literal_elements(
                            arena,
                            &inner_elements,
                            &inner.kind,
                            off,
                            frame_ptr_local,
                            ctx,
                            skip_zero_stores,
                        );
                    } else {
                        memory::emit_ptr_offset_addr(self.func(), frame_ptr_local, off);
                        self.lower_expression(arena, element_id, ctx, None);
                        self.emit_memory_copy(stride);
                    }
                }
                scalar_kind => {
                    if skip_zero_stores && Self::is_syntactic_zero(arena, element_id) {
                        continue;
                    }
                    self.func()
                        .instruction(&Instruction::LocalGet(frame_ptr_local));
                    #[allow(clippy::cast_possible_wrap)]
                    self.func().instruction(&Instruction::I32Const(off as i32));
                    self.func().instruction(&Instruction::I32Add);
                    self.lower_expression(arena, element_id, ctx, None);
                    self.emit_scalar_store(scalar_kind);
                }
            }
        }
    }

    /// Lowers struct-element array literal elements using recursive field stores.
    ///
    /// For each element at index `i`, computes base offset `slot_offset + i * elem_size`.
    /// If the element is a `StructLiteral`, uses `lower_struct_literal_fields` to emit
    /// per-field stores. Otherwise (identifier, function call), evaluates the expression
    /// to get a source pointer and copies the full struct size from it (see
    /// [`Self::emit_memory_copy`]).
    #[allow(clippy::too_many_arguments)]
    fn lower_array_literal_struct_elements(
        &mut self,
        arena: &AstArena,
        elements: &[ExprId],
        field_slots: &[memory::StructFieldSlot],
        frame_ptr_local: u32,
        slot_offset: u32,
        elem_size: u32,
        ctx: &TypedContext,
        skip_zero_stores: bool,
    ) {
        let field_slots_clone = field_slots.to_vec();
        assert!(
            !skip_zero_stores
                || frame_ptr_local == self.frame_layout.as_ref().unwrap().frame_ptr_local,
            "zero-store elision requires frame pointer base, got local {frame_ptr_local}"
        );
        for (i, &element_id) in elements.iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            let base_offset = slot_offset
                .checked_add((i as u32) * elem_size)
                .expect("byte offset overflow in array literal struct elements");

            if let Expr::StructLiteral { fields, .. } = &arena[element_id].kind {
                let fields: Vec<_> = fields.iter().map(|(id, expr)| (*id, *expr)).collect();
                self.lower_struct_literal_fields(
                    arena,
                    &fields,
                    &field_slots_clone,
                    frame_ptr_local,
                    base_offset,
                    ctx,
                    "<array element>",
                    0,
                    skip_zero_stores,
                );
            } else {
                memory::emit_ptr_offset_addr(self.func(), frame_ptr_local, base_offset);
                self.lower_expression(arena, element_id, ctx, None);
                self.emit_memory_copy(elem_size);
            }
        }
    }

    /// Lowers a struct literal expression to field-by-field stores into the frame slot.
    ///
    /// For each field in the literal, emits:
    /// ```text
    /// local.get $__frame_ptr
    /// i32.const <struct_offset + field_offset>
    /// i32.add
    /// <lower field value expression>
    /// <store instruction for field type>
    /// ```
    ///
    /// After all fields are stored, pushes the struct pointer onto the stack:
    /// ```text
    /// local.get $__frame_ptr
    /// i32.const <struct_offset>
    /// i32.add
    /// ```
    fn lower_struct_literal(
        &mut self,
        arena: &AstArena,
        fields: &[(IdentId, ExprId)],
        enclosing_var_name: &str,
        ctx: &TypedContext,
    ) {
        let Some(ref layout) = self.frame_layout else {
            unreachable!("struct literal requires frame layout");
        };

        let slot = layout
            .struct_offsets
            .get(enclosing_var_name)
            .unwrap_or_else(|| {
                panic!(
                    "Struct variable '{enclosing_var_name}' not found in frame layout struct_offsets"
                )
            });

        let slot_offset = slot.offset;
        let frame_ptr_local = layout.frame_ptr_local;
        let field_slots = slot.fields.clone();

        self.lower_struct_literal_fields(
            arena,
            fields,
            &field_slots,
            frame_ptr_local,
            slot_offset,
            ctx,
            enclosing_var_name,
            0,
            self.init_zero_elision,
        );

        self.func()
            .instruction(&Instruction::LocalGet(frame_ptr_local));
        if slot_offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(slot_offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }
    }

    /// Emits stores for struct literal fields at a given base offset from a base pointer.
    ///
    /// Handles both sret return destinations and frame-pointer-based local variable
    /// initialization. The `base_ptr_local` is the WASM local holding the destination
    /// pointer (either sret param or frame pointer), and `base_offset` is the byte
    /// offset within that region.
    ///
    /// For scalar fields, emits `base_ptr + base_offset + field.offset` then a store.
    /// For nested struct literal fields, recurses with `base_offset + field.offset`.
    /// For compound fields with non-literal values (identifiers, function calls), copies
    /// the source region to `base_ptr + base_offset + field.offset` (see
    /// [`Self::emit_memory_copy`]).
    ///
    /// When `skip_zero_stores` is `true`, scalar fields and nested array elements that
    /// are syntactic zero values are skipped because the function prologue's zero
    /// fill already initialized the frame to zero. This flag must be `false`
    /// for sret return paths where the destination is caller memory, not the callee's
    /// zero-filled frame.
    ///
    /// NOTE: This function is recursive for nested compound types, but analysis
    /// rule A026 permanently limits nesting to one level. If A026 were ever
    /// relaxed, uzumaki emission would also need extension for deeper nesting.
    #[allow(clippy::too_many_arguments)]
    fn lower_struct_literal_fields(
        &mut self,
        arena: &AstArena,
        fields: &[(IdentId, ExprId)],
        field_slots: &[memory::StructFieldSlot],
        base_ptr_local: u32,
        base_offset: u32,
        ctx: &TypedContext,
        struct_name: &str,
        depth: u32,
        skip_zero_stores: bool,
    ) {
        debug_assert!(
            depth < 3,
            "lower_struct_literal_fields recursion depth {depth} exceeds limit; \
             A026 bounds nesting to one level (max expected depth is 2)"
        );
        assert!(
            !skip_zero_stores
                || base_ptr_local == self.frame_layout.as_ref().unwrap().frame_ptr_local,
            "zero-store elision requires frame pointer base, got local {base_ptr_local}"
        );

        for &(field_name_id, field_value_expr_id) in fields {
            let field_name = &arena[field_name_id].name;
            let field_slot = field_slots
                .iter()
                .find(|fs| fs.name == *field_name)
                .unwrap_or_else(|| {
                    panic!(
                        "Struct field '{field_name}' not found in layout for struct '{struct_name}'"
                    )
                });

            let offset = base_offset + field_slot.offset;

            match &field_slot.layout {
                memory::CompoundFieldLayout::NestedStruct {
                    fields: nested_slots,
                    total_size,
                } => {
                    if let Expr::StructLiteral {
                        fields: inner_fields,
                        ..
                    } = &arena[field_value_expr_id].kind
                    {
                        let nested_name = match &field_slot.type_kind {
                            TypeInfoKind::Struct(name, _) | TypeInfoKind::Custom(name) => {
                                name.as_str()
                            }
                            _ => "<nested struct>",
                        };
                        let inner_fields: Vec<_> =
                            inner_fields.iter().map(|(id, expr)| (*id, *expr)).collect();
                        let nested_slots = nested_slots.clone();
                        self.lower_struct_literal_fields(
                            arena,
                            &inner_fields,
                            &nested_slots,
                            base_ptr_local,
                            offset,
                            ctx,
                            nested_name,
                            depth + 1,
                            skip_zero_stores,
                        );
                    } else {
                        emit_ptr_offset_addr(self.func(), base_ptr_local, offset);
                        self.lower_expression(arena, field_value_expr_id, ctx, None);
                        self.emit_memory_copy(*total_size);
                    }
                }
                memory::CompoundFieldLayout::NestedArray {
                    elem_kind,
                    elem_size,
                    length,
                    ..
                } => {
                    self.lower_array_field(
                        arena,
                        field_value_expr_id,
                        elem_kind,
                        *elem_size,
                        *length,
                        base_ptr_local,
                        offset,
                        ctx,
                        skip_zero_stores,
                    );
                }
                memory::CompoundFieldLayout::Scalar => {
                    if !(skip_zero_stores && Self::is_syntactic_zero(arena, field_value_expr_id)) {
                        emit_ptr_offset_addr(self.func(), base_ptr_local, offset);
                        self.lower_expression(arena, field_value_expr_id, ctx, None);
                        self.emit_scalar_store(&field_slot.type_kind);
                    }
                }
            }
        }
    }

    /// Lowers an array-typed struct field initializer into the field's slot.
    ///
    /// An array literal is stored element by element, dispatching on the element
    /// kind: 1D arrays of (flat) structs go through
    /// [`Self::lower_array_literal_struct_elements`] (the machinery shared with
    /// top-level array-of-struct locals); multi-dimensional arrays go through
    /// [`Self::store_array_literal_elements`], which recurses over nested scalar
    /// arrays and nested arrays-of-structs; and 1D arrays of scalars/enums use
    /// direct element-wise stores. Any non-literal initializer (identifier,
    /// function call) is copied whole as a byte region ([`Self::emit_memory_copy`]).
    #[allow(clippy::too_many_arguments)]
    fn lower_array_field(
        &mut self,
        arena: &AstArena,
        field_value_expr_id: ExprId,
        elem_kind: &TypeInfoKind,
        elem_size: u32,
        length: u32,
        base_ptr_local: u32,
        offset: u32,
        ctx: &TypedContext,
        skip_zero_stores: bool,
    ) {
        if let Expr::ArrayRepeat { value, .. } = &arena[field_value_expr_id].kind {
            let value = *value;
            self.store_array_repeat(
                arena,
                value,
                elem_kind,
                length,
                base_ptr_local,
                offset,
                ctx,
                skip_zero_stores,
            );
        } else if let Expr::ArrayLiteral { elements } = &arena[field_value_expr_id].kind {
            let elements: Vec<_> = elements.clone();
            if let Some(elem_field_slots) =
                compute_element_layout_if_struct(elem_kind, ctx, &self.current_module_path)
                    .expect("array element struct layout already validated during frame layout")
            {
                // 1D array of (flat) structs.
                self.lower_array_literal_struct_elements(
                    arena,
                    &elements,
                    &elem_field_slots,
                    base_ptr_local,
                    offset,
                    elem_size,
                    ctx,
                    skip_zero_stores,
                );
            } else if matches!(elem_kind, TypeInfoKind::Array(_, _)) {
                // Multi-dimensional array field: delegate to the recursive
                // leaf-store machinery shared with top-level array locals, which
                // handles nested scalar arrays and nested arrays-of-structs.
                self.store_array_literal_elements(
                    arena,
                    &elements,
                    elem_kind,
                    offset,
                    base_ptr_local,
                    ctx,
                    skip_zero_stores,
                );
            } else {
                // 1D array of scalars/enums: each element stored directly. The
                // address sequence elides `i32.const 0; i32.add` at offset 0,
                // which differs from the unconditional sequence emitted by
                // `store_array_literal_elements`, so scalar fields are not routed
                // through it.
                for (i, &element_id) in elements.iter().enumerate() {
                    if skip_zero_stores && Self::is_syntactic_zero(arena, element_id) {
                        continue;
                    }
                    #[allow(clippy::cast_possible_truncation)]
                    let elem_byte_offset = offset + (i as u32) * elem_size;
                    emit_ptr_offset_addr(self.func(), base_ptr_local, elem_byte_offset);
                    self.lower_expression(arena, element_id, ctx, None);
                    self.emit_scalar_store(elem_kind);
                }
            }
        } else {
            let array_byte_size = elem_size
                .checked_mul(length)
                .expect("Array byte size overflow: elem_size * length exceeds u32::MAX");
            emit_ptr_offset_addr(self.func(), base_ptr_local, offset);
            self.lower_expression(arena, field_value_expr_id, ctx, None);
            self.emit_memory_copy(array_byte_size);
        }
    }

    /// Lowers a member access expression (e.g., `p.x` or `outer.inner`) to WASM instructions.
    ///
    /// For scalar fields, emits a load from struct pointer + field offset:
    /// ```text
    /// <lower expr>           ;; struct pointer
    /// i32.const <field_offset>
    /// i32.add
    /// <load instruction>     ;; load field value
    /// ```
    ///
    /// For compound fields (nested struct or array), pushes a pointer without loading:
    /// ```text
    /// <lower expr>           ;; struct pointer
    /// i32.const <field_offset>
    /// i32.add                ;; result is pointer to nested compound
    /// ```
    /// This enables chaining: `outer.inner.x` = pointer + pointer + load.
    ///
    /// NOTE: This function supports recursive access chains for nested compound
    /// types (e.g., `outer.inner.x`), but analysis rule A026 permanently limits
    /// nesting to one level. If A026 were ever relaxed, uzumaki emission would
    /// also need extension for deeper nesting.
    fn lower_member_access(
        &mut self,
        arena: &AstArena,
        _member_access_expr_id: ExprId,
        struct_expr_id: ExprId,
        field_name_id: IdentId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_member_access_read);

        let field = match self.resolve_struct_field_offset(arena, struct_expr_id, field_name_id, ctx)
        {
            Ok(field) => field,
            Err(e) => {
                self.poison(e);
                return;
            }
        };

        self.lower_expression(arena, struct_expr_id, ctx, None);

        if field.offset > 0 {
            #[allow(clippy::cast_possible_wrap)]
            self.func()
                .instruction(&Instruction::I32Const(field.offset as i32));
            self.func().instruction(&Instruction::I32Add);
        }

        if !field.layout.is_compound() {
            self.emit_scalar_load(&field.type_kind);
        }
    }

    /// Lowers a member access write (e.g., `p.x = 42`) to WASM instructions.
    ///
    /// For scalar fields, emits a store at struct pointer + field offset:
    /// ```text
    /// <lower struct expr>      ;; struct base pointer
    /// i32.const <field_offset>
    /// i32.add
    /// <lower RHS>              ;; value to store
    /// <store instruction>
    /// ```
    ///
    /// For compound fields (nested structs or arrays), copies the field's bytes
    /// from the RHS pointer to the destination field address (see
    /// [`Self::emit_memory_copy`]).
    fn lower_member_access_write(
        &mut self,
        arena: &AstArena,
        struct_expr_id: ExprId,
        field_name_id: IdentId,
        right_expr_id: ExprId,
        ctx: &TypedContext,
    ) {
        cov_mark::hit!(wasm_codegen_emit_member_access_write);

        let field = match self.resolve_struct_field_offset(arena, struct_expr_id, field_name_id, ctx)
        {
            Ok(field) => field,
            Err(e) => {
                self.poison(e);
                return;
            }
        };

        if field.layout.is_compound() {
            let compound_size = field.layout.byte_size();

            // dest: struct_ptr + field_offset
            self.lower_expression(arena, struct_expr_id, ctx, None);
            if field.offset > 0 {
                #[allow(clippy::cast_possible_wrap)]
                self.func()
                    .instruction(&Instruction::I32Const(field.offset as i32));
                self.func().instruction(&Instruction::I32Add);
            }
            // src: RHS expression (pointer to compound)
            self.lower_expression(arena, right_expr_id, ctx, None);
            self.emit_memory_copy(compound_size);
        } else {
            self.lower_expression(arena, struct_expr_id, ctx, None);

            if field.offset > 0 {
                #[allow(clippy::cast_possible_wrap)]
                self.func()
                    .instruction(&Instruction::I32Const(field.offset as i32));
                self.func().instruction(&Instruction::I32Add);
            }

            self.lower_expression(arena, right_expr_id, ctx, None);

            self.emit_scalar_store(&field.type_kind);
        }
    }

    /// Resolves a struct field's byte offset, type kind, and compound layout for member access.
    ///
    /// Tries the precomputed layout in `frame_layout.struct_offsets` first (O(1) lookup
    /// when the struct expression is a simple variable). Falls back to recomputing via
    /// `compute_struct_field_layout` for parameters or complex expressions.
    ///
    /// The returned [`ResolvedField`] allows callers to decide whether to emit a
    /// load instruction (scalar) or push a pointer (compound field).
    ///
    /// Fails two ways. The accessed expression may not be of a struct type,
    /// which only a caller that reached code generation with type errors can
    /// produce. And the fallback recomputation may refuse: a struct reached only
    /// through an array parameter is never laid out while its signature is
    /// lowered, so this is the first place its layout is asked for, and a field
    /// whose type has no lowering is refused here for a program the whole
    /// pipeline accepted up to this point.
    fn resolve_struct_field_offset(
        &self,
        arena: &AstArena,
        struct_expr_id: ExprId,
        field_name_id: IdentId,
        ctx: &TypedContext,
    ) -> Result<ResolvedField, CodegenError> {
        let field_name = &arena[field_name_id].name;

        if let Some(ref layout) = self.frame_layout
            && let Expr::Identifier(ident_id) = &arena[struct_expr_id].kind
            && ctx.module_const_ref(struct_expr_id).is_none()
        {
            let var_name = &arena[*ident_id].name;
            if let Some(struct_slot) = layout.struct_offsets.get(var_name) {
                let field_slot = struct_slot
                    .fields
                    .iter()
                    .find(|fs| fs.name == *field_name)
                    .unwrap_or_else(|| {
                        panic!("Field '{field_name}' not found in cached layout for '{var_name}'")
                    });
                return Ok(ResolvedField {
                    offset: field_slot.offset,
                    type_kind: field_slot.type_kind.clone(),
                    layout: field_slot.layout.clone(),
                });
            }
        }

        let struct_type = ctx
            .get_node_typeinfo(NodeId::Expr(struct_expr_id))
            .expect("MemberAccess: struct expression must have type info");

        // Only a struct has fields to resolve an offset in. A scalar, an array
        // or an enum reaching here means the accessed expression was never
        // typed as a struct, which the type checker refuses with a source
        // location; nothing has been emitted yet, so refuse rather than resolve
        // an offset into a layout that does not exist.
        let (TypeInfoKind::Struct(struct_name, _) | TypeInfoKind::Custom(struct_name)) =
            &struct_type.kind
        else {
            cov_mark::hit!(wasm_codegen_member_access_on_non_struct_rejected);
            return Err(CodegenError::UnsupportedConstruct {
                construct: format!("a field access on `{struct_type}`, a type with no fields"),
                rule: "the type checker",
                location: Some(arena[struct_expr_id].location),
            });
        };

        // The receiver's type carries the file-qualified canonical key of its
        // struct. A chained access (`o.mid.a`) reaches a struct whose bare name
        // may name a *different* struct in the file being emitted, so resolving
        // the bare name against `current_module_path` would pick the wrong
        // layout. Prefer the canonical key, which identifies the struct by its
        // defining file (#63).
        let struct_info = match &struct_type.kind {
            TypeInfoKind::Struct(_, key) => ctx
                .lookup_struct(key)
                .or_else(|| ctx.lookup_struct_in(struct_name, &self.current_module_path)),
            _ => ctx.lookup_struct_in(struct_name, &self.current_module_path),
        }
        .unwrap_or_else(|| panic!("Struct '{struct_name}' not found in type context"));

        // Aborting here would turn a diagnostic the caller was going to print into
        // a crash; see this function's own docs for why the layout can refuse.
        let (_, field_slots) =
            compute_struct_field_layout(&struct_info, ctx, &self.current_module_path)?;
        let field_slot = field_slots
            .iter()
            .find(|fs| fs.name == *field_name)
            .unwrap_or_else(|| {
                panic!("Field '{field_name}' not found in struct '{struct_name}' layout")
            });

        Ok(ResolvedField {
            offset: field_slot.offset,
            type_kind: field_slot.type_kind.clone(),
            layout: field_slot.layout.clone(),
        })
    }

    /// One of the crate's exactly two `0xfc` write sites; the counter it bumps
    /// backs the end-of-body vanilla contract in
    /// [`Self::visit_function_definition_body`].
    fn emit_nondet_block_start(&mut self, opcode: u8) {
        self.nondet_block_opcodes += 1;
        self.func().raw([OPCODE_PREFIX, opcode, BLOCK_TYPE_VOID]);
    }

    fn emit_nondet_block_end(&mut self) {
        self.func().raw([END_OPCODE]);
    }

    /// The other of the crate's exactly two `0xfc` write sites; the counter it
    /// bumps backs the end-of-body vanilla contract in
    /// [`Self::visit_function_definition_body`].
    fn emit_uzumaki(&mut self, opcode: u8) {
        self.uzumaki_draw_opcodes += 1;
        self.func().raw([OPCODE_PREFIX, opcode]);
    }

    /// Supplies one scalar leaf of an aggregate `@`: a read of its planned
    /// choice parameter, or the draw the emitter would otherwise have written.
    ///
    /// The class the cursor checks comes from `opcode`, which the caller
    /// selected from the leaf's own type — so the check compares the emitter's
    /// classification against the planner's, which is the drift this cursor
    /// exists to catch.
    fn emit_choice_or_draw(&mut self, cursor: &mut Option<ChoiceCursor>, opcode: u8) {
        if let Some(cursor) = cursor.as_mut() {
            let local = cursor.take(ChoiceClass::of_draw_opcode(opcode));
            self.func().instruction(&Instruction::LocalGet(local));
        } else {
            self.emit_uzumaki(opcode);
        }
    }

    /// Copies `byte_size` bytes between a destination and a source address that
    /// the caller has already pushed, destination first.
    ///
    /// The region is moved by one `memory.copy` when the build permits bulk
    /// memory, and otherwise by plain loads and stores — straight-line for a small
    /// region, an index loop with a static tail for a large one. See
    /// [`emit_memcpy_via_stack`] for the shapes and for why a forward copy is
    /// sound at every site that reaches it.
    fn emit_memory_copy(&mut self, byte_size: u32) {
        let (func, region) = self.func_and_region();
        emit_memcpy_via_stack(func, byte_size, region);
    }

    pub(crate) fn has_main(&self) -> bool {
        self.has_main
    }

    #[cfg(test)]
    pub(crate) fn enable_memory(&mut self) {
        self.has_memory = true;
    }

    /// Whether the module declares a linear memory: when some function needs
    /// one, or when the build configured a layout other than the default.
    ///
    /// A configured layout is declared even by a program whose own code touches
    /// no memory. Without it the module would carry no memory for the layout to
    /// describe, and linked modules that address memory would supply their own —
    /// the linker builds a memoryless main's memory from those modules'
    /// declarations, one module's verbatim — so the size and maximum the build
    /// asked for would be replaced by whatever they declare, an unbounded maximum
    /// included. A declared memory is also what lets a program link libraries
    /// whose own caps disagree: its maximum then governs them all. The default
    /// layout is left to the program's use, which keeps a default build of a
    /// memoryless program byte-identical to what it always was.
    ///
    /// An imported layout always declares its memory, by importing it, even for
    /// a program that touches none: it is never the default layout, so what its
    /// host has to supply does not depend on what the program happens to use.
    fn declares_memory(&self) -> bool {
        self.has_memory || !self.memory_layout.is_default_memory()
    }

    /// Writes the static data region, once at instantiation, directly above
    /// the stack: one active segment of the whole region, zero padding
    /// included, so a constant's address is its base plus its offset with no
    /// per-segment bookkeeping. Nothing for a program with no region. No
    /// `DataCount` section accompanies it: one is required only by
    /// `memory.init` and `data.drop`, which nothing emits, and the `SpaceWasm`
    /// interpreter cannot decode one. Data is section 11, so this runs after
    /// the Code section and before the custom sections.
    ///
    /// In import mode memory 0 is the host's, so the segment writes the region
    /// into the host's memory when the module is instantiated.
    fn emit_data_section(&self, module: &mut Module) {
        if self.static_data.is_empty() {
            return;
        }
        cov_mark::hit!(wasm_codegen_emit_data_section);
        let mut data_section = DataSection::new();
        data_section.active(
            0,
            &ConstExpr::i32_const(self.memory_layout.data_base().cast_signed()),
            self.static_data.iter().copied(),
        );
        module.section(&data_section);
    }

    /// Writes the import section: the memory import first when the layout
    /// imports its memory, named and bounded by the layout's
    /// [`MemoryImport`], then every function import in the order it was
    /// interned. Nothing for a module that imports neither.
    ///
    /// Imported functions occupy the lowest function indices, so emitting them
    /// here is what makes the local `func_idx` base reservation correct. An
    /// imported memory occupies memory index 0, since imported memories
    /// precede defined ones, and shifts no function index: the function index
    /// space counts function imports only.
    fn emit_import_section(&self, module: &mut Module) {
        let memory_import = self.memory_layout.memory_import();
        if self.imports.is_empty() && memory_import.is_none() {
            return;
        }
        cov_mark::hit!(wasm_codegen_emit_import_section);
        let mut import_section = ImportSection::new();
        if let Some(MemoryImport { minimum, maximum }) = memory_import {
            cov_mark::hit!(wasm_codegen_emit_memory_import);
            import_section.import(
                MemoryImport::MODULE,
                MemoryImport::FIELD,
                EntityType::Memory(bounded_memory_type(minimum, maximum)),
            );
        }
        for import in &self.imports {
            import_section.import(
                &import.module,
                &import.field,
                EntityType::Function(import.type_idx),
            );
        }
        module.section(&import_section);
    }

    /// Assembles the complete WASM binary from accumulated sections AND
    /// returns the recorded spec function indices and per-function frame sizes
    /// alongside it.
    ///
    /// Consumes `self` so the recorded maps are moved out exactly once; there is
    /// no separate drain step and no flag to track. The custom
    /// `inference.spec_funcs` section is emitted from `self.spec_func_indices_by_spec`
    /// before the move, and — in proof mode — the `inference.hspecs` section is
    /// emitted from `hspecs` immediately after it (borrowed, since the caller
    /// retains the map to attach to its output). Both are additive custom
    /// sections: proof-mode function bodies stay byte-identical. `hspecs` must
    /// have cleared the depth guard before this call. The `frame_sizes` map
    /// (canonical [`FnKey`] → real shadow-stack frame bytes) is surfaced for the
    /// cross-crate A036 frame-size soundness check.
    pub(crate) fn finish_and_take(self, hspecs: &HSpecMap) -> FinishedModule {
        let mut module = Module::new();

        let mut type_section = TypeSection::new();
        for (params, results) in &self.types {
            type_section
                .ty()
                .function(params.iter().copied(), results.iter().copied());
        }
        module.section(&type_section);

        let declares_memory = self.declares_memory();

        // Import section sits between Type and Function (WASM section order).
        self.emit_import_section(&mut module);

        let mut function_section = FunctionSection::new();
        for &type_idx in &self.functions {
            function_section.function(type_idx);
        }
        module.section(&function_section);

        if declares_memory && !self.memory_layout.is_imported() {
            cov_mark::hit!(wasm_codegen_emit_memory_section);
            let mut memory_section = MemorySection::new();
            memory_section.memory(bounded_memory_type(
                self.memory_layout.pages(),
                self.memory_layout.max_pages(),
            ));
            module.section(&memory_section);
        }

        if declares_memory {
            let mut global_section = GlobalSection::new();
            global_section.global(
                GlobalType {
                    val_type: ValType::I32,
                    mutable: true,
                    shared: false,
                },
                &ConstExpr::i32_const(self.memory_layout.stack_pointer_init()),
            );
            module.section(&global_section);
        }

        let has_func_exports = !self.exports.is_empty();
        if has_func_exports || declares_memory {
            let mut export_section = ExportSection::new();
            for (name, kind, idx) in &self.exports {
                export_section.export(name, *kind, *idx);
            }
            if declares_memory {
                // In import mode memory 0 is the imported memory, so this
                // re-exports it under the name every module's memory has.
                export_section.export("memory", ExportKind::Memory, 0);
                export_section.export("__stack_pointer", ExportKind::Global, 0);
            }
            module.section(&export_section);
        }

        let mut code_section = CodeSection::new();
        for body in &self.bodies {
            code_section.function(body);
        }
        module.section(&code_section);

        self.emit_data_section(&mut module);

        let mut name_section = NameSection::new();
        name_section.module(&self.module_name);

        if !self.func_names.is_empty() {
            let mut func_name_map = NameMap::new();
            for (idx, name) in &self.func_names {
                func_name_map.append(*idx, name);
            }
            name_section.functions(&func_name_map);
        }

        if !self.local_names.is_empty() {
            let mut indirect_map = IndirectNameMap::new();
            for (func_idx, locals) in &self.local_names {
                let mut local_map = NameMap::new();
                for (local_idx, name) in locals {
                    local_map.append(*local_idx, name);
                }
                indirect_map.append(*func_idx, &local_map);
            }
            name_section.locals(&indirect_map);
        }

        module.section(&name_section);

        self.attach_verification_sections(&mut module, hspecs);

        (
            module.finish(),
            self.spec_func_indices_by_spec,
            self.frame_sizes,
        )
    }

    /// Appends the `inference.*` custom sections, in the order a reader finds
    /// them: the per-spec function indices, the obligations that apply them,
    /// the guarded-function list, then the functions that omit a bounds
    /// guard.
    ///
    /// Each is omitted when it would say nothing, and for each the omission is
    /// the statement rather than a saving. A compile-mode build records no
    /// specifications and no obligations, so it emits neither of the first two;
    /// a program whose arithmetic is all written `wrapping(...)`, or that has
    /// none, has no function that traps on overflow, so it emits none of the
    /// third — and *that* absence is what a linker reads as "no
    /// Inference-emitted overflow guard in this module", which is also true of
    /// every module a foreign toolchain produced. A build under the default
    /// bounds-check policy omits no guard, so it emits none of the fourth, and
    /// its bytes are those every build produced before the policy existed.
    fn attach_verification_sections(&self, module: &mut Module, hspecs: &HSpecMap) {
        if !self.spec_func_indices_by_spec.is_empty() {
            module.section(&crate::spec_section::SpecFuncSection::new(
                &self.spec_func_indices_by_spec,
            ));
        }
        if !hspecs.is_empty() {
            module.section(&crate::hspecs_section::HspecsSection::new(hspecs));
        }
        if !self.guarded_func_indices.is_empty() {
            module.section(&crate::checked_section::CheckedSection::new(
                &self.guarded_func_indices,
            ));
        }
        if !self.elided_bounds_func_indices.is_empty() {
            module.section(&crate::bounds_elided_section::BoundsElidedSection::new(
                &self.elided_bounds_func_indices,
            ));
        }
    }
}

/// The type of the module's linear memory, defined or imported: `minimum`
/// pages, bounded by `maximum`.
///
/// The maximum is the layout's own, which is the page count unless the build
/// asked for more: by default the memory is fixed, so `memory.grow` can never
/// move the end of memory. A larger maximum is room for a linked module or the
/// host to grow into. Either way it is always bounded, and the layout's
/// overflow-trap headroom is measured against it, so growth cannot carry the
/// end of memory under a wrapped stack pointer. An imported memory declares
/// the same limits, and import matching holds the host's memory to them.
fn bounded_memory_type(minimum: u32, maximum: u32) -> MemoryType {
    MemoryType {
        minimum: u64::from(minimum),
        maximum: Some(u64::from(maximum)),
        memory64: false,
        shared: false,
        page_size_log2: None,
    }
}

/// Computes and returns the struct field layout if the given type is a struct.
///
/// Returns `Some(field_slots)` when `kind` is `Struct(name)` or `Custom(name)` and
/// the struct is found in the type context. Returns `None` for non-struct types.
/// Used when building `ArraySlot` to cache the element layout for struct-element arrays.
fn compute_element_layout_if_struct(
    kind: &TypeInfoKind,
    ctx: &TypedContext,
    module_path: &[String],
) -> Result<Option<Vec<memory::StructFieldSlot>>, CodegenError> {
    match kind {
        TypeInfoKind::Struct(..) | TypeInfoKind::Custom(_) => {
            // Resolve the element struct by its canonical key, not by bare name.
            // A `::`-qualified element type (`[lib::geom::Point; 2]`) carries a
            // `Struct(_, key)` whose leaf name is not bound in the accessing file,
            // so a bare-name lookup against `module_path` would miss it and the
            // struct-element path would be skipped. Mirrors the scalar-struct field
            // resolution so an array-of-struct local lays out by the element's
            // defining file regardless of how its type was named (#63).
            let Some((struct_info, defining_path)) =
                memory::resolve_struct_with_defining_path(kind, ctx, module_path)
            else {
                return Ok(None);
            };
            let (_, field_slots) =
                compute_struct_field_layout(&struct_info, ctx, &defining_path)?;
            Ok(Some(field_slots))
        }
        _ => Ok(None),
    }
}

/// Returns the pre-computed byte offset when `index_expr` is a constant number literal.
fn try_const_index_byte_offset(
    arena: &AstArena,
    index_expr_id: ExprId,
    elem_sz: u32,
) -> Option<i32> {
    if let Expr::NumberLiteral { ref value } = arena[index_expr_id].kind {
        let index_val = value.parse::<i32>().ok()?;
        #[allow(clippy::cast_possible_wrap)]
        let byte_offset = index_val.checked_mul(elem_sz as i32)?;
        Some(byte_offset)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `external fn` registration as [`Compiler::register_imports`] leaves
    /// it: the program's own declaration index, plus an import index for each
    /// declaration a `use … from` clause bound.
    ///
    /// The scans driven from here resolve a callee name to a *declaration* and
    /// only then to an import index, so a list of names no longer describes a
    /// registration — the declarations have to be the subject program's.
    struct RegisteredExterns {
        index: ExternIndex,
        imports: FxHashMap<DefId, u32>,
    }

    impl RegisteredExterns {
        /// The registration `register_imports` leaves for a program whose
        /// `external fn`s are all bound: every top-level declaration, in
        /// declaration order, at import indices `0..N`.
        fn all(arena: &AstArena) -> Self {
            let mut imports = FxHashMap::default();
            for file in arena.source_files() {
                for &def_id in &file.defs {
                    if matches!(arena[def_id].kind, Def::ExternFunction { .. }) {
                        let idx =
                            u32::try_from(imports.len()).expect("test import index fits in u32");
                        imports.insert(def_id, idx);
                    }
                }
            }
            Self {
                index: ExternIndex::build(arena),
                imports,
            }
        }

        /// The same program with nothing registered, as an unbound declaration
        /// leaves it: there is no import for a call to reach.
        fn none(arena: &AstArena) -> Self {
            Self {
                index: ExternIndex::build(arena),
                imports: FxHashMap::default(),
            }
        }

        /// The entry file's top level, which is where every subject program
        /// below writes its calls.
        fn scope(&self) -> ExternCallScope<'_> {
            ExternCallScope {
                index: &self.index,
                module_path: &[],
                spec: None,
                imports: &self.imports,
            }
        }
    }

    /// Prepares `compiler` to emit a function body whose eager declarations are
    /// `declarations`, mirroring what `visit_function_definition` sets up before
    /// lowering, and returns the compiler ready for `take_completed_function`.
    fn begin_body(compiler: &mut Compiler, declarations: Vec<(u32, ValType)>, first_free: u32) {
        compiler.local_declarations = declarations;
        compiler.region_emit = RegionEmit::new(first_free, EmitFeatures::default());
        compiler.func = Some(Function::new([]));
    }

    /// A body with no scratch use must encode exactly as it would have if the
    /// declarations had been handed to `Function::new` up front — this is what
    /// keeps every artifact that needs no region loop and no copy unchanged.
    #[test]
    fn completed_function_without_scratch_matches_eager_declarations() {
        let declarations = vec![(1, ValType::I32), (1, ValType::I64)];
        let mut compiler = Compiler::new("test");
        begin_body(&mut compiler, declarations.clone(), 2);
        compiler.func().instruction(&Instruction::I32Const(7));
        compiler.func().instruction(&Instruction::Drop);
        compiler.func().instruction(&Instruction::End);

        let mut expected = Function::new(declarations);
        expected.instruction(&Instruction::I32Const(7));
        expected.instruction(&Instruction::Drop);
        expected.instruction(&Instruction::End);

        assert_eq!(
            compiler.take_completed_function().into_raw_body(),
            expected.into_raw_body(),
            "a function that allocates no scratch must be byte-identical"
        );
    }

    /// Scratch locals are appended after the eager declarations, so their
    /// indices — handed out from one past the last eager local — address the
    /// slots the body already referenced.
    #[test]
    fn completed_function_appends_one_declaration_per_scratch_local() {
        let declarations = vec![(1, ValType::I32)];
        let mut compiler = Compiler::new("test");
        begin_body(&mut compiler, declarations.clone(), 1);
        let dst = compiler.region_emit.dst();
        let src = compiler.region_emit.src();
        assert_eq!(
            (dst, src),
            (1, 2),
            "scratch numbering starts past the eager locals"
        );
        compiler.func().instruction(&Instruction::LocalGet(dst));
        compiler.func().instruction(&Instruction::LocalSet(src));
        compiler.func().instruction(&Instruction::End);

        let mut expected = Function::new([(1, ValType::I32), (1, ValType::I32), (1, ValType::I32)]);
        expected.instruction(&Instruction::LocalGet(dst));
        expected.instruction(&Instruction::LocalSet(src));
        expected.instruction(&Instruction::End);

        assert_eq!(
            compiler.take_completed_function().into_raw_body(),
            expected.into_raw_body(),
            "two scratch locals add two i32 declarations after the eager ones"
        );
    }

    #[test]
    fn finish_without_memory_omits_memory_section() {
        let compiler = Compiler::new("test");
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        assert!(!wasm.is_empty());
        assert!(!has_memory_section(&wasm));
    }

    /// A configured layout is declared by a module none of whose functions uses
    /// memory, with its stack pointer and both exports, so a linked module
    /// cannot substitute its own memory for the one the build asked for. The
    /// default layout is not: a memoryless program's default build keeps its
    /// bytes.
    #[test]
    fn a_configured_layout_is_declared_without_a_memory_user() {
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(
            MemoryLayout::resolve(
                crate::MemoryRequest {
                    pages: Some(1),
                    max_pages: Some(3),
                    stack_size: None,
                    import: false,
                },
                crate::MemoryLayoutSource::Flag,
            )
            .expect("one page growable to three is admissible"),
        );
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            wat.contains("(memory (;0;) 1 3)"),
            "a configured layout must be declared though nothing uses it:\n{wat}"
        );
        assert!(
            wat.contains("(export \"memory\" (memory 0))")
                && wat.contains("(export \"__stack_pointer\" (global 0))"),
            "the declared memory is exported like any other:\n{wat}"
        );
        inf_wasmparser::validate(&wasm).expect("the module is valid");

        let mut default = Compiler::new("test");
        default.set_memory_layout(MemoryLayout::default());
        let (wasm, _spec_map, _frame_sizes) = default.finish_and_take(&HSpecMap::default());
        assert!(
            !has_memory_section(&wasm),
            "the default layout is declared only when something uses it"
        );
    }

    /// A layout of `pages` pages that may grow to `max_pages`, imported from
    /// the host.
    fn imported_layout(pages: u32, max_pages: u32) -> MemoryLayout {
        MemoryLayout::resolve(
            crate::MemoryRequest {
                pages: Some(pages),
                max_pages: Some(max_pages),
                stack_size: None,
                import: true,
            },
            crate::MemoryLayoutSource::Flag,
        )
        .expect("the imported layout is admissible")
    }

    /// The lines of `wat` that declare an import, in order.
    fn import_lines(wat: &str) -> Vec<&str> {
        wat.lines()
            .map(str::trim)
            .filter(|line| line.starts_with("(import "))
            .collect()
    }

    /// An imported layout emits no Memory section: memory 0 is the import,
    /// declared with the layout's limits, ahead of every function import, and
    /// re-exported with the stack pointer as a defined memory would be. A
    /// function import keeps function index 0, since memory imports occupy a
    /// different index space.
    #[test]
    fn an_imported_layout_replaces_the_memory_section_with_an_import() {
        cov_mark::check!(wasm_codegen_emit_memory_import);
        cov_mark::check!(wasm_codegen_emit_import_section);
        cov_mark::check_count!(wasm_codegen_emit_memory_section, 0);
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(imported_layout(2, 8));
        compiler.enable_memory();
        let type_idx = compiler.intern_type(Vec::new(), vec![ValType::I64]);
        let import_idx = compiler.intern_import(ImportEntry {
            module: "env".to_string(),
            field: "clock_ms".to_string(),
            type_idx,
        });
        assert_eq!(import_idx, 0, "the function import is function 0");
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        inf_wasmparser::validate(&wasm).expect("the module is valid");
        assert!(
            !has_memory_section(&wasm),
            "an imported memory is not also defined"
        );
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert_eq!(
            import_lines(&wat),
            vec![
                "(import \"env\" \"memory\" (memory (;0;) 2 8))",
                "(import \"env\" \"clock_ms\" (func (;0;) (type 0)))",
            ],
            "the memory import comes first, then the function import:\n{wat}"
        );
        assert!(
            wat.contains("(export \"memory\" (memory 0))")
                && wat.contains("(export \"__stack_pointer\" (global 0))"),
            "the imported memory is re-exported with the stack pointer:\n{wat}"
        );
        assert!(
            wat.contains("(global (;0;) (mut i32) i32.const 65536)"),
            "the stack pointer starts at the layout's stack size:\n{wat}"
        );
    }

    /// The control for the import: the same compiler with the defined twin of
    /// the layout declares the memory in a Memory section and imports only the
    /// function.
    #[test]
    fn a_defined_layout_keeps_its_memory_section_beside_a_function_import() {
        cov_mark::check_count!(wasm_codegen_emit_memory_import, 0);
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(
            MemoryLayout::resolve(
                crate::MemoryRequest {
                    pages: Some(2),
                    max_pages: Some(8),
                    stack_size: None,
                    import: false,
                },
                crate::MemoryLayoutSource::Flag,
            )
            .expect("two pages growable to eight is admissible"),
        );
        compiler.enable_memory();
        let type_idx = compiler.intern_type(Vec::new(), vec![ValType::I64]);
        compiler.intern_import(ImportEntry {
            module: "env".to_string(),
            field: "clock_ms".to_string(),
            type_idx,
        });
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        assert!(has_memory_section(&wasm));
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert_eq!(
            import_lines(&wat),
            vec!["(import \"env\" \"clock_ms\" (func (;0;) (type 0)))"],
            "only the function is imported:\n{wat}"
        );
        assert!(wat.contains("(memory (;0;) 2 8)"), "{wat}");
    }

    /// A program that touches no memory still imports one, with the stack
    /// pointer and both exports, so what the host has to supply does not
    /// depend on what the program uses. At the default numbers that is the
    /// difference from a defined build, which declares nothing of the kind.
    #[test]
    fn a_memoryless_program_still_imports_its_memory() {
        cov_mark::check!(wasm_codegen_emit_memory_import);
        cov_mark::check_count!(wasm_codegen_emit_memory_section, 0);
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(imported_layout(1, 1));
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        inf_wasmparser::validate(&wasm).expect("the module is valid");
        assert!(!has_memory_section(&wasm));
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert_eq!(
            import_lines(&wat),
            vec!["(import \"env\" \"memory\" (memory (;0;) 1 1))"],
            "a memoryless program imports its memory all the same:\n{wat}"
        );
        assert!(
            wat.contains("(global (;0;) (mut i32) i32.const 65536)")
                && wat.contains("(export \"memory\" (memory 0))")
                && wat.contains("(export \"__stack_pointer\" (global 0))"),
            "the stack pointer and both exports accompany the import:\n{wat}"
        );

        let defined = Compiler::new("test");
        let (wasm, _spec_map, _frame_sizes) = defined.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            !wat.contains("(import ") && !wat.contains("(global ") && !wat.contains("(export "),
            "the default defined build of the same program declares no memory:\n{wat}"
        );
    }

    #[test]
    fn finish_with_memory_includes_memory_section() {
        cov_mark::check!(wasm_codegen_emit_memory_section);
        let mut compiler = Compiler::new("test");
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        assert!(has_memory_section(&wasm));
    }

    #[test]
    fn finish_with_memory_validates_via_wasmparser() {
        let mut compiler = Compiler::new("test");
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        inf_wasmparser::validate(&wasm)
            .unwrap_or_else(|e| panic!("Generated WASM with memory is invalid: {e}"));
    }

    #[test]
    fn finish_with_memory_exports_memory_and_stack_pointer() {
        let mut compiler = Compiler::new("test");
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            wat.contains("(export \"memory\""),
            "WAT must export memory:\n{wat}"
        );
        assert!(
            wat.contains("(export \"__stack_pointer\""),
            "WAT must export __stack_pointer:\n{wat}"
        );
    }

    #[test]
    fn finish_with_memory_has_correct_stack_pointer_init() {
        let mut compiler = Compiler::new("test");
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        let expected = crate::MemoryLayout::default().stack_pointer_init();
        assert!(
            wat.contains(&format!("i32.const {expected}")),
            "Stack pointer must be initialized to the top of the default layout's stack \
             ({expected}):\n{wat}"
        );
    }

    /// A configured layout must reach both places that read it, and the two must
    /// be read independently: the memory section takes the page count and the
    /// stack-pointer global takes the stack size. A layout whose stack is
    /// smaller than its memory is the case that separates them — with the
    /// default they are numerically equal, so an emitter that confused one for
    /// the other would still look right.
    #[test]
    fn a_configured_layout_sizes_the_memory_and_the_stack_pointer_separately() {
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(
            MemoryLayout::resolve(
                crate::MemoryRequest {
                    pages: Some(2),
                    max_pages: None,
                    stack_size: Some(32_768),
                    import: false,
                },
                crate::MemoryLayoutSource::Flag,
            )
            .expect("a half-page stack in two pages is admissible"),
        );
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            wat.contains("(memory (;0;) 2 2)"),
            "the memory section must declare 2 fixed pages:\n{wat}"
        );
        assert!(
            wat.contains("i32.const 32768"),
            "the stack pointer must start at the configured stack size:\n{wat}"
        );
        assert!(
            !wat.contains("i32.const 65536"),
            "the stack pointer must not fall back to the page count:\n{wat}"
        );
    }

    /// A layout whose maximum exceeds its size declares both: the size as the
    /// minimum, the maximum as the maximum, and the stack pointer still at the
    /// stack size, which growth does not move.
    #[test]
    fn a_growable_layout_declares_its_maximum() {
        let mut compiler = Compiler::new("test");
        compiler.set_memory_layout(
            MemoryLayout::resolve(
                crate::MemoryRequest {
                    pages: Some(2),
                    max_pages: Some(8),
                    stack_size: None,
                    import: false,
                },
                crate::MemoryLayoutSource::Flag,
            )
            .expect("two pages growable to eight is admissible"),
        );
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            wat.contains("(memory (;0;) 2 8)"),
            "the memory section must declare 2 pages growable to 8:\n{wat}"
        );
        assert!(
            wat.contains("i32.const 65536"),
            "the stack pointer must start at the default stack size:\n{wat}"
        );
    }

    #[test]
    fn finish_with_memory_has_mutable_global() {
        let mut compiler = Compiler::new("test");
        compiler.enable_memory();
        let (wasm, _spec_map, _frame_sizes) = compiler.finish_and_take(&HSpecMap::default());
        let wat =
            wasmprinter::print_bytes(&wasm).unwrap_or_else(|e| panic!("Failed to print WAT: {e}"));
        assert!(
            wat.contains("(mut i32)"),
            "Stack pointer global must be mutable i32:\n{wat}"
        );
    }

    #[test]
    fn enable_memory_is_sticky() {
        let mut compiler = Compiler::new("test");
        assert!(!compiler.has_memory);
        compiler.enable_memory();
        assert!(compiler.has_memory);
    }

    #[test]
    fn emit_bounds_checks_defaults_off_and_toggles() {
        let mut compiler = Compiler::new("test");
        assert!(
            !compiler.emit_bounds_checks,
            "bounds checks must default off so bare `Compiler::new` output stays unguarded"
        );
        compiler.set_emit_bounds_checks(true);
        assert!(compiler.emit_bounds_checks);
        compiler.set_emit_bounds_checks(false);
        assert!(!compiler.emit_bounds_checks);
    }

    /// The typed context and body block of the free function `f` in `source`.
    fn typed_body_of_f(source: &str) -> (TypedContext, BlockId) {
        let parsed = inference_parser::parse(source);
        assert!(
            parsed.errors.is_empty(),
            "parse errors: {:?}\nsource:\n{source}",
            parsed.errors
        );
        let ctx = inference_type_checker::TypeCheckerBuilder::build_typed_context(parsed.arena)
            .expect("type checking should succeed")
            .typed_context();
        let body_id = {
            let arena = ctx.arena();
            arena
                .source_files()
                .flat_map(|file| file.defs.iter().copied())
                .find_map(|def_id| match &arena[def_id].kind {
                    Def::Function { name, body, .. } if arena[*name].name == "f" => Some(*body),
                    _ => None,
                })
                .expect("function `f` must be present")
        };
        (ctx, body_id)
    }

    /// The scratch-local reservation and the offset fold have to classify an
    /// index identically: emission guards exactly the accesses whose byte offset
    /// does not fold, and a guard whose scratch was never reserved aborts code
    /// generation.
    ///
    /// Three of the rows below are the ones a "the index is a number literal,
    /// therefore constant" paraphrase gets wrong. `2147483648` does not parse as
    /// `i32` at all. `536870912` folds against a 2-byte element and overflows
    /// the `i32` byte offset against a 4-byte one, so the answer depends on the
    /// element size and not on the literal alone. Analysis rule A037 rejects all
    /// three, but it is a separate pass that codegen entry points can skip.
    #[test]
    fn reservation_scan_matches_the_offset_fold_on_literal_indices() {
        for (index, elem_ty, expected_dynamic) in [
            ("0", "i32", false),
            ("3", "i32", false),
            ("i", "i32", true),
            ("2147483648", "i32", true),
            ("536870912", "i16", false),
            ("536870912", "i32", true),
        ] {
            let source = format!(
                "pub fn f(i: u32) -> {elem_ty} {{\n    let arr: [{elem_ty}; 4] = [1, 2, 3, 4];\n    return arr[{index}];\n}}\n"
            );
            let (ctx, body_id) = typed_body_of_f(&source);
            let compiler = Compiler::new("test");
            assert_eq!(
                compiler.body_has_guarded_array_index(ctx.arena(), body_id, &ctx),
                expected_dynamic,
                "arr[{index}] on [{elem_ty}; 4]"
            );
        }
    }

    /// An access analysis proved in bounds needs no scratch, and a body keeps
    /// its scratch as long as one access in it is still guarded.
    #[test]
    fn reservation_scan_skips_accesses_proven_in_bounds() {
        let source = "pub fn f(i: u32, j: u32) -> i32 {\n    let arr: [i32; 4] = [1, 2, 3, 4];\n    return arr[i] + arr[j];\n}\n";
        let (ctx, body_id) = typed_body_of_f(source);
        let accesses: Vec<ExprId> = ctx
            .arena()
            .exprs
            .iter()
            .filter(|(_, data)| matches!(data.kind, Expr::ArrayIndexAccess { .. }))
            .map(|(id, _)| id)
            .collect();
        assert_eq!(accesses.len(), 2, "the body indexes twice");

        let mut compiler = Compiler::new("test");
        compiler.set_proven_in_bounds(accesses.iter().copied().take(1).collect());
        assert!(
            compiler.body_has_guarded_array_index(ctx.arena(), body_id, &ctx),
            "the access not proven still needs the scratch"
        );
        compiler.set_proven_in_bounds(accesses.iter().copied().collect());
        assert!(
            !compiler.body_has_guarded_array_index(ctx.arena(), body_id, &ctx),
            "a body whose every access is proven reserves nothing"
        );
    }

    fn has_memory_section(wasm: &[u8]) -> bool {
        let mut pos = 8;
        while pos < wasm.len() {
            let section_id = wasm[pos];
            pos += 1;
            let (size, consumed) = read_leb128_u32(&wasm[pos..]);
            pos += consumed;
            if section_id == 5 {
                return true;
            }
            pos += size as usize;
        }
        false
    }

    fn read_leb128_u32(bytes: &[u8]) -> (u32, usize) {
        let mut result: u32 = 0;
        let mut shift: u32 = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            result |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return (result, i + 1);
            }
            shift += 7;
        }
        (result, bytes.len())
    }

    /// On normal exit, the guard restores the previous `current_spec`.
    #[test]
    fn spec_scope_guard_restores_on_normal_exit() {
        let mut compiler = Compiler::new("test");
        compiler.current_spec = Some("Outer".to_string());
        {
            let _guard = SpecScopeGuard::enter(&mut compiler, Some("Active".to_string()));
        }
        assert_eq!(
            compiler.current_spec.as_deref(),
            Some("Outer"),
            "guard must restore previous current_spec on drop; got {:?}",
            compiler.current_spec
        );
    }

    /// On panic-induced unwind, the guard's `Drop` still fires and restores
    /// `current_spec`. This is the load-bearing case: it proves the field
    /// can't leak past the function boundary even on early `?` propagation
    /// (the drop semantics are identical).
    #[test]
    fn spec_scope_guard_restores_on_unwind() {
        let mut compiler = Compiler::new("test");
        compiler.current_spec = Some("Outer".to_string());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = SpecScopeGuard::enter(&mut compiler, Some("Active".to_string()));
            panic!("simulated failure inside guarded scope");
        }));
        assert!(result.is_err(), "panic must propagate out of catch_unwind");
        assert_eq!(
            compiler.current_spec.as_deref(),
            Some("Outer"),
            "guard must restore previous current_spec on unwind; got {:?}",
            compiler.current_spec
        );
    }

    /// The guard sets `current_spec` to the spec passed at entry, so the
    /// body of a guarded scope observes the new value before drop. If the
    /// pre-entry value was `None`, drop restores `None`.
    #[test]
    fn spec_scope_guard_sets_field_on_entry() {
        let mut compiler = Compiler::new("test");
        let guard = SpecScopeGuard::enter(&mut compiler, Some("MySpec".to_string()));
        assert_eq!(guard.current_spec.as_deref(), Some("MySpec"));
        drop(guard);
        assert!(compiler.current_spec.is_none());
    }

    /// Nested guards must compose: the inner guard's drop restores the
    /// outer guard's spec, not `None`. Without save/restore semantics this
    /// test fails (the inner drop would clear the outer's value).
    #[test]
    fn spec_scope_guard_nested_restores_outer() {
        let mut compiler = Compiler::new("test");
        {
            let mut outer = SpecScopeGuard::enter(&mut compiler, Some("Outer".to_string()));
            assert_eq!(outer.current_spec.as_deref(), Some("Outer"));
            {
                let inner = SpecScopeGuard::enter(&mut outer, Some("Inner".to_string()));
                assert_eq!(inner.current_spec.as_deref(), Some("Inner"));
            }
            assert_eq!(
                outer.current_spec.as_deref(),
                Some("Outer"),
                "inner guard drop must restore outer's spec"
            );
        }
        assert!(compiler.current_spec.is_none());
    }

    /// Tests for the shared function-body descent ([`Compiler::nested_blocks`]
    /// and [`Compiler::walk_statements`]). These guard the single source of
    /// truth that keeps local discovery and frame-slot collection from
    /// desynchronizing (#167): if the descent ever drops a nested block or a
    /// statement kind, every pass built on it drops the same one, and these
    /// tests fail first — before a mislaid array can corrupt a frame layout.
    mod body_walk {
        use super::*;
        use inference_ast::arena::AstArena;
        use inference_ast::ids::{BlockId, ExprId, StmtId};
        use inference_ast::nodes::{BlockData, BlockKind, Expr, ExprData, Location, Stmt, StmtData};

        fn leaf(arena: &mut AstArena) -> StmtId {
            arena.stmts.alloc(StmtData {
                location: Location::default(),
                kind: Stmt::Break,
            })
        }

        fn block(arena: &mut AstArena, stmts: Vec<StmtId>) -> BlockId {
            arena.blocks.alloc(BlockData {
                location: Location::default(),
                block_kind: BlockKind::Regular,
                stmts,
            })
        }

        fn cond(arena: &mut AstArena) -> ExprId {
            arena.exprs.alloc(ExprData {
                location: Location::default(),
                kind: Expr::BoolLiteral { value: true },
            })
        }

        fn stmt(arena: &mut AstArena, kind: Stmt) -> StmtId {
            arena.stmts.alloc(StmtData {
                location: Location::default(),
                kind,
            })
        }

        /// [`Compiler::walk_statements`] must visit every statement of a
        /// nesting-heavy body exactly once, each container before its children,
        /// `then` before `else`, and an `else`-less `if` descending only its
        /// `then` arm. This visitation order is what every body pass inherits,
        /// so pinning it pins the order slot and local indices are assigned in.
        #[test]
        fn walk_statements_visits_every_statement_in_traversal_order() {
            let mut arena = AstArena::default();

            let top_leaf = leaf(&mut arena);

            let inner_leaf = leaf(&mut arena);
            let inner_block = block(&mut arena, vec![inner_leaf]);
            let block_stmt = stmt(&mut arena, Stmt::Block(inner_block));

            let then_leaf = leaf(&mut arena);
            let then_block = block(&mut arena, vec![then_leaf]);
            let else_leaf = leaf(&mut arena);
            let else_block = block(&mut arena, vec![else_leaf]);
            let if_cond = cond(&mut arena);
            let if_stmt = stmt(
                &mut arena,
                Stmt::If {
                    condition: if_cond,
                    then_block,
                    else_block: Some(else_block),
                },
            );

            let loop_leaf = leaf(&mut arena);
            let loop_body = block(&mut arena, vec![loop_leaf]);
            let loop_stmt = stmt(
                &mut arena,
                Stmt::Loop {
                    condition: None,
                    body: loop_body,
                },
            );

            let elseless_leaf = leaf(&mut arena);
            let elseless_then = block(&mut arena, vec![elseless_leaf]);
            let elseless_cond = cond(&mut arena);
            let elseless_if = stmt(
                &mut arena,
                Stmt::If {
                    condition: elseless_cond,
                    then_block: elseless_then,
                    else_block: None,
                },
            );

            let body = block(
                &mut arena,
                vec![top_leaf, block_stmt, if_stmt, loop_stmt, elseless_if],
            );

            let mut visited = Vec::new();
            Compiler::walk_statements(&arena, body, &mut |_, stmt_id| visited.push(stmt_id));

            assert_eq!(
                visited,
                vec![
                    top_leaf,
                    block_stmt,
                    inner_leaf,
                    if_stmt,
                    then_leaf,
                    else_leaf,
                    loop_stmt,
                    loop_leaf,
                    elseless_if,
                    elseless_leaf,
                ],
                "walk must visit each statement once, container before children, then before else",
            );
        }

        /// [`Compiler::nested_blocks`] is the one match naming every
        /// block-bearing statement kind. Each block-bearing kind must classify
        /// with the blocks it actually carries, and every other kind as `None`,
        /// so that no pass silently skips a sub-block.
        #[test]
        fn nested_blocks_classifies_each_statement_kind() {
            let mut arena = AstArena::default();
            let a = block(&mut arena, vec![]);
            let b = block(&mut arena, vec![]);
            let c = cond(&mut arena);

            assert!(
                matches!(Compiler::nested_blocks(&Stmt::Block(a)), NestedBlocks::Sequential(x) if x == a),
                "a bare block descends into its single inner block",
            );
            assert!(
                matches!(
                    Compiler::nested_blocks(&Stmt::Loop { condition: None, body: a }),
                    NestedBlocks::Sequential(x) if x == a
                ),
                "a loop descends into its body",
            );

            match Compiler::nested_blocks(&Stmt::If {
                condition: c,
                then_block: a,
                else_block: Some(b),
            }) {
                NestedBlocks::Alternatives {
                    then_block,
                    else_block,
                } => {
                    assert_eq!(then_block, a);
                    assert_eq!(else_block, Some(b));
                }
                _ => panic!("an if with an else classifies as two alternative arms"),
            }

            match Compiler::nested_blocks(&Stmt::If {
                condition: c,
                then_block: a,
                else_block: None,
            }) {
                NestedBlocks::Alternatives {
                    then_block,
                    else_block,
                } => {
                    assert_eq!(then_block, a);
                    assert_eq!(else_block, None);
                }
                _ => panic!("an else-less if still classifies as an alternative (single arm)"),
            }

            assert!(
                matches!(Compiler::nested_blocks(&Stmt::Break), NestedBlocks::None),
                "a statement carrying no sub-block must classify as None",
            );
        }
    }

    /// Tests for [`ExternCallScope`], the one resolution that both extern-call
    /// emission and the frame-layout escape gate go through.
    ///
    /// These pin **resolution only**: which declaration a bare name denotes at a
    /// given point, and which import index that declaration holds. They say
    /// nothing about the bytes that come out. That an emitted `call` carries the
    /// resolved index is asserted by the executed coverage in
    /// `tests/src/codegen/wasm/multi_file_extern.rs`, which runs the module.
    ///
    /// They build their arenas with the parser alone. The scope an `external fn`
    /// is resolved in is a property of where declarations and calls are
    /// *written*, which the parser already establishes, so driving the
    /// resolution directly keeps these cases reachable regardless of which
    /// programs the binding pass accepts.
    mod extern_call_scope {
        use super::*;

        /// Folds `(module_path, source)` pairs into one arena, the shape a
        /// multi-file program reaches code generation in.
        fn multi_file_arena(files: &[(&[&str], &str)]) -> AstArena {
            let mut arena = AstArena::default();
            for (module_path, source) in files {
                let module_path = module_path.iter().map(|s| (*s).to_string()).collect();
                let parsed = inference_parser::parse_into(arena, source, module_path);
                assert!(
                    parsed.errors.is_empty(),
                    "parse errors: {:?}\nsource:\n{source}",
                    parsed.errors
                );
                arena = parsed.arena;
            }
            arena
        }

        fn path(segments: &[&str]) -> Vec<String> {
            segments.iter().map(|s| (*s).to_string()).collect()
        }

        /// Two files each declaring `external fn f`, each binding it to a
        /// different foreign module, resolve to their own declaration and so to
        /// their own import.
        ///
        /// This is the shape a name-keyed table cannot express: it holds one
        /// `f` for the whole program, so one of the two files calls an import
        /// satisfied by the other file's library. Each file's call must reach
        /// the import its own declaration registered.
        #[test]
        fn same_named_externs_in_two_files_resolve_per_file() {
            let arena = multi_file_arena(&[
                (
                    &["a"],
                    "external fn f(x: i32) -> i32;\nuse { f } from libA;\npub fn ua(x: i32) -> \
                     i32 { return f(x); }\n",
                ),
                (
                    &["b"],
                    "external fn f(x: i32) -> i32;\nuse { f } from libB;\npub fn ub(x: i32) -> \
                     i32 { return f(x); }\n",
                ),
            ]);
            let index = ExternIndex::build(&arena);
            let (path_a, path_b) = (path(&["a"]), path(&["b"]));
            let decl_a = index
                .lookup_top_level(&path_a, "f")
                .expect("file `a` declares `f`");
            let decl_b = index
                .lookup_top_level(&path_b, "f")
                .expect("file `b` declares `f`");
            assert_ne!(
                decl_a, decl_b,
                "the two files declare two different `f`s, which a key that dropped the \
                 file would collapse into one"
            );

            let mut imports = FxHashMap::default();
            imports.insert(decl_a, 0);
            imports.insert(decl_b, 1);
            let scope_a = ExternCallScope {
                index: &index,
                module_path: &path_a,
                spec: None,
                imports: &imports,
            };
            let scope_b = ExternCallScope {
                module_path: &path_b,
                ..scope_a
            };

            assert_eq!(
                scope_a.import_target("f"),
                Some(0),
                "file `a`'s call must reach the import its own declaration registered"
            );
            assert_eq!(
                scope_b.import_target("f"),
                Some(1),
                "file `b`'s call must reach the import its own declaration registered"
            );
        }

        /// A file that declares no `external fn f` sees none, even though
        /// another file in the program declares and binds one.
        ///
        /// This is the miscompile the scope key closes: with a whole-program
        /// name table the entry file's call to its *own* `f` matched the
        /// sibling's import and was emitted as a call into the foreign module,
        /// leaving the entry's own function compiled and unreachable.
        #[test]
        fn a_siblings_extern_is_not_visible_to_the_entry_file() {
            let arena = multi_file_arena(&[
                (
                    &[],
                    "use side;\nfn f(x: i32) -> i32 { return x * 10; }\npub fn run(x: i32) -> \
                     i32 { return f(x); }\n",
                ),
                (
                    &["side"],
                    "external fn f(x: i32) -> i32;\nuse { f } from libA;\npub fn boost(x: i32) \
                     -> i32 { return f(x); }\n",
                ),
            ]);
            let index = ExternIndex::build(&arena);
            let side = path(&["side"]);
            let decl = index
                .lookup_top_level(&side, "f")
                .expect("file `side` declares `f`");
            let mut imports = FxHashMap::default();
            imports.insert(decl, 0);

            let entry_scope = ExternCallScope {
                index: &index,
                module_path: &[],
                spec: None,
                imports: &imports,
            };
            assert_eq!(
                entry_scope.import_target("f"),
                None,
                "the entry file names its own `f`, not the sibling's external one"
            );

            let side_scope = ExternCallScope {
                index: &index,
                module_path: &side,
                spec: None,
                imports: &imports,
            };
            assert_eq!(
                side_scope.import_target("f"),
                Some(0),
                "the declaring file still reaches its own import"
            );
        }

        /// Within a `spec` block, a spec-inner declaration shadows a top-level
        /// one of the same name, and an unbound declaration registers no import
        /// — so a call there reaches no import at all.
        ///
        /// A key without the spec component would hand the spec's call the
        /// top-level declaration's import, emitting a call to a foreign body
        /// the program never bound it to.
        #[test]
        fn a_spec_inner_declaration_shadows_the_top_level_one() {
            let arena = multi_file_arena(&[(
                &[],
                "external fn probe(x: i32) -> i32;\nuse { probe } from sensors;\nspec S {\n  \
                 external fn probe(x: i32) -> i32;\n}\n",
            )]);
            let index = ExternIndex::build(&arena);
            let top_level = index
                .lookup_top_level(&[], "probe")
                .expect("the file declares a top-level `probe`");
            let mut imports = FxHashMap::default();
            imports.insert(top_level, 0);

            let file_scope = ExternCallScope {
                index: &index,
                module_path: &[],
                spec: None,
                imports: &imports,
            };
            assert_eq!(
                file_scope.import_target("probe"),
                Some(0),
                "at the file's top level `probe` is the bound declaration"
            );

            let spec_scope = ExternCallScope {
                index: &index,
                module_path: &[],
                spec: Some("S"),
                imports: &imports,
            };
            assert_eq!(
                spec_scope.import_target("probe"),
                None,
                "inside `spec S` the name is the spec's own unbound declaration"
            );
        }
    }

    /// Tests for [`Compiler::param_extern_reach`], the gate that decides whether
    /// a compound parameter — here the `self` receiver — needs its own frame
    /// slot.
    ///
    /// The scan reads only the AST and the extern scope the body sits in, so
    /// these drive it directly on parsed source rather than through codegen:
    /// the emitted bytes are pinned by the codegen fixtures, while these pin the
    /// *shapes* the gate must recognize. A missed shape is a silently missing
    /// copy, so the negative cases are as load-bearing as the positive ones.
    ///
    /// Both writing declarations carry `mut`, which is what makes the receiver
    /// they are handed keep its copy; `peek` is the wholly read-only control
    /// that must not.
    mod self_escape_scan {
        use super::*;

        const PREAMBLE: &str = "\
external fn sort_pair(mut p: Pair);
external fn probe(mut p: Pair) -> i32;
external fn peek(p: Pair) -> i32;
use { sort_pair, probe, peek } from sortlib;
";

        /// Parses `body` as the body of `Pair::touch` and returns the arena and
        /// that body's block, the two inputs the scan takes.
        fn touch_body(body: &str) -> (AstArena, BlockId) {
            let source = format!(
                "{PREAMBLE}
struct Pair {{
    a: i32;
    b: i32;

    fn touch(self) -> i32 {{
{body}
    }}
}}
"
            );
            let parsed = inference_parser::parse(&source);
            assert!(
                parsed.errors.is_empty(),
                "parse errors: {:?}\nsource:\n{source}",
                parsed.errors
            );
            let arena = parsed.arena;
            let block_id = arena
                .source_files()
                .flat_map(|file| file.defs.iter().copied())
                .filter_map(|def_id| match &arena[def_id].kind {
                    Def::Struct { methods, .. } => Some(methods.clone()),
                    _ => None,
                })
                .flatten()
                .find_map(|method_id| match &arena[method_id].kind {
                    Def::Function { name, body, .. } if arena[*name].name == "touch" => Some(*body),
                    _ => None,
                })
                .expect("method `touch` must be present");
            (arena, block_id)
        }

        fn reach(body: &str) -> ExternReach {
            let (arena, block_id) = touch_body(body);
            let registered = RegisteredExterns::all(&arena);
            Compiler::param_extern_reach(&arena, block_id, registered.scope(), "self")
        }

        fn escapes(body: &str) -> bool {
            reach(body) == ExternReach::MayWrite
        }

        /// Every argument shape whose root peels to `self` hands the external an
        /// address inside the receiver, so each must trigger the copy — including
        /// a scalar projection, which the type-blind scan treats like any other
        /// (deliberately over-copying rather than needing a second predicate that
        /// agrees with argument lowering).
        #[test]
        fn self_rooted_argument_shapes_escape() {
            for body in [
                "        sort_pair(self);\n        return 0;",
                "        sort_pair((self));\n        return 0;",
                "        sort_pair(self.a);\n        return 0;",
                "        sort_pair(self.a[1]);\n        return 0;",
                "        sort_pair(self.a.b[1].c);\n        return 0;",
                "        sort_pair(0, self);\n        return 0;",
            ] {
                assert!(escapes(body), "must escape:\n{body}");
            }
        }

        /// An extern call can sit in any statement or expression position, so the
        /// scan descends nested blocks and full expression trees. A `const`
        /// initializer counts: it lowers through the same path as a `let`.
        #[test]
        fn extern_call_escapes_from_any_position() {
            for body in [
                "        if self.a > 0 { sort_pair(self); }\n        return 0;",
                "        if probe(self) > 0 { return 1; }\n        return 0;",
                "        loop self.a > 0 { sort_pair(self); break; }\n        return 0;",
                "        loop probe(self) > 0 { break; }\n        return 0;",
                "        let x: i32 = 1 + probe(self);\n        return x;",
                "        const Q: i32 = probe(self);\n        return Q;",
                "        return probe(self);",
                "        assert(probe(self) > 0);\n        return 0;",
                "        let mut x: i32 = 0;\n        x = probe(self);\n        return x;",
                "        return helper(probe(self));",
            ] {
                assert!(escapes(body), "must escape:\n{body}");
            }
        }

        /// The gate must stay narrow: it fires only when a call to a *registered
        /// import* receives a `self`-rooted argument. A local alias is already
        /// safe — the `let` copies `self` into the alias's own slot and the
        /// external is handed that copy's address, not the caller's.
        #[test]
        fn unrelated_shapes_do_not_escape() {
            for body in [
                "        return self.a;",
                "        helper(self);\n        return 0;",
                "        return self.other();",
                "        let q: Pair = self;\n        sort_pair(q);\n        return 0;",
                "        sort_pair(other);\n        return 0;",
                "        let probe: i32 = 0;\n        return probe;",
            ] {
                assert!(!escapes(body), "must not escape:\n{body}");
            }
        }

        /// A receiver handed only to declarations that mark no parameter `mut`
        /// is classified as reaching a read-only external, not as escaping.
        ///
        /// That is a distinct answer from reaching nothing at all, and the
        /// distinction is the licence for the elision: the linker admits a body
        /// for such a declaration only if the merged bytes record no store outside
        /// its own stack frames, so there is nothing the receiver's caller could
        /// observe.
        #[test]
        fn receivers_reaching_only_read_only_declarations_are_read_only() {
            for body in [
                "        return peek(self);",
                "        return peek(self.a);",
                "        return peek(self) + peek(self.b);",
                "        if peek(self) > 0 { return 1; }\n        return 0;",
            ] {
                assert_eq!(reach(body), ExternReach::ReadOnly, "body:\n{body}");
            }
        }

        /// One writing declaration decides the receiver however many read-only
        /// calls sit beside it, in either order.
        #[test]
        fn one_writing_declaration_outweighs_the_read_only_ones() {
            for body in [
                "        let x: i32 = peek(self);\n        sort_pair(self);\n        return x;",
                "        sort_pair(self);\n        return peek(self);",
            ] {
                assert_eq!(reach(body), ExternReach::MayWrite, "body:\n{body}");
            }
        }

        /// A body that hands the receiver to nothing foreign reaches nothing —
        /// the answer that is not merely "not writing".
        #[test]
        fn receivers_that_reach_no_extern_report_none() {
            for body in [
                "        return self.a;",
                "        return peek(other);",
                "        return helper(self);",
            ] {
                assert_eq!(reach(body), ExternReach::None, "body:\n{body}");
            }
        }
    }

    /// Tests for the two scans behind
    /// [`Compiler::compound_param_is_by_reference`] as they apply to *named*
    /// parameters, and for the decision the two combine into.
    ///
    /// [`self_escape_scan`] drives the extern gate through a receiver. What
    /// these add is the write scan, which has no receiver analogue, and the
    /// composed predicate, whose answer is what decides that a frame slot exists
    /// at all. A write shape the scan fails to recognize is a copy silently
    /// dropped from a parameter the callee does write, so the negative cases
    /// carry the same weight as the positive ones.
    mod param_by_ref_scan {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        use super::*;

        const PREAMBLE: &str = "\
external fn scramble(mut h: Holder);
external fn probe(mut h: Holder) -> i32;
external fn peek(h: Holder) -> i32;
use { scramble, probe, peek } from lib;

struct Cell {
    x: i32;
    y: i32;
}

struct Holder {
    tag: i32;
    cells: [Cell; 2];
}

fn native(h: Holder) -> i32 {
    return h.tag;
}

fn native_scalar(v: i32) -> i32 {
    return v;
}
";

        /// Parses `body` as the body of
        /// `fn subject(mut g: Holder, mut arr: [i32; 4], mut n: i32)` and
        /// returns the arena and that body's block — the two inputs both scans
        /// take.
        ///
        /// Both compound parameters are declared `mut` so that every write shape
        /// can be exercised on the same subject; the scans read neither the
        /// marker nor any type information.
        fn subject_body(body: &str) -> (AstArena, BlockId) {
            let source = format!(
                "{PREAMBLE}
fn subject(mut g: Holder, mut arr: [i32; 4], mut n: i32) -> i32 {{
{body}
    return 0;
}}
"
            );
            let parsed = inference_parser::parse(&source);
            assert!(
                parsed.errors.is_empty(),
                "parse errors: {:?}\nsource:\n{source}",
                parsed.errors
            );
            let arena = parsed.arena;
            let block_id = arena
                .source_files()
                .flat_map(|file| file.defs.iter().copied())
                .find_map(|def_id| match &arena[def_id].kind {
                    Def::Function { name, body, .. } if arena[*name].name == "subject" => {
                        Some(*body)
                    }
                    _ => None,
                })
                .expect("function `subject` must be present");
            (arena, block_id)
        }

        fn written(body: &str, param: &str) -> bool {
            let (arena, block_id) = subject_body(body);
            Compiler::param_is_written(&arena, block_id, param)
        }

        fn reach(body: &str, param: &str) -> ExternReach {
            let (arena, block_id) = subject_body(body);
            let registered = RegisteredExterns::all(&arena);
            Compiler::param_extern_reach(&arena, block_id, registered.scope(), param)
        }

        fn escapes(body: &str, param: &str) -> bool {
            reach(body, param) == ExternReach::MayWrite
        }

        /// The `left` expression of the first assignment in the subject body.
        fn first_assign_target(arena: &AstArena, block_id: BlockId) -> ExprId {
            arena[block_id]
                .stmts
                .iter()
                .find_map(|&stmt_id| match &arena[stmt_id].kind {
                    Stmt::Assign { left, .. } => Some(*left),
                    _ => None,
                })
                .expect("the subject body must contain an assignment")
        }

        /// A compiler staged as if the write scan and the frame layout had
        /// disagreed: `g` recorded as a compound parameter, `frame_layout` as
        /// given.
        fn staged_with_layout(frame_layout: Option<FrameLayout>) -> Compiler {
            let mut compiler = Compiler::new("test");
            compiler.compound_params.insert("g".to_string());
            compiler.frame_layout = frame_layout;
            compiler
        }

        /// The text of a caught panic. A formatted `assert!` message arrives as a
        /// `String`; the other arms keep an unexpected payload from reading as an
        /// empty message and failing an assertion for the wrong reason.
        fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
            if let Some(text) = payload.downcast_ref::<String>() {
                return text.clone();
            }
            if let Some(text) = payload.downcast_ref::<&str>() {
                return (*text).to_string();
            }
            "<non-string panic payload>".to_string()
        }

        /// The tripwire fires on the divergence it exists to catch: an
        /// assignment rooted at a compound parameter that has no frame slot.
        ///
        /// Slot presence is the entry-copy decision *and* what assignment
        /// lowering's destination gates key on, so a real write to a slotless
        /// compound parameter would silently take the scalar branch and store
        /// into the caller's memory. Excluding a field-less struct from
        /// `compound_params` removes the one case where a missing slot is not a
        /// divergence; it must not have removed the guard. The abort is caught
        /// with `catch_unwind` and asserted on by message rather than declared as
        /// an expected panic, and the panic hook is left alone so no
        /// process-global state is touched.
        #[test]
        fn assignment_to_a_slotless_compound_parameter_aborts() {
            let (arena, block_id) = subject_body("        g.tag = 1;");
            let left = first_assign_target(&arena, block_id);
            let compiler = staged_with_layout(None);
            let unwound = catch_unwind(AssertUnwindSafe(|| {
                compiler.assert_assign_target_has_slot(&arena, left);
            }));
            let payload =
                unwound.expect_err("a slotless compound parameter must abort compilation");
            let text = panic_text(payload.as_ref());
            assert!(
                text.contains("assignment targets compound parameter `g`"),
                "the abort must name the parameter it fired on, got: {text}"
            );
        }

        /// The same assignment passes once the parameter has its slot, so the
        /// abort above is slot absence and not the walk finding the parameter.
        #[test]
        fn assignment_to_a_compound_parameter_with_a_slot_is_accepted() {
            let (arena, block_id) = subject_body("        g.tag = 1;");
            let left = first_assign_target(&arena, block_id);
            let mut struct_offsets = FxHashMap::default();
            struct_offsets.insert(
                "g".to_string(),
                StructSlot {
                    offset: 0,
                    total_size: 4,
                    fields: Vec::new(),
                },
            );
            let layout = FrameLayout {
                total_size: 16,
                array_offsets: FxHashMap::default(),
                struct_offsets,
                frame_ptr_local: 0,
                scratch_offset: None,
                wide_ret_offset: None,
            };
            staged_with_layout(Some(layout)).assert_assign_target_has_slot(&arena, left);
        }

        /// An assignment counts wherever it sits. The scan descends through the
        /// shared block walk, so a bare block, either arm of an `if`, a loop
        /// body and a non-deterministic block are all covered structurally
        /// rather than one arm at a time.
        ///
        /// A scan that read only top-level statements would call a parameter
        /// written inside `if c { .. }` unwritten, drop its copy, and let the
        /// assignment store into the caller's memory.
        #[test]
        fn assignment_anywhere_in_the_body_is_a_write() {
            for body in [
                "        g.tag = 1;",
                "        { g.tag = 1; }",
                "        if n > 0 { g.tag = 1; }",
                "        if n > 0 { n = 1; } else { g.tag = 1; }",
                "        loop n > 0 { g.tag = 1; break; }",
                "        forall { g.tag = 1; }",
                "        exists { g.tag = 1; }",
                "        if n > 0 { loop n > 0 { g.tag = 1; break; } }",
            ] {
                assert!(written(body, "g"), "must count as a write:\n{body}");
            }
        }

        /// Writes *through* a parameter count, not just whole-binding
        /// reassignment. Every projection form reduces to the same root test,
        /// including the uzumaki form, which is an ordinary assignment
        /// statement whose right-hand side happens to be `@`.
        ///
        /// A predicate that matched only `g = ..` would leave `g.tag = 9` and
        /// `arr[0] = 9` looking read-only, which is the shape most of the
        /// corpus's writing parameters actually have.
        #[test]
        fn writes_through_projections_are_writes() {
            for (body, param) in [
                ("        g = other;", "g"),
                ("        g.tag = 1;", "g"),
                ("        g.cells[1].y = 9;", "g"),
                ("        g.cells[n].y = 9;", "g"),
                ("        arr[0] = 9;", "arr"),
                ("        arr[n] = 9;", "arr"),
                ("        g = @;", "g"),
                ("        arr[0] = @;", "arr"),
            ] {
                assert!(
                    written(body, param),
                    "`{param}` must count as written:\n{body}"
                );
            }
        }

        /// A parenthesized root counts too, although the type checker's own root
        /// extraction stops at the parenthesis and rejects the program outright.
        ///
        /// The extra peel is deliberate and safe in one direction only: peeling
        /// more shapes makes *more* assignments count as writes, so the worst it
        /// costs is a copy that was not needed. Concluding "not written" where
        /// the type checker concluded "written" is the direction that drops a
        /// live copy, and peeling more can never produce it.
        #[test]
        fn parenthesized_roots_count_as_written() {
            for (body, param) in [
                ("        (g) = other;", "g"),
                ("        (g).tag = 1;", "g"),
                ("        (g.cells)[1].y = 9;", "g"),
                ("        (arr)[0] = 9;", "arr"),
            ] {
                assert!(
                    written(body, param),
                    "`{param}` must count as written:\n{body}"
                );
            }
        }

        /// The scan must stay narrow: only an assignment whose *root* is the
        /// parameter counts. A parameter read on the right-hand side, used as an
        /// index, or copied into a local that is then written, is not written
        /// itself — and calling it written would cost every reader its copy back.
        #[test]
        fn reads_and_unrelated_assignments_are_not_writes() {
            for (body, param) in [
                ("        return g.tag;", "g"),
                ("        n = g.tag;", "g"),
                ("        other.tag = g.tag;", "g"),
                ("        arr[g.tag] = 9;", "g"),
                ("        arr[0] = g.tag;", "g"),
                ("        let t: Holder = g;\n        t.tag = 9;", "g"),
                ("        g.tag = 1;", "arr"),
                ("        g.cells[1].y = arr[0];", "arr"),
            ] {
                assert!(
                    !written(body, param),
                    "`{param}` must not count as written:\n{body}"
                );
            }
        }

        /// The extern gate reaches a named parameter in every position an
        /// extern call can occupy, nested blocks included.
        ///
        /// A scalar projection triggers it as well. The gate is deliberately
        /// type-blind: refining it would need a second predicate that agrees
        /// with how the argument is actually lowered, and a disagreement there
        /// fails by dropping a copy. A false positive costs one extra copy.
        #[test]
        fn extern_arguments_rooted_at_a_named_parameter_escape() {
            for body in [
                "        scramble(g);",
                "        scramble((g));",
                "        scramble(g.cells[1]);",
                "        return probe(g.cells[1].y);",
                "        if n > 0 { scramble(g); }",
                "        if n > 0 { n = 1; } else { scramble(g); }",
                "        loop n > 0 { scramble(g); break; }",
                "        let x: i32 = 1 + probe(g);",
                "        const Q: i32 = probe(g);",
                "        n = probe(g);",
                "        return native_scalar(probe(g));",
            ] {
                assert!(escapes(body, "g"), "`g` must escape:\n{body}");
            }
        }

        /// Forwarding to a *native* callee does not disqualify anything, whether
        /// the argument is compound or scalar.
        ///
        /// This is what keeps the common `fn length(v: Vec3) { .. dot(v, v) .. }`
        /// shape by reference. It is sound because the chain always breaks at
        /// the function that touches the external: a native callee's own
        /// parameter is disqualified there if *it* forwards, so the foreign
        /// write lands in that callee's frame. A local copy is not an alias
        /// either — the binding copies — so laundering through one does not
        /// reach back to the parameter.
        #[test]
        fn native_calls_and_unrelated_roots_do_not_escape() {
            for (body, param) in [
                ("        return g.tag;", "g"),
                ("        return native(g);", "g"),
                ("        return native_scalar(g.tag);", "g"),
                ("        return g.tag + native(g);", "g"),
                ("        scramble(other);", "g"),
                ("        let t: Holder = g;\n        scramble(t);", "g"),
                ("        scramble(g);", "arr"),
                ("        return probe(g);", "arr"),
            ] {
                assert!(!escapes(body, param), "`{param}` must not escape:\n{body}");
            }
        }

        /// The gate reads the *declaration*, so the same forwarding shape
        /// answers differently for a declaration that marks a parameter `mut`
        /// and one that does not.
        ///
        /// The rows are otherwise identical, which is what makes this the whole
        /// content of the refined decision: `scramble` and `peek` take the same
        /// argument, in the same position, from the same body.
        #[test]
        fn the_declarations_mut_markers_decide_the_reach() {
            for (body, expected) in [
                ("        scramble(g);", ExternReach::MayWrite),
                ("        peek(g);", ExternReach::ReadOnly),
                ("        return peek(g.cells[1].y);", ExternReach::ReadOnly),
                ("        native(g);", ExternReach::None),
                (
                    "        peek(g);\n        scramble(g);",
                    ExternReach::MayWrite,
                ),
                (
                    "        scramble(g);\n        peek(g);",
                    ExternReach::MayWrite,
                ),
                (
                    "        peek(g);\n        scramble(arr);",
                    ExternReach::ReadOnly,
                ),
            ] {
                assert_eq!(reach(body, "g"), expected, "body:\n{body}");
            }
        }

        /// Whether the subject program's `external fn` declarations are handed to
        /// the decision as registered imports.
        ///
        /// The escape gate fires only on a declaration that registered an
        /// import, so the same source answers differently under the two, and
        /// which one a case means is the whole point of that case — a bare
        /// `true`/`false` at the call site would hide it.
        #[derive(Clone, Copy)]
        enum Imports {
            Registered,
            Unregistered,
        }

        /// Drives [`Compiler::compound_param_is_by_reference`] itself on the
        /// parameter at `param_index` of `fn_name`.
        fn by_reference(
            source: &str,
            fn_name: &str,
            param_index: usize,
            imports_state: Imports,
        ) -> bool {
            let parsed = inference_parser::parse(source);
            assert!(
                parsed.errors.is_empty(),
                "parse errors: {:?}\nsource:\n{source}",
                parsed.errors
            );
            let outcome = inference_type_checker::check_with_diagnostics(parsed.arena);
            assert!(
                outcome.errors.is_empty(),
                "type errors: {:?}\nsource:\n{source}",
                outcome
                    .errors
                    .iter()
                    .map(|d| d.error.to_string())
                    .collect::<Vec<_>>()
            );
            let ctx = &outcome.typed_context;
            let arena = ctx.arena();
            let (args, block_id) = arena
                .source_files()
                .flat_map(|file| file.defs.iter().copied())
                .find_map(|def_id| match &arena[def_id].kind {
                    Def::Function {
                        name, args, body, ..
                    } if arena[*name].name == fn_name => Some((args.clone(), *body)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("function `{fn_name}` must be present"));
            let registered = match imports_state {
                Imports::Registered => RegisteredExterns::all(arena),
                Imports::Unregistered => RegisteredExterns::none(arena),
            };
            let input = FrameLayoutInput {
                arena,
                block_id,
                ctx,
                frame_ptr_local_idx: 0,
                args: &args,
                method_struct_name: None,
                module_path: &[],
                extern_scope: registered.scope(),
            };
            Compiler::compound_param_is_by_reference(&input, &args[param_index])
                .expect("the subject programs lay out")
        }

        const SHAPES: &str = "\
struct Pair {
    a: i32;
    b: i32;
}

struct Nothing {
}

enum Color {
    Red,
    Green,
}
";

        /// The composed decision on a compound parameter nothing writes and
        /// nothing forwards: by reference, for both the struct and the array
        /// arm.
        #[test]
        fn unwritten_compound_parameters_are_by_reference() {
            let source = format!(
                "{SHAPES}
fn reader(p: Pair, v: [i32; 4]) -> i32 {{
    return p.a + p.b + v[0];
}}
"
            );
            assert!(
                by_reference(&source, "reader", 0, Imports::Unregistered),
                "struct parameter"
            );
            assert!(
                by_reference(&source, "reader", 1, Imports::Unregistered),
                "array parameter"
            );
        }

        /// A `mut` parameter that is never assigned is by reference too.
        ///
        /// This is the entire difference between the write scan and the `mut`
        /// marker: everywhere else the two must agree, because an assignment
        /// rooted at a non-`mut` parameter is already a type error. Keying the
        /// decision on the marker instead would have made deleting `mut` a
        /// performance change, which is the opposite of what an annotation
        /// stating a guarantee should be worth.
        #[test]
        fn mut_parameters_that_are_never_written_are_by_reference() {
            let source = format!(
                "{SHAPES}
fn quiet(mut p: Pair, mut v: [i32; 4]) -> i32 {{
    return p.a + v[0];
}}
"
            );
            assert!(
                by_reference(&source, "quiet", 0, Imports::Unregistered),
                "struct parameter"
            );
            assert!(
                by_reference(&source, "quiet", 1, Imports::Unregistered),
                "array parameter"
            );
        }

        /// A parameter the body assigns keeps its slot, whichever projection the
        /// assignment goes through and wherever the assignment sits — including
        /// inside a non-deterministic block, the arm where a scan that stopped at
        /// deterministic statements would drop a copy the callee needs.
        #[test]
        fn written_parameters_are_not_by_reference() {
            let source = format!(
                "{SHAPES}
fn writes_field(mut p: Pair) -> i32 {{
    p.a = 9;
    return p.a;
}}

fn writes_element(mut v: [i32; 4]) -> i32 {{
    v[0] = 9;
    return v[0];
}}

fn writes_in_a_nested_block(mut p: Pair, c: i32) -> i32 {{
    if c > 0 {{
        p.a = 9;
    }}
    return p.a;
}}

fn writes_in_a_nondet_block(mut p: Pair) -> i32 {{
    forall {{
        p.a = 1;
    }}
    return p.a;
}}
"
            );
            for fn_name in [
                "writes_field",
                "writes_element",
                "writes_in_a_nested_block",
                "writes_in_a_nondet_block",
            ] {
                assert!(
                    !by_reference(&source, fn_name, 0, Imports::Unregistered),
                    "`{fn_name}` writes its parameter and must keep its slot"
                );
            }
        }

        /// A parameter forwarded to a registered import keeps its slot; the same
        /// program with no imports registered does not.
        ///
        /// The second half is what makes the first non-vacuous: the gate fires
        /// only on a declaration that registered an import, so a fixture
        /// whose `external fn` was never bound would exercise the *ungated*
        /// path while looking like it exercised the gate.
        #[test]
        fn parameters_forwarded_to_an_extern_are_not_by_reference() {
            let source = "\
external fn scramble(mut h: Holder);
use { scramble } from lib;

struct Holder {
    tag: i32;
    other: i32;
}

fn forwards(mut h: Holder) -> i32 {
    scramble(h);
    return h.tag;
}
";
            assert!(
                !by_reference(source, "forwards", 0, Imports::Registered),
                "a parameter handed to a registered import keeps its own copy"
            );
            assert!(
                by_reference(source, "forwards", 0, Imports::Unregistered),
                "with no import registered there is nothing to escape to, and the \
                 same body is by reference"
            );
        }

        /// The same forwarding body against a declaration that marks nothing
        /// `mut` is by reference.
        ///
        /// This and the test above differ in one keyword, which is exactly the
        /// claim: it is the declaration, not the act of forwarding, that costs
        /// the caller a copy. A declaration with an empty write set links only
        /// against a merged body that stores nowhere outside its own stack
        /// frames, so the elided storage cannot be reached.
        #[test]
        fn parameters_forwarded_to_a_read_only_extern_are_by_reference() {
            let source = "\
external fn peek(h: Holder) -> i32;
use { peek } from lib;

struct Holder {
    tag: i32;
    other: i32;
}

fn forwards(h: Holder) -> i32 {
    return peek(h) + h.tag;
}
";
            assert!(
                by_reference(source, "forwards", 0, Imports::Registered),
                "a wholly read-only declaration cannot store, so the caller's \
                 storage is handed over as it lies"
            );
        }

        /// A declaration marking *any* parameter `mut` keeps the copy for every
        /// parameter handed to it, including one at a position declared without
        /// `mut`.
        ///
        /// The link bounds which declared parameter a store's address derives
        /// from, never which bytes it reaches, so a body admitted for
        /// `mixed(mut a, b)` may store outside `a`'s region. Narrowing this to
        /// the `mut` positions would hand `b`'s caller storage to a body free to
        /// land in it (#420).
        #[test]
        fn a_non_mut_position_of_a_writing_declaration_still_keeps_its_copy() {
            let source = "\
external fn mixed(mut a: Holder, b: Holder);
use { mixed } from lib;

struct Holder {
    tag: i32;
    other: i32;
}

fn forwards(mut a: Holder, b: Holder) -> i32 {
    mixed(a, b);
    return b.tag;
}
";
            assert!(
                !by_reference(source, "forwards", 1, Imports::Registered),
                "the argument at the non-`mut` position keeps its copy too"
            );
        }

        /// Only parameters that occupy a region of memory are candidates.
        ///
        /// Scalars are passed by value and have nothing to alias. An enum is the
        /// case worth pinning: it is spelled like a struct at the parameter, and
        /// a predicate that classified by syntax rather than by resolving the
        /// name would treat its `i32` tag as a compound region.
        #[test]
        fn scalar_and_enum_parameters_are_not_candidates() {
            let source = format!(
                "{SHAPES}
fn takes_scalars(n: i32, c: Color, p: Pair) -> i32 {{
    return n + p.a;
}}
"
            );
            assert!(
                !by_reference(&source, "takes_scalars", 0, Imports::Unregistered),
                "i32"
            );
            assert!(
                !by_reference(&source, "takes_scalars", 1, Imports::Unregistered),
                "enum"
            );
            assert!(
                by_reference(&source, "takes_scalars", 2, Imports::Unregistered),
                "the struct beside them is still a candidate, so the two negatives \
                 are not the predicate refusing to run"
            );
        }

        /// A field-less struct parameter is not a candidate either, written or
        /// not.
        ///
        /// It lays out to zero bytes, and the layout pass allocates a slot only
        /// for a positive size, so calling it compound would put a parameter in
        /// `compound_params` that can never have a slot —
        /// `assert_assign_target_has_slot` would then read the missing slot as a
        /// failed write scan and abort `fn take(mut e: Nothing) { e = e; }`, a
        /// program that compiles. The wider representation hole this shape sits
        /// in is #332; the decision here only has to keep the guard from
        /// misattributing it.
        #[test]
        fn field_less_struct_parameters_are_not_candidates() {
            let source = format!(
                "{SHAPES}
fn ignores(e: Nothing, p: Pair) -> i32 {{
    return p.a;
}}

fn assigns(mut e: Nothing, p: Pair) -> i32 {{
    e = e;
    return p.a;
}}
"
            );
            assert!(
                !by_reference(&source, "ignores", 0, Imports::Unregistered),
                "a field-less struct owns no region to pass by reference"
            );
            assert!(
                !by_reference(&source, "assigns", 0, Imports::Unregistered),
                "and assigning it does not make one"
            );
            assert!(
                by_reference(&source, "ignores", 1, Imports::Unregistered),
                "the struct beside it is still a candidate, so the negatives are \
                 not the predicate refusing to run"
            );
        }
    }

    /// Tests pinning that codegen's assignment-root extraction
    /// ([`Compiler::expr_root_is`]) recognizes every shape the type checker's
    /// own root extraction does.
    ///
    /// The two are separate code with different jobs — the type checker's
    /// rejects an assignment to an immutable binding, codegen's decides whether
    /// a compound parameter needs a private copy — and only one direction of
    /// drift is dangerous. Codegen concluding "not rooted here" where the type
    /// checker concluded "rooted here" drops the copy from a parameter the
    /// callee does write. Drift the other way is already present and deliberate:
    /// codegen additionally peels parentheses.
    ///
    /// Both tests are exhaustive over `Expr` through
    /// [`one_expression_of_each_variant`], so a new variant has to be
    /// classified in both matches or neither compiles.
    mod assignment_root_shapes {
        use super::*;
        use inference_ast::nodes::{
            ExprData, Ident, Location, OperatorKind, SimpleTypeKind, TypeData, TypeNode,
            UnaryOperatorKind,
        };
        use inference_type_checker::errors::TypeCheckError;

        fn expr(arena: &mut AstArena, kind: Expr) -> ExprId {
            arena.exprs.alloc(ExprData {
                location: Location::default(),
                kind,
            })
        }

        fn ident(arena: &mut AstArena, name: &str) -> IdentId {
            arena.idents.alloc(Ident {
                location: Location::default(),
                name: name.to_string(),
            })
        }

        fn identifier(arena: &mut AstArena, name: &str) -> ExprId {
            let id = ident(arena, name);
            expr(arena, Expr::Identifier(id))
        }

        /// One expression of every `Expr` variant, each built over the binding
        /// `p` wherever the variant has a sub-expression at all.
        ///
        /// Placing `p` inside every variant is what makes the negative answers
        /// mean something: a shape that is not a projection must report "not
        /// this binding" even with `p` sitting directly inside it.
        ///
        /// One named binding per variant, so a reader of the returned list sees
        /// which shape each entry is; the length is the number of `Expr`
        /// variants and grows by one line whenever the AST does.
        #[allow(clippy::too_many_lines)]
        fn one_expression_of_each_variant(arena: &mut AstArena) -> Vec<ExprId> {
            let base = identifier(arena, "p");
            let field = ident(arena, "a");
            let index = expr(
                arena,
                Expr::NumberLiteral {
                    value: "0".to_string(),
                },
            );
            let type_id = arena.types.alloc(TypeData {
                location: Location::default(),
                kind: TypeNode::Simple(SimpleTypeKind::I32),
            });

            let identifier_expr = identifier(arena, "p");
            let member = expr(
                arena,
                Expr::MemberAccess {
                    expr: base,
                    name: field,
                },
            );
            let element = expr(arena, Expr::ArrayIndexAccess { array: base, index });
            let parenthesized = expr(arena, Expr::Parenthesized { expr: base });
            let binary = expr(
                arena,
                Expr::Binary {
                    left: base,
                    right: base,
                    op: OperatorKind::Add,
                },
            );
            let unary = expr(
                arena,
                Expr::PrefixUnary {
                    expr: base,
                    op: UnaryOperatorKind::Neg,
                },
            );
            let call = expr(
                arena,
                Expr::FunctionCall {
                    function: base,
                    type_params: Vec::new(),
                    args: vec![(None, base)],
                },
            );
            let type_member = expr(
                arena,
                Expr::TypeMemberAccess {
                    expr: base,
                    name: field,
                },
            );
            let struct_literal = expr(
                arena,
                Expr::StructLiteral {
                    name: field,
                    fields: vec![(field, base)],
                },
            );
            let array_literal = expr(
                arena,
                Expr::ArrayLiteral {
                    elements: vec![base],
                },
            );
            let array_repeat = expr(
                arena,
                Expr::ArrayRepeat {
                    value: base,
                    count: index,
                },
            );
            let number = expr(
                arena,
                Expr::NumberLiteral {
                    value: "1".to_string(),
                },
            );
            let boolean = expr(arena, Expr::BoolLiteral { value: true });
            let string = expr(
                arena,
                Expr::StringLiteral {
                    value: "p".to_string(),
                },
            );
            let unit = expr(arena, Expr::UnitLiteral);
            let uzumaki = expr(arena, Expr::Uzumaki);
            let type_expr = expr(arena, Expr::Type(type_id));
            let arith_mode = expr(
                arena,
                Expr::ArithMode {
                    mode: ArithMode::Checked,
                    expr: base,
                },
            );
            let cast = expr(
                arena,
                Expr::Cast {
                    expr: base,
                    ty: type_id,
                },
            );

            vec![
                identifier_expr,
                member,
                element,
                parenthesized,
                binary,
                unary,
                call,
                type_member,
                struct_literal,
                array_literal,
                array_repeat,
                number,
                boolean,
                string,
                unit,
                uzumaki,
                type_expr,
                arith_mode,
                cast,
            ]
        }

        /// Whether [`Compiler::expr_root_is`] must peel this shape down to the
        /// binding underneath it. The two grouping forms are peeled together,
        /// as [`AstArena::transparent_inner`] defines them to be.
        ///
        /// Exhaustive over `Expr` on purpose: a new variant fails to compile
        /// here as well as in `expr_root_is`, so it cannot be classified as a
        /// projection in the emitter and forgotten in the test that guards it.
        fn is_projection(kind: &Expr) -> bool {
            match kind {
                Expr::Identifier(_)
                | Expr::MemberAccess { .. }
                | Expr::ArrayIndexAccess { .. }
                | Expr::Parenthesized { .. }
                | Expr::ArithMode { .. } => true,
                Expr::Binary { .. }
                | Expr::PrefixUnary { .. }
                | Expr::Cast { .. }
                | Expr::FunctionCall { .. }
                | Expr::TypeMemberAccess { .. }
                | Expr::StructLiteral { .. }
                | Expr::ArrayLiteral { .. }
                | Expr::ArrayRepeat { .. }
                | Expr::NumberLiteral { .. }
                | Expr::BoolLiteral { .. }
                | Expr::StringLiteral { .. }
                | Expr::UnitLiteral
                | Expr::Uzumaki
                | Expr::Type(_) => false,
            }
        }

        /// Every `Expr` variant is classified as a projection of its base or
        /// not, and nesting the projection forms keeps peeling to the same root.
        #[test]
        fn expr_root_is_classifies_every_expression_shape() {
            let mut arena = AstArena::default();
            for expr_id in one_expression_of_each_variant(&mut arena) {
                let kind = arena[expr_id].kind.clone();
                assert_eq!(
                    Compiler::expr_root_is(&arena, expr_id, "p"),
                    is_projection(&kind),
                    "unexpected root classification for {kind:?}",
                );
            }

            // `p.cells[1].a`, `(p).a` and `(p.cells)[1]` — the nestings a real
            // assignment target takes — and one rooted at a different binding.
            let mut arena = AstArena::default();
            let base = identifier(&mut arena, "p");
            let other = identifier(&mut arena, "q");
            let field = ident(&mut arena, "a");
            let cells = ident(&mut arena, "cells");
            let index = expr(
                &mut arena,
                Expr::NumberLiteral {
                    value: "1".to_string(),
                },
            );
            let cells_of = expr(
                &mut arena,
                Expr::MemberAccess {
                    expr: base,
                    name: cells,
                },
            );
            let element = expr(
                &mut arena,
                Expr::ArrayIndexAccess {
                    array: cells_of,
                    index,
                },
            );
            let nested = expr(
                &mut arena,
                Expr::MemberAccess {
                    expr: element,
                    name: field,
                },
            );
            let parens = expr(&mut arena, Expr::Parenthesized { expr: base });
            let field_of_parens = expr(
                &mut arena,
                Expr::MemberAccess {
                    expr: parens,
                    name: field,
                },
            );
            let parens_of_member = expr(&mut arena, Expr::Parenthesized { expr: cells_of });
            let element_of_parens = expr(
                &mut arena,
                Expr::ArrayIndexAccess {
                    array: parens_of_member,
                    index,
                },
            );
            let other_field = expr(
                &mut arena,
                Expr::MemberAccess {
                    expr: other,
                    name: field,
                },
            );

            for nesting in [nested, field_of_parens, element_of_parens] {
                assert!(
                    Compiler::expr_root_is(&arena, nesting, "p"),
                    "nested projections must keep peeling to the same root",
                );
            }
            assert!(
                !Compiler::expr_root_is(&arena, other_field, "p"),
                "a projection of a different binding is not this one",
            );
        }

        /// The type checker's root extraction is read off its behaviour: with
        /// `p` declared without `mut`, an assignment whose root it resolves to
        /// `p` is reported as `AssignToImmutable`.
        fn type_checker_roots_it_at_p(source: &str) -> bool {
            let parsed = inference_parser::parse(source);
            assert!(
                parsed.errors.is_empty(),
                "parse errors: {:?}\nsource:\n{source}",
                parsed.errors
            );
            inference_type_checker::check_with_diagnostics(parsed.arena)
                .errors
                .iter()
                .any(|diagnostic| {
                    matches!(
                        &diagnostic.error,
                        TypeCheckError::AssignToImmutable { name, .. } if name == "p"
                    )
                })
        }

        /// Codegen's answer for the same program's assignment target.
        fn codegen_roots_it_at_p(source: &str) -> bool {
            let parsed = inference_parser::parse(source);
            let arena = parsed.arena;
            let block_id = arena
                .source_files()
                .flat_map(|file| file.defs.iter().copied())
                .find_map(|def_id| match &arena[def_id].kind {
                    Def::Function { name, body, .. } if arena[*name].name == "f" => Some(*body),
                    _ => None,
                })
                .expect("function `f` must be present");
            let mut left = None;
            Compiler::walk_statements(&arena, block_id, &mut |arena, stmt_id| {
                if let Stmt::Assign { left: target, .. } = &arena[stmt_id].kind {
                    left = Some(*target);
                }
            });
            let left = left.expect("the program must contain an assignment");
            Compiler::expr_root_is(&arena, left, "p")
        }

        /// A source-level assignment target of this shape, or `None` when the
        /// shape cannot stand in assignment position.
        ///
        /// Exhaustive over `Expr` for the same reason [`is_projection`] is: a
        /// new variant that *can* be written as an assignment target has to be
        /// named here, and the implication below then covers it without anyone
        /// remembering to extend a list.
        fn assignment_target(kind: &Expr) -> Option<&'static str> {
            match kind {
                Expr::Identifier(_) => Some("p"),
                Expr::MemberAccess { .. } => Some("p.a"),
                Expr::ArrayIndexAccess { .. } => Some("p.b[0]"),
                Expr::Parenthesized { .. } => Some("(p).a"),
                Expr::Binary { .. } => Some("p.a + q.a"),
                Expr::PrefixUnary { .. } => Some("-p.a"),
                Expr::FunctionCall { .. } => Some("helper(p)"),
                Expr::ArithMode { .. } => Some("wrapping(p.a)"),
                Expr::Cast { .. } => Some("p.a as i64"),
                Expr::NumberLiteral { .. } => Some("5"),
                // A type-qualified name, a compound literal, and the remaining
                // literals are values rather than places: the parser accepts no
                // assignment whose left side is one of them.
                Expr::TypeMemberAccess { .. }
                | Expr::StructLiteral { .. }
                | Expr::ArrayLiteral { .. }
                | Expr::ArrayRepeat { .. }
                | Expr::BoolLiteral { .. }
                | Expr::StringLiteral { .. }
                | Expr::UnitLiteral
                | Expr::Uzumaki
                | Expr::Type(_) => None,
            }
        }

        /// Every grouping spelling of one target roots at the same binding.
        ///
        /// The parenthesized and annotated spellings denote the same place, so
        /// a pass that peeled one and not the other would call `p` unwritten
        /// under one spelling and written under the other — and the unwritten
        /// answer drops the private copy that keeps a caller's memory intact.
        #[test]
        fn every_grouping_form_roots_at_the_same_binding() {
            let mut arena = AstArena::default();
            let base = identifier(&mut arena, "p");
            let field = ident(&mut arena, "a");
            let member = expr(
                &mut arena,
                Expr::MemberAccess {
                    expr: base,
                    name: field,
                },
            );
            let other = identifier(&mut arena, "q");
            for inner in [base, member, other] {
                let expected = Compiler::expr_root_is(&arena, inner, "p");
                let wrappers = vec![
                    expr(&mut arena, Expr::Parenthesized { expr: inner }),
                    expr(
                        &mut arena,
                        Expr::ArithMode {
                            mode: ArithMode::Checked,
                            expr: inner,
                        },
                    ),
                    expr(
                        &mut arena,
                        Expr::ArithMode {
                            mode: ArithMode::Wrapping,
                            expr: inner,
                        },
                    ),
                ];
                for wrapper in wrappers {
                    assert_eq!(
                        Compiler::expr_root_is(&arena, wrapper, "p"),
                        expected,
                        "a grouping form changed the root of {:?}",
                        arena[inner].kind,
                    );
                }
            }
        }

        /// Every shape the type checker treats as an assignment root is one
        /// codegen treats as a root too.
        ///
        /// The implication is asserted rather than set equality, because the two
        /// lists are allowed to differ in exactly one direction. The extra
        /// shapes codegen peels are listed explicitly so that *losing* one is a
        /// failure as well, and the non-vacuity check keeps a matrix in which
        /// the type checker suddenly rooted nothing from passing silently.
        #[test]
        fn type_checker_assignment_roots_are_also_codegen_roots() {
            let mut arena = AstArena::default();
            let mut targets: Vec<&'static str> = one_expression_of_each_variant(&mut arena)
                .into_iter()
                .filter_map(|expr_id| assignment_target(&arena[expr_id].kind))
                .collect();
            // Nestings and a parenthesized root that the per-variant list, one
            // shape per variant, cannot carry.
            targets.extend(["p.b[1]", "(p)", "(p.a)", "(p.b)[0]", "q.a"]);

            let mut rooted_by_type_checker = 0usize;
            let mut extra_codegen_roots = Vec::new();
            for target in targets {
                let source = format!(
                    "struct S {{ a: i32; b: [i32; 2]; }}
fn helper(z: S) -> i32 {{ return z.a; }}
fn f(p: S, q: S) -> i32 {{
    {target} = 9;
    return 0;
}}
"
                );
                let type_checker = type_checker_roots_it_at_p(&source);
                let codegen = codegen_roots_it_at_p(&source);
                assert!(
                    !type_checker || codegen,
                    "`{target} = 9` is an assignment to `p` for the type checker but \
                     not for codegen; codegen would call `p` unwritten and drop the \
                     copy that keeps the caller's memory intact",
                );
                if type_checker {
                    rooted_by_type_checker += 1;
                } else if codegen {
                    extra_codegen_roots.push(target);
                }
            }

            assert!(
                rooted_by_type_checker >= 4,
                "the matrix must contain assignments the type checker does root at \
                 `p`, or the implication above holds vacuously; only \
                 {rooted_by_type_checker} did",
            );
            extra_codegen_roots.sort_unstable();
            assert_eq!(
                extra_codegen_roots,
                ["(p)", "(p).a", "(p.a)", "(p.b)[0]", "wrapping(p.a)"],
                "codegen peels the grouping forms and the type checker does not; that is \
                 the safe direction, but which shapes it covers is pinned so losing one \
                 is a failure rather than a silent narrowing",
            );
        }
    }

    /// The language's default arithmetic mode, observed from both sides.
    ///
    /// [`ArithMode::DEFAULT`] is what every unannotated `+`, `-`, `*` and unary
    /// `-` falls back to, and it is the whole of what this language means by
    /// those operators. Compiling one source under each polarity is what shows
    /// the fallback is actually consulted rather than merely present: the same
    /// unannotated program reaches the guard under the shipped default and the
    /// bare machine operator under the other.
    mod default_arith_mode {
        use super::*;
        use crate::overflow_guard::SCRATCH_SLOTS_PER_WIDTH;
        use crate::target::CompilationMode;
        use inference_type_checker::TypeCheckerBuilder;
        use inference_type_checker::typed_context::TypedContext;

        const UNANNOTATED: &str = "pub fn op(a: i32, b: i32) -> i32 { return a + b; }";

        fn type_check(source: &str) -> TypedContext {
            let parsed = inference_parser::parse(source);
            assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
            TypeCheckerBuilder::build_typed_context(parsed.arena)
                .expect("type checking should succeed")
                .typed_context()
        }

        /// Compiles `source` with the fallback mode set to `mode`, returning the
        /// module bytes.
        fn compile_under(source: &str, mode: ArithMode) -> Vec<u8> {
            compile_under_in(source, mode, CompilationMode::Compile)
        }

        /// [`compile_under`] at an explicit compilation mode, for the bodies
        /// only one of the two modes lowers.
        fn compile_under_in(
            source: &str,
            mode: ArithMode,
            compilation_mode: CompilationMode,
        ) -> Vec<u8> {
            let ctx = type_check(source);
            let mut compiler = Compiler::new("default_arith_mode_test");
            compiler.set_emit_bounds_checks(true);
            compiler.set_default_arith_mode(mode);
            let hspecs =
                crate::traverse_t_ast_with_compiler(&ctx, &mut compiler, compilation_mode)
                    .expect("code generation should succeed");
            compiler.finish_and_take(&hspecs).0
        }

        /// The shipped fallback is the checked one.
        ///
        /// Every other assertion in this module is written against whichever
        /// value the constant holds, which is what lets one source be compiled
        /// at both polarities; this is the one place that says which of them
        /// ships, so moving the language's default is a deliberate edit here
        /// rather than a silent consequence somewhere else.
        #[test]
        fn the_shipped_default_traps_on_overflow() {
            assert_eq!(ArithMode::DEFAULT, ArithMode::Checked);
        }

        #[test]
        fn an_unannotated_operator_takes_the_fallback_mode() {
            // Nothing in this source names a mode, so the guard in the second
            // module can only have come from the fallback -- and it is the same
            // module the annotation produces, which is what makes the annotation
            // and the default two spellings of one thing rather than two
            // features.
            cov_mark::check!(wasm_codegen_overflow_guard_add);
            let wrapping = compile_under(UNANNOTATED, ArithMode::Wrapping);
            let checked = compile_under(UNANNOTATED, ArithMode::Checked);
            assert!(
                checked.len() > wrapping.len(),
                "a checked fallback must grow the module the guard is emitted into"
            );
            let annotated = compile_under(
                "pub fn op(a: i32, b: i32) -> i32 { return checked(a + b); }",
                ArithMode::Wrapping,
            );
            assert_eq!(
                checked, annotated,
                "the fallback and the annotation must say the same thing"
            );
        }

        #[test]
        fn an_annotation_still_overrides_the_fallback_in_both_directions() {
            let plain_wrapping = compile_under(UNANNOTATED, ArithMode::Wrapping);
            let plain_checked = compile_under(UNANNOTATED, ArithMode::Checked);
            assert_eq!(
                compile_under(
                    "pub fn op(a: i32, b: i32) -> i32 { return wrapping(a + b); }",
                    ArithMode::Checked,
                ),
                plain_wrapping,
                "`wrapping(…)` must name the mode the fallback does not"
            );
            assert_eq!(
                compile_under(
                    "pub fn op(a: i32, b: i32) -> i32 { return checked(a + b); }",
                    ArithMode::Wrapping,
                ),
                plain_checked,
                "`checked(…)` must name the mode the fallback does not"
            );
        }

        #[test]
        fn a_spec_free_source_is_one_module_in_both_compilation_modes_at_either_polarity() {
            // Nothing may gate an instruction on the compilation mode: the Rocq
            // translation reads the artifact a proof build produces, so a
            // compile build that emitted anything else would put a proof behind
            // a program that does not ship. The guard is emitted from the
            // fallback, which is why the equality is asserted at both
            // polarities rather than only at the one in force — a guard
            // reachable in only one of the two modes would satisfy a single
            // reading of it.
            const ARITHMETIC: &str = "pub fn op(a: i64, b: i64) -> i64 { return a * b + a; }";
            for mode in [ArithMode::Wrapping, ArithMode::Checked] {
                assert_eq!(
                    compile_under_in(ARITHMETIC, mode, CompilationMode::Compile),
                    compile_under_in(ARITHMETIC, mode, CompilationMode::Proof),
                    "a spec-free source must emit one module in both compilation modes, \
                     whatever an unannotated operator means"
                );
            }
        }

        #[test]
        fn the_ungoverned_operators_ignore_the_fallback_mode() {
            // Division, remainder, the shifts and the bitwise operators are
            // never governed, so flipping the fallback must leave their modules
            // byte-for-byte alone -- scratch declarations included, since a pool
            // reserved for a guard that is never emitted would show up here.
            for op in ["/", "%", "<<", ">>", "&", "|", "^"] {
                let source = format!("pub fn op(a: u32, b: u32) -> u32 {{ return a {op} b; }}");
                assert_eq!(
                    compile_under(&source, ArithMode::Checked),
                    compile_under(&source, ArithMode::Wrapping),
                    "`{op}` must not consult the mode"
                );
            }
        }

        /// The name a locals declaration's value type carries in an assertion.
        ///
        /// The pool is the only source of `i64` locals in these bodies, so
        /// spelling the type is what separates "reserved the class it guards"
        /// from "reserved a class".
        fn valtype_name(ty: inf_wasmparser::ValType) -> &'static str {
            match ty {
                inf_wasmparser::ValType::I32 => "i32",
                inf_wasmparser::ValType::I64 => "i64",
                other => panic!("these bodies declare no {other:?} local"),
            }
        }

        /// Each defined function's locals declarations, as `(count, type)` pairs
        /// in the order the code section carries them.
        ///
        /// Read back out of the emitted module rather than inferred from its
        /// length. A pool that reserved a class the body never guards costs the
        /// same number of bytes wherever it appears, so a comparison of module
        /// sizes is satisfied by a reservation that ignores what the body asked
        /// for; only the declaration list itself distinguishes the two.
        fn local_declarations(wasm: &[u8]) -> Vec<Vec<(u32, &'static str)>> {
            let mut out = Vec::new();
            for payload in inf_wasmparser::Parser::new(0).parse_all(wasm) {
                let inf_wasmparser::Payload::CodeSectionEntry(body) =
                    payload.expect("the emitted module parses")
                else {
                    continue;
                };
                let mut locals = Vec::new();
                for entry in body.get_locals_reader().expect("a locals reader") {
                    let (count, ty) = entry.expect("a locals declaration");
                    locals.push((count, valtype_name(ty)));
                }
                out.push(locals);
            }
            out
        }

        /// The pool's declarations for a body that guards the i32 class alone.
        const I32_POOL: &[(u32, &str)] = &[(SCRATCH_SLOTS_PER_WIDTH, "i32")];
        /// The pool's declarations for a body that guards the i64 class alone.
        const I64_POOL: &[(u32, &str)] = &[(SCRATCH_SLOTS_PER_WIDTH, "i64")];
        /// The pool's declarations for a body that guards both classes.
        const BOTH_POOLS: &[(u32, &str)] = &[
            (SCRATCH_SLOTS_PER_WIDTH, "i32"),
            (SCRATCH_SLOTS_PER_WIDTH, "i64"),
        ];

        #[test]
        fn a_function_with_no_guard_declares_no_pool() {
            // The reservation is per function, so a guarded function's neighbour
            // pays nothing for it. These bodies need no frame, no bounds scratch
            // and no narrow-division scratch, so whatever they declare is the
            // pool and nothing else.
            const MIXED: &str = "pub fn guarded(a: i32, b: i32) -> i32 { return checked(a + b); } \
                                 pub fn plain(a: i32, b: i32) -> i32 { return a * b; }";
            const NEITHER: &str =
                "pub fn guarded(a: i32, b: i32) -> i32 { return a + b; } \
                 pub fn plain(a: i32, b: i32) -> i32 { return a * b; }";
            assert_eq!(
                local_declarations(&compile_under(MIXED, ArithMode::Wrapping)),
                vec![I32_POOL.to_vec(), Vec::new()],
                "only the guarded function may declare a pool"
            );
            assert_eq!(
                local_declarations(&compile_under(NEITHER, ArithMode::Wrapping)),
                vec![Vec::new(), Vec::new()],
                "a program with no effectively-checked arithmetic declares no pool at all"
            );
            assert_eq!(
                local_declarations(&compile_under(NEITHER, ArithMode::Checked)),
                vec![I32_POOL.to_vec(), I32_POOL.to_vec()],
                "under a checked fallback each function reserves its own pool"
            );
        }

        #[test]
        fn a_specification_body_reserves_its_own_guard_scratch() {
            // A specification function's body is lowered to WebAssembly in proof
            // mode like any other, so its arithmetic reaches the same
            // reservation and the same emitter. A guard gets there only through
            // the fallback: the obligation translator refuses an annotation
            // written inside a specification, so an unannotated body under a
            // checked fallback is the one route by which one arrives. A
            // reservation that skipped these bodies would abort at the guard's
            // `expect` instead of returning a module.
            //
            // The body is universal on purpose. A guard inside an
            // `exists`/`unique` body is what `P017` rejects — the judgment
            // reduces that body, so a trap in it makes the claim false — so the
            // one specification body that both carries a guard and translates is
            // one no judgment reduces.
            const SPEC: &str = "fn main() -> i32 { return 0; } \
                                spec S { fn f(x: i32) forall { assert(x + 1 >= x); } }";
            let wrapping = compile_under_in(SPEC, ArithMode::Wrapping, CompilationMode::Proof);
            let checked = compile_under_in(SPEC, ArithMode::Checked, CompilationMode::Proof);
            assert!(
                checked.len() > wrapping.len(),
                "the retained body's `+` must carry a guard under a checked fallback: \
                 wrapping={} checked={}",
                wrapping.len(),
                checked.len()
            );
        }

        #[test]
        fn a_body_reserves_only_the_width_classes_it_guards() {
            // Three sources whose guarded arithmetic differs only in its width
            // class, each held to the exact declarations its class asks for. A
            // reservation that took both classes whenever it took either would
            // satisfy every size comparison between these three and fail here on
            // the two single-class bodies.
            let cases: &[(&str, &[(u32, &str)])] = &[
                (
                    "pub fn op(a: i32, b: i32) -> i32 { return checked(a + b); }",
                    I32_POOL,
                ),
                (
                    "pub fn op(a: i64, b: i64) -> i64 { return checked(a + b); }",
                    I64_POOL,
                ),
                (
                    "pub fn op(a: i32, b: i32, c: i64, d: i64) -> i64 { \
                     if checked(a + b) > 0 { return checked(c + d); } return 0; }",
                    BOTH_POOLS,
                ),
            ];
            for (source, expected) in cases {
                assert_eq!(
                    local_declarations(&compile_under(source, ArithMode::Wrapping)),
                    vec![expected.to_vec()],
                    "the pool must hold the classes this body guards and no others: {source}"
                );
            }

            // The pool is laid out after the locals the body names, so a `let`
            // keeps the index it would have had with no guard anywhere -- which
            // is what lets an obligation naming a slot survive the arrival of a
            // guard elsewhere in the same function.
            let mut named_then_pool = vec![(1, "i64")];
            named_then_pool.extend_from_slice(BOTH_POOLS);
            assert_eq!(
                local_declarations(&compile_under(
                    "pub fn op(a: i32, b: i32, c: i64, d: i64) -> i32 { \
                     let n: i64 = checked(c + d); return checked(a + b); }",
                    ArithMode::Wrapping,
                )),
                vec![named_then_pool],
                "the pool must follow every local the body names"
            );
        }
    }

    /// The descriptor hand-out refuses to publish a list that does not cover
    /// every exported function.
    ///
    /// No source can produce the mismatch today, which is exactly why nothing
    /// else would notice if a future one could: the descriptor walk and the
    /// value-type walk range over two different representations, so a nominal
    /// form taught to one and not the other would export a function the
    /// descriptor is silent about and still return `Ok`. The mismatch is
    /// therefore built directly, by registering an export with no descriptor
    /// beside it.
    ///
    /// A `debug_assert` fires only where debug assertions are compiled in, so
    /// the test is compiled under the same condition rather than failing a
    /// release run.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "source-type descriptor")]
    fn an_exported_function_without_a_descriptor_trips_the_hand_out_check() {
        let mut compiler = Compiler::new("output");
        compiler
            .exports
            .push(("orphan".to_string(), ExportKind::Func, 0));
        drop(compiler.export_signatures());
    }

    /// The export description describes every integer, alone and as an array
    /// element, by its own width and signedness — a 128-bit one included, as
    /// the type the two `i64` words it lowers to stand for (#559).
    #[test]
    fn abi_type_from_kind_describes_every_integer() {
        let (ctx, _) = typed_body_of_f("fn f() {}");
        for &number in NumberType::ALL {
            let kind = TypeInfoKind::Number(number);
            let element = TypeInfo {
                kind: kind.clone(),
                type_params: vec![],
            };
            let array = TypeInfoKind::Array(Box::new(element), 2);
            let want = match number {
                NumberType::I8 => AbiType::I8,
                NumberType::U8 => AbiType::U8,
                NumberType::I16 => AbiType::I16,
                NumberType::U16 => AbiType::U16,
                NumberType::I32 => AbiType::I32,
                NumberType::U32 => AbiType::U32,
                NumberType::I64 => AbiType::I64,
                NumberType::U64 => AbiType::U64,
                NumberType::I128 => AbiType::I128,
                NumberType::U128 => AbiType::U128,
            };
            assert_eq!(
                Compiler::abi_type_from_kind(&kind, &ctx, &[]),
                Some(want.clone()),
                "{number:?}"
            );
            assert_eq!(
                Compiler::abi_type_from_kind(&array, &ctx, &[]),
                Some(AbiType::Array {
                    elem: Box::new(want),
                    len: 2
                }),
                "[{number:?}; 2]"
            );
        }
    }

    /// A binding of a 128-bit type takes two `i64` locals, low word first;
    /// every other integer takes one at its machine width.
    #[test]
    fn a_binding_of_a_wide_integer_takes_two_locals() {
        for &number in NumberType::ALL {
            let slot = LocalSlot::starting_at(7, ScalarRepr::of(&TypeInfoKind::Number(number)));
            let want = match number.bits() {
                128 => LocalSlot::Wide { lo: 7, hi: 8 },
                64 => LocalSlot::One(7, ValType::I64),
                _ => LocalSlot::One(7, ValType::I32),
            };
            assert_eq!(slot, want, "{number:?}");
            assert_eq!(
                slot.locals().collect::<Vec<_>>().len(),
                slot.len() as usize,
                "{number:?}"
            );
        }
        assert_eq!(
            LocalSlot::Wide { lo: 7, hi: 8 }.name_entries("x"),
            vec![(7, "x.lo".to_string()), (8, "x.hi".to_string())]
        );
    }

    /// A scalar module constant of a 128-bit type is its low and then its high
    /// word, at both ends of its range and at a value whose words differ.
    #[test]
    fn a_wide_scalar_constant_is_two_words_low_first() {
        use inference_type_checker::ConstInt;
        // `Instruction` has no equality; every immediate here is an `i64.const`.
        let i64_immediates = |instructions: Vec<Instruction<'static>>| {
            instructions
                .into_iter()
                .map(|instruction| match instruction {
                    Instruction::I64Const(value) => value,
                    other => panic!("expected an i64.const, found {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let rows: [(NumberType, ConstInt, i64, i64); 5] = [
            (NumberType::I128, *NumberType::I128.range().start(), 0, i64::MIN),
            (NumberType::I128, *NumberType::I128.range().end(), -1, i64::MAX),
            (NumberType::I128, ConstInt::from(-2i64), -2, -1),
            (NumberType::U128, *NumberType::U128.range().end(), -1, -1),
            (NumberType::U128, ConstInt::from(u64::MAX), -1, 0),
        ];
        for (number, value, low, high) in rows {
            let constant = ConstValue::Int { value, number };
            assert_eq!(
                i64_immediates(Compiler::scalar_const_instructions(&constant)),
                vec![low, high],
                "{value} at {number:?}"
            );
        }
        let narrow = ConstValue::Int {
            value: u64::MAX.into(),
            number: NumberType::U64,
        };
        assert_eq!(
            i64_immediates(Compiler::scalar_const_instructions(&narrow)),
            vec![-1]
        );
    }
}
