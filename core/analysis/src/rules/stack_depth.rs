//! A036: Cumulative shadow-stack depth must not exceed the stack budget.
//!
//! Inference compiles to WebAssembly with a downward-growing shadow stack
//! (`__stack_pointer`) whose size the build's [`AnalysisOptions::layout`]
//! decides once the program's static data is placed above it: the size the
//! build asks for, or the default 64 KiB less whatever the constant data needs
//! when the memory has no other room (see `MemoryLayout::with_static_data`).
//! Only functions that allocate array or struct frames consume it; scalar locals
//! live in WASM locals and never touch linear memory. The one scalar exception
//! is a call to a function returning a 128-bit integer, and a 128-bit `*`, `/`
//! or `%`, which calls a routine the compiler synthesizes: the callee stores
//! the result through a pointer into a staging region of the caller's frame,
//! 16 bytes, or 32 for a quotient and its remainder. Code generation refuses a
//! single frame larger than the whole stack, but the *cumulative* depth across a
//! call chain is unchecked there and would only trap opaquely at runtime (an
//! out-of-bounds store in the frame prologue's zero-fill).
//!
//! Together with A058, which judges the stack and the static data against the
//! memory's pages, this proves the program's whole static footprint fits the
//! memory it declares: the deepest chain fits the stack, and the stack and the
//! data fit the pages. Nothing else in linear memory is ever allocated.
//!
//! Because A035 forbids recursion, the whole-program call graph is a DAG, so the
//! worst-case shadow-stack usage is the **maximum-weight root-to-leaf path**,
//! where each node's weight is its frame size. This rule computes that
//! maximum and emits a compile-time error naming the offending chain when it
//! exceeds the budget.
//!
//! # The Stellar contract wrapper
//!
//! At [`TargetName::Stellar`] each exported function is called by a wrapper that
//! is added after code generation, so it is no node of this graph. The wrapper
//! of a method returning a 128-bit integer lowers the stack pointer by
//! [`STELLAR_RESULT_SLOT_BYTES`] and lends the method those bytes to store its
//! result in. The rule charges them as a frame of their own ahead of the
//! method's, on a chain that starts at the method and on no other: a call from
//! inside the program does not go through the wrapper. Every other wrapper
//! uses no linear memory.
//!
//! # The scalar adapters of an obligation
//!
//! A proof build adds one more kind of function that is no node of this graph. An
//! obligation is applied to scalars, so when a specification function calls a
//! function that takes a struct or an array, or hands its result back through a
//! pointer, the obligation applies an adapter of that function: it writes the
//! aggregates into a frame of its own and calls the function. The adapter is only
//! ever entered from outside, by the proof, and an obligation about a chain that
//! overflows the stack could not be proved, so the rule charges the adapter's frame
//! on a chain that starts at the function it calls. The specification function's
//! own chain reaches the same function, and the two are never on the stack
//! together, so the deeper one decides. When it is the adapter's, the finding
//! lists the adapter as a frame of its own and points at the specification function
//! that needs it.
//!
//! Only a call from a `forall`-bodied or plain specification function counts, since
//! an `exists` or `unique` body is run itself and has no adapters. A call counts
//! in every build, whether it carries proofs or not, as everything else about a
//! specification does here: a program does not become too deep by being proved.
//!
//! A function no obligation can apply has no adapter and is charged none: one
//! with a parameter or a result a specification cannot take apart into scalars,
//! or one whose parameters come to more scalars than a function may take. A proof build
//! refuses a specification that calls such a function, so the frame is never
//! emitted, and charging it would refuse a build for a stack nothing uses.
//!
//! # Soundness
//!
//! The per-function weight is a conservative **upper bound** on codegen's real
//! [`FrameLayout`] size: it must never under-approximate, or the analysis would
//! accept a program that codegen overflows. The estimator computes the **exact**
//! codegen byte size for every compound type (mirroring
//! `compute_struct_field_layout` field-by-field, including each field's natural
//! alignment), so a type's intrinsic size matches codegen precisely — even for
//! an array of structs, whose size is `exact_size(elem) * length` with no
//! per-element inflation. One over-approximation is at *slot placement*:
//! each slot sits at an unknown frame offset that codegen aligns to the type's
//! natural alignment (at most 8 bytes — `i64`/`u64`), so up to 7 leading padding
//! bytes can appear before it. The estimator therefore adds [`MAX_SLOT_PADDING`]
//! once **per slot** — not per field, not per array element — which always
//! covers codegen's real `padding + size`. Summing those charges and rounding up
//! to a 16-byte frame boundary yields a value at least codegen's
//! `FrameLayout.total_size` for every function. `if`/`else` branches take the
//! per-branch maximum (mirroring codegen, which reuses the offset across the two
//! arms) rather than the sum.
//!
//! Three further sources of slack sit outside the size computation, and each is
//! argued at the function that introduces it. Every `self` receiver is charged a
//! full slot, where codegen copies the receiver into the frame only when the body
//! assigns through it or forwards it to an argument of an `external fn` whose
//! declaration marks a parameter `mut` — so a method that only reads `self`, or
//! forwards it only to a wholly read-only external, is charged for a frame
//! codegen does not build. The
//! self-referential scratch charge is a flat maximum over the whole body, both
//! arms of an `if` included; that mirrors codegen's own scan rather than
//! exceeding it, but neither side is branch-aware, so a function whose two arms
//! stage different literals is charged for the larger although no run needs both.
//! The 128-bit result staging region is charged once per function whose body
//! calls a function returning a 128-bit integer or applies a 128-bit `*`, `/`
//! or `%` (each of which calls a synthesized routine), as codegen reserves it:
//! one region serves every such call, because each call's result is loaded
//! back before another call can run. It is charged like a slot, its 16 bytes —
//! 32 when the body divides — plus the worst-case leading padding, although
//! codegen aligns it to 8.
//!
//! None of the four can push the estimate *below* codegen's frame, which is the
//! only direction soundness constrains. The invariant is one-sided —
//! estimate ≥ real — so tightening any of them is a precision improvement rather
//! than a correctness fix, and the cost of leaving them loose is a rejected
//! program, never an overflowed stack.
//!
//! # Limitation
//!
//! v1 treats *any* node as a potential root: the maximum is taken over every
//! function, not only exported or `spec` entry points. This is a sound
//! over-approximation — it may flag a heavy chain that no real entry point can
//! reach — and keeps the rule independent of entry-point discovery. A future
//! refinement could restrict the roots to reachable entry points.
//!
//! [`AnalysisOptions::layout`]: crate::AnalysisOptions::layout

use std::collections::HashSet;

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, DefId, ExprId, NodeId};
use inference_ast::nodes::{
    ArgData, ArgKind, BlockKind, Def, Expr, Location, OperatorKind, Stmt, Visibility,
};
use inference_fn_key::FnKey;
use inference_type_checker::type_info::{NumberType, TypeInfo, TypeInfoKind};
use inference_type_checker::StructInfo;
use rustc_hash::FxHashMap;

use crate::call_graph::{build_call_graph, resolve_adjacency, FnNode, BLACK, GRAY, WHITE};
use crate::errors::{AnalysisDiagnostic, LabeledDiagnostic, StackChain, StackFrame};
use crate::rule::TypedContext;
use crate::walker;
use inference_compiler_interface::{
    MemoryLayout, MAX_WASM_PARAMS, STELLAR_RESULT_SLOT_BYTES, TargetName,
};

/// Stack frame alignment in bytes.
///
/// This rule is sound only while its per-function estimate never falls below the
/// frame code generation really allocates, and the last step on both sides is a
/// rounding to this grid. A grid of the rule's own would carry that guarantee
/// only for as long as the two numbers happened to agree: a coarser grid in code
/// generation would leave the estimate below the frame it is meant to bound, and
/// the rule would admit a chain that overflows the shadow stack.
use inference_compiler_interface::FRAME_ALIGNMENT;

/// Worst-case alignment padding charged per compound slot.
///
/// Every supported array element and struct field has a natural alignment of at
/// most 8 bytes (`i64`/`u64`, and `i128`/`u128`, which are two 8-byte words and
/// align as one), so codegen inserts at most 7 padding bytes before any one
/// slot. Charging this maximum to every slot guarantees the estimate is never
/// below codegen's real layout.
///
/// This `≤ 8` alignment invariant is now defended on both sides. On the codegen
/// side the test `every_supported_type_aligns_within_max_slot_padding` in
/// `core/wasm-codegen/src/memory.rs` fails for a future 16-byte-aligned type
/// (such as `v128`). On the analysis side the exhaustive `NumberType` matches in
/// [`exact_byte_size_visited`] and [`alignment_of`] fail to compile when a new
/// numeric variant is added, forcing this constant to be revisited.
const MAX_SLOT_PADDING: u32 = 7;

/// The bytes of one 128-bit integer, two 8-byte words: codegen's result
/// staging region in a function that calls a function returning one or
/// multiplies two. A function that divides two stages a quotient and a
/// remainder, twice as much.
const WIDE_RESULT_BYTES: u32 = 16;

crate::rule! {
    /// Cumulative shadow-stack usage across a call chain must fit the budget.
    #[id = "A036"]
    #[name = "Stack depth exceeded"]
    #[severity = error]
    pub struct StackDepthExceeded;
    fn check(ctx: &TypedContext, options: AnalysisOptions) -> Vec<LabeledDiagnostic> {
        // The stack the module declares is the one left once the static data
        // is placed. When the data does not fit at all, A058 reports that, and
        // the chain is measured against the stack as the build asked for it.
        let layout = options
            .layout
            .with_static_data(ctx.static_data().size())
            .unwrap_or(options.layout);
        let nodes = build_call_graph(ctx);
        check_stack_depth(ctx, &nodes, layout, options.target)
    }
}

/// Reports the deepest weighted path when it exceeds the stack `layout` gives.
///
/// The diagnostic is anchored at the chain's first function, or at the
/// specification function whose obligation enters the chain through an adapter;
/// that function's defining file names the finding.
fn check_stack_depth(
    ctx: &TypedContext,
    nodes: &[FnNode],
    layout: MemoryLayout,
    target: TargetName,
) -> Vec<LabeledDiagnostic> {
    let Some((chain, first)) = deepest_chain_of(ctx, nodes, target) else {
        return Vec::new();
    };
    if chain.total() <= layout.stack_size() {
        return Vec::new();
    }
    vec![LabeledDiagnostic::new(
        nodes[first].module_path.clone(),
        AnalysisDiagnostic::StackDepthExceeded {
            chain,
            layout,
            location: nodes[first].location,
        },
    )]
}

/// The deepest call chain in the program, itemized by frame, or `None` for a
/// program with no functions. A058 reads it to tell whether a smaller stack
/// would still hold the program.
pub(crate) fn deepest_chain(ctx: &TypedContext, target: TargetName) -> Option<StackChain> {
    deepest_chain_of(ctx, &build_call_graph(ctx), target).map(|(chain, _)| chain)
}

/// The deepest weighted path through `nodes` as an itemized chain, with the
/// index of the node a finding about it is reported at.
fn deepest_chain_of(
    ctx: &TypedContext,
    nodes: &[FnNode],
    target: TargetName,
) -> Option<(StackChain, usize)> {
    if nodes.is_empty() {
        return None;
    }
    let weights: Vec<u32> = nodes
        .iter()
        .map(|n| estimate_frame_size(ctx, n))
        .collect();
    let adj = resolve_adjacency(nodes);
    let mut callers = outside_callers(ctx, nodes, &adj, target);
    let entries: Vec<u32> = callers
        .iter()
        .map(|caller| caller.as_ref().map_or(0, |caller| caller.frame.bytes))
        .collect();
    let (_, path) = deepest_path(&adj, &weights, &entries)?;
    let first = path[0];
    let caller = callers[first].take();
    let reported_at = caller.as_ref().map_or(first, |caller| caller.reported_at);
    let frames = path.iter().map(|&i| StackFrame {
        function: nodes[i].key.to_string(),
        bytes: weights[i],
    });
    let chain = StackChain {
        frames: caller.map(|caller| caller.frame).into_iter().chain(frames).collect(),
    };
    Some((chain, reported_at))
}

/// A function that calls into the program and is no node of its call graph,
/// because the compiler adds it after the program's own functions.
struct OutsideCaller {
    frame: StackFrame,
    /// The node a finding about a chain through this caller is reported at.
    reported_at: usize,
}

/// Per node, the outside caller that uses the most stack, or `None` when nothing
/// outside the graph calls the node with a frame. See the module documentation.
fn outside_callers(
    ctx: &TypedContext,
    nodes: &[FnNode],
    adj: &[Vec<(usize, Location)>],
    target: TargetName,
) -> Vec<Option<OutsideCaller>> {
    let mut callers: Vec<Option<OutsideCaller>> = wrapper_frame_sizes(ctx, nodes, target)
        .into_iter()
        .enumerate()
        .map(|(node, bytes)| {
            (bytes > 0).then(|| OutsideCaller {
                frame: StackFrame {
                    function: format!("contract wrapper of {}", nodes[node].key),
                    bytes,
                },
                reported_at: node,
            })
        })
        .collect();
    for (spec_fn, node) in nodes.iter().enumerate() {
        if !applies_adapters(ctx, node) {
            continue;
        }
        for &(callee, _) in &adj[spec_fn] {
            let bytes = adapter_frame_size(ctx, &nodes[callee]);
            if bytes > callers[callee].as_ref().map_or(0, |caller| caller.frame.bytes) {
                callers[callee] = Some(OutsideCaller {
                    frame: StackFrame {
                        function: format!(
                            "scalar adapter of {} for {}",
                            nodes[callee].key, node.key
                        ),
                        bytes,
                    },
                    reported_at: spec_fn,
                });
            }
        }
    }
    callers
}

/// Whether the obligation of this function applies its callees, and not the
/// function itself: it is a specification function whose body is plain or
/// quantified by `forall`.
fn applies_adapters(ctx: &TypedContext, node: &FnNode) -> bool {
    matches!(node.key, FnKey::SpecFree { .. })
        && matches!(
            ctx.arena()[node.body].block_kind,
            BlockKind::Regular | BlockKind::Forall
        )
}

/// The frame of the scalar adapter of a function, or 0 for a function that has
/// none: one of a specification, an instance method, one whose parameters and
/// result are all single scalars, or one no obligation can apply (see
/// [`adapter_argument_count`]).
///
/// Unlike [`estimate_frame_size`] this is the emitted frame exactly, because its
/// shape is fixed: the region a result pointer addresses first, then every struct
/// and array parameter in order, each at the alignment of its type. A parameter
/// without a name is among them, since the adapter still has to pass an address
/// for it.
fn adapter_frame_size(ctx: &TypedContext, node: &FnNode) -> u32 {
    if !matches!(node.key, FnKey::Free { .. } | FnKey::Method { .. }) {
        return 0;
    }
    let arena = ctx.arena();
    let Def::Function { args, returns, .. } = &arena[node.def_id].kind else {
        return 0;
    };
    let result = returns.map(|ty| TypeInfo::from_type_id(arena, ty).kind);
    let mut bytes = match &result {
        Some(TypeInfoKind::Number(NumberType::I128 | NumberType::U128)) => WIDE_RESULT_BYTES,
        Some(kind) if slot_bytes(ctx, kind, &node.module_path) > 0 => {
            if adapter_argument_count(ctx, kind, &node.module_path).is_none() {
                return 0;
            }
            exact_byte_size(ctx, kind, &node.module_path)
        }
        _ => 0,
    };
    let mut scalars = 0usize;
    for arg in args {
        let ty = match &arg.kind {
            ArgKind::Named { ty, .. } | ArgKind::Ignored { ty } | ArgKind::TypeOnly(ty) => *ty,
            ArgKind::SelfRef { .. } => return 0,
        };
        let kind = TypeInfo::from_type_id(arena, ty).kind;
        let Some(count) = adapter_argument_count(ctx, &kind, &node.module_path) else {
            return 0;
        };
        scalars = scalars.saturating_add(count);
        if slot_bytes(ctx, &kind, &node.module_path) > 0 {
            let alignment = alignment_of(ctx, &kind, &node.module_path, &mut HashSet::new());
            bytes = align_to(bytes, alignment)
                .saturating_add(exact_byte_size(ctx, &kind, &node.module_path));
        }
    }
    if scalars > MAX_WASM_PARAMS {
        return 0;
    }
    align_to(bytes, FRAME_ALIGNMENT)
}

/// How many scalars an obligation passes for one parameter of this type: one
/// for a scalar, two for a 128-bit integer, and one per scalar leaf for a struct
/// or an array, a 128-bit leaf again counting as two. `None` for a struct or an
/// array a specification cannot take apart, which no adapter is built for.
///
/// The shapes are the ones the specification translator accepts as a call's
/// argument, and as its result, for which the count is of the words an
/// obligation can read: an array of scalars at any rank, and a struct whose
/// fields are scalars or one-dimensional arrays of scalars. A field's type is read where
/// the struct was written, as the translator reads it. The two are separate
/// code, and `a036_charges_an_adapter_exactly_where_a_proof_build_emits_one` in
/// the workspace test crate holds them to the same answer.
fn adapter_argument_count(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
) -> Option<usize> {
    if let TypeInfoKind::Array(element, len) = kind {
        let leaves = array_leaf_count(ctx, &element.kind, module_path)?
            .saturating_mul(*len as usize);
        return (leaves > 0).then_some(leaves);
    }
    let Some((info, _)) = resolve_struct_size(ctx, kind, module_path) else {
        return Some(scalar_leaf_count(ctx, kind, module_path).unwrap_or(1));
    };
    let defining = ctx.module_path_of_scope(info.definition_scope_id);
    let mut leaves = 0usize;
    for field in &info.fields {
        let kind = &field.type_info.kind;
        let count = match kind {
            TypeInfoKind::Array(element, len) => {
                scalar_leaf_count(ctx, &element.kind, &defining)?.saturating_mul(*len as usize)
            }
            _ => scalar_leaf_count(ctx, kind, &defining)?,
        };
        leaves = leaves.saturating_add(count);
    }
    (leaves > 0).then_some(leaves)
}

/// The scalar leaves of an array whose elements have this type: the elements of
/// a nested array, or one scalar. `None` for an element that is a struct or
/// holds one.
fn array_leaf_count(
    ctx: &TypedContext,
    element: &TypeInfoKind,
    module_path: &[String],
) -> Option<usize> {
    match element {
        TypeInfoKind::Array(inner, len) => {
            Some(array_leaf_count(ctx, &inner.kind, module_path)?.saturating_mul(*len as usize))
        }
        _ => scalar_leaf_count(ctx, element, module_path),
    }
}

/// One for a type an obligation holds in one term, two for a 128-bit integer,
/// which it holds as two, and `None` for any other type.
fn scalar_leaf_count(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
) -> Option<usize> {
    match kind {
        TypeInfoKind::Number(NumberType::I128 | NumberType::U128) => Some(2),
        TypeInfoKind::Bool | TypeInfoKind::Enum(_, _) | TypeInfoKind::Number(_) => Some(1),
        TypeInfoKind::Custom(name) => ctx.lookup_enum_in(name, module_path).map(|_| 1),
        TypeInfoKind::Qualified(path) => ctx
            .qualified_path_is_enum(&split_path(path), module_path)
            .then_some(1),
        _ => None,
    }
}

/// The shadow stack the contract wrapper of each node uses: the slot it lends a
/// method returning a 128-bit integer, and nothing for any other function or at
/// any target but Stellar. See the module documentation.
///
/// The methods are the functions code generation exports, the `pub fn`s that are
/// direct definitions of the entry file; struct and spec functions nest.
fn wrapper_frame_sizes(ctx: &TypedContext, nodes: &[FnNode], target: TargetName) -> Vec<u32> {
    if target != TargetName::Stellar {
        return vec![0; nodes.len()];
    }
    let arena = ctx.arena();
    let top_level: HashSet<DefId> = ctx
        .source_files()
        .filter(|source_file| source_file.is_entry())
        .flat_map(|source_file| source_file.defs.iter().copied())
        .collect();
    nodes
        .iter()
        .map(|node| match &arena[node.def_id].kind {
            Def::Function {
                vis: Visibility::Public,
                returns: Some(returns),
                ..
            } if top_level.contains(&node.def_id)
                && matches!(
                    TypeInfo::from_type_id(arena, *returns).kind,
                    TypeInfoKind::Number(NumberType::I128 | NumberType::U128)
                ) =>
            {
                STELLAR_RESULT_SLOT_BYTES
            }
            _ => 0,
        })
        .collect()
}

/// Returns the maximum total weight over all root-to-leaf paths and the node
/// indices of that path, or `None` for an empty graph.
///
/// `max_depth(u) = weight(u) + max over edges u->v of max_depth(v)`, memoized
/// and cycle-safe: a GRAY (back-edge) target is not descended into, leaving the
/// recursion diagnostic to A035. Because every node may be a root (see the
/// module limitation), the global maximum is taken over all start nodes.
///
/// `entries[u]` is what a path costs on top when it *starts* at `u`: the frame
/// of a caller outside the graph, which a path passing through `u` never pays.
fn deepest_path(
    adj: &[Vec<(usize, Location)>],
    weights: &[u32],
    entries: &[u32],
) -> Option<(u32, Vec<usize>)> {
    let n = weights.len();
    if n == 0 {
        return None;
    }
    let mut color = vec![WHITE; n];
    // Memoized best (total_bytes, successor_path) for the subtree rooted at each
    // node. `None` until computed.
    let mut best: Vec<Option<(u32, Vec<usize>)>> = vec![None; n];

    for start in 0..n {
        if color[start] == WHITE {
            longest_from(start, adj, weights, &mut color, &mut best);
        }
    }

    (0..n)
        .filter_map(|i| {
            let (bytes, path) = best[i].clone()?;
            Some((bytes.saturating_add(entries[i]), path))
        })
        .max_by_key(|(bytes, _)| *bytes)
}

/// Computes the memoized longest weighted path starting at `u`.
fn longest_from(
    u: usize,
    adj: &[Vec<(usize, Location)>],
    weights: &[u32],
    color: &mut [u8],
    best: &mut [Option<(u32, Vec<usize>)>],
) {
    color[u] = GRAY;
    let mut best_child: Option<(u32, Vec<usize>)> = None;
    for &(v, _) in &adj[u] {
        // Skip back edges into the current DFS path; A035 owns recursion.
        if color[v] == GRAY {
            continue;
        }
        if best[v].is_none() && color[v] == WHITE {
            longest_from(v, adj, weights, color, best);
        }
        if let Some((child_bytes, child_path)) = &best[v]
            && best_child
                .as_ref()
                .is_none_or(|(cur, _)| *child_bytes > *cur)
        {
            best_child = Some((*child_bytes, child_path.clone()));
        }
    }

    let (child_bytes, mut path) = best_child.unwrap_or((0, Vec::new()));
    let total = weights[u].saturating_add(child_bytes);
    let mut full_path = Vec::with_capacity(path.len() + 1);
    full_path.push(u);
    full_path.append(&mut path);
    best[u] = Some((total, full_path));
    color[u] = BLACK;
}

/// Returns each function's estimated stack-frame size in bytes, keyed by the
/// structured [`FnKey`].
///
/// Exposed so the codegen↔analysis frame-size soundness invariant
/// (estimate ≥ real) can be checked cross-crate; see the parity test in
/// `inference-tests`. Keys are the structured [`FnKey`] from the shared
/// [`inference_fn_key`] crate — the same key codegen records its frame-size map
/// under, which is the interchange format the parity test compares. Keying on
/// the structured `FnKey` rather than its lossy `Display` string keeps two
/// functions whose keys render identically distinct, so the parity test cannot
/// compare one function's estimate against another's real frame.
#[must_use = "returns the estimated frame sizes"]
pub fn estimate_frame_sizes(ctx: &TypedContext) -> FxHashMap<FnKey, u32> {
    build_call_graph(ctx)
        .iter()
        .map(|node| (node.key.clone(), estimate_frame_size(ctx, node)))
        .collect()
}

/// Returns the frame of the scalar adapter of every function that would have one
/// if an obligation applied it.
///
/// Exposed for the same reason as [`estimate_frame_sizes`]: a cross-crate test
/// compares these with the frames of the adapters code generation emits. They are
/// equal, not merely bounds.
#[must_use = "returns the adapters' frame sizes"]
pub fn adapter_frame_sizes(ctx: &TypedContext) -> FxHashMap<FnKey, u32> {
    build_call_graph(ctx)
        .iter()
        .map(|node| (node.key.clone(), adapter_frame_size(ctx, node)))
        .filter(|&(_, bytes)| bytes > 0)
        .collect()
}

/// Estimates a conservative upper bound on a function's codegen frame size.
///
/// Mirrors codegen's slot rules: array/struct/custom params, a mutable `self`,
/// and array/struct/custom `let`/`const` bindings each get a slot; scalars and
/// enums get none. Self-referential compound reassignments add codegen's single
/// shared scratch region on top (one max charge, see [`max_self_ref_scratch`]),
/// and a call to a function returning a 128-bit integer or a 128-bit `*`, `/`
/// or `%` adds its result staging region (see [`wide_result_staging`]).
/// See the module-level soundness note for why this is always at least codegen's
/// real `FrameLayout.total_size`.
fn estimate_frame_size(ctx: &TypedContext, node: &FnNode) -> u32 {
    let arena = ctx.arena();
    let mut bytes: u32 = 0;

    if let Def::Function { args, .. } = &arena[node.def_id].kind {
        bytes = bytes.saturating_add(params_frame_bytes(
            ctx,
            args,
            &node.module_path,
            node.struct_name.as_deref(),
        ));
    }

    bytes = bytes.saturating_add(body_frame_bytes(ctx, node.body, &node.module_path));
    bytes = bytes.saturating_add(max_self_ref_scratch(ctx, node.body, &node.module_path));
    bytes = bytes.saturating_add(wide_result_staging(ctx, node.body));

    if bytes == 0 {
        return 0;
    }
    align_to(bytes, FRAME_ALIGNMENT)
}

/// Accumulates the slot bytes for compound parameters and a `self` receiver.
///
/// `module_path` is the function's defining file, used to resolve a bare
/// parameter type name to its file-qualified struct: a parameter annotation
/// carries only the bare name (`TypeInfo::from_type_id`), and the same bare name
/// can name a different struct in another file.
fn params_frame_bytes(
    ctx: &TypedContext,
    args: &[ArgData],
    module_path: &[String],
    struct_name: Option<&str>,
) -> u32 {
    let arena = ctx.arena();
    let mut bytes: u32 = 0;
    for arg in args {
        match &arg.kind {
            ArgKind::Named { ty, .. } => {
                let type_info = TypeInfo::from_type_id(arena, *ty);
                bytes = bytes.saturating_add(slot_bytes(ctx, &type_info.kind, module_path));
            }
            // Codegen copies the receiver into the callee's frame when the
            // method body assigns through it or forwards it to an argument of
            // an `external fn` whose declaration marks a parameter `mut`, so
            // either receiver shape can carry a real slot. Every
            // `self` receiver is charged rather than re-deriving that
            // condition in this crate: the estimate is licensed to be loose,
            // but never to under-count.
            ArgKind::SelfRef { .. } => {
                if let Some(name) = struct_name {
                    bytes = bytes.saturating_add(slot_bytes(
                        ctx,
                        &TypeInfoKind::Custom(name.to_string()),
                        module_path,
                    ));
                }
            }
            // A parameter with no name is charged nothing, and that matches
            // code generation rather than merely under-counting by omission:
            // nothing can read an unnamed parameter, so it is passed by
            // reference and given no frame slot there either. Written as an
            // explicit arm so a new `ArgKind` has to be considered here rather
            // than silently costing zero bytes.
            ArgKind::Ignored { .. } | ArgKind::TypeOnly(_) => {}
        }
    }
    bytes
}

/// Walks a block accumulating slot bytes for compound bindings, mirroring
/// codegen's `collect_compound_slots`: descends `Block`/`Loop`, and for an
/// `If` with an `else` takes the per-branch maximum rather than the sum.
fn body_frame_bytes(ctx: &TypedContext, block_id: BlockId, module_path: &[String]) -> u32 {
    let arena = ctx.arena();
    let mut bytes: u32 = 0;
    for &stmt_id in &arena[block_id].stmts {
        match &arena[stmt_id].kind {
            Stmt::VarDef { .. } | Stmt::ConstDef(_) => {
                if let Some(type_info) = ctx.get_node_typeinfo(NodeId::Stmt(stmt_id)) {
                    bytes = bytes.saturating_add(slot_bytes(ctx, &type_info.kind, module_path));
                }
            }
            Stmt::Block(inner) => {
                bytes = bytes.saturating_add(body_frame_bytes(ctx, *inner, module_path));
            }
            Stmt::Loop { body, .. } => {
                bytes = bytes.saturating_add(body_frame_bytes(ctx, *body, module_path));
            }
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                let then_bytes = body_frame_bytes(ctx, *then_block, module_path);
                let branch_bytes = match else_block {
                    Some(else_id) => then_bytes.max(body_frame_bytes(ctx, *else_id, module_path)),
                    None => then_bytes,
                };
                bytes = bytes.saturating_add(branch_bytes);
            }
            _ => {}
        }
    }
    bytes
}

/// Returns the size of codegen's single shared self-referential-reassignment
/// scratch region for the whole function body: the **maximum** slot size over
/// every self-referential compound-literal reassignment
/// (`p = P { x: p.y, y: p.x }`, `a = [a[1], a[0]]`), or `0` if there are none.
///
/// A self-referential compound reassignment forces codegen to stage the literal
/// in an in-frame scratch region before copying it to the destination, since
/// building it field-by-field directly into the destination would clobber the
/// operands mid-build. Codegen reserves exactly **one** such region per function
/// (`scan_self_ref_scratch` in `core/wasm-codegen/src/compiler.rs`), reused
/// sequentially and sized to the largest such destination — not one region per
/// assignment. Taking the max here therefore mirrors codegen's real frame,
/// whereas summing (one charge per assignment) would over-count a function with
/// two or more such reassignments and could falsely exceed the budget.
///
/// The walk descends `Block`/`Loop` and **both** `if`/`else` branches with a flat
/// max (not branch-aware). A flat max over the whole body is a sound upper bound
/// of codegen's shared region regardless of branch structure — a max over a
/// superset is never below the max over whichever subset a run actually reaches —
/// and equals it in the common case. `slot_bytes` (exact size plus the worst-case
/// per-slot leading padding) upper-bounds the aligned scratch region the same way
/// it bounds every other slot.
fn max_self_ref_scratch(ctx: &TypedContext, block_id: BlockId, module_path: &[String]) -> u32 {
    let arena = ctx.arena();
    let mut scratch: u32 = 0;
    for &stmt_id in &arena[block_id].stmts {
        match &arena[stmt_id].kind {
            Stmt::Assign { left, right } => {
                if let Expr::Identifier(ident_id) = &arena[*left].kind {
                    let dest = &arena[*ident_id].name;
                    let self_ref = match &arena[*right].kind {
                        Expr::StructLiteral { fields, .. } => fields
                            .iter()
                            .any(|(_, fe)| expr_reads_var(arena, *fe, dest)),
                        Expr::ArrayLiteral { elements } => elements
                            .iter()
                            .any(|e| expr_reads_var(arena, *e, dest)),
                        Expr::ArrayRepeat { value, .. } => expr_reads_var(arena, *value, dest),
                        _ => false,
                    };
                    if self_ref
                        && let Some(type_info) = ctx.get_node_typeinfo(NodeId::Expr(*right))
                    {
                        scratch = scratch.max(slot_bytes(ctx, &type_info.kind, module_path));
                    }
                }
            }
            Stmt::Block(inner) => {
                scratch = scratch.max(max_self_ref_scratch(ctx, *inner, module_path));
            }
            Stmt::Loop { body, .. } => {
                scratch = scratch.max(max_self_ref_scratch(ctx, *body, module_path));
            }
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                scratch = scratch.max(max_self_ref_scratch(ctx, *then_block, module_path));
                if let Some(else_id) = else_block {
                    scratch = scratch.max(max_self_ref_scratch(ctx, *else_id, module_path));
                }
            }
            _ => {}
        }
    }
    scratch
}

/// Returns `true` if `expr_id` lexically reads the variable named `dest`.
///
/// Duplicates the codegen predicate `Compiler::expr_reads_var`
/// (`core/wasm-codegen/src/compiler.rs`); the two crates cannot share it. See
/// [`max_self_ref_scratch`] for why the estimate must charge scratch for a
/// self-referential compound reassignment.
fn expr_reads_var(arena: &AstArena, expr_id: ExprId, dest: &str) -> bool {
    match &arena[expr_id].kind {
        Expr::Identifier(ident_id) => arena[*ident_id].name == dest,
        Expr::Binary { left, right, .. } => {
            expr_reads_var(arena, *left, dest) || expr_reads_var(arena, *right, dest)
        }
        Expr::PrefixUnary { expr, .. }
        | Expr::Parenthesized { expr }
        | Expr::ArithMode { expr, .. }
        | Expr::Cast { expr, .. }
        | Expr::MemberAccess { expr, .. }
        | Expr::TypeMemberAccess { expr, .. } => expr_reads_var(arena, *expr, dest),
        Expr::FunctionCall { function, args, .. } => {
            expr_reads_var(arena, *function, dest)
                || args
                    .iter()
                    .any(|(_, arg_expr)| expr_reads_var(arena, *arg_expr, dest))
        }
        Expr::ArrayIndexAccess { array, index } => {
            expr_reads_var(arena, *array, dest) || expr_reads_var(arena, *index, dest)
        }
        Expr::StructLiteral { fields, .. } => fields
            .iter()
            .any(|(_, field_expr)| expr_reads_var(arena, *field_expr, dest)),
        Expr::ArrayLiteral { elements } => elements
            .iter()
            .any(|elem| expr_reads_var(arena, *elem, dest)),
        Expr::ArrayRepeat { value, .. } => expr_reads_var(arena, *value, dest),
        Expr::NumberLiteral { .. }
        | Expr::BoolLiteral { .. }
        | Expr::StringLiteral { .. }
        | Expr::UnitLiteral
        | Expr::Uzumaki
        | Expr::Type(_) => false,
    }
}

/// The bytes of codegen's result staging region, aligned to 8: 16 in a
/// function whose body calls a function returning a 128-bit integer or
/// multiplies two, 32 in one whose body divides two or takes a remainder, and
/// none in any other.
///
/// A call has its callee's result type, so codegen reserves the region by
/// asking every expression of the body whether it is a call typed as a 128-bit
/// integer, and this asks the same question of the same expressions. A `*`,
/// `/` or `%` with a 128-bit operand calls a routine codegen synthesizes,
/// which writes its result — a product, or a quotient and a remainder —
/// through a pointer into the same region, and this asks codegen's question of
/// those too. One region serves every such call, so it is charged once, at
/// the size of the largest result it holds, with the worst-case leading
/// padding [`slot_bytes`] charges any other slot.
fn wide_result_staging(ctx: &TypedContext, body: BlockId) -> u32 {
    let arena = ctx.arena();
    let is_wide = |expr_id: ExprId| {
        matches!(
            ctx.get_node_typeinfo(NodeId::Expr(expr_id)).map(|info| info.kind),
            Some(TypeInfoKind::Number(NumberType::I128 | NumberType::U128))
        )
    };
    let mut staged: u32 = 0;
    walker::walk_block_stmts(arena, body, &mut |stmt_id| {
        walker::for_each_stmt_expr(&arena[stmt_id].kind, arena, &mut |root| {
            walker::walk_expr(arena, root, &mut |expr_id| {
                let bytes = match &arena[expr_id].kind {
                    Expr::FunctionCall { .. } if is_wide(expr_id) => WIDE_RESULT_BYTES,
                    Expr::Binary { left, right, op } if is_wide(*left) || is_wide(*right) => {
                        match op {
                            OperatorKind::Mul => WIDE_RESULT_BYTES,
                            OperatorKind::Div | OperatorKind::Mod => 2 * WIDE_RESULT_BYTES,
                            OperatorKind::Pow
                            | OperatorKind::Add
                            | OperatorKind::Sub
                            | OperatorKind::And
                            | OperatorKind::Or
                            | OperatorKind::Eq
                            | OperatorKind::Ne
                            | OperatorKind::Lt
                            | OperatorKind::Le
                            | OperatorKind::Gt
                            | OperatorKind::Ge
                            | OperatorKind::BitAnd
                            | OperatorKind::BitOr
                            | OperatorKind::BitXor
                            | OperatorKind::Shl
                            | OperatorKind::Shr => 0,
                        }
                    }
                    _ => 0,
                };
                staged = staged.max(bytes);
            });
        });
    });
    if staged > 0 {
        staged.saturating_add(MAX_SLOT_PADDING)
    } else {
        0
    }
}

/// Returns the upper-bound slot contribution for a binding/parameter of the
/// given type: `0` for scalars and enums (no frame slot), otherwise the exact
/// compound byte size plus the worst-case per-slot leading alignment padding.
///
/// `module_path` is the referencing file, used to resolve a bare `Custom` name
/// to the struct it names from that file (see [`resolve_struct_size`]).
fn slot_bytes(ctx: &TypedContext, kind: &TypeInfoKind, module_path: &[String]) -> u32 {
    match kind {
        TypeInfoKind::Array(..) | TypeInfoKind::Struct(_, _) => {
            exact_byte_size(ctx, kind, module_path).saturating_add(MAX_SLOT_PADDING)
        }
        // A `Custom` name gets a slot only when it resolves to a struct from the
        // referencing file; enum and unresolved names are scalars (or invalid)
        // and get none.
        TypeInfoKind::Custom(name) if ctx.lookup_struct_in(name, module_path).is_some() => {
            exact_byte_size(ctx, kind, module_path).saturating_add(MAX_SLOT_PADDING)
        }
        // A `::`-qualified type annotation (`lib::big::Big`) reaches a parameter
        // by-value the same as a bare struct does; it carries the path unresolved,
        // so it gets a slot only when the path names a struct. Sizing it to zero
        // would let an oversized cross-file struct frame slip past the budget.
        TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path)
            if ctx
                .resolve_struct_by_qualified_path(&split_path(path), module_path)
                .is_some() =>
        {
            exact_byte_size(ctx, kind, module_path).saturating_add(MAX_SLOT_PADDING)
        }
        _ => 0,
    }
}

/// Splits a `::`-joined type path (`lib::big::Big`) into its segments, the form
/// [`TypedContext::resolve_struct_by_qualified_path`] expects. A
/// [`TypeInfoKind::Qualified`]/[`TypeInfoKind::QualifiedName`] carries its path as
/// a single joined string.
fn split_path(path: &str) -> Vec<String> {
    path.split("::").map(ToString::to_string).collect()
}

/// Resolves a struct/custom type to the [`StructInfo`] it names and the
/// canonical key under which it (and its fields) should be re-keyed.
///
/// A `Struct(_, canonical_key)` already carries its file-qualified key, so it is
/// looked up directly. A bare `Custom(name)` (a parameter or `mut self` slot)
/// resolves through the referencing `module_path`, so the same bare name in two
/// files maps to each file's own struct. Returns `None` when the name does not
/// name a struct from that file (it may be an enum or a scalar).
fn resolve_struct_size(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
) -> Option<(StructInfo, String)> {
    match kind {
        TypeInfoKind::Struct(_, canonical_key) => ctx
            .lookup_struct(canonical_key)
            .map(|info| (info, canonical_key.clone())),
        TypeInfoKind::Custom(name) => ctx.lookup_struct_in(name, module_path).map(|info| {
            let key = ctx
                .canonical_struct_key(name, module_path)
                .unwrap_or_else(|| name.clone());
            (info, key)
        }),
        // A qualified annotation carries an unresolved `::`-joined path; resolve it
        // against the referencing file to the same struct and canonical key codegen
        // lays it out under.
        TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => {
            ctx.resolve_struct_by_qualified_path(&split_path(path), module_path)
        }
        _ => None,
    }
}

/// Whether a struct/custom type names an enum (which has no frame slot but a
/// known 4-byte tag size), resolved by canonical key or the referencing file.
fn names_enum(ctx: &TypedContext, kind: &TypeInfoKind, module_path: &[String]) -> bool {
    match kind {
        TypeInfoKind::Enum(_, canonical_key) => ctx.lookup_enum(canonical_key).is_some(),
        TypeInfoKind::Custom(name) => ctx.lookup_enum_in(name, module_path).is_some(),
        TypeInfoKind::Qualified(path) | TypeInfoKind::QualifiedName(path) => {
            ctx.qualified_path_is_enum(&split_path(path), module_path)
        }
        _ => false,
    }
}

/// Computes the **exact** codegen byte size of a type, mirroring codegen's
/// `type_byte_size` / `compute_struct_field_layout` (`core/wasm-codegen/src/
/// memory.rs`) field-by-field. Structs are laid out with each field aligned to
/// its natural alignment against a running offset and the total rounded up to
/// the struct's maximum field alignment; arrays are `exact_size(elem) * length`.
/// The result equals codegen's deterministic layout — there is no
/// over-approximation here. Per-slot leading-padding margin is added separately
/// by [`slot_bytes`].
///
/// `module_path` is the referencing file, threaded so a bare cross-file `Custom`
/// type resolves to the struct it names from that file. Field types stored in a
/// resolved struct already carry their canonical keys, so the nested walk needs
/// the path only for the (rare) bare entry point.
///
/// The inner [`NumberType`] match is exhaustive (no wildcard): a future numeric
/// variant fails compilation here rather than being silently sized as zero,
/// which would under-approximate the frame and make A036 unsound. The outer
/// `_ => 0` arm covers only genuinely non-frame `TypeInfoKind` variants
/// (`String`/`Unit`/`Generic`/etc.) that never reach a frame slot — A048, A049
/// and A051 refuse the first three before a frame is laid out.
///
/// A visited set keyed by canonical key guards against cyclic struct definitions
/// (defense-in-depth; the type checker and A026 reject these first) and keeps
/// same-named structs in different files distinct.
fn exact_byte_size(ctx: &TypedContext, kind: &TypeInfoKind, module_path: &[String]) -> u32 {
    let mut visited = HashSet::new();
    exact_byte_size_visited(ctx, kind, module_path, &mut visited)
}

fn exact_byte_size_visited(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
    visited: &mut HashSet<String>,
) -> u32 {
    match kind {
        TypeInfoKind::Bool => 1,
        TypeInfoKind::Number(nt) => match nt {
            NumberType::I8 | NumberType::U8 => 1,
            NumberType::I16 | NumberType::U16 => 2,
            NumberType::I32 | NumberType::U32 => 4,
            NumberType::I64 | NumberType::U64 => 8,
            NumberType::I128 | NumberType::U128 => 16,
        },
        TypeInfoKind::Enum(_, _) => 4,
        TypeInfoKind::Array(elem, length) => {
            let elem_sz = exact_byte_size_visited(ctx, &elem.kind, module_path, visited);
            elem_sz.saturating_mul(*length)
        }
        TypeInfoKind::Struct(_, _)
        | TypeInfoKind::Custom(_)
        | TypeInfoKind::Qualified(_)
        | TypeInfoKind::QualifiedName(_) => {
            if let Some((struct_info, key)) = resolve_struct_size(ctx, kind, module_path) {
                if !visited.insert(key.clone()) {
                    return 0;
                }
                // Mirror `compute_struct_field_layout`: place each field at its
                // natural alignment against a running offset, then round the
                // total up to the struct's maximum field alignment. A field's
                // own defining file is irrelevant once it carries a canonical
                // key, so the path is threaded only for completeness.
                let mut current: u32 = 0;
                let mut max_align: u32 = 1;
                for field in &struct_info.fields {
                    let a = alignment_of(ctx, &field.type_info.kind, module_path, visited);
                    let field_sz =
                        exact_byte_size_visited(ctx, &field.type_info.kind, module_path, visited);
                    current = align_to(current, a).saturating_add(field_sz);
                    max_align = max_align.max(a);
                }
                visited.remove(&key);
                align_to(current, max_align)
            } else if names_enum(ctx, kind, module_path) {
                4
            } else {
                0
            }
        }
        // String/Unit/Generic are refused by A048/A049/A051 before a frame is
        // laid out; no non-frame variant reaches a slot.
        _ => 0,
    }
}

/// Returns the natural alignment in bytes of a type, mirroring codegen's
/// `natural_alignment_for_type` / `natural_alignment` (`core/wasm-codegen/src/
/// memory.rs`). Every supported type aligns within [`MAX_SLOT_PADDING`] + 1
/// bytes (the `≤ 8` invariant the codegen guard test enforces).
///
/// The inner [`NumberType`] match is exhaustive (no wildcard): a future numeric
/// variant fails compilation here rather than being silently aligned to one,
/// which would under-approximate slot padding and make A036 unsound. The outer
/// `_ => 1` arm covers only byte-aligned `Bool`/`i8`/`u8` and genuinely
/// non-frame `TypeInfoKind` variants (`String`/`Unit`/`Generic`/unresolved
/// names) that never reach a frame slot — A048, A049 and A051 refuse the first
/// three before a frame is laid out.
///
/// A visited set keyed by canonical key guards against cyclic struct definitions
/// (defense-in-depth), matching the pattern in [`exact_byte_size_visited`].
fn alignment_of(
    ctx: &TypedContext,
    kind: &TypeInfoKind,
    module_path: &[String],
    visited: &mut HashSet<String>,
) -> u32 {
    match kind {
        TypeInfoKind::Number(nt) => match nt {
            NumberType::I8 | NumberType::U8 => 1,
            NumberType::I16 | NumberType::U16 => 2,
            NumberType::I32 | NumberType::U32 => 4,
            NumberType::I64 | NumberType::U64 | NumberType::I128 | NumberType::U128 => 8,
        },
        TypeInfoKind::Enum(_, _) => 4,
        TypeInfoKind::Array(elem, _) => alignment_of(ctx, &elem.kind, module_path, visited),
        TypeInfoKind::Struct(_, _)
        | TypeInfoKind::Custom(_)
        | TypeInfoKind::Qualified(_)
        | TypeInfoKind::QualifiedName(_) => {
            if let Some((struct_info, key)) = resolve_struct_size(ctx, kind, module_path) {
                if !visited.insert(key.clone()) {
                    return 1;
                }
                let mut max_align: u32 = 1;
                for field in &struct_info.fields {
                    max_align =
                        max_align.max(alignment_of(ctx, &field.type_info.kind, module_path, visited));
                }
                visited.remove(&key);
                max_align
            } else if names_enum(ctx, kind, module_path) {
                4
            } else {
                1
            }
        }
        // Bool and i8/u8 are byte-aligned; String/Unit/Generic are refused by
        // A048/A049/A051 and unresolved names by the type checker, so none of
        // them reaches a frame slot; they align to 1.
        _ => 1,
    }
}

/// Rounds `value` up to the next multiple of `alignment` (a power of two).
fn align_to(value: u32, alignment: u32) -> u32 {
    value
        .saturating_add(alignment - 1)
        & !(alignment - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry file's (empty) module path: every `register_test_struct` keys a
    /// struct by its bare name, which is its canonical key in a single file.
    const NO_PATH: &[String] = &[];

    /// Builds an adjacency list directly (bypassing key resolution) so the
    /// longest-path tests can use hand-built graphs without arena setup.
    fn adj(edges: &[&[usize]]) -> Vec<Vec<(usize, Location)>> {
        edges
            .iter()
            .map(|succs| succs.iter().map(|&v| (v, Location::default())).collect())
            .collect()
    }

    #[test]
    fn single_node_path_is_its_own_weight() {
        let weights = vec![100];
        let adj = adj(&[&[]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert_eq!(bytes, 100);
        assert_eq!(path, vec![0]);
    }

    #[test]
    fn linear_chain_sums_weights_along_path() {
        // 0 -> 1 -> 2, weights 10 + 20 + 30 = 60.
        let weights = vec![10, 20, 30];
        let adj = adj(&[&[1], &[2], &[]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert_eq!(bytes, 60);
        assert_eq!(path, vec![0, 1, 2]);
    }

    #[test]
    fn branching_takes_the_heavier_child() {
        // 0 -> {1, 2}; 1 -> 3 (light), 2 -> 4 (heavy).
        // 0:5, 1:1, 2:1, 3:2, 4:100 => 0->2->4 = 106.
        let weights = vec![5, 1, 1, 2, 100];
        let adj = adj(&[&[1, 2], &[3], &[4], &[], &[]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert_eq!(bytes, 106);
        assert_eq!(path, vec![0, 2, 4]);
    }

    #[test]
    fn diamond_picks_single_deepest_path_not_double_counting() {
        // 0 -> {1, 2}; 1 -> 3; 2 -> 3 (shared leaf). Weight must not be summed
        // across both branches into 3.
        let weights = vec![10, 20, 30, 40];
        let adj = adj(&[&[1, 2], &[3], &[3], &[]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        // 0 -> 2 -> 3 = 10 + 30 + 40 = 80 (heavier than 0->1->3 = 70).
        assert_eq!(bytes, 80);
        assert_eq!(path, vec![0, 2, 3]);
    }

    /// An entry charge counts at the start of a path and nowhere else: 1 is
    /// reached from 0, so its charge competes with 0's frame and is never added
    /// to it.
    #[test]
    fn an_entry_charge_is_paid_only_by_the_path_that_starts_there() {
        let adj = adj(&[&[1], &[]]);
        assert_eq!(deepest_path(&adj, &[10, 20], &[0, 16]), Some((36, vec![1])));
        assert_eq!(deepest_path(&adj, &[17, 20], &[0, 16]), Some((37, vec![0, 1])));
        assert_eq!(deepest_path(&adj, &[10, 20], &[16, 16]), Some((46, vec![0, 1])));
    }

    #[test]
    fn cycle_does_not_hang_or_panic() {
        // 0 -> 1 -> 2 -> 0 (a cycle A035 would reject). The back edge into the
        // gray ancestor is skipped, so traversal terminates.
        let weights = vec![10, 20, 30];
        let adj = adj(&[&[1], &[2], &[0]]);
        let result = deepest_path(&adj, &weights, &vec![0; weights.len()]);
        assert!(result.is_some(), "cycle traversal must terminate with a result");
        let (bytes, _) = result.unwrap();
        // The deepest acyclic walk visits all three nodes once: 10+20+30 = 60.
        assert_eq!(bytes, 60);
    }

    #[test]
    fn self_loop_is_cycle_safe() {
        let weights = vec![42];
        let adj = adj(&[&[0]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert_eq!(bytes, 42);
        assert_eq!(path, vec![0]);
    }

    #[test]
    fn under_budget_chain_yields_no_diagnostic() {
        // Wire weights through resolve_adjacency by exercising check via a tiny
        // longest-path that stays under budget.
        let weights = vec![1000, 2000];
        let adj = adj(&[&[1], &[]]);
        let (bytes, _) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert!(bytes <= crate::AnalysisOptions::default().layout.stack_size());
    }

    #[test]
    fn over_budget_chain_is_detected() {
        let weights = vec![40_000, 40_000];
        let adj = adj(&[&[1], &[]]);
        let (bytes, path) = deepest_path(&adj, &weights, &vec![0; weights.len()]).unwrap();
        assert!(bytes > crate::AnalysisOptions::default().layout.stack_size());
        assert_eq!(bytes, 80_000);
        assert_eq!(path, vec![0, 1]);
    }

    #[test]
    fn a_chain_renders_with_arrows_and_totals_its_frames() {
        let frame = |function: &str, bytes| StackFrame {
            function: function.to_string(),
            bytes,
        };
        let chain = StackChain {
            frames: vec![frame("a", 16), frame("b", 0), frame("c", 32)],
        };
        assert_eq!(chain.to_string(), "a -> b -> c");
        assert_eq!(chain.total(), 48);
        let single = StackChain {
            frames: vec![frame("b", u32::MAX), frame("c", 1)],
        };
        assert_eq!(single.total(), u32::MAX, "the total saturates rather than wrapping");
    }

    #[test]
    fn align_to_rounds_up_to_frame_boundary() {
        assert_eq!(align_to(0, FRAME_ALIGNMENT), 0);
        assert_eq!(align_to(1, FRAME_ALIGNMENT), 16);
        assert_eq!(align_to(16, FRAME_ALIGNMENT), 16);
        assert_eq!(align_to(17, FRAME_ALIGNMENT), 32);
    }

    /// Builds a `TypedContext` with the given structs registered, mirroring the
    /// `register_test_struct` pattern used by `core/wasm-codegen` unit tests.
    fn ctx_with_structs(structs: &[(&str, &[(&str, TypeInfoKind)])]) -> TypedContext {
        let mut ctx = TypedContext::default();
        for (name, fields) in structs {
            let field_specs: Vec<_> = fields
                .iter()
                .map(|(fname, kind)| {
                    (
                        (*fname).to_string(),
                        TypeInfo {
                            kind: kind.clone(),
                            type_params: vec![],
                        },
                    )
                })
                .collect();
            ctx.register_test_struct(name, &field_specs).unwrap();
        }
        ctx
    }

    fn num(n: NumberType) -> TypeInfoKind {
        TypeInfoKind::Number(n)
    }

    /// `{ i8, i64, i8, i16 }`: i8@0, i64@8, i8@16, i16@18..20, rounded to the
    /// max field alignment (8) = 24. Mirrors codegen's `compute_struct_field_layout`.
    #[test]
    fn exact_byte_size_struct_mixed_alignment_is_24() {
        let ctx = ctx_with_structs(&[(
            "S",
            &[
                ("a", num(NumberType::I8)),
                ("b", num(NumberType::I64)),
                ("c", num(NumberType::I8)),
                ("d", num(NumberType::I16)),
            ],
        )]);
        assert_eq!(
            exact_byte_size(&ctx, &TypeInfoKind::Struct("S".to_string(), "S".to_string()), NO_PATH),
            24
        );
    }

    /// A packed two-byte struct `{ i8, i8 }` has size 2 (align 1, no padding).
    /// An array of 8000 such structs is `2 * 8000 = 16000` bytes exactly — the
    /// over-approximation bug previously multiplied per-field padding by 8000.
    #[test]
    fn exact_byte_size_array_of_structs_is_not_inflated() {
        let ctx = ctx_with_structs(&[("P", &[("a", num(NumberType::I8)), ("b", num(NumberType::I8))])]);
        let elem = TypeInfo {
            kind: TypeInfoKind::Struct("P".to_string(), "P".to_string()),
            type_params: vec![],
        };
        assert_eq!(
            exact_byte_size(&ctx, &TypeInfoKind::Struct("P".to_string(), "P".to_string()), NO_PATH),
            2,
            "{{ i8, i8 }} packs to 2 bytes"
        );
        assert_eq!(
            exact_byte_size(&ctx, &TypeInfoKind::Array(Box::new(elem), 8000), NO_PATH),
            16_000,
            "[{{ i8, i8 }}; 8000] is exactly 2 * 8000, not per-field inflated"
        );
    }

    /// One level of struct nesting mirrors codegen: `Inner { i32, i32 }` = 8,
    /// `Outer { Inner, i32 }` = 12.
    #[test]
    fn exact_byte_size_nested_struct() {
        let ctx = ctx_with_structs(&[
            ("Inner", &[("x", num(NumberType::I32)), ("y", num(NumberType::I32))]),
            (
                "Outer",
                &[
                    ("inner", TypeInfoKind::Struct("Inner".to_string(), "Inner".to_string())),
                    ("val", num(NumberType::I32)),
                ],
            ),
        ]);
        assert_eq!(
            exact_byte_size(
                &ctx,
                &TypeInfoKind::Struct("Inner".to_string(), "Inner".to_string()),
                NO_PATH
            ),
            8
        );
        assert_eq!(
            exact_byte_size(
                &ctx,
                &TypeInfoKind::Struct("Outer".to_string(), "Outer".to_string()),
                NO_PATH
            ),
            12
        );
    }

    /// `alignment_of` mirrors codegen's `natural_alignment`: a struct's alignment
    /// is its widest field's alignment, an array's is its element's.
    #[test]
    fn alignment_of_mirrors_codegen() {
        let ctx = ctx_with_structs(&[(
            "S",
            &[("a", num(NumberType::I8)), ("b", num(NumberType::I64))],
        )]);
        let mut v = HashSet::new();
        assert_eq!(alignment_of(&ctx, &num(NumberType::I8), NO_PATH, &mut v), 1);
        assert_eq!(alignment_of(&ctx, &num(NumberType::I16), NO_PATH, &mut v), 2);
        assert_eq!(alignment_of(&ctx, &num(NumberType::I32), NO_PATH, &mut v), 4);
        assert_eq!(alignment_of(&ctx, &num(NumberType::I64), NO_PATH, &mut v), 8);
        assert_eq!(
            alignment_of(
                &ctx,
                &TypeInfoKind::Struct("S".to_string(), "S".to_string()),
                NO_PATH,
                &mut v
            ),
            8,
            "struct alignment = widest field (i64) = 8"
        );
        let arr = TypeInfoKind::Array(
            Box::new(TypeInfo {
                kind: num(NumberType::I16),
                type_params: vec![],
            }),
            10,
        );
        assert_eq!(
            alignment_of(&ctx, &arr, NO_PATH, &mut v),
            2,
            "array alignment = element alignment (i16) = 2"
        );
    }
}
