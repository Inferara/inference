//! Typed Context - Type Annotation Storage for AST Nodes
//!
//! This module provides [`TypedContext`], the central data structure that stores
//! type information for all value expressions in the AST after type checking completes.

use crate::{
    errors::TypeMismatchContext,
    extern_index::ExternIndex,
    module_consts::{ConstValue, StaticData},
    symbol_table::{
        BindingMutability, EnumInfo, ExternOrigin, ResolvedNominalType, StructInfo, SymbolTable,
    },
    type_info::{CastKind, GovernedOperator, NumberType, TypeInfo, TypeInfoKind},
};

use inference_ast::{
    arena::AstArena,
    ids::{DefId, ExprId, NodeId},
    nodes::{Expr, GuardedOp, SourceFileData, Visibility},
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Builds the file-local canonical key for a bare type name in the file whose
/// module path is `module_path`: the `::`-joined module path followed by the
/// name, or the bare name for the entry file (empty module path). This mirrors
/// how the symbol table keys a type by its enclosing file.
fn file_local_key(bare_name: &str, module_path: &[String]) -> String {
    if module_path.is_empty() {
        bare_name.to_string()
    } else {
        format!("{}::{bare_name}", module_path.join("::"))
    }
}

/// The scope a declaration is written in: a source file, and the `spec` block
/// inside it when the declaration sits in a spec body.
///
/// A `spec` block is a scope of its own, so the items declared there are
/// invisible everywhere else, including to another spec in the same file. Naming
/// only the file would collapse those declarations together with the file's own,
/// so a consumer that has to find a declaration back in the arena — to read the
/// type nodes the type checker's tables do not keep — carries both halves.
#[derive(Debug, Clone)]
pub struct DeclarationScope {
    /// Source-root-relative segments of the file. Empty for the entry file.
    pub module_path: Vec<String>,
    /// The enclosing `spec` block's name, or `None` at the file's top level.
    pub spec_name: Option<String>,
}

/// The defining-file identity of a resolved function/method call target.
///
/// Type checking resolves every call — including a cross-file path
/// (`math::arith::add`) that crosses one or more `pub use` re-exports — to the
/// function's actual defining file. Code generation needs that defining file to
/// build the function's file-qualified flat WASM name, but the source-level call
/// path can differ from the defining path because of re-export indirection, and
/// the inferred node type only records the source path string. This struct
/// carries the resolved identity forward so codegen reproduces the same
/// file-qualified name the registration pass assigned, without re-walking the
/// scope tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallTarget {
    /// Source-root-relative segments of the callee's defining file. Empty for a
    /// callee defined in the entry file (its WASM name stays unqualified). For a
    /// method this is the *struct's* defining file.
    pub module_path: Vec<String>,
    /// The callee's bare name (the final path segment), e.g. `add` or `new`.
    pub name: String,
    /// `Some(struct_name)` when the target is an associated function reached
    /// through a namespace (`geo::Point::new`): the call lowers to the struct's
    /// file-qualified method, not a free function. `None` for a free function.
    pub receiver_struct: Option<String>,
}

/// Public metadata about a method defined on a type.
///
/// This is the public projection of the type-checker's internal
/// `MethodInfo`. It exposes only the information that downstream phases
/// (such as WASM code generation, IDE features, and analysis) need:
/// parameter types, return type, whether the method takes `self`, and
/// its visibility.
///
/// Obtained via [`TypedContext::lookup_method`].
#[derive(Debug, Clone)]
pub struct MethodMetadata {
    pub name: String,
    /// Parameter types, excluding `self`. See `has_self` for whether the method takes a receiver.
    pub param_types: Vec<TypeInfo>,
    pub return_type: TypeInfo,
    pub has_self: bool,
    pub visibility: Visibility,
}

/// Central store produced by type checking.
///
/// `TypedContext` combines the original parsed [`AstArena`] with a map from
/// AST node IDs to their inferred [`TypeInfo`] values and the populated
/// [`SymbolTable`]. It is the primary output of
/// [`TypeCheckerBuilder::build_typed_context`](crate::TypeCheckerBuilder::build_typed_context)
/// and the primary input to subsequent compiler phases such as WASM code generation.
#[derive(Default)]
pub struct TypedContext {
    pub(crate) symbol_table: SymbolTable,
    node_types: FxHashMap<NodeId, TypeInfo>,
    arena: AstArena,
    /// Structs indexed by canonical key (`<defining-file-path>::<name>`, bare
    /// for the entry file). Built once after type checking; the single source of
    /// truth for unambiguous struct-layout resolution in later phases when two
    /// files define a same-named struct.
    structs_by_key: FxHashMap<String, StructInfo>,
    /// Enums indexed by canonical key. Mirrors [`Self::structs_by_key`].
    enums_by_key: FxHashMap<String, EnumInfo>,
    /// Topological order of top-level `const` definitions across all files,
    /// dependencies first. Empty when there are no such definitions.
    /// A later phase emits constant values in this order so a const that reads
    /// another const sees a computed value; the order is well-defined because a
    /// value cycle is rejected during type checking.
    definition_order: Vec<DefId>,
    /// The defining-file identity of each resolved function/method call,
    /// keyed by the call's *function* expression id. Populated during type
    /// checking for calls that resolve to a known function. Code generation
    /// consumes it to file-qualify the WASM call target across re-export
    /// indirection; calls absent from the map (e.g. higher-order, or to an
    /// `external fn` import) fall back to the existing bare-name resolution.
    resolved_call_targets: FxHashMap<ExprId, CallTarget>,
    /// The position that gave each integer literal its type, keyed by the
    /// literal's expression id. An entry describes one write: the literal arm
    /// of inference recording an expected type it consumed. A literal left at
    /// the `i32` default is absent.
    ///
    /// **Contract.** The entry explains the type in [`Self::node_types`] for
    /// the same id, so a later `set_node_typeinfo` on that id must either
    /// preserve the recorded type or clear the entry — otherwise the note
    /// explains a type the literal no longer has. Nothing violates this today:
    /// the only later writer for a literal id is `check_const_initializer`,
    /// which re-stamps the *same* `TypeInfo` to normalize an unresolved
    /// `Custom`. That is a coincidence of the current code, not a property of
    /// it, which is why the rule is written down.
    ///
    /// Diagnostics only. A literal's type is rarely written where the literal
    /// is, so a range error against it reads as action at a distance without
    /// the position to point at — this table is what lets A022 name it. No
    /// later phase may consult it: [`Self::node_types`] is the single source of
    /// truth for what a literal denotes, and nothing about how a program
    /// compiles depends on which position supplied that type.
    literal_type_sources: FxHashMap<ExprId, TypeMismatchContext>,
    /// How the declaration of the binding an identifier expression resolves to
    /// constrains a write to it, keyed by the identifier's expression id.
    ///
    /// **Contract.** An entry exists exactly for an identifier that resolves to
    /// a *scope variable*, which is every `let` binding, every function or
    /// method parameter, the `self` receiver, and — because a `const` is
    /// registered as a scope variable so an intra-file use site resolves it by
    /// value — every `const`. A `const` is therefore present, as
    /// [`BindingMutability::Constant`]: the reason it is not writable is
    /// recorded, not flattened into the same answer a non-`mut` `let` gives.
    /// That distinction is load-bearing rather than descriptive, because
    /// `const mut` is a parse error, so a diagnostic that asked a `const` for
    /// `mut` would name a declaration form the grammar rejects.
    ///
    /// An identifier naming a function, a type, or nothing at all has no entry,
    /// so `None` means "not a resolvable binding", never "a binding whose
    /// mutability was not recorded".
    ///
    /// The fact cannot be recovered afterwards. Mutability lives on the scope
    /// entry the symbol table walks from its *current* scope cursor, and that
    /// cursor is meaningless once checking has finished — so a later phase
    /// asking how a binding was declared has no scope to ask from. This map is
    /// written where the answer is still available, at the identifier arm of
    /// inference.
    ///
    /// Read by A047, which requires a compound argument at a `mut` `external fn`
    /// parameter to be rooted at a `mut` binding: a linked external shares the
    /// caller's linear memory and may store through the pointer it is handed, so
    /// the binding's value changes across the call and the source must say it
    /// may.
    binding_mutability: FxHashMap<ExprId, BindingMutability>,
    /// What each `as` conversion can do to its operand's value, keyed by the
    /// conversion's expression id.
    ///
    /// **Contract.** An entry exists exactly for a conversion that type-checked:
    /// both its operand and its target are integer types and they differ. A
    /// conversion that was refused, or whose operand could not be typed, has no
    /// entry, so `None` means "not a well-typed conversion".
    ///
    /// The classification is made once, by `infer_cast`, from the operand's
    /// inferred type and the target, while both are at hand. It is recorded so
    /// a later pass that needs to know whether a conversion can fail reads one
    /// answer instead of deriving its own from the two types.
    cast_kinds: FxHashMap<ExprId, CastKind>,
    /// Every `external fn` declaration in the program, keyed by the scope that
    /// introduces it. A pure function of the arena, so it is built at
    /// construction and is already answering queries while type checking runs.
    extern_index: ExternIndex,
    /// The module-scope `const` each value expression that names one resolves
    /// to, keyed by the expression's id: a bare identifier (`TABLE`), a bare
    /// item import (`use lib::t::{TABLE};` then `TABLE`), or a qualified path
    /// (`lib::t::TABLE`, recorded on the outermost `TypeMemberAccess`).
    ///
    /// **Contract.** An entry exists exactly when name resolution *landed on*
    /// the module constant, so a parameter or local that shadows one has no
    /// entry and keeps reading the binding it names. Code generation reads an
    /// entry as "this expression is that constant's value", which is why the
    /// entry has to be written by the identifier arm of inference, where the
    /// scope cursor still knows which of the two a name resolved to.
    module_const_refs: FxHashMap<ExprId, DefId>,
    /// Every module-scope `const` some function, method or spec function body
    /// names. A compound constant occupies the static data region only when it
    /// is in this set: one named only by another constant's initializer is
    /// folded into that constant's value and needs no bytes of its own.
    body_const_refs: FxHashSet<DefId>,
    /// The value of every module-scope `const` whose initializer evaluated, in
    /// the representation [`crate::module_consts`] defines. Absent for a
    /// constant whose initializer was rejected (with its own diagnostic) or
    /// could not be typed.
    module_const_values: FxHashMap<DefId, ConstValue>,
    /// Where each compound module constant a body names lives in the static
    /// data region. Laid out once, after evaluation, so analysis (which sizes
    /// the region against the memory) and code generation (which emits it)
    /// read one placement rather than computing two that have to agree.
    static_data: StaticData,
}

// Compile-time assertion: TypedContext is Send + Sync. Its symbol table is an
// index arena with no interior mutability, so this falls out structurally — the
// proof that the scope tree carries no `Arc<RefCell<_>>` (#157). Mirrors the
// `AstArena` assertion in `inference_ast::arena`.
const _: () = {
    const fn assert_send<T: Send>() {}
    const fn assert_sync<T: Sync>() {}
    assert_send::<TypedContext>();
    assert_sync::<TypedContext>();
};

impl TypedContext {
    pub(crate) fn new(arena: AstArena) -> Self {
        Self {
            symbol_table: SymbolTable::default(),
            node_types: FxHashMap::default(),
            extern_index: ExternIndex::build(&arena),
            arena,
            structs_by_key: FxHashMap::default(),
            enums_by_key: FxHashMap::default(),
            definition_order: Vec::new(),
            resolved_call_targets: FxHashMap::default(),
            literal_type_sources: FxHashMap::default(),
            binding_mutability: FxHashMap::default(),
            cast_kinds: FxHashMap::default(),
            module_const_refs: FxHashMap::default(),
            body_const_refs: FxHashSet::default(),
            module_const_values: FxHashMap::default(),
            static_data: StaticData::default(),
        }
    }

    /// Records that the value expression at `expr_id` names the module-scope
    /// `const` declared by `def_id`, and whether it does so from a body (as
    /// opposed to another constant's initializer). See the contract on
    /// [`Self::module_const_refs`].
    pub(crate) fn set_module_const_ref(&mut self, expr_id: ExprId, def_id: DefId, from_body: bool) {
        self.module_const_refs.insert(expr_id, def_id);
        if from_body {
            self.body_const_refs.insert(def_id);
        }
    }

    /// The module-scope `const` the value expression at `expr_id` names, or
    /// `None` when it names a local, a parameter or no constant at all.
    ///
    /// A bare identifier, a bare item import and a qualified path all answer
    /// here; for a qualified path the outermost `TypeMemberAccess` carries the
    /// entry. Resolution has already decided shadowing, so a caller that finds
    /// an entry is reading the constant and one that finds none is not.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn module_const_ref(&self, expr_id: ExprId) -> Option<DefId> {
        self.module_const_refs.get(&expr_id).copied()
    }

    /// Whether some function, method or spec function body names the module
    /// constant `def_id`, which is what earns a compound constant its bytes in
    /// the static data region.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn is_const_named_by_a_body(&self, def_id: DefId) -> bool {
        self.body_const_refs.contains(&def_id)
    }

    /// The computed value of the module-scope `const` declared by `def_id`, or
    /// `None` when its initializer was rejected or could not be typed (both of
    /// which carry their own diagnostic).
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn module_const_value(&self, def_id: DefId) -> Option<&ConstValue> {
        self.module_const_values.get(&def_id)
    }

    /// Records the evaluated values of the program's module constants.
    pub(crate) fn set_module_const_values(&mut self, values: FxHashMap<DefId, ConstValue>) {
        self.module_const_values = values;
    }

    /// Where each compound module constant a body names is placed in the static
    /// data region, relative to the region's start. See [`StaticData`].
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn static_data(&self) -> &StaticData {
        &self.static_data
    }

    /// Records the static data placement computed after evaluation.
    pub(crate) fn set_static_data(&mut self, static_data: StaticData) {
        self.static_data = static_data;
    }

    /// Records the position that gave the integer literal at `expr_id` its
    /// type. Called from the literal arm of inference, on the same line as the
    /// type it explains — see the contract on [`Self::literal_type_sources`].
    pub(crate) fn set_literal_type_source(&mut self, expr_id: ExprId, source: TypeMismatchContext) {
        self.literal_type_sources.insert(expr_id, source);
    }

    /// The position that gave the integer literal at `expr_id` its type, or
    /// `None` for a literal that kept the `i32` default.
    ///
    /// For diagnostics only: the recorded node type is what a literal denotes,
    /// and no compilation outcome depends on which position supplied it. A
    /// range error uses this to name a type the reader cannot otherwise find.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn literal_type_source(&self, expr_id: ExprId) -> Option<&TypeMismatchContext> {
        self.literal_type_sources.get(&expr_id)
    }

    /// Records how the declaration of the binding the identifier at `expr_id`
    /// names constrains a write to it. Called from the identifier arm of
    /// inference, the one point at which the scope cursor still resolves the
    /// name — see the contract on [`Self::binding_mutability`].
    pub(crate) fn set_binding_mutability(
        &mut self,
        expr_id: ExprId,
        mutability: BindingMutability,
    ) {
        self.binding_mutability.insert(expr_id, mutability);
    }

    /// How the binding the identifier at `expr_id` resolves to was declared, or
    /// `None` when the identifier names no binding.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn binding_mutability(&self, expr_id: ExprId) -> Option<BindingMutability> {
        self.binding_mutability.get(&expr_id).copied()
    }

    /// Records what the well-typed `as` conversion at `expr_id` can do to a
    /// value — see the contract on [`Self::cast_kinds`].
    pub(crate) fn set_cast_kind(&mut self, expr_id: ExprId, kind: CastKind) {
        self.cast_kinds.insert(expr_id, kind);
    }

    /// What the `as` conversion at `expr_id` can do to a value, or `None` when
    /// `expr_id` is not a conversion that type-checked.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn cast_kind(&self, expr_id: ExprId) -> Option<CastKind> {
        self.cast_kinds.get(&expr_id).copied()
    }

    /// The operator an arithmetic-mode annotation governs at `expr_id`, or
    /// `None` when the node is not one.
    ///
    /// The whole definition of "governed", asked by every pass that has to
    /// agree on it: the analysis rules that judge an annotation, fold a
    /// constant or bound a value, and the emitter that decides which operators
    /// carry a guard and how much scratch a body reserves for them.
    ///
    /// `+`, `-` and `*` are read at their left operand's type and a negation at
    /// its own, as [`AstArena::guarded_operator`] pairs them, and count when the
    /// type has the operator at all. A conversion counts when the type checker
    /// classified it [`CastKind::Narrowing`]: one that cannot lose a value has
    /// nothing for an annotation to decide. It reads its operand's type and its
    /// result has to fit its own, so it is the one operator whose
    /// [`GovernedOperator::source`] and [`GovernedOperator::target`] differ. A
    /// node whose types were never recorded, or are not numbers, is not one.
    #[must_use = "this is a pure classification with no side effects"]
    pub fn governed_operator(&self, expr_id: ExprId) -> Option<GovernedOperator> {
        let number_at = |node: ExprId| match self.get_node_typeinfo(NodeId::Expr(node))?.kind {
            TypeInfoKind::Number(number) => Some(number),
            _ => None,
        };
        if let Expr::Cast { expr, .. } = &self.arena[expr_id].kind {
            if self.cast_kind(expr_id)? != CastKind::Narrowing {
                return None;
            }
            return Some(GovernedOperator {
                op: GuardedOp::Cast,
                source: number_at(*expr)?,
                target: number_at(expr_id)?,
            });
        }
        let (op, operand) = self.arena.guarded_operator(expr_id)?;
        let number = number_at(operand)?;
        number.has_operator(op).then_some(GovernedOperator {
            op,
            source: number,
            target: number,
        })
    }

    /// Records the defining-file identity of a resolved call, keyed by its
    /// function expression id. Called during type checking once a call resolves
    /// to a known function or method.
    pub(crate) fn set_call_target(&mut self, function_expr_id: ExprId, target: CallTarget) {
        self.resolved_call_targets.insert(function_expr_id, target);
    }

    /// Returns the resolved defining-file identity of the call whose function
    /// expression is `function_expr_id`, if type checking recorded one.
    ///
    /// Code generation uses this to build the callee's file-qualified WASM name,
    /// reproducing the defining file the registration pass keyed it under even
    /// when the source call path crossed a `pub use` re-export.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn call_target(&self, function_expr_id: ExprId) -> Option<&CallTarget> {
        self.resolved_call_targets.get(&function_expr_id)
    }

    /// Records the topological order of `const` definitions (dependencies
    /// first). Set during type checking once the value graph is confirmed
    /// acyclic.
    pub(crate) fn set_definition_order(&mut self, order: Vec<DefId>) {
        self.definition_order = order;
    }

    /// Topological order of top-level `const` definitions across all files,
    /// dependencies first. A later phase emits constants in this order so
    /// cross-definition reads observe computed values.
    #[must_use = "the ordering is the return value"]
    pub fn definition_order(&self) -> &[DefId] {
        &self.definition_order
    }

    /// Folds the symbol table's structs and enums into canonical-key-indexed
    /// maps. Called once after type checking completes so later phases resolve a
    /// type by its file-qualified canonical key.
    pub(crate) fn build_type_indexes(&mut self) {
        self.structs_by_key = self
            .symbol_table
            .structs_with_canonical_keys()
            .into_iter()
            .collect();
        self.enums_by_key = self
            .symbol_table
            .enums_with_canonical_keys()
            .into_iter()
            .collect();
    }

    /// Returns a reference to the underlying AST arena.
    #[must_use]
    pub fn arena(&self) -> &AstArena {
        &self.arena
    }

    /// Returns all source files in the arena.
    pub fn source_files(&self) -> impl ExactSizeIterator<Item = &SourceFileData> + '_ {
        self.arena.source_files()
    }

    /// Returns all function definition IDs across all source files: top-level
    /// functions, struct methods and functions declared inside a spec.
    #[must_use = "returns function definition IDs without side effects"]
    pub fn function_def_ids(&self) -> Vec<DefId> {
        self.arena.function_def_ids()
    }

    /// Checks if a node has type `i32`.
    #[must_use = "this is a pure type check with no side effects"]
    pub fn is_node_i32(&self, node_id: NodeId) -> bool {
        self.is_node_type(node_id, |kind| {
            matches!(kind, TypeInfoKind::Number(NumberType::I32))
        })
    }

    /// Checks if a node has type `i64`.
    #[must_use = "this is a pure type check with no side effects"]
    pub fn is_node_i64(&self, node_id: NodeId) -> bool {
        self.is_node_type(node_id, |kind| {
            matches!(kind, TypeInfoKind::Number(NumberType::I64))
        })
    }

    /// Gets the type information for a given node ID.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn get_node_typeinfo(&self, node_id: NodeId) -> Option<TypeInfo> {
        self.node_types.get(&node_id).cloned()
    }

    /// Looks up a struct by its canonical key.
    ///
    /// The canonical key is the struct's file-qualified name
    /// (`lib::arith::Point`), or the bare name for a struct in the entry file
    /// (`Point`). A single-file program defines every struct in the entry file,
    /// so a bare name *is* its canonical key and existing callers keep working
    /// unchanged. Cross-file callers must pass the file-qualified key (available
    /// via [`Self::canonical_struct_key`]) to disambiguate same-named structs.
    ///
    /// Returns `None` if no struct with that canonical key exists. Fields in the
    /// returned [`StructInfo`] are in declaration order.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_struct(&self, key: &str) -> Option<StructInfo> {
        self.structs_by_key.get(key).cloned()
    }

    /// Looks up an enum by its canonical key. Mirrors [`Self::lookup_struct`].
    ///
    /// Variants in the returned [`EnumInfo`] are in declaration order, which
    /// determines their zero-based integer tag for WASM codegen.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_enum(&self, key: &str) -> Option<EnumInfo> {
        self.enums_by_key.get(key).cloned()
    }

    /// Looks up the struct named `bare_name` as referenced from the file whose
    /// module path is `from_module_path`, resolving the bare name to its
    /// file-qualified canonical key first.
    ///
    /// This is the multi-file-safe form of [`Self::lookup_struct`]: a bare type
    /// name in a given file may name a different struct than the same bare name
    /// in another file, so code generation passes the file it is emitting for.
    /// For a single-file program the canonical key *is* the bare name, so this
    /// is equivalent to `lookup_struct(bare_name)`.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_struct_in(
        &self,
        bare_name: &str,
        from_module_path: &[String],
    ) -> Option<StructInfo> {
        if let Some(key) = self.canonical_struct_key(bare_name, from_module_path) {
            return self.lookup_struct(&key);
        }
        // A type defined inside a `spec` block is keyed by its enclosing file
        // but is not reachable by name resolution from the bare file scope, so
        // `canonical_struct_key` cannot find it. Code generating that spec's
        // body knows its file, so try the file-local canonical key directly.
        self.lookup_struct(&file_local_key(bare_name, from_module_path))
    }

    /// Looks up the enum named `bare_name` as referenced from the file whose
    /// module path is `from_module_path`. Mirrors [`Self::lookup_struct_in`].
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_enum_in(
        &self,
        bare_name: &str,
        from_module_path: &[String],
    ) -> Option<EnumInfo> {
        if let Some(key) = self.canonical_enum_key(bare_name, from_module_path) {
            return self.lookup_enum(&key);
        }
        self.lookup_enum(&file_local_key(bare_name, from_module_path))
    }

    /// Whether the `::`-qualified type path (`geo::Level`, `lib::geom::Point`)
    /// names a struct or enum as referenced from the file whose module path is
    /// `from_module_path`.
    ///
    /// A qualified type annotation that resolves to a nominal type is represented
    /// in WASM as an `I32` pointer (like a bare struct/enum reference). Code
    /// generation asks this to confirm a qualified parameter or return type is a
    /// resolvable nominal type before treating it as a pointer, so a malformed
    /// path fails at the codegen boundary rather than emitting plausible WASM.
    #[must_use = "this is a pure check with no side effects"]
    pub fn qualified_type_is_nominal(
        &self,
        path: &[String],
        from_module_path: &[String],
    ) -> bool {
        let Some(from_scope) = self.symbol_table.find_module_scope(from_module_path) else {
            return false;
        };
        self.symbol_table
            .resolve_qualified_type_path(path, from_scope)
            .is_some()
    }

    /// Resolves the `::`-qualified type path (`lib::geom::Point`) to the
    /// [`StructInfo`] it names, as referenced from the file whose module path is
    /// `from_module_path`, or `None` if the path does not name a struct.
    ///
    /// A function returning a struct uses the sret calling convention, which code
    /// generation decides from the declared return type. A `::`-qualified return
    /// type carries the struct's path rather than a bare name, so codegen resolves
    /// it here to recover the same [`StructInfo`] a bare return type would yield.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_struct_by_qualified_path(
        &self,
        path: &[String],
        from_module_path: &[String],
    ) -> Option<StructInfo> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        match self.symbol_table.resolve_qualified_type_path(path, from_scope)? {
            ResolvedNominalType::Struct(info, _) => Some(info),
            ResolvedNominalType::Enum(..) => None,
        }
    }

    /// Resolves the `::`-qualified type path (`geo::Level`) to the [`EnumInfo`] it
    /// names, as referenced from the file whose module path is `from_module_path`,
    /// or `None` if the path does not name an enum. The enum twin of
    /// [`Self::lookup_struct_by_qualified_path`].
    ///
    /// An exported parameter typed by a `::`-qualified path carries the path, not
    /// a bare name; code generation resolves it here to recover the same
    /// [`EnumInfo`] a bare annotation would yield, so the exported-prologue tag
    /// guard validates qualified enum parameters exactly as it does bare ones.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_enum_by_qualified_path(
        &self,
        path: &[String],
        from_module_path: &[String],
    ) -> Option<EnumInfo> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        match self.symbol_table.resolve_qualified_type_path(path, from_scope)? {
            ResolvedNominalType::Enum(info, _) => Some(info),
            ResolvedNominalType::Struct(..) => None,
        }
    }

    /// Resolves the `::`-qualified type path (`lib::big::Big`) to the
    /// [`StructInfo`] it names *and its canonical key*, as referenced from the
    /// file whose module path is `from_module_path`, or `None` if the path does
    /// not name a struct.
    ///
    /// A qualified type annotation reaches analysis as an unresolved path carrier
    /// (the type checker canonicalizes it in a function's stored signature, but a
    /// pass that re-derives a type from the raw AST sees the carrier). Sizing such
    /// a type for the shadow-stack budget needs both the layout (`StructInfo`) and
    /// the canonical key (to key a cyclic-definition visited set), so this returns
    /// both — the key the same identity codegen lays the struct out under.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn resolve_struct_by_qualified_path(
        &self,
        path: &[String],
        from_module_path: &[String],
    ) -> Option<(StructInfo, String)> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        match self.symbol_table.resolve_qualified_type_path(path, from_scope)? {
            ResolvedNominalType::Struct(info, key) => Some((info, key)),
            ResolvedNominalType::Enum(..) => None,
        }
    }

    /// Whether the `::`-qualified type path names an enum as referenced from the
    /// file whose module path is `from_module_path`. Mirrors
    /// [`Self::resolve_struct_by_qualified_path`] for the enum case, used by the
    /// stack-depth estimator to size a qualified-typed enum binding (a 4-byte tag,
    /// no frame slot) rather than treating the unresolved carrier as zero.
    #[must_use = "this is a pure check with no side effects"]
    pub fn qualified_path_is_enum(&self, path: &[String], from_module_path: &[String]) -> bool {
        let Some(from_scope) = self.symbol_table.find_module_scope(from_module_path) else {
            return false;
        };
        matches!(
            self.symbol_table.resolve_qualified_type_path(path, from_scope),
            Some(ResolvedNominalType::Enum(..))
        )
    }

    /// Returns the canonical key of the struct named `bare_name` as referenced
    /// from the file whose module path is `from_module_path`.
    ///
    /// This is how a later phase translates a bare struct name appearing in a
    /// given file into the unambiguous canonical key needed to fetch its layout:
    /// the name resolves relative to the referencing file (own file first, then
    /// the program root), so two files each defining a private `Buffer` map to
    /// distinct keys. Returns `None` if the name does not resolve to a struct
    /// visible from that file.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn canonical_struct_key(
        &self,
        bare_name: &str,
        from_module_path: &[String],
    ) -> Option<String> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        self.symbol_table
            .resolve_struct_in_scope(bare_name, from_scope)
            .map(|(_, key)| key)
    }

    /// Returns the canonical key of the enum named `bare_name` as referenced
    /// from the file whose module path is `from_module_path`. Mirrors
    /// [`Self::canonical_struct_key`].
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn canonical_enum_key(
        &self,
        bare_name: &str,
        from_module_path: &[String],
    ) -> Option<String> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        self.symbol_table
            .resolve_enum_in_scope(bare_name, from_scope)
            .map(|(_, key)| key)
    }

    /// Returns the defining-file module path of the struct named `bare_name` as
    /// referenced from the file whose module path is `from_module_path`.
    ///
    /// A method's mangled WASM name is qualified by its **struct's** defining
    /// file, not the call site's. Code generation resolves the receiver's struct
    /// name and asks for that struct's defining file here. The result is empty
    /// for a struct defined in the entry file (its methods stay unqualified) and
    /// `["lib", "arith"]` for a struct in `lib/arith.inf`. Returns `None` if the
    /// name does not resolve to a struct visible from that file.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn struct_module_path(
        &self,
        bare_name: &str,
        from_module_path: &[String],
    ) -> Option<Vec<String>> {
        let from_scope = self.symbol_table.find_module_scope(from_module_path)?;
        self.symbol_table
            .resolve_struct_in_scope(bare_name, from_scope)
            .map(|(info, _)| {
                self.symbol_table
                    .file_module_path_of_scope(info.definition_scope_id)
            })
    }

    /// Returns the defining-file module path of the struct identified by its
    /// `canonical_key` (`lib::geo::Inner`, or the bare name for an entry-file
    /// struct), or `None` if no struct has that key.
    ///
    /// A method's mangled WASM name is qualified by its **struct's** defining
    /// file. Dispatch must derive that file from the receiver's canonical identity
    /// — never from a bare name re-resolved at the call site, which can name a
    /// different same-named struct. This is the single mapping from a canonical key
    /// to a defining module path that code generation uses to rebuild a method's
    /// [`FnKey`](inference_wasm_codegen) key. The result is empty for an entry-file
    /// struct (its methods stay unqualified), matching how methods are registered.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn module_path_of_struct_key(&self, canonical_key: &str) -> Option<Vec<String>> {
        self.lookup_struct(canonical_key)
            .map(|info| self.module_path_of_scope(info.definition_scope_id))
    }

    /// Returns the source-root-relative module path of the file that contains the
    /// scope `scope_id`. The entry file yields an empty vector; an imported file
    /// `lib/arith.inf` yields `["lib", "arith"]`.
    ///
    /// A type's layout depends only on its defining file, never the file that
    /// accesses it: two files can each define a same-named struct with different
    /// fields. Code generation derives a struct's own defining path from its
    /// [`StructInfo::definition_scope_id`](crate::StructInfo::definition_scope_id)
    /// and lays its fields out relative to that path, so a nested cross-file field
    /// resolves to the layout of *its* defining file rather than the access site
    /// (#63).
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn module_path_of_scope(&self, scope_id: u32) -> Vec<String> {
        self.symbol_table.file_module_path_of_scope(scope_id)
    }

    /// The [`DeclarationScope`] a definition registered in `scope_id` is written
    /// in: the file that contains the scope, together with the `spec` block when
    /// `scope_id` is one.
    ///
    /// [`Self::module_path_of_scope`] answers the file half alone, which is the
    /// whole answer for a layout — a struct's fields lay out the same wherever
    /// they are declared. It is not the whole answer for *finding the
    /// declaration*: a `spec` block holds its own items, so a consumer that has
    /// to read a definition back out of the arena needs the spec half too, and
    /// the file alone would look straight past a spec-inner declaration.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn declaration_scope_of_scope(&self, scope_id: u32) -> DeclarationScope {
        DeclarationScope {
            module_path: self.symbol_table.file_module_path_of_scope(scope_id),
            spec_name: self.symbol_table.spec_name_of_scope(scope_id),
        }
    }

    /// Registers a struct definition in the type context for testing.
    ///
    /// Intended for unit tests in downstream crates (e.g. `wasm-codegen`) that
    /// need a populated `TypedContext` without running the full type-checker.
    #[cfg(feature = "test-utils")]
    #[doc(hidden)]
    pub fn register_test_struct(
        &mut self,
        name: &str,
        fields: &[(String, TypeInfo)],
    ) -> anyhow::Result<()> {
        self.symbol_table.register_struct(
            name,
            fields,
            vec![],
            Visibility::Public,
            inference_ast::nodes::Location::default(),
        )?;
        self.build_type_indexes();
        Ok(())
    }

    /// Registers an enum definition in the type context for testing.
    ///
    /// Intended for unit tests in downstream crates (e.g. `wasm-codegen`) that
    /// need a populated `TypedContext` without running the full type-checker.
    #[cfg(feature = "test-utils")]
    #[doc(hidden)]
    pub fn register_test_enum(
        &mut self,
        name: &str,
        variants: &[&str],
    ) -> anyhow::Result<()> {
        self.symbol_table.register_enum(
            name,
            variants,
            Visibility::Public,
            inference_ast::nodes::Location::default(),
        )?;
        self.build_type_indexes();
        Ok(())
    }

    /// Records a node's type in the type context for testing.
    ///
    /// Intended for unit tests in downstream crates (e.g. `wasm-codegen`) that
    /// need a node typed in a way the type-checker itself never produces, so a
    /// defensive branch keyed on that type can be exercised.
    #[cfg(feature = "test-utils")]
    #[doc(hidden)]
    pub fn register_test_node_type(&mut self, node_id: NodeId, type_info: TypeInfo) {
        self.set_node_typeinfo(node_id, type_info);
    }

    /// Looks up a method on the given type by name and returns its metadata.
    ///
    /// Returns `None` if no method with the given name exists on the type.
    /// The returned [`MethodMetadata`] contains parameter types (excluding
    /// `self`), return type, whether the method takes `self`, and visibility.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn lookup_method(&self, type_name: &str, method_name: &str) -> Option<MethodMetadata> {
        self.symbol_table
            .lookup_method(type_name, method_name)
            .map(|info| MethodMetadata {
                name: info.signature.name.clone(),
                param_types: info.signature.param_types.clone(),
                return_type: info.signature.return_type.clone(),
                has_self: info.has_self,
                visibility: info.visibility,
            })
    }

    /// The program's `external fn` declarations, indexed by the scope that
    /// declares them.
    ///
    /// Resolves the bare callee name at a call site to the declaration that
    /// site actually names, which is what an `external fn`'s identity is: two
    /// declarations may share a name and differ in everything else. See
    /// [`ExternIndex`] for why every consumer must share one index.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn extern_index(&self) -> &ExternIndex {
        &self.extern_index
    }

    /// Returns the provenance of the **bound** `external fn` declared by
    /// `decl`, resolved by declaration identity rather than by name.
    ///
    /// Analysis uses this to decide whether a specific call resolves to a bound
    /// or unbound extern when two same-named externs exist (e.g. a top-level
    /// and a spec-inner `f`): a name keyed query cannot tell them apart, but the
    /// declaring [`DefId`] can. Code generation reserves one import per bound
    /// declaration through it, and the specification translator names the body
    /// a spec's obligation refers to.
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn extern_origin_by_decl(&self, decl: DefId) -> Option<ExternOrigin> {
        self.symbol_table.extern_origin_by_decl(decl)
    }

    /// Returns the provenance of every **bound** `external fn` in the program,
    /// deduplicated by `(logical_module, export_field, decl)`.
    ///
    /// The build driver consumes this to resolve and validate each external
    /// `.wasm` before linking. Unbound bare externs carry no origin and do not
    /// appear here.
    ///
    /// Every bound *declaration* appears, including two that name the same
    /// module and field: the driver validates the library against the signature
    /// each declaration states, and only one entry per `(module, field)` would
    /// leave the other's signature unchecked.
    #[must_use = "this enumeration has no side effects"]
    pub fn extern_origins(&self) -> Vec<ExternOrigin> {
        self.symbol_table.extern_origins()
    }

    pub(crate) fn set_node_typeinfo(&mut self, node_id: NodeId, type_info: TypeInfo) {
        self.node_types.insert(node_id, type_info);
    }

    fn is_node_type<T>(&self, node_id: NodeId, type_checker: T) -> bool
    where
        T: Fn(&TypeInfoKind) -> bool,
    {
        if let Some(type_info) = self.get_node_typeinfo(node_id) {
            type_checker(&type_info.kind)
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbol_table::{FuncInfo, FuncKind};
    use crate::type_info::{NumberType, TypeInfo, TypeInfoKind};
    use inference_ast::nodes::Visibility;

    fn make_i32_type() -> TypeInfo {
        TypeInfo {
            kind: TypeInfoKind::Number(NumberType::I32),
            type_params: vec![],
        }
    }

    fn make_typed_context_with_method(
        type_name: &str,
        method_name: &str,
        param_types: Vec<TypeInfo>,
        return_type: TypeInfo,
        visibility: Visibility,
        has_self: bool,
    ) -> TypedContext {
        let arena = AstArena::default();
        let mut ctx = TypedContext::new(arena);
        let param_names = vec![None; param_types.len()];
        let sig = FuncInfo {
            name: method_name.to_string(),
            type_params: vec![],
            param_types,
            param_names,
            return_type,
            visibility: visibility.clone(),
            definition_scope_id: 0,
            definition_location: inference_ast::nodes::Location::default(),
            kind: FuncKind::Local,
        };
        ctx.symbol_table
            .register_method(type_name, sig, visibility, has_self)
            .expect("register_method should succeed");
        ctx
    }

    #[test]
    fn lookup_method_returns_none_for_missing_method() {
        let ctx = make_typed_context_with_method(
            "Point",
            "get_x",
            vec![],
            make_i32_type(),
            Visibility::Public,
            true,
        );
        assert!(ctx.lookup_method("Point", "nonexistent").is_none());
    }

    #[test]
    fn lookup_method_returns_none_for_missing_type() {
        let ctx = make_typed_context_with_method(
            "Point",
            "get_x",
            vec![],
            make_i32_type(),
            Visibility::Public,
            true,
        );
        assert!(ctx.lookup_method("NoSuchType", "get_x").is_none());
    }

    #[test]
    fn lookup_method_returns_instance_method_metadata() {
        let ctx = make_typed_context_with_method(
            "Point",
            "get_x",
            vec![],
            make_i32_type(),
            Visibility::Public,
            true,
        );
        let meta = ctx
            .lookup_method("Point", "get_x")
            .expect("method should be found");
        assert_eq!(meta.name, "get_x");
        assert!(meta.param_types.is_empty());
        assert!(matches!(
            meta.return_type.kind,
            TypeInfoKind::Number(NumberType::I32)
        ));
        assert!(meta.has_self);
        assert!(matches!(meta.visibility, Visibility::Public));
    }

    #[test]
    fn lookup_method_returns_associated_function_metadata() {
        let params = vec![make_i32_type(), make_i32_type()];
        let ret = TypeInfo {
            kind: TypeInfoKind::Custom("Point".to_string()),
            type_params: vec![],
        };
        let ctx = make_typed_context_with_method(
            "Point",
            "new",
            params,
            ret,
            Visibility::Public,
            false,
        );
        let meta = ctx
            .lookup_method("Point", "new")
            .expect("method should be found");
        assert_eq!(meta.name, "new");
        assert_eq!(meta.param_types.len(), 2);
        assert!(!meta.has_self);
        assert!(matches!(
            meta.return_type.kind,
            TypeInfoKind::Custom(ref name) if name == "Point"
        ));
    }

    #[test]
    fn lookup_method_preserves_visibility() {
        let ctx = make_typed_context_with_method(
            "Counter",
            "internal_helper",
            vec![],
            TypeInfo::default(),
            Visibility::Private,
            true,
        );
        let meta = ctx
            .lookup_method("Counter", "internal_helper")
            .expect("method should be found");
        assert!(matches!(meta.visibility, Visibility::Private));
    }

    #[test]
    fn lookup_method_multiple_methods_on_same_type() {
        let arena = AstArena::default();
        let mut ctx = TypedContext::new(arena);

        let sig_get_x = FuncInfo {
            name: "get_x".to_string(),
            type_params: vec![],
            param_types: vec![],
            param_names: vec![],
            return_type: make_i32_type(),
            visibility: Visibility::Public,
            definition_scope_id: 0,
            definition_location: inference_ast::nodes::Location::default(),
            kind: FuncKind::Local,
        };
        ctx.symbol_table
            .register_method("Point", sig_get_x, Visibility::Public, true)
            .expect("register get_x should succeed");

        let sig_get_y = FuncInfo {
            name: "get_y".to_string(),
            type_params: vec![],
            param_types: vec![],
            param_names: vec![],
            return_type: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I64),
                type_params: vec![],
            },
            visibility: Visibility::Public,
            definition_scope_id: 0,
            definition_location: inference_ast::nodes::Location::default(),
            kind: FuncKind::Local,
        };
        ctx.symbol_table
            .register_method("Point", sig_get_y, Visibility::Public, true)
            .expect("register get_y should succeed");

        let meta_x = ctx
            .lookup_method("Point", "get_x")
            .expect("get_x should be found");
        assert_eq!(meta_x.name, "get_x");
        assert!(matches!(
            meta_x.return_type.kind,
            TypeInfoKind::Number(NumberType::I32)
        ));

        let meta_y = ctx
            .lookup_method("Point", "get_y")
            .expect("get_y should be found");
        assert_eq!(meta_y.name, "get_y");
        assert!(matches!(
            meta_y.return_type.kind,
            TypeInfoKind::Number(NumberType::I64)
        ));
    }

    #[test]
    fn lookup_method_same_name_on_different_types() {
        let arena = AstArena::default();
        let mut ctx = TypedContext::new(arena);

        let sig_point = FuncInfo {
            name: "get_x".to_string(),
            type_params: vec![],
            param_types: vec![],
            param_names: vec![],
            return_type: make_i32_type(),
            visibility: Visibility::Public,
            definition_scope_id: 0,
            definition_location: inference_ast::nodes::Location::default(),
            kind: FuncKind::Local,
        };
        ctx.symbol_table
            .register_method("Point", sig_point, Visibility::Public, true)
            .expect("register Point::get_x should succeed");

        let sig_vector = FuncInfo {
            name: "get_x".to_string(),
            type_params: vec![],
            param_types: vec![],
            param_names: vec![],
            return_type: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I64),
                type_params: vec![],
            },
            visibility: Visibility::Private,
            definition_scope_id: 0,
            definition_location: inference_ast::nodes::Location::default(),
            kind: FuncKind::Local,
        };
        ctx.symbol_table
            .register_method("Vector", sig_vector, Visibility::Private, false)
            .expect("register Vector::get_x should succeed");

        let meta_point = ctx
            .lookup_method("Point", "get_x")
            .expect("Point::get_x should be found");
        assert_eq!(meta_point.name, "get_x");
        assert!(matches!(
            meta_point.return_type.kind,
            TypeInfoKind::Number(NumberType::I32)
        ));
        assert!(meta_point.has_self);
        assert!(matches!(meta_point.visibility, Visibility::Public));

        let meta_vector = ctx
            .lookup_method("Vector", "get_x")
            .expect("Vector::get_x should be found");
        assert_eq!(meta_vector.name, "get_x");
        assert!(matches!(
            meta_vector.return_type.kind,
            TypeInfoKind::Number(NumberType::I64)
        ));
        assert!(!meta_vector.has_self);
        assert!(matches!(meta_vector.visibility, Visibility::Private));
    }
}
