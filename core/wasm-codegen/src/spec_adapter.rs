//! The scalar adapters a proof build carries for its obligations (#560).
//!
//! An obligation applies a function to scalar terms and reads one scalar back. A
//! function that takes a struct or an array, or stores its result through a
//! pointer, has no such signature, so an obligation applies an *adapter* of it: a
//! function that takes every argument leaf by leaf, writes the aggregates into its
//! own frame, calls the function and returns one word of the result.
//!
//! For `fn advance(h: Head, active: u64) -> Head` with
//! `struct Head { whole: u64; rem: u32; }`, the adapter that returns `rem` is
//!
//! ```text
//! (func (param i64 i32 i64) (result i32) (local i32)
//!   global.get 0  i32.const 32  i32.sub  local.tee 3  global.set 0
//!   local.get 3  local.get 0  i64.store offset=16     ;; h.whole
//!   local.get 3  local.get 1  i32.store offset=24     ;; h.rem
//!   local.get 3                                       ;; where the result goes
//!   local.get 3  i32.const 16  i32.add                ;; h
//!   local.get 2                                       ;; active
//!   call $advance
//!   local.get 3  i32.load offset=8                    ;; the word returned
//!   local.get 3  i32.const 32  i32.add  global.set 0)
//! ```
//!
//! The body is a contract a proof reads, as the routines of
//! [`crate::wide_runtime`] are, and one lemma covers every signature because the
//! shape does not vary:
//!
//! - the only extra local is the frame pointer, right after the parameters;
//! - the frame is not cleared. Every leaf the callee reads is stored first, the
//!   padding between leaves is never read as a value, and the stack overflow the
//!   fill of [`crate::memory::emit_stack_prologue`] traps on cannot happen in a
//!   frame [`build`] measured against the stack;
//! - a result stored through a pointer goes to the start of the frame, and one
//!   slot per aggregate argument follows, in parameter order;
//! - offsets are static, in the `offset` of the store or load. The address of an
//!   argument is always the frame pointer plus a constant, the constant zero
//!   included;
//! - the body runs off its end. Adapters of one callee that return different
//!   words differ in the last load alone, so they trap on the same arguments.

use inference_ast::ids::DefId;
use inference_ast::nodes::{ArgData, ArgKind, Def};
use inference_type_checker::type_info::{NumberType, TypeInfo, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;
use wasm_encoder::{Function, Instruction, ValType};

use crate::compiler::{MAX_WASM_PARAMS, ResultClass};
use crate::errors::CodegenError;
use crate::hassert::adapter::AdapterWord;
use crate::memory;
use crate::wide;

/// A finished adapter, ready to be appended to the module.
pub(crate) struct AdapterFunction {
    /// The function type's parameters: one per leaf of an aggregate argument, two
    /// for a 128-bit integer, one for any other scalar.
    pub(crate) params: Vec<ValType>,
    /// The function type's results: the word the adapter returns, if any.
    pub(crate) results: Vec<ValType>,
    /// The locals and the instructions.
    pub(crate) body: Function,
    /// What each parameter stands for in the source: `h.whole`, `a.2`, `n.lo`.
    pub(crate) param_names: Vec<String>,
}

/// One word of a value, at its place in the value's memory layout.
pub(crate) struct Leaf {
    /// The path to the word, starting with the name of the value: a struct field
    /// is its name, an array element its decimal index, and the halves of a
    /// 128-bit integer are `lo` and `hi`.
    pub(crate) name: String,
    /// The word's byte offset from the start of the value.
    pub(crate) offset: u32,
    /// The scalar type the word is stored and loaded as; `u64` for each half of a
    /// 128-bit integer.
    pub(crate) kind: TypeInfoKind,
}

impl Leaf {
    /// The class the word rides in as a parameter, a result or an operand.
    pub(crate) fn val_type(&self) -> ValType {
        match self.kind {
            TypeInfoKind::Number(NumberType::I64 | NumberType::U64) => ValType::I64,
            _ => ValType::I32,
        }
    }
}

/// How a value of one type lies in linear memory.
pub(crate) struct Region {
    pub(crate) size: u32,
    pub(crate) align: u32,
    /// Every word, in declaration order: struct fields as they are written,
    /// arrays row by row.
    pub(crate) leaves: Vec<Leaf>,
}

impl Region {
    /// The layout of a value of type `kind`, which is written in the file
    /// `module_path`, with every leaf's path starting at `name`.
    ///
    /// Sizes, offsets and alignments are asked of the functions that lay the same
    /// value out for the callee, so the two cannot disagree about where a word is.
    pub(crate) fn of(
        kind: &TypeInfoKind,
        name: &str,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<Self, CodegenError> {
        let size = memory::type_byte_size(kind, ctx, module_path)?;
        let align = memory::natural_alignment_for_type(kind, ctx, module_path)?;
        let mut leaves = Vec::new();
        push_leaves(kind, name.to_string(), 0, ctx, module_path, &mut leaves)?;
        Ok(Region { size, align, leaves })
    }
}

/// Appends the leaves of a value of type `kind` that starts at `offset`.
fn push_leaves(
    kind: &TypeInfoKind,
    name: String,
    offset: u32,
    ctx: &TypedContext,
    module_path: &[String],
    leaves: &mut Vec<Leaf>,
) -> Result<(), CodegenError> {
    if let TypeInfoKind::Array(element, length) = kind {
        let stride = memory::type_byte_size(&element.kind, ctx, module_path)?;
        for index in 0..*length {
            let name = format!("{name}.{index}");
            let offset = offset + index * stride;
            push_leaves(&element.kind, name, offset, ctx, module_path, leaves)?;
        }
        return Ok(());
    }
    if let Some((info, defining_path)) =
        memory::resolve_struct_with_defining_path(kind, ctx, module_path)
    {
        let (_, fields) = memory::compute_struct_field_layout(&info, ctx, module_path)?;
        for field in fields {
            let name = format!("{name}.{}", field.name);
            let offset = offset + field.offset;
            // A field's type is written where the struct is declared.
            push_leaves(&field.type_kind, name, offset, ctx, &defining_path, leaves)?;
        }
        return Ok(());
    }
    match kind {
        TypeInfoKind::Number(NumberType::I128 | NumberType::U128) => {
            let word = TypeInfoKind::Number(NumberType::U64);
            leaves.push(Leaf {
                name: format!("{name}.lo"),
                offset,
                kind: word.clone(),
            });
            leaves.push(Leaf {
                name: format!("{name}.hi"),
                offset: offset + wide::BYTES / 2,
                kind: word,
            });
        }
        TypeInfoKind::Bool | TypeInfoKind::Number(_) | TypeInfoKind::Enum(_, _) => {
            leaves.push(Leaf {
                name,
                offset,
                kind: kind.clone(),
            });
        }
        // A nominal type that is no struct is an enum: the value's size was taken
        // first, and that refuses a name that is neither.
        TypeInfoKind::Custom(ty)
        | TypeInfoKind::Struct(ty, _)
        | TypeInfoKind::Qualified(ty)
        | TypeInfoKind::QualifiedName(ty) => leaves.push(Leaf {
            name,
            offset,
            kind: TypeInfoKind::Enum(ty.clone(), ty.clone()),
        }),
        TypeInfoKind::Array(..)
        | TypeInfoKind::Unit
        | TypeInfoKind::String
        | TypeInfoKind::Generic(_)
        | TypeInfoKind::Function(_)
        | TypeInfoKind::Spec(_) => unreachable!(
            "`{kind:?}` has no leaf: arrays are walked above, and taking the size of a value \
             refuses every kind that describes no bytes"
        ),
    }
    Ok(())
}

/// One argument of the callee, as the adapter pushes it.
enum Argument {
    /// A scalar passed straight through: `words` consecutive parameters.
    Scalar { first_param: u32, words: u32 },
    /// The address of the aggregate stored in the frame at `slot`.
    Aggregate { slot: u32 },
}

/// One parameter of the adapter, stored into an aggregate argument's slot.
struct LeafStore {
    param: u32,
    /// The word's byte offset from the frame pointer.
    offset: u32,
    kind: TypeInfoKind,
}

/// The callee's arguments: the adapter's parameters they arrive in, and the frame
/// slots their aggregates are written to.
struct Arguments {
    params: Vec<ValType>,
    param_names: Vec<String>,
    /// In parameter order, which is the order a slot's leaves lie in.
    stores: Vec<LeafStore>,
    /// In the callee's order.
    passed: Vec<Argument>,
    /// The offset past the last slot.
    frame_bytes: u32,
}

impl Arguments {
    /// Lays out the arguments of a callee declaring `args`, the first slot
    /// starting at or after `result_bytes`.
    fn lay_out(
        args: &[ArgData],
        result_bytes: u32,
        ctx: &TypedContext,
        module_path: &[String],
    ) -> Result<Self, CodegenError> {
        let arena = ctx.arena();
        let mut frame_bytes = result_bytes;
        let mut params = Vec::new();
        let mut param_names = Vec::new();
        let mut passed = Vec::with_capacity(args.len());
        let mut stores = Vec::new();
        for arg in args {
            let (name, ty) = match &arg.kind {
                ArgKind::Named { name, ty, .. } => (arena[*name].name.as_str(), *ty),
                // The callee reads nothing from it, but its slot in the signature is
                // there and a call fills it.
                ArgKind::Ignored { ty } => ("_", *ty),
                ArgKind::SelfRef { .. } | ArgKind::TypeOnly(_) => unreachable!(
                    "a specification calls no instance method, and a parameter declared by its \
                     type alone belongs to an `external fn`"
                ),
            };
            let kind = TypeInfo::from_type_id(arena, ty).kind;
            let region = Region::of(&kind, name, ctx, module_path)?;
            let first_param = index(params.len());
            if is_aggregate(&kind, ctx, module_path) {
                let slot = memory::align_to(frame_bytes, region.align);
                frame_bytes = slot
                    .checked_add(region.size)
                    .expect("Frame offset overflow: adapter argument slots exceed u32::MAX");
                stores.extend(region.leaves.iter().zip(first_param..).map(|(leaf, param)| {
                    LeafStore {
                        param,
                        offset: slot + leaf.offset,
                        kind: leaf.kind.clone(),
                    }
                }));
                passed.push(Argument::Aggregate { slot });
            } else {
                passed.push(Argument::Scalar {
                    first_param,
                    words: index(region.leaves.len()),
                });
            }
            for leaf in region.leaves {
                params.push(leaf.val_type());
                param_names.push(leaf.name);
            }
        }
        Ok(Arguments { params, param_names, stores, passed, frame_bytes })
    }
}

/// The adapter of the function `callee_def` that returns the result word `word`.
///
/// `module_path` is the file the callee is written in, `callee_index` its function
/// index, `class` how it hands its result back, and `stack_size` the bytes of
/// stack the module declares.
///
/// # Errors
///
/// [`CodegenError::FrameExceedsStack`], positioned at the callee, when the
/// adapter's frame is larger than the stack, and whatever the layout of an
/// argument or of the result refuses.
///
/// # Panics
///
/// When the callee takes a receiver, or `word` is not one its result has. The
/// translation refuses such a call, so either is a bug of the compiler.
pub(crate) fn build(
    ctx: &TypedContext,
    callee_def: DefId,
    module_path: &[String],
    callee_index: u32,
    class: ResultClass,
    word: AdapterWord,
    stack_size: u32,
) -> Result<AdapterFunction, CodegenError> {
    let arena = ctx.arena();
    let Def::Function { args, returns, .. } = &arena[callee_def].kind else {
        unreachable!("an adapter calls a function");
    };

    let mut result_bytes = 0;
    let mut result_word = None;
    let results = match (class, word) {
        (ResultClass::None, AdapterWord::Call) => vec![],
        (ResultClass::One(val_type), AdapterWord::Result) => vec![val_type],
        (ResultClass::WideSret | ResultClass::CompoundSret, AdapterWord::ResultWord(ordinal)) => {
            let returns = returns.expect("a function with a result pointer declares its result");
            let kind = TypeInfo::from_type_id(arena, returns).kind;
            let region = Region::of(&kind, "result", ctx, module_path)?;
            let leaf = region
                .leaves
                .into_iter()
                .nth(ordinal as usize)
                .unwrap_or_else(|| panic!("the callee's result has no word {ordinal}"));
            result_bytes = region.size;
            let val_type = leaf.val_type();
            result_word = Some(leaf);
            vec![val_type]
        }
        _ => unreachable!("a result handed back as {class:?} has no word {word:?}"),
    };

    let Arguments { params, param_names, stores, passed, frame_bytes } =
        Arguments::lay_out(args, result_bytes, ctx, module_path)?;
    debug_assert!(
        params.len() <= MAX_WASM_PARAMS,
        "an adapter with {} parameters is no valid function",
        params.len()
    );

    let frame_size = memory::align_to_frame(frame_bytes);
    if frame_size > stack_size {
        return Err(CodegenError::FrameExceedsStack {
            frame_bytes: frame_size,
            stack_bytes: stack_size,
            location: arena[callee_def].location,
        });
    }

    let frame_ptr = index(params.len());
    let mut body = Function::new([(1, ValType::I32)]);
    memory::emit_frame_allocation(&mut body, frame_ptr, frame_size);
    for store in &stores {
        body.instruction(&Instruction::LocalGet(frame_ptr));
        body.instruction(&Instruction::LocalGet(store.param));
        body.instruction(&memory::store_instruction_at(&store.kind, store.offset));
    }
    if class.has_result_pointer() {
        body.instruction(&Instruction::LocalGet(frame_ptr));
    }
    for argument in &passed {
        emit_argument(&mut body, frame_ptr, argument);
    }
    body.instruction(&Instruction::Call(callee_index));
    if let Some(leaf) = &result_word {
        body.instruction(&Instruction::LocalGet(frame_ptr));
        body.instruction(&memory::load_instruction_at(&leaf.kind, leaf.offset));
    }
    memory::emit_frame_release(&mut body, frame_ptr, frame_size);
    body.instruction(&Instruction::End);

    Ok(AdapterFunction {
        params,
        results,
        body,
        param_names,
    })
}

/// `[] -> [argument]`.
///
/// The address of an aggregate is an addition even at slot zero, where
/// [`memory::emit_ptr_offset_addr`] would leave it out: one form for every slot is
/// what lets one lemma cover them all.
fn emit_argument(body: &mut Function, frame_ptr: u32, argument: &Argument) {
    match *argument {
        Argument::Scalar { first_param, words } => {
            for param in first_param..first_param + words {
                body.instruction(&Instruction::LocalGet(param));
            }
        }
        Argument::Aggregate { slot } => {
            body.instruction(&Instruction::LocalGet(frame_ptr));
            body.instruction(&Instruction::I32Const(slot.cast_signed()));
            body.instruction(&Instruction::I32Add);
        }
    }
}

/// Whether a function written in the file `module_path` takes a value of type
/// `kind`, as the type of its parameter spells it, by address.
pub(crate) fn is_aggregate(kind: &TypeInfoKind, ctx: &TypedContext, module_path: &[String]) -> bool {
    matches!(kind, TypeInfoKind::Array(..))
        || memory::resolve_struct_with_defining_path(kind, ctx, module_path).is_some()
}

/// A position in the parameter list as a local index.
fn index(position: usize) -> u32 {
    u32::try_from(position).expect("a function has far fewer than 2^32 parameters")
}

#[cfg(test)]
mod tests {
    use super::*;
    use inference_ast::arena::AstArena;
    use inference_type_checker::TypeCheckerBuilder;
    use wasm_encoder::{
        CodeSection, EntityType, FunctionSection, GlobalSection, GlobalType, ImportSection,
        MemorySection, MemoryType, Module, TypeSection,
    };

    /// The stack a module has when its build asks for nothing else.
    const STACK: u32 = 65_536;

    /// The callee's index in the module [`Built::wat`] places an adapter in: not
    /// zero, so that a call of a fixed index is caught.
    const CALLEE: u32 = 1;

    fn type_check(files: &[(&[&str], &str)]) -> TypedContext {
        let mut arena = AstArena::default();
        for (module_path, source) in files {
            let module_path = module_path.iter().map(ToString::to_string).collect();
            let parsed = inference_parser::parse_into(arena, source, module_path);
            assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
            arena = parsed.arena;
        }
        TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed")
            .typed_context()
    }

    /// The function `name`, free or associated, and the file it is written in.
    fn function(ctx: &TypedContext, name: &str) -> (DefId, Vec<String>) {
        let arena = ctx.arena();
        for file in ctx.source_files() {
            for &def in &file.defs {
                let candidates = match &arena[def].kind {
                    Def::Struct { methods, .. } => methods.clone(),
                    Def::Function { .. } => vec![def],
                    _ => vec![],
                };
                for candidate in candidates {
                    if arena.def_name(candidate) == name {
                        return (candidate, file.module_path.clone());
                    }
                }
            }
        }
        panic!("no function `{name}`");
    }

    /// The WebAssembly type of the function whose symbol is `symbol`, as code
    /// generation compiles the program.
    fn compiled_type(ctx: &TypedContext, symbol: &str) -> (Vec<ValType>, Vec<ValType>) {
        use wasmparser::{KnownCustom, Name, Parser, Payload};
        fn val_type(ty: wasmparser::ValType) -> ValType {
            match ty {
                wasmparser::ValType::I32 => ValType::I32,
                wasmparser::ValType::I64 => ValType::I64,
                other => panic!("no program value has the type {other}"),
            }
        }
        let output = crate::codegen(ctx, "program", crate::CodegenOptions::default())
            .expect("the program compiles");
        let mut types = Vec::new();
        let mut functions = Vec::new();
        let mut index = None;
        for payload in Parser::new(0).parse_all(output.wasm()) {
            match payload.expect("the module parses") {
                Payload::TypeSection(reader) => {
                    for ty in reader.into_iter_err_on_gc_types() {
                        types.push(ty.expect("a function type"));
                    }
                }
                Payload::FunctionSection(reader) => {
                    functions.extend(reader.into_iter().map(|ty| ty.expect("a type index")));
                }
                Payload::CustomSection(reader) => {
                    let KnownCustom::Name(subsections) = reader.as_known() else {
                        continue;
                    };
                    for subsection in subsections {
                        if let Name::Function(map) = subsection.expect("the name section parses") {
                            for naming in map {
                                let naming = naming.expect("a name entry");
                                if naming.name == symbol {
                                    index = Some(naming.index as usize);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let index = index.unwrap_or_else(|| panic!("the module has no function `{symbol}`"));
        let ty = &types[functions[index] as usize];
        (
            ty.params().iter().copied().map(val_type).collect(),
            ty.results().iter().copied().map(val_type).collect(),
        )
    }

    /// An adapter, with the type its callee compiles to.
    struct Built {
        adapter: AdapterFunction,
        callee: (Vec<ValType>, Vec<ValType>),
    }

    impl Built {
        /// The bytes of stack the adapter takes, as its first subtraction spells
        /// them.
        fn frame_size(&self) -> u32 {
            self.wat()[3]
                .strip_prefix("i32.const ")
                .and_then(|size| size.parse().ok())
                .expect("the body starts by taking its frame")
        }

        /// The adapter's text, one instruction a line and without indentation, in
        /// a module an upstream validator accepts. The callee is imported there at
        /// the type code generation gives it, so an argument list that does not fit
        /// the callee is a validation error and not a wrong expectation.
        fn wat(&self) -> Vec<String> {
            let mut types = TypeSection::new();
            types.ty().function([], []);
            types.ty().function(self.callee.0.clone(), self.callee.1.clone());
            types
                .ty()
                .function(self.adapter.params.clone(), self.adapter.results.clone());
            let mut imports = ImportSection::new();
            imports.import("program", "other", EntityType::Function(0));
            imports.import("program", "callee", EntityType::Function(CALLEE));
            let mut functions = FunctionSection::new();
            functions.function(2);
            let mut memories = MemorySection::new();
            memories.memory(MemoryType {
                minimum: 1,
                maximum: Some(1),
                memory64: false,
                shared: false,
                page_size_log2: None,
            });
            let mut globals = GlobalSection::new();
            globals.global(
                GlobalType { val_type: ValType::I32, mutable: true, shared: false },
                &wasm_encoder::ConstExpr::i32_const(STACK.cast_signed()),
            );
            let mut code = CodeSection::new();
            code.function(&self.adapter.body);
            let mut module = Module::new();
            module
                .section(&types)
                .section(&imports)
                .section(&functions)
                .section(&memories)
                .section(&globals)
                .section(&code);
            let bytes = module.finish();
            wasmparser::Validator::new()
                .validate_all(&bytes)
                .expect("the adapter is valid WebAssembly");

            let text = wasmprinter::print_bytes(&bytes).expect("the module prints");
            let start = text.find("  (func (;2;)").expect("the adapter is function 2");
            let end = text[start..].find("\n  )").expect("the function closes") + start;
            lines(&text[start..end])
        }
    }

    /// The non-empty lines of `text`, without their indentation.
    fn lines(text: &str) -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    fn build_with_stack(
        ctx: &TypedContext,
        symbol: &str,
        word: AdapterWord,
        stack_size: u32,
    ) -> Result<Built, CodegenError> {
        let name = symbol.rsplit('.').next().expect("a symbol has a last component");
        let (def, module_path) = function(ctx, name);
        let callee = compiled_type(ctx, symbol);
        let Def::Function { returns, .. } = &ctx.arena()[def].kind else {
            unreachable!("`function` finds functions");
        };
        let class = match returns.map(|ty| TypeInfo::from_type_id(ctx.arena(), ty).kind) {
            Some(kind) if is_aggregate(&kind, ctx, &module_path) => ResultClass::CompoundSret,
            Some(TypeInfoKind::Number(NumberType::I128 | NumberType::U128)) => {
                ResultClass::WideSret
            }
            _ => callee.1.first().map_or(ResultClass::None, |ty| ResultClass::One(*ty)),
        };
        let adapter = build(ctx, def, &module_path, CALLEE, class, word, stack_size)?;
        assert_eq!(adapter.params.len(), adapter.param_names.len());
        Ok(Built { adapter, callee })
    }

    /// The adapter of the function `symbol` of a one-file program.
    fn adapter(source: &str, symbol: &str, word: AdapterWord) -> Built {
        let ctx = type_check(&[(&[], source)]);
        build_with_stack(&ctx, symbol, word, STACK).expect("the adapter builds")
    }

    #[track_caller]
    fn assert_wat(built: &Built, expected: &str) {
        let (actual, expected) = (built.wat(), lines(expected));
        assert_eq!(actual, expected, "the adapter reads:\n{}", actual.join("\n"));
    }

    // ----- the template -----------------------------------------------------
    //
    // The texts below are a contract with the proof that covers every adapter by
    // its shape. A change here needs the matching change there.

    const ADVANCE: &str = "struct Head { whole: u64; rem: u32; } \
        pub fn advance(h: Head, active: u64, bump: u32) -> Head { \
          let next: Head = Head { whole: active, rem: bump }; return next; }";

    #[test]
    fn the_first_word_of_a_struct_result() {
        let built = adapter(ADVANCE, "advance", AdapterWord::ResultWord(0));
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i64 i32 i64 i32) (result i64)
               (local i32)
               global.get 0
               i32.const 32
               i32.sub
               local.tee 4
               global.set 0
               local.get 4
               local.get 0
               i64.store offset=16
               local.get 4
               local.get 1
               i32.store offset=24
               local.get 4
               local.get 4
               i32.const 16
               i32.add
               local.get 2
               local.get 3
               call 1
               local.get 4
               i64.load
               local.get 4
               i32.const 32
               i32.add
               global.set 0",
        );
        assert_eq!(built.frame_size(), 32);
        assert_eq!(built.adapter.param_names, ["h.whole", "h.rem", "active", "bump"]);
    }

    #[test]
    fn a_later_word_of_a_struct_result() {
        let built = adapter(ADVANCE, "advance", AdapterWord::ResultWord(1));
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i64 i32 i64 i32) (result i32)
               (local i32)
               global.get 0
               i32.const 32
               i32.sub
               local.tee 4
               global.set 0
               local.get 4
               local.get 0
               i64.store offset=16
               local.get 4
               local.get 1
               i32.store offset=24
               local.get 4
               local.get 4
               i32.const 16
               i32.add
               local.get 2
               local.get 3
               call 1
               local.get 4
               i32.load offset=8
               local.get 4
               i32.const 32
               i32.add
               global.set 0",
        );
    }

    /// With no result region the array's slot is at zero, and its address is still
    /// an addition.
    #[test]
    fn a_scalar_result_of_an_array_argument() {
        let built = adapter(
            "pub fn pick(a: [u32; 4]) -> u32 { return a[1]; }",
            "pick",
            AdapterWord::Result,
        );
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i32 i32 i32 i32) (result i32)
               (local i32)
               global.get 0
               i32.const 16
               i32.sub
               local.tee 4
               global.set 0
               local.get 4
               local.get 0
               i32.store
               local.get 4
               local.get 1
               i32.store offset=4
               local.get 4
               local.get 2
               i32.store offset=8
               local.get 4
               local.get 3
               i32.store offset=12
               local.get 4
               i32.const 0
               i32.add
               call 1
               local.get 4
               i32.const 16
               i32.add
               global.set 0",
        );
        assert_eq!(built.adapter.param_names, ["a.0", "a.1", "a.2", "a.3"]);
    }

    #[test]
    fn a_callee_that_returns_nothing() {
        let built = adapter(
            "struct Head { whole: u64; rem: u32; } pub fn log(level: u32, h: Head) { }",
            "log",
            AdapterWord::Call,
        );
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i32 i64 i32)
               (local i32)
               global.get 0
               i32.const 16
               i32.sub
               local.tee 3
               global.set 0
               local.get 3
               local.get 1
               i64.store
               local.get 3
               local.get 2
               i32.store offset=8
               local.get 0
               local.get 3
               i32.const 0
               i32.add
               call 1
               local.get 3
               i32.const 16
               i32.add
               global.set 0",
        );
        assert_eq!(built.adapter.param_names, ["level", "h.whole", "h.rem"]);
    }

    const MIX: &str = "struct Mix { flag: u8; small: i16; on: bool; wide: u128; } \
        pub fn turn(m: Mix) -> Mix { \
          let r: Mix = Mix { flag: m.flag, small: m.small, on: m.on, wide: m.wide }; return r; }";

    /// Narrow leaves and a 128-bit one, in and out.
    #[test]
    fn narrow_and_wide_leaves() {
        let built = adapter(MIX, "turn", AdapterWord::ResultWord(1));
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i32 i32 i32 i64 i64) (result i32)
               (local i32)
               global.get 0
               i32.const 48
               i32.sub
               local.tee 5
               global.set 0
               local.get 5
               local.get 0
               i32.store8 offset=24
               local.get 5
               local.get 1
               i32.store16 offset=26
               local.get 5
               local.get 2
               i32.store8 offset=28
               local.get 5
               local.get 3
               i64.store offset=32
               local.get 5
               local.get 4
               i64.store offset=40
               local.get 5
               local.get 5
               i32.const 24
               i32.add
               call 1
               local.get 5
               i32.load16_s offset=2
               local.get 5
               i32.const 48
               i32.add
               global.set 0",
        );
        assert_eq!(
            built.adapter.param_names,
            ["m.flag", "m.small", "m.on", "m.wide.lo", "m.wide.hi"]
        );
    }

    /// Adapters of one callee are one function up to the last load, and give the
    /// frame back the same way after it, so they trap on the same arguments: what
    /// lets an obligation read the words of one result one by one.
    #[test]
    fn adapters_of_one_callee_differ_in_the_word_they_load() {
        for (source, symbol, loads) in [
            (
                MIX,
                "turn",
                vec![
                    "i32.load8_u",
                    "i32.load16_s offset=2",
                    "i32.load8_u offset=4",
                    "i64.load offset=8",
                    "i64.load offset=16",
                ],
            ),
            (ADVANCE, "advance", vec!["i64.load", "i32.load offset=8"]),
            // From scalars alone, so with no store.
            (
                "struct Row { ok: bool; cells: [i16; 2]; n: i64; } \
                 pub fn row(w: u128, k: u8) -> Row { \
                   let r: Row = Row { ok: true, cells: [1, 2], n: 3 }; return r; }",
                "row",
                vec![
                    "i32.load8_u",
                    "i32.load16_s offset=2",
                    "i32.load16_s offset=4",
                    "i64.load offset=8",
                ],
            ),
            (
                "pub fn turned(m: [[u16; 2]; 2]) -> [[u16; 2]; 2] { return m; }",
                "turned",
                vec![
                    "i32.load16_u",
                    "i32.load16_u offset=2",
                    "i32.load16_u offset=4",
                    "i32.load16_u offset=6",
                ],
            ),
            (
                "pub fn sum(a: [i64; 2], n: i32) -> i128 { return 1; }",
                "sum",
                vec!["i64.load", "i64.load offset=8"],
            ),
        ] {
            let without_load = |ordinal: u32| {
                let mut wat = adapter(source, symbol, AdapterWord::ResultWord(ordinal)).wat();
                let load = wat.remove(wat.len() - 5);
                // The first line spells the result's type.
                (load, wat.split_off(1))
            };
            let (_, common) = without_load(0);
            assert_eq!(
                common[common.len() - 6],
                "call 1",
                "`{symbol}`: nothing but the word's address follows the call"
            );
            for (ordinal, expected) in (0..).zip(loads) {
                let (load, rest) = without_load(ordinal);
                assert_eq!(load, expected, "word {ordinal} of `{symbol}`");
                assert_eq!(rest, common, "word {ordinal} of `{symbol}`");
            }
        }
    }

    // ----- signatures and frames --------------------------------------------

    /// Every scalar type goes in through the store of its width and comes out
    /// through the load of its width and signedness. The argument's slot follows a
    /// result of the same type, so it starts at the type's size.
    #[test]
    fn every_scalar_type_has_its_own_store_and_load() {
        for (ty, store, load, slot) in [
            ("bool", "i32.store8", "i32.load8_u", 1),
            ("u8", "i32.store8", "i32.load8_u", 1),
            ("i8", "i32.store8", "i32.load8_s", 1),
            ("u16", "i32.store16", "i32.load16_u", 2),
            ("i16", "i32.store16", "i32.load16_s", 2),
            ("u32", "i32.store", "i32.load", 4),
            ("i32", "i32.store", "i32.load", 4),
            ("Color", "i32.store", "i32.load", 4),
            ("u64", "i64.store", "i64.load", 8),
            ("i64", "i64.store", "i64.load", 8),
            ("u128", "i64.store", "i64.load", 16),
            ("i128", "i64.store", "i64.load", 16),
        ] {
            let source = format!(
                "enum Color {{ Red, Green }} struct One {{ v: {ty}; }} \
                 pub fn f(p: One) -> One {{ let r: One = One {{ v: p.v }}; return r; }}"
            );
            let wat = adapter(&source, "f", AdapterWord::ResultWord(0)).wat();
            assert!(wat.contains(&format!("{store} offset={slot}")), "`{ty}`: {wat:?}");
            assert!(wat.contains(&load.to_string()), "`{ty}`: {wat:?}");
        }
    }

    /// The frame of an adapter: its size, and the address each aggregate is passed
    /// at.
    #[track_caller]
    fn assert_frame(source: &str, word: AdapterWord, frame_size: u32, slots: &[u32]) {
        let built = adapter(source, "f", word);
        assert_eq!(built.frame_size(), frame_size, "{source}");
        let wat = built.wat();
        let call = wat.iter().position(|line| line == "call 1").expect("the call");
        let addresses: Vec<u32> = wat[6..call]
            .iter()
            .filter_map(|line| line.strip_prefix("i32.const "))
            .map(|slot| slot.parse().expect("a slot"))
            .collect();
        assert_eq!(addresses, slots, "{source}");
        for size in [&wat[3], &wat[wat.len() - 3]] {
            assert_eq!(size, &format!("i32.const {frame_size}"), "{source}");
        }
    }

    #[test]
    fn the_frame_holds_the_result_and_then_one_aligned_slot_per_aggregate() {
        const TYPES: &str = "struct Head { whole: u64; rem: u32; } struct Byte { b: u8; }";
        const HEAD: &str = "{ let r: Head = Head { whole: 1, rem: 2 }; return r; }";
        const BYTE: &str = "{ let r: Byte = Byte { b: 1 }; return r; }";
        let word = AdapterWord::ResultWord(0);
        let scalar = AdapterWord::Result;
        for (function, word, frame_size, slots) in [
            // Slots follow the parameters, each at its own alignment.
            (
                "(a: [u8; 3], b: [u16; 2], c: [u64; 1]) -> u32 { return 0; }",
                scalar,
                16,
                vec![0, 4, 8],
            ),
            (
                "(c: [u64; 1], b: [u16; 2], a: [u8; 3]) -> u32 { return 0; }",
                scalar,
                16,
                vec![0, 8, 12],
            ),
            ("(a: [u8; 1], w: [u128; 1]) -> u32 { return 0; }", scalar, 32, vec![0, 8]),
            // A scalar between two aggregates takes no slot.
            ("(a: Head, n: u64, w: u128, b: Head) -> u64 { return n; }", scalar, 32, vec![0, 16]),
            // The result comes first, and a slot after it at the slot's alignment.
            (&format!("(h: Head) -> Byte {BYTE}"), word, 32, vec![8]),
            (&format!("(b: Byte) -> Head {HEAD}"), word, 32, vec![16]),
            ("(a: [u8; 3]) -> u128 { return 1; }", word, 32, vec![16]),
            // A function of scalars needs the result region alone.
            (&format!("(n: u64) -> Head {HEAD}"), word, 16, vec![]),
            ("(n: u128) -> u128 { return n; }", word, 16, vec![]),
            // Sizes on both sides of a multiple of sixteen.
            ("(a: [u8; 16]) -> u32 { return 0; }", scalar, 16, vec![0]),
            ("(a: [u8; 17]) -> u32 { return 0; }", scalar, 32, vec![0]),
        ] {
            assert_frame(&format!("{TYPES} pub fn f{function}"), word, frame_size, &slots);
        }
    }

    /// A frame may take the whole stack and no more: nothing in the body would
    /// notice an overflow.
    #[test]
    fn a_frame_larger_than_the_stack_is_refused() {
        let ctx = type_check(&[(
            &[],
            "struct Head { whole: u64; rem: u32; } \
             pub fn f(a: [u64; 4], h: Head) -> u32 { return 0; }",
        )]);
        let word = AdapterWord::Result;
        assert_eq!(
            build_with_stack(&ctx, "f", word, 48).expect("48 bytes fit").frame_size(),
            48
        );
        let Err(error) = build_with_stack(&ctx, "f", word, 32) else {
            panic!("a 48-byte frame does not fit a 32-byte stack");
        };
        let CodegenError::FrameExceedsStack { frame_bytes, stack_bytes, location } = error else {
            panic!("expected `FrameExceedsStack`, got {error:?}");
        };
        assert_eq!((frame_bytes, stack_bytes), (48, 32));
        assert_eq!(location, ctx.arena()[function(&ctx, "f").0].location);
    }

    #[test]
    fn scalars_pass_straight_through() {
        let built = adapter(
            "enum Color { Red, Green } struct Byte { b: u8; } \
             pub fn f(n: u128, c: Color, x: Byte, on: bool, m: i128, s: i8) -> u128 { return n; }",
            "f",
            AdapterWord::ResultWord(1),
        );
        assert_wat(
            &built,
            "(func (;2;) (type 2) (param i64 i64 i32 i32 i32 i64 i64 i32) (result i64)
               (local i32)
               global.get 0
               i32.const 32
               i32.sub
               local.tee 8
               global.set 0
               local.get 8
               local.get 3
               i32.store8 offset=16
               local.get 8
               local.get 0
               local.get 1
               local.get 2
               local.get 8
               i32.const 16
               i32.add
               local.get 4
               local.get 5
               local.get 6
               local.get 7
               call 1
               local.get 8
               i64.load offset=8
               local.get 8
               i32.const 32
               i32.add
               global.set 0",
        );
        assert_eq!(
            built.adapter.param_names,
            ["n.lo", "n.hi", "c", "x.b", "on", "m.lo", "m.hi", "s"]
        );
    }

    #[test]
    fn an_unnamed_parameter_keeps_its_place() {
        let built = adapter(
            "struct Pair { a: u32; b: u64; } \
             pub fn f(_: Pair, _: u128, n: u32) -> u32 { return n; }",
            "f",
            AdapterWord::Result,
        );
        assert_eq!(built.adapter.param_names, ["_.a", "_.b", "_.lo", "_.hi", "n"]);
        assert_eq!(built.wat()[0], "(func (;2;) (type 2) (param i32 i64 i64 i64 i32) (result i32)");
    }

    #[test]
    fn an_associated_function_is_a_callee_like_any_other() {
        let built = adapter(
            "struct Pair { a: u32; b: u32; \
               fn swap(p: Pair) -> Pair { let r: Pair = Pair { a: p.b, b: p.a }; return r; } }",
            "Pair.swap",
            AdapterWord::ResultWord(1),
        );
        assert_eq!(built.adapter.param_names, ["p.a", "p.b"]);
        assert_eq!(built.frame_size(), 16);
        assert!(built.wat().contains(&"i32.load offset=4".to_string()));
    }

    /// A type is read in the file it is written in: a parameter's in the callee's
    /// file, a field's in the file that declares the struct. The entry file declares
    /// types of the same names whose layouts would put every word somewhere else.
    #[test]
    fn types_resolve_in_the_file_that_writes_them() {
        let ctx = type_check(&[
            (
                &[],
                "use lib::clock; struct Head { a: u8; } struct Tick { b: u8; } \
                 pub fn read(h: lib::clock::Head) -> u64 { return h.at; }",
            ),
            (
                &["lib", "clock"],
                "struct Tick { n: u16; scale: Scale; } enum Scale { Second, Minute } \
                 pub struct Head { at: u64; tick: Tick; scales: [Scale; 2]; ticks: [Tick; 1]; } \
                 pub fn stamp(h: Head) -> u64 { return h.at; }",
            ),
        ]);
        for symbol in ["read", "lib.clock.stamp"] {
            let built = build_with_stack(&ctx, symbol, AdapterWord::Result, STACK)
                .expect("the adapter builds");
            assert_eq!(
                built.adapter.param_names,
                [
                    "h.at", "h.tick.n", "h.tick.scale", "h.scales.0", "h.scales.1", "h.ticks.0.n",
                    "h.ticks.0.scale",
                ],
                "`{symbol}`"
            );
            let wat = built.wat();
            let stores: Vec<&String> = wat.iter().filter(|line| line.contains("store")).collect();
            assert_eq!(
                stores,
                [
                    "i64.store", "i32.store16 offset=8", "i32.store offset=12",
                    "i32.store offset=16", "i32.store offset=20", "i32.store16 offset=24",
                    "i32.store offset=28",
                ],
                "`{symbol}`"
            );
        }
    }

    // ----- leaves -----------------------------------------------------------

    /// Every leaf of a value of the declared type `ty`, as `name type @offset`,
    /// then the value's size and alignment.
    fn region(ty: &str) -> (Vec<String>, u32, u32) {
        let ctx = type_check(&[(
            &[],
            &format!(
                "enum Color {{ Red, Green }} \
                 struct Head {{ whole: u64; rem: u32; }} \
                 struct Mix {{ flag: u8; small: i16; on: bool; wide: u128; }} \
                 struct Limbs {{ sign: bool; limbs: [u16; 3]; hue: Color; }} \
                 struct Nested {{ tag: u8; head: Head; tail: i8; }} \
                 struct Wides {{ n: u32; w: [i128; 2]; }} \
                 fn f(v: {ty}) {{ }}"
            ),
        )]);
        let Def::Function { args, .. } = &ctx.arena()[function(&ctx, "f").0].kind else {
            unreachable!("`function` finds functions");
        };
        let ArgKind::Named { ty, .. } = &args[0].kind else {
            unreachable!("`v` is named");
        };
        let kind = TypeInfo::from_type_id(ctx.arena(), *ty).kind;
        let region = Region::of(&kind, "v", &ctx, &[]).expect("the type has a layout");
        let leaves = region
            .leaves
            .iter()
            .map(|leaf| format!("{} {} @{}", leaf.name, leaf.kind, leaf.offset))
            .collect();
        (leaves, region.size, region.align)
    }

    #[track_caller]
    fn assert_region(ty: &str, leaves: &[&str], size: u32, align: u32) {
        let leaves = leaves.iter().map(ToString::to_string).collect();
        assert_eq!(region(ty), (leaves, size, align), "`{ty}`");
    }

    #[test]
    fn leaves_lie_where_the_type_s_layout_puts_them() {
        assert_region("u32", &["v u32 @0"], 4, 4);
        assert_region("Color", &["v Color @0"], 4, 4);
        assert_region("i128", &["v.lo u64 @0", "v.hi u64 @8"], 16, 8);
        assert_region("Head", &["v.whole u64 @0", "v.rem u32 @8"], 16, 8);
        assert_region(
            "Mix",
            &[
                "v.flag u8 @0", "v.small i16 @2", "v.on bool @4", "v.wide.lo u64 @8",
                "v.wide.hi u64 @16",
            ],
            24,
            8,
        );
        assert_region(
            "Limbs",
            &[
                "v.sign bool @0", "v.limbs.0 u16 @2", "v.limbs.1 u16 @4", "v.limbs.2 u16 @6",
                "v.hue Color @8",
            ],
            12,
            4,
        );
        assert_region(
            "Nested",
            &["v.tag u8 @0", "v.head.whole u64 @8", "v.head.rem u32 @16", "v.tail i8 @24"],
            32,
            8,
        );
        assert_region(
            "Wides",
            &[
                "v.n u32 @0", "v.w.0.lo u64 @8", "v.w.0.hi u64 @16", "v.w.1.lo u64 @24",
                "v.w.1.hi u64 @32",
            ],
            40,
            8,
        );
        assert_region("[Color; 2]", &["v.0 Color @0", "v.1 Color @4"], 8, 4);
        assert_region(
            "[[i16; 2]; 3]",
            &[
                "v.0.0 i16 @0", "v.0.1 i16 @2", "v.1.0 i16 @4", "v.1.1 i16 @6", "v.2.0 i16 @8",
                "v.2.1 i16 @10",
            ],
            12,
            2,
        );
        assert_region(
            "[Head; 2]",
            &["v.0.whole u64 @0", "v.0.rem u32 @8", "v.1.whole u64 @16", "v.1.rem u32 @24"],
            32,
            8,
        );
    }
}
