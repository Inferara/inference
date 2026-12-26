//! Shared AST walker with depth tracking for analysis rules.
//!
//! Extracts the traversal logic into a reusable function that any rule can
//! call with its own visitor closure. The walker resolves arena-indexed IDs
//! to access node data.

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, DefId, ExprId, NodeId, StmtId};
use inference_ast::nodes::{ArithMode, BlockKind, Def, Expr, GuardedOp, Stmt, UnaryOperatorKind};
use inference_type_checker::{ConstInt, StructInfo};
use inference_type_checker::type_info::{NumberType, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;

use crate::errors::NonDetBlockKind;

/// Context passed to visitor callbacks during AST walking.
pub(crate) struct WalkContext {
    pub loop_depth: u32,
    pub nondet_depth: u32,
    pub nondet_block_kind: Option<NonDetBlockKind>,
    /// Module path of the file whose body is currently being walked (empty for
    /// the entry file). A rule pairs each finding with this so the report names
    /// the file it belongs to.
    pub module_path: Vec<String>,
}

/// Walks all function bodies and calls `visitor` for every statement.
///
/// Uses `dyn FnMut` (not `impl FnMut`) to avoid monomorphization
/// bloat when called from hundreds of rules.
pub(crate) fn walk_function_bodies(
    typed_context: &TypedContext,
    visitor: &mut dyn FnMut(StmtId, &WalkContext),
) {
    let arena = typed_context.arena();
    let mut walk_ctx = WalkContext {
        loop_depth: 0,
        nondet_depth: 0,
        nondet_block_kind: None,
        module_path: Vec::new(),
    };

    for source_file in typed_context.source_files() {
        walk_ctx.module_path.clone_from(&source_file.module_path);
        for_each_function_body(arena, &source_file.defs, &mut |body_id| {
            assert_eq!(walk_ctx.loop_depth, 0, "loop_depth leaked");
            assert_eq!(walk_ctx.nondet_depth, 0, "nondet_depth leaked");
            assert!(walk_ctx.nondet_block_kind.is_none(), "nondet_block_kind leaked");
            walk_block(arena, body_id, &mut walk_ctx, visitor);
        });
    }
}

/// Calls `visitor` with every expression root in the program: each expression
/// a statement of a function body holds directly (see [`for_each_stmt_expr`]),
/// and the initializer of every module-scope `const`.
///
/// This is the entry point for a rule about an expression form. A module
/// constant's initializer is an expression context like any other: it is
/// computed under the same arithmetic a body is, so an index, a literal or an
/// operator in one means what it would in a body, and a rule that refuses a
/// form in a body refuses it there too. Going through here, a rule covers
/// initializers by construction and a new one cannot forget them (#529).
///
/// A rule that is about statements or control flow — where a `break` or a
/// `return` may stand, what an assignment's target is — has no initializer to
/// look at, and opts out by calling [`walk_function_bodies`] instead.
///
/// The [`WalkContext`] of an initializer has both depths at zero and no
/// non-deterministic block: a module scope is inside no loop and no block.
/// Roots are visited bodies first, then initializers, each in source order.
pub(crate) fn walk_expression_roots(
    typed_context: &TypedContext,
    visitor: &mut dyn FnMut(ExprId, &WalkContext),
) {
    let arena = typed_context.arena();
    walk_function_bodies(typed_context, &mut |stmt_id, walk_ctx| {
        for_each_stmt_expr(&arena[stmt_id].kind, arena, &mut |expr_id| {
            visitor(expr_id, walk_ctx);
        });
    });
    let mut walk_ctx = WalkContext {
        loop_depth: 0,
        nondet_depth: 0,
        nondet_block_kind: None,
        module_path: Vec::new(),
    };
    for_each_module_const_initializer(typed_context, &mut |expr_id, module_path| {
        walk_ctx.module_path.clear();
        walk_ctx.module_path.extend_from_slice(module_path);
        visitor(expr_id, &walk_ctx);
    });
}

/// Calls `visitor` with the initializer of every module-scope `const` and the
/// module path of the file it is declared in.
///
/// No function-body walk reaches these; [`walk_expression_roots`] is the walk
/// that visits them beside the bodies, and what an expression rule should use.
/// This is for a rule that treats an initializer differently from a body
/// expression. A `const` inside a `spec` block is not visited — A032 rejects
/// it before its initializer could mean anything.
pub(crate) fn for_each_module_const_initializer(
    typed_context: &TypedContext,
    visitor: &mut dyn FnMut(ExprId, &[String]),
) {
    let arena = typed_context.arena();
    for source_file in typed_context.source_files() {
        for &def_id in &source_file.defs {
            if let Def::Constant { value, .. } = &arena[def_id].kind {
                visitor(*value, &source_file.module_path);
            }
        }
    }
}

/// Extracts top-level expressions from a statement and calls the callback
/// for each one. Covers variable definitions, expression statements,
/// assignments, returns, asserts, if conditions, loop conditions, and
/// constant definitions. Does not recurse into sub-expressions.
pub(crate) fn for_each_stmt_expr(
    stmt: &Stmt,
    arena: &AstArena,
    callback: &mut dyn FnMut(ExprId),
) {
    match stmt {
        Stmt::VarDef {
            value: Some(expr_id),
            ..
        }
        | Stmt::Expr(expr_id) => callback(*expr_id),
        Stmt::Assign { left, right } => {
            callback(*left);
            callback(*right);
        }
        Stmt::Return { expr } | Stmt::Assert { expr } => callback(*expr),
        Stmt::If { condition, .. } => callback(*condition),
        Stmt::Loop {
            condition: Some(cond_expr),
            ..
        } => callback(*cond_expr),
        Stmt::ConstDef(def_id) => {
            if let Def::Constant { value, .. } = &arena[*def_id].kind {
                callback(*value);
            }
        }
        _ => {}
    }
}

/// Recursively visits all sub-expressions in pre-order, calling `visitor`
/// for every node including the root.
pub(crate) fn walk_expr(
    arena: &AstArena,
    expr_id: ExprId,
    visitor: &mut dyn FnMut(ExprId),
) {
    visitor(expr_id);
    expr_children(arena, expr_id, &mut |child| walk_expr(arena, child, visitor));
}

/// Applies `visit` to each expression `expr_id` holds directly.
///
/// The crate's single enumeration of an expression's children: every general
/// descent goes through it, so a scan cannot reach a shape its siblings miss.
pub(crate) fn expr_children(
    arena: &AstArena,
    expr_id: ExprId,
    visit: &mut dyn FnMut(ExprId),
) {
    match &arena[expr_id].kind {
        Expr::FunctionCall {
            function, args, ..
        } => {
            visit(*function);
            for (_, arg_expr) in args {
                visit(*arg_expr);
            }
        }
        Expr::Binary { left, right, .. } => {
            visit(*left);
            visit(*right);
        }
        Expr::PrefixUnary { expr, .. }
        | Expr::Parenthesized { expr }
        | Expr::ArithMode { expr, .. }
        | Expr::Cast { expr, .. }
        | Expr::MemberAccess { expr, .. }
        | Expr::TypeMemberAccess { expr, .. } => visit(*expr),
        Expr::ArrayIndexAccess { array, index } => {
            visit(*array);
            visit(*index);
        }
        Expr::StructLiteral { fields, .. } => {
            for (_, field_expr) in fields {
                visit(*field_expr);
            }
        }
        Expr::ArrayLiteral { elements } => {
            for elem in elements {
                visit(*elem);
            }
        }
        // The count is not visited: it is the array's length, an integer literal
        // the type checker has already held to the size rule, and is never
        // evaluated — it sits where a type's size does, which no rule walks.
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

/// The operator an arithmetic-mode annotation would govern at this node, or
/// `None` when the node is not one, for a rule that only asks whether there is
/// one.
///
/// A rule that needs the types asks [`TypedContext::governed_operator`]
/// directly. Its answer is the classifier the emitter asks as well, so what the
/// rules call a governed operator and what the emitter puts a guard on are one
/// set. A conversion is governed only when it can lose a value, and it is the
/// one operator whose result is measured against a type other than its
/// operand's: a rule asking whether a result fits reads the
/// [`target`](inference_type_checker::type_info::GovernedOperator::target),
/// never the source.
pub(crate) fn governed_operator(ctx: &TypedContext, expr_id: ExprId) -> Option<GuardedOp> {
    ctx.governed_operator(expr_id).map(|governed| governed.op)
}

/// Whether the literal text `value` names a number outside `number`'s range.
///
/// A022's whole condition, and the handoff A052 makes to it: an operation one of
/// whose operands is a literal this answers `true` for is already reported, on
/// that literal, so the operation says nothing further about it. Both rules read
/// it here rather than restating the comparison, so the one that steps aside
/// cannot start stepping aside for a shape the other has stopped covering.
///
/// A literal too large for [`ConstInt`] is out of range at every width, which is
/// the same reading the range comparison would give if the number could be held
/// to make it.
pub(crate) fn literal_leaves_range(value: &str, number: NumberType) -> bool {
    ConstInt::parse(value).is_none_or(|parsed| !number.range().contains(&parsed))
}

/// Whether any operator an arithmetic-mode annotation could govern is written
/// inside `expr_id`.
///
/// Containment, not government: an operator with a nearer annotation of its own
/// still counts, because the question this answers is whether the author wrote
/// arithmetic here at all. It does not look into a callee's body — the
/// annotation does not reach there either.
pub(crate) fn contains_governed_operator(ctx: &TypedContext, expr_id: ExprId) -> bool {
    let mut found = false;
    walk_expr(ctx.arena(), expr_id, &mut |node| {
        found = found || governed_operator(ctx, node).is_some();
    });
    found
}

/// Applies `visit` to every expression under `expr_id`, with the innermost
/// arithmetic-mode annotation enclosing it.
///
/// The enclosure is carried down exactly as lowering carries the mode: an
/// annotation replaces it for its own subtree, and the innermost one wins. The
/// enclosure handed to `visit` for an annotation node is the one *outside* it,
/// which is what a rule asking whether that annotation changes anything needs —
/// and it is the node rather than the mode, because such a rule also has to say
/// whether the mode it is comparing against came from source the author can see
/// or from the language's default.
pub(crate) fn walk_expr_with_arith_mode(
    arena: &AstArena,
    expr_id: ExprId,
    enclosing: Option<ExprId>,
    visit: &mut dyn FnMut(ExprId, Option<ExprId>),
) {
    visit(expr_id, enclosing);
    let inner = match &arena[expr_id].kind {
        Expr::ArithMode { .. } => Some(expr_id),
        _ => enclosing,
    };
    expr_children(arena, expr_id, &mut |child| {
        walk_expr_with_arith_mode(arena, child, inner, visit);
    });
}

/// The arithmetic mode in force under `enclosing`: the annotation's own mode, or
/// the language's default outside every annotation.
pub(crate) fn arith_mode_under(arena: &AstArena, enclosing: Option<ExprId>) -> ArithMode {
    match enclosing {
        Some(node) => match &arena[node].kind {
            Expr::ArithMode { mode, .. } => *mode,
            _ => ArithMode::DEFAULT,
        },
        None => ArithMode::DEFAULT,
    }
}

/// Returns the numeric literal a `-` is applied to but written apart from,
/// or `None` when `expr_id` is anything else.
///
/// This is A046's whole predicate, and the exact construct A022 hands over to
/// it: a `Neg` whose operand is *directly* a `NumberLiteral` — no parentheses
/// peeled — where the literal does not begin one byte after the minus. Both
/// rules read it from here so neither can drift into flagging a shape the other
/// has stopped covering.
///
/// Separation is measured on offsets rather than on the source text, which
/// analysis never sees: a `PrefixUnary` node starts at its operator, so the only
/// spelling in which the digits begin at `offset_start + 1` is the glued one.
/// Every kind of gap — a space, several, a newline, a line comment — puts them
/// further along, and none is distinguished from the others.
///
/// A literal whose own text carries a sign is excluded, because that is the
/// grammar's eager lexing of `--42` / `- -42` and belongs to A033: `--42` is
/// already glued and would be excluded by the offsets alone, but the spaced
/// `- -42` is not, and A046's advice there ("write `--42`") would recommend a
/// form A033 rejects. Restricting the predicate to an unsigned literal keeps the
/// two rules disjoint by construction: A033 owns every doubled sign, A046 owns
/// the single detached one.
pub(crate) fn separated_negated_literal(arena: &AstArena, expr_id: ExprId) -> Option<ExprId> {
    let Expr::PrefixUnary {
        op: UnaryOperatorKind::Neg,
        expr: operand,
    } = &arena[expr_id].kind
    else {
        return None;
    };
    let Expr::NumberLiteral { value } = &arena[*operand].kind else {
        return None;
    };
    let separated =
        arena[*operand].location.offset_start > arena[expr_id].location.offset_start + 1;
    (separated && !value.starts_with('-')).then_some(*operand)
}

/// Returns how many array layers deep a type is.
///
/// `[i32; 3]` => 1, `[[i32; 3]; 2]` => 2, `[[[i32; 2]; 3]; 4]` => 3,
/// `i32` / `Point` => 0.
pub(crate) fn array_nesting_depth(kind: &TypeInfoKind) -> u32 {
    match kind {
        TypeInfoKind::Array(elem, _) => 1 + array_nesting_depth(&elem.kind),
        _ => 0,
    }
}

/// The element type at the bottom of any array nesting.
///
/// `[i32; 3]` and `[[i32; 2]; 3]` both yield `i32`; a kind that is not an array
/// is returned unchanged, so a caller can apply it unconditionally.
///
/// An array type is never a value position on its own — it always sits inside a
/// binding, a parameter, a return type, or a field — so a rule that rejects a
/// type wherever a value of it could appear asks its question of the element,
/// and reports the annotation that carries it once rather than once per layer.
#[must_use = "this is a pure projection with no side effects"]
pub(crate) fn innermost_element(kind: &TypeInfoKind) -> &TypeInfoKind {
    match kind {
        TypeInfoKind::Array(elem, _) => innermost_element(&elem.kind),
        _ => kind,
    }
}

/// Returns true if a *field's* type is compound: a struct, or an array whose
/// innermost element type is compound. Scalar arrays like `[i32; 3]` and
/// multidimensional scalar arrays like `[[i32; 3]; 2]` are not compound.
///
/// A bare name is compound when it *names a struct*, which is not the same
/// question as whether it fails to name an enum. The type checker rewrites every
/// field-type name that resolves to a struct or an enum into
/// [`TypeInfoKind::Struct`] or [`TypeInfoKind::Enum`] before analysis runs, so a
/// name still spelled `Custom` here is one it canonicalizes into nothing — a
/// `spec` block's name is one such — and none of those describes bytes at all,
/// let alone compound ones. Answering yes reports nesting the program does not
/// have, and reports it ahead of the message that names the real reason: code
/// generation refuses such a field wherever its struct's layout is computed, at
/// a signature, a frame slot or a field access. A declaration no layout reaches
/// is accepted today, by this rule and by code generation alike; no rule owns
/// that gap, and answering yes here would not close it, only mislabel it.
#[must_use]
fn is_compound_field_type(ctx: &TypedContext, kind: &TypeInfoKind) -> bool {
    match kind {
        TypeInfoKind::Struct(_, _) => true,
        TypeInfoKind::Custom(name) => ctx.lookup_struct(name).is_some(),
        TypeInfoKind::Array(elem, _) => is_compound_field_type(ctx, &elem.kind),
        _ => false,
    }
}

/// Returns true if a compound type contains fields that are unsupported
/// for struct uzumaki lowering.
///
/// - **Struct/Custom**: looks up the struct definition and checks whether any
///   of its fields are nested structs, arrays of structs, or multidimensional
///   arrays (nesting depth > 1). Fields that are 1D scalar arrays (e.g.
///   `[i32; 3]`) are not considered compound.
/// - **Array**: recurses into the element type.
/// - **Scalars**: returns false.
#[must_use]
pub(crate) fn has_compound_fields(ctx: &TypedContext, kind: &TypeInfoKind) -> bool {
    match kind {
        // A resolved struct carries its canonical, file-qualified key; look it up
        // by that key so a field typed as a cross-file struct reaches the right
        // definition. A same-named struct in another file has a distinct key, so a
        // bare-name lookup would otherwise land on the wrong struct and misjudge
        // its nesting depth. `Custom` is an unresolved name with no key, for which
        // the bare name is the only handle.
        TypeInfoKind::Struct(_, key) => ctx
            .lookup_struct(key)
            .is_some_and(|s| struct_has_compound_field(ctx, &s)),
        TypeInfoKind::Custom(name) => ctx
            .lookup_struct(name)
            .is_some_and(|s| struct_has_compound_field(ctx, &s)),
        TypeInfoKind::Array(elem, _) => has_compound_fields(ctx, &elem.kind),
        _ => false,
    }
}

/// Whether any field of `s` is itself a compound type (a struct, an array of
/// structs, or a multidimensional array), which would push nesting past the one
/// supported level.
#[must_use = "this is a pure check with no side effects"]
fn struct_has_compound_field(ctx: &TypedContext, s: &StructInfo) -> bool {
    s.fields.iter().any(|f| match &f.type_info.kind {
        TypeInfoKind::Struct(_, _) => true,
        TypeInfoKind::Custom(n) => ctx.lookup_struct(n).is_some(),
        TypeInfoKind::Array(_, _) => {
            is_compound_field_type(ctx, &f.type_info.kind)
                || array_nesting_depth(&f.type_info.kind) > 1
        }
        _ => false,
    })
}

/// Returns the bare name of the field-less struct a type is, or is an array of
/// at any nesting depth — `None` for every other type.
///
/// This is A045's whole predicate. A struct with no fields occupies zero bytes,
/// and an array is zero-sized exactly when its element type is (array lengths are
/// required to be positive), so looking through [`TypeInfoKind::Array`] at every
/// depth and testing `fields.is_empty()` on the leaf covers both. No transitive
/// size computation is needed: A045 also rejects a field-less struct as the type
/// of a struct *field*, so in any accepted program a struct is zero-sized if and
/// only if it has no fields.
///
/// All four type carriers are resolved, because a rule reading raw signature
/// annotations meets each of them: a resolved `Struct` carries its canonical,
/// file-qualified key and is looked up by that key alone — the key a resolved
/// carrier holds is by construction one the struct is registered under, so key
/// lookup is complete, and falling back to the bare name could only add a path
/// to a same-named struct in *another* file, which is exactly what the key
/// exists to distinguish; `Custom` is an unresolved name whose only handle is
/// the bare name, resolved against the referencing file; and a
/// `::`-qualified annotation carries an unresolved path resolved against that
/// same file. Enums, scalars, and names that resolve to nothing yield `None`.
///
/// The returned name is the struct's bare name, which is how the source spells
/// it — never the canonical key, which is file-qualified and would read as noise
/// in a diagnostic.
pub(crate) fn fieldless_struct_name(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
) -> Option<String> {
    let info = match kind {
        TypeInfoKind::Struct(_, key) => ctx.lookup_struct(key),
        TypeInfoKind::Custom(name) => ctx.lookup_struct_in(name, module_path),
        TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => ctx
            .resolve_struct_by_qualified_path(
                &path
                    .split("::")
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                module_path,
            )
            .map(|(info, _key)| info),
        TypeInfoKind::Array(elem, _) => {
            return fieldless_struct_name(ctx, &elem.kind, module_path);
        }
        _ => None,
    }?;
    info.fields.is_empty().then_some(info.name)
}

/// Classifies the `Custom`-named type carried by an uzumaki (`@`) node as
/// struct-like (`true`) or enum-like (`false`), for the "needs a named frame
/// slot" rules (A038/A039/A040).
///
/// The `debug_assert!` encodes an invariant those rules rely on: a `@` node
/// never reaches classification carrying a bare *enum*-named `Custom`. Every
/// site that types a `@` routes the type through `resolve_custom_type*`, so an
/// enum canonicalizes to `TypeInfoKind::Enum` first and only struct-like (or
/// genuinely unresolved) names remain as `Custom`. A future `@` position that
/// types from a raw, unresolved annotation would trip this. In release builds
/// the `lookup_enum` result is still returned, so behaviour is unchanged.
pub(crate) fn uzumaki_custom_is_struct_like(ctx: &TypedContext, name: &str) -> bool {
    let is_struct_like = ctx.lookup_enum(name).is_none();
    debug_assert!(
        is_struct_like,
        "uzumaki (@) node typed as Custom(`{name}`) that resolves to an enum; enums must \
         canonicalize to TypeInfoKind::Enum before classification (every @-typing site \
         resolves through resolve_custom_type*)"
    );
    is_struct_like
}

/// Returns `true` when `expr_id` is a function call that returns a compound
/// type (array, struct, or custom). Used by multiple rules to detect sret
/// calling convention restrictions.
pub(crate) fn is_compound_returning_call(ctx: &TypedContext, expr_id: ExprId) -> bool {
    if !matches!(ctx.arena()[expr_id].kind, Expr::FunctionCall { .. }) {
        return false;
    }
    if let Some(ti) = ctx.get_node_typeinfo(NodeId::Expr(expr_id)) {
        match &ti.kind {
            TypeInfoKind::Array(_, _) | TypeInfoKind::Struct(_, _) => true,
            TypeInfoKind::Custom(name) => ctx.lookup_enum(name).is_none(),
            _ => false,
        }
    } else {
        false
    }
}

/// Checks whether a loop body contains at least one `break` that targets
/// the current loop (not a nested inner loop).
///
/// This function scans the body recursively but:
/// - Does NOT recurse into nested `Loop` statement bodies (break there targets the nested loop)
/// - Does NOT recurse into non-det block bodies (break inside non-det is prohibited)
/// - DOES recurse into `if/else` arms and regular `Block` statements
pub(crate) fn contains_break_for_this_loop(arena: &AstArena, block_id: BlockId) -> bool {
    let block = &arena[block_id];
    if block.block_kind != BlockKind::Regular {
        return false;
    }
    block
        .stmts
        .iter()
        .any(|&sid| contains_break_in_stmt(arena, sid))
}

fn contains_break_in_stmt(arena: &AstArena, stmt_id: StmtId) -> bool {
    match &arena[stmt_id].kind {
        Stmt::Break => true,
        Stmt::If {
            then_block,
            else_block,
            ..
        } => {
            contains_break_for_this_loop(arena, *then_block)
                || else_block.is_some_and(|b| contains_break_for_this_loop(arena, b))
        }
        Stmt::Block(block_id) => {
            let block = &arena[*block_id];
            if block.block_kind != BlockKind::Regular {
                return false;
            }
            block
                .stmts
                .iter()
                .any(|&sid| contains_break_in_stmt(arena, sid))
        }
        Stmt::Loop { .. }
        | Stmt::Return { .. }
        | Stmt::Assign { .. }
        | Stmt::Expr(_)
        | Stmt::VarDef { .. }
        | Stmt::Assert { .. }
        | Stmt::ConstDef(_) => false,
    }
}

/// Recursively visits every statement in a single block, calling `visitor`
/// for each one. Unlike [`walk_function_bodies`], this walks one body in
/// isolation and tracks no loop/non-det depth — for rules that maintain their
/// own per-body context (e.g. an enclosing-scope stack) across the traversal.
pub(crate) fn walk_block_stmts(
    arena: &AstArena,
    block_id: BlockId,
    visitor: &mut dyn FnMut(StmtId),
) {
    for &stmt_id in &arena[block_id].stmts {
        walk_stmt_recursive(arena, stmt_id, visitor);
    }
}

fn walk_stmt_recursive(
    arena: &AstArena,
    stmt_id: StmtId,
    visitor: &mut dyn FnMut(StmtId),
) {
    visitor(stmt_id);
    match &arena[stmt_id].kind {
        Stmt::Loop { body, .. } | Stmt::Block(body) => {
            walk_block_stmts(arena, *body, visitor);
        }
        Stmt::If {
            then_block,
            else_block,
            ..
        } => {
            walk_block_stmts(arena, *then_block, visitor);
            if let Some(else_id) = else_block {
                walk_block_stmts(arena, *else_id, visitor);
            }
        }
        Stmt::Assign { .. }
        | Stmt::Return { .. }
        | Stmt::Break
        | Stmt::Expr(_)
        | Stmt::VarDef { .. }
        | Stmt::Assert { .. }
        | Stmt::ConstDef(_) => {}
    }
}

/// Where a function body was declared, which decides whether code generation
/// ever lowers it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BodyScope {
    /// Declared outside every `spec` block.
    Executable,
    /// Declared inside a `spec` block, directly or as a method of a struct
    /// declared there.
    Specification,
}

/// Calls `callback` once for every function body in `def_ids`, wherever it was
/// declared.
///
/// A free function, a struct method and anything a `spec` block encloses all
/// reach the callback; the descent into a `spec` is recursive, so a struct
/// declared there carries its methods along. The scope each body was found in
/// is discarded, which is the whole difference from
/// [`for_each_lowered_function_body`]: a rule reaching for this one is asking
/// about every body the source declares, not about the ones that run.
pub(crate) fn for_each_function_body(
    arena: &AstArena,
    def_ids: &[DefId],
    callback: &mut dyn FnMut(BlockId),
) {
    for_each_function_body_in_scope(arena, def_ids, BodyScope::Executable, &mut |body, _| {
        callback(body);
    });
}

/// [`for_each_function_body`], restricted to the bodies code generation lowers.
///
/// A specification function's body reaches WebAssembly only when its quantifier
/// is `exists` or `unique`: those are compiled and reduced by their own
/// obligation. A `forall`-quantified body and an unquantified one become
/// *terms* — the translator turns each into an obligation and emits no
/// instruction for it, in either compilation mode — so nothing written there
/// ever runs, and a rule whose finding is about what happens at run time has
/// nothing to say about them.
///
/// The distinction is the body's own quantifier, the way the proof-mode rules
/// key theirs, rather than lexical containment in `spec { }`: a struct declared
/// inside a `spec` carries its methods into the same scope, and each is judged
/// by its own body.
pub(crate) fn for_each_lowered_function_body(
    arena: &AstArena,
    def_ids: &[DefId],
    callback: &mut dyn FnMut(BlockId),
) {
    for_each_function_body_in_scope(arena, def_ids, BodyScope::Executable, &mut |body, scope| {
        let lowered = scope == BodyScope::Executable
            || matches!(
                arena[body].block_kind,
                BlockKind::Exists | BlockKind::Unique
            );
        if lowered {
            callback(body);
        }
    });
}

/// [`for_each_function_body`], restricted to the bodies declared outside every
/// `spec` block.
///
/// These are the program's own code: every one of them is lowered and runs as
/// written. A specification body that is lowered too — an `exists` or `unique`
/// one — is still a specification, where an `assert` is part of what the
/// specification claims rather than a check the program makes.
pub(crate) fn for_each_executable_function_body(
    arena: &AstArena,
    def_ids: &[DefId],
    callback: &mut dyn FnMut(BlockId),
) {
    for_each_function_body_in_scope(arena, def_ids, BodyScope::Executable, &mut |body, scope| {
        if scope == BodyScope::Executable {
            callback(body);
        }
    });
}

/// The one descent over definitions, carrying the scope each body was found in.
fn for_each_function_body_in_scope(
    arena: &AstArena,
    def_ids: &[DefId],
    scope: BodyScope,
    callback: &mut dyn FnMut(BlockId, BodyScope),
) {
    for &def_id in def_ids {
        match &arena[def_id].kind {
            Def::Function { body, .. } => {
                callback(*body, scope);
            }
            Def::Struct { methods, .. } => {
                for &method_id in methods {
                    if let Def::Function { body, .. } = &arena[method_id].kind {
                        callback(*body, scope);
                    }
                }
            }
            Def::Spec { defs, .. } => {
                for_each_function_body_in_scope(
                    arena,
                    defs,
                    BodyScope::Specification,
                    callback,
                );
            }
            Def::Enum { .. }
            | Def::Constant { .. }
            | Def::ExternFunction { .. } => {}
        }
    }
}

fn walk_block(
    arena: &AstArena,
    block_id: BlockId,
    ctx: &mut WalkContext,
    visitor: &mut dyn FnMut(StmtId, &WalkContext),
) {
    let block = &arena[block_id];
    if let Some(kind) = NonDetBlockKind::from_block_kind(block.block_kind) {
        let prev_kind = ctx.nondet_block_kind;
        ctx.nondet_block_kind = Some(kind);
        ctx.nondet_depth += 1;
        walk_statements(arena, &block.stmts, ctx, visitor);
        ctx.nondet_depth -= 1;
        ctx.nondet_block_kind = prev_kind;
    } else {
        walk_statements(arena, &block.stmts, ctx, visitor);
    }
}

fn walk_statements(
    arena: &AstArena,
    stmt_ids: &[StmtId],
    ctx: &mut WalkContext,
    visitor: &mut dyn FnMut(StmtId, &WalkContext),
) {
    for &stmt_id in stmt_ids {
        walk_statement(arena, stmt_id, ctx, visitor);
    }
}

fn walk_statement(
    arena: &AstArena,
    stmt_id: StmtId,
    ctx: &mut WalkContext,
    visitor: &mut dyn FnMut(StmtId, &WalkContext),
) {
    // Pre-order: call visitor BEFORE recursing into children.
    visitor(stmt_id, ctx);

    match &arena[stmt_id].kind {
        Stmt::Loop { body, .. } => {
            ctx.loop_depth += 1;
            walk_block(arena, *body, ctx, visitor);
            ctx.loop_depth -= 1;
        }
        Stmt::If {
            then_block,
            else_block,
            ..
        } => {
            walk_block(arena, *then_block, ctx, visitor);
            if let Some(else_id) = else_block {
                walk_block(arena, *else_id, ctx, visitor);
            }
        }
        Stmt::Block(block_id) => {
            walk_block(arena, *block_id, ctx, visitor);
        }
        Stmt::Assign { .. }
        | Stmt::Return { .. }
        | Stmt::Break
        | Stmt::Expr(_)
        | Stmt::VarDef { .. }
        | Stmt::Assert { .. }
        | Stmt::ConstDef(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inference_ast::arena::AstArena;
    use inference_ast::ids::*;
    use inference_ast::nodes::*;
    use inference_type_checker::type_info::{NumberType, TypeInfo};

    fn dummy_location() -> Location {
        Location::default()
    }

    fn alloc_ident(arena: &mut AstArena, name: &str) -> IdentId {
        arena.idents.alloc(Ident {
            location: dummy_location(),
            name: name.to_string(),
        })
    }

    fn alloc_break_block(arena: &mut AstArena) -> BlockId {
        let break_stmt = arena.stmts.alloc(StmtData {
            location: dummy_location(),
            kind: Stmt::Break,
        });
        arena.blocks.alloc(BlockData {
            location: dummy_location(),
            block_kind: BlockKind::Regular,
            stmts: vec![break_stmt],
        })
    }

    fn alloc_unit_type(arena: &mut AstArena) -> TypeId {
        arena.types.alloc(TypeData {
            location: dummy_location(),
            kind: TypeNode::Simple(SimpleTypeKind::Unit),
        })
    }

    fn alloc_function_with_break(arena: &mut AstArena, name: &str) -> DefId {
        let name_id = alloc_ident(arena, name);
        let body_id = alloc_break_block(arena);
        arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Function {
                name: name_id,
                vis: Visibility::default(),
                type_params: vec![],
                args: vec![],
                returns: None,
                body: body_id,
            },
        })
    }

    /// The entry file's (empty) module path: `register_test_struct` keys a
    /// struct by its bare name, which is its canonical key in a single file.
    const NO_PATH: &[String] = &[];

    /// Builds a `TypedContext` with the given structs and enums registered,
    /// mirroring the `register_test_struct` pattern used by other rule tests.
    fn ctx_with_types(
        structs: &[(&str, &[(&str, TypeInfoKind)])],
        enums: &[(&str, &[&str])],
    ) -> TypedContext {
        let mut ctx = TypedContext::default();
        for (name, fields) in structs {
            let field_specs: Vec<_> = fields
                .iter()
                .map(|(field_name, kind)| {
                    (
                        (*field_name).to_string(),
                        TypeInfo {
                            kind: kind.clone(),
                            type_params: vec![],
                        },
                    )
                })
                .collect();
            ctx.register_test_struct(name, &field_specs).unwrap();
        }
        for (name, variants) in enums {
            ctx.register_test_enum(name, variants).unwrap();
        }
        ctx
    }

    fn array_of(kind: TypeInfoKind, length: u32) -> TypeInfoKind {
        TypeInfoKind::Array(
            Box::new(TypeInfo {
                kind,
                type_params: vec![],
            }),
            length,
        )
    }

    #[test]
    fn fieldless_struct_name_detects_struct_with_no_fields() {
        let ctx = ctx_with_types(&[("E", &[])], &[]);
        assert_eq!(
            fieldless_struct_name(&ctx, &TypeInfoKind::Custom("E".to_string()), NO_PATH),
            Some("E".to_string()),
            "a bare name resolving to a field-less struct must be detected"
        );
        assert_eq!(
            fieldless_struct_name(
                &ctx,
                &TypeInfoKind::Struct("E".to_string(), "E".to_string()),
                NO_PATH
            ),
            Some("E".to_string()),
            "a resolved struct type carrying a canonical key must be detected"
        );
    }

    #[test]
    fn fieldless_struct_name_ignores_struct_with_fields() {
        let ctx = ctx_with_types(
            &[("P", &[("x", TypeInfoKind::Number(NumberType::I32))])],
            &[],
        );
        assert_eq!(
            fieldless_struct_name(&ctx, &TypeInfoKind::Custom("P".to_string()), NO_PATH),
            None,
            "a struct with one field is not zero-sized"
        );
    }

    #[test]
    fn fieldless_struct_name_sees_through_array_nesting() {
        let ctx = ctx_with_types(&[("E", &[])], &[]);
        let e = || TypeInfoKind::Custom("E".to_string());
        assert_eq!(
            fieldless_struct_name(&ctx, &array_of(e(), 3), NO_PATH),
            Some("E".to_string()),
            "`[E; 3]` is zero-sized because its element type is"
        );
        assert_eq!(
            fieldless_struct_name(&ctx, &array_of(array_of(e(), 2), 3), NO_PATH),
            Some("E".to_string()),
            "the predicate must recurse past one array layer"
        );
        assert_eq!(
            fieldless_struct_name(
                &ctx,
                &array_of(TypeInfoKind::Number(NumberType::I32), 3),
                NO_PATH
            ),
            None,
            "an array of a scalar is never zero-sized"
        );
    }

    #[test]
    fn innermost_element_peels_every_array_layer() {
        let i32_kind = TypeInfoKind::Number(NumberType::I32);
        assert_eq!(
            innermost_element(&array_of(i32_kind.clone(), 3)),
            &i32_kind,
            "`[i32; 3]` must yield its element type"
        );
        assert_eq!(
            innermost_element(&array_of(
                array_of(array_of(i32_kind.clone(), 2), 3),
                4
            )),
            &i32_kind,
            "peeling must recurse past the outermost layer, not stop at it"
        );
    }

    #[test]
    fn innermost_element_returns_a_non_array_unchanged() {
        let string_kind = TypeInfoKind::String;
        assert_eq!(
            innermost_element(&string_kind),
            &string_kind,
            "a scalar carries no nesting and must be returned as it stands"
        );
        let struct_kind = TypeInfoKind::Struct("P".to_string(), "P".to_string());
        assert_eq!(
            innermost_element(&struct_kind),
            &struct_kind,
            "a named type is a leaf, so a caller may apply the peel unconditionally"
        );
    }

    #[test]
    fn fieldless_struct_name_returns_none_for_scalars_bool_and_enum() {
        let ctx = ctx_with_types(
            &[("E", &[])],
            &[("Color", &["Red", "Green"]), ("Never", &[])],
        );
        for &number_type in NumberType::ALL {
            assert_eq!(
                fieldless_struct_name(&ctx, &TypeInfoKind::Number(number_type), NO_PATH),
                None,
                "{number_type:?} is a scalar, never zero-sized"
            );
        }
        assert_eq!(
            fieldless_struct_name(&ctx, &TypeInfoKind::Bool, NO_PATH),
            None
        );
        // An enum lowers to a 4-byte tag regardless of variant count, so even a
        // variantless one is not zero-sized — through either carrier.
        for kind in [
            TypeInfoKind::Custom("Color".to_string()),
            TypeInfoKind::Custom("Never".to_string()),
            TypeInfoKind::Enum("Never".to_string(), "Never".to_string()),
        ] {
            assert_eq!(
                fieldless_struct_name(&ctx, &kind, NO_PATH),
                None,
                "an enum is never zero-sized, got a hit for {kind:?}"
            );
        }
    }

    #[test]
    fn fieldless_struct_name_returns_none_for_unresolved_custom_name() {
        let ctx = ctx_with_types(&[("E", &[])], &[]);
        assert_eq!(
            fieldless_struct_name(&ctx, &TypeInfoKind::Custom("Nope".to_string()), NO_PATH),
            None,
            "an unresolved name must yield None rather than panicking"
        );
        assert_eq!(
            fieldless_struct_name(&ctx, &TypeInfoKind::Generic("T".to_string()), NO_PATH),
            None,
            "a generic type parameter never names a struct"
        );
    }

    /// Builds `<op> <literal>` with the operator at `op_start` and the literal
    /// at `literal_start` — the two offsets are the whole of what the predicate
    /// reads. Returns the operator node and its operand.
    fn alloc_negation(
        arena: &mut AstArena,
        op: UnaryOperatorKind,
        op_start: u32,
        literal: &str,
        literal_start: u32,
    ) -> (ExprId, ExprId) {
        let width = u32::try_from(literal.len()).expect("test literal fits a u32 span");
        let operand = arena.exprs.alloc(ExprData {
            location: Location::new(
                literal_start,
                literal_start + width,
                1,
                literal_start + 1,
                1,
                literal_start + 1 + width,
            ),
            kind: Expr::NumberLiteral {
                value: literal.to_string(),
            },
        });
        let negation = arena.exprs.alloc(ExprData {
            location: Location::new(op_start, literal_start, 1, op_start + 1, 1, op_start + 2),
            kind: Expr::PrefixUnary { expr: operand, op },
        });
        (negation, operand)
    }

    #[test]
    fn separated_negated_literal_measures_the_gap_at_one_byte() {
        // `-42` never reaches the predicate as a negation (the lexer folds it
        // into one token), but `--42` does, glued: the digits begin exactly one
        // byte after the minus. That boundary is what separates A033's subject
        // from A046's, so it is pinned on both sides.
        let mut arena = AstArena::default();
        let (glued, _) = alloc_negation(&mut arena, UnaryOperatorKind::Neg, 0, "42", 1);
        assert_eq!(
            separated_negated_literal(&arena, glued),
            None,
            "a literal beginning one byte after the minus is written glued"
        );
        let (spaced, spaced_literal) =
            alloc_negation(&mut arena, UnaryOperatorKind::Neg, 0, "42", 2);
        assert_eq!(
            separated_negated_literal(&arena, spaced),
            Some(spaced_literal),
            "one space is already a separation, and the operand is what A022 skips"
        );
        let (far, far_literal) = alloc_negation(&mut arena, UnaryOperatorKind::Neg, 0, "42", 40);
        assert_eq!(
            separated_negated_literal(&arena, far),
            Some(far_literal),
            "a newline or a comment is no different from a space"
        );
    }

    #[test]
    fn separated_negated_literal_ignores_a_signed_literal() {
        // `- -42` is separated, but the operand carries its own sign: that is
        // A033's doubled-operator subject, and A046's advice there would spell
        // out a form A033 rejects.
        let mut arena = AstArena::default();
        let (doubled, _) = alloc_negation(&mut arena, UnaryOperatorKind::Neg, 0, "-42", 2);
        assert_eq!(separated_negated_literal(&arena, doubled), None);
    }

    #[test]
    fn separated_negated_literal_ignores_other_operators() {
        // Only `-` is folded into a literal by the lexer, so only `-` has a
        // second spelling to remove.
        let mut arena = AstArena::default();
        for op in [UnaryOperatorKind::Not, UnaryOperatorKind::BitNot] {
            let (expr, _) = alloc_negation(&mut arena, op.clone(), 0, "42", 2);
            assert_eq!(
                separated_negated_literal(&arena, expr),
                None,
                "`{op:?}` is out of scope"
            );
        }
    }

    #[test]
    fn separated_negated_literal_ignores_a_non_literal_operand() {
        // Negating a value has no glued spelling to prefer.
        let mut arena = AstArena::default();
        let name = alloc_ident(&mut arena, "x");
        let operand = arena.exprs.alloc(ExprData {
            location: Location::new(2, 3, 1, 3, 1, 4),
            kind: Expr::Identifier(name),
        });
        let expr = arena.exprs.alloc(ExprData {
            location: Location::new(0, 3, 1, 1, 1, 2),
            kind: Expr::PrefixUnary {
                expr: operand,
                op: UnaryOperatorKind::Neg,
            },
        });
        assert_eq!(separated_negated_literal(&arena, expr), None);
    }

    #[test]
    fn for_each_function_body_visits_free_function() {
        let mut arena = AstArena::default();
        let def_id = alloc_function_with_break(&mut arena, "free_fn");
        let mut count = 0;
        for_each_function_body(&arena, &[def_id], &mut |_body| {
            count += 1;
        });
        assert_eq!(count, 1, "should visit 1 free function body");
    }

    #[test]
    fn for_each_function_body_visits_struct_methods() {
        let mut arena = AstArena::default();
        let method_a = alloc_function_with_break(&mut arena, "method_a");
        let method_b = alloc_function_with_break(&mut arena, "method_b");
        let struct_name = alloc_ident(&mut arena, "Foo");
        let struct_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Struct {
                name: struct_name,
                vis: Visibility::default(),
                fields: vec![],
                methods: vec![method_a, method_b],
            },
        });
        let mut count = 0;
        for_each_function_body(&arena, &[struct_def], &mut |_body| {
            count += 1;
        });
        assert_eq!(count, 2, "should visit 2 struct method bodies");
    }

    #[test]
    fn for_each_function_body_visits_spec_functions() {
        let mut arena = AstArena::default();
        let check_fn = alloc_function_with_break(&mut arena, "check");
        let spec_name = alloc_ident(&mut arena, "MySpec");
        let spec_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Spec {
                name: spec_name,
                vis: Visibility::default(),
                defs: vec![check_fn],
            },
        });
        let mut count = 0;
        for_each_function_body(&arena, &[spec_def], &mut |_body| {
            count += 1;
        });
        assert_eq!(count, 1, "should visit 1 spec function body");
    }

    #[test]
    fn for_each_function_body_visits_spec_nested_struct_method() {
        let mut arena = AstArena::default();
        let method = alloc_function_with_break(&mut arena, "method");
        let inner_struct_name = alloc_ident(&mut arena, "Inner");
        let inner_struct = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Struct {
                name: inner_struct_name,
                vis: Visibility::default(),
                fields: vec![],
                methods: vec![method],
            },
        });
        let spec_name = alloc_ident(&mut arena, "MySpec");
        let spec_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Spec {
                name: spec_name,
                vis: Visibility::default(),
                defs: vec![inner_struct],
            },
        });
        let mut count = 0;
        for_each_function_body(&arena, &[spec_def], &mut |_body| {
            count += 1;
        });
        assert_eq!(
            count, 1,
            "should visit struct method inside spec definition"
        );
    }

    #[test]
    fn for_each_function_body_skips_non_function_definitions() {
        let mut arena = AstArena::default();
        let color_name = alloc_ident(&mut arena, "Color");
        let enum_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Enum {
                name: color_name,
                vis: Visibility::default(),
                variants: vec![],
            },
        });
        let max_name = alloc_ident(&mut arena, "MAX");
        let unit_type = alloc_unit_type(&mut arena);
        let value_expr = arena.exprs.alloc(ExprData {
            location: dummy_location(),
            kind: Expr::NumberLiteral {
                value: "42".to_string(),
            },
        });
        let const_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Constant {
                name: max_name,
                vis: Visibility::default(),
                ty: unit_type,
                value: value_expr,
            },
        });
        let mut count = 0;
        for_each_function_body(&arena, &[enum_def, const_def], &mut |_body| {
            count += 1;
        });
        assert_eq!(
            count, 0,
            "should not visit bodies for enum or constant definitions"
        );
    }

    #[test]
    fn for_each_function_body_mixed_definitions() {
        let mut arena = AstArena::default();
        let free_fn = alloc_function_with_break(&mut arena, "free_fn");

        let struct_method = alloc_function_with_break(&mut arena, "method");
        let foo_name = alloc_ident(&mut arena, "Foo");
        let struct_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Struct {
                name: foo_name,
                vis: Visibility::default(),
                fields: vec![],
                methods: vec![struct_method],
            },
        });

        let spec_check = alloc_function_with_break(&mut arena, "check");
        let spec_name = alloc_ident(&mut arena, "MySpec");
        let spec_def = arena.defs.alloc(DefData {
            location: dummy_location(),
            kind: Def::Spec {
                name: spec_name,
                vis: Visibility::default(),
                defs: vec![spec_check],
            },
        });

        let mut count = 0;
        for_each_function_body(&arena, &[free_fn, struct_def, spec_def], &mut |_body| {
            count += 1;
        });
        assert_eq!(
            count, 3,
            "should visit: 1 free fn + 1 struct method + 1 spec fn = 3"
        );
    }
}
