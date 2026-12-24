//! Whether a module's deepest call chain fits its shadow stack.
//!
//! Once library frames and program frames share one stack, no analysis of the
//! source sees the whole of it: an `external fn` is a leaf there. This pass
//! measures the finished module instead. It reads every function's frame size
//! off its prologue, takes the longest path through the call graph, and compares
//! the sum with the address the stack pointer starts at.
//!
//! ## What the comparison assumes
//!
//! The stack grows down from its initial pointer to address 0, and nothing else
//! lives there. That is `infc`'s memory layout; the module's bytes cannot confirm
//! it.
//!
//! An imported function is charged nothing. A host that calls back into the
//! module while one of its functions is running uses stack no path here counts.
//!
//! ## What it over-approximates
//!
//! - Every function is a possible start of a chain, called from anywhere or not.
//! - A `call_indirect` may reach every function of the signature it names,
//!   whether or not a table holds one. It can reach no other: a merged module
//!   declares no subtyping, so the callee's signature is the one named.
//! - A tail call counts as a call, although the caller has no frame left by then.
//!
//! ## Recursion
//!
//! A cycle through a function with a frame has no bound and is refused. A cycle
//! of functions without frames costs nothing however often it runs, so its
//! members are treated as one node of size zero that calls whatever any of them
//! calls.
//!
//! Every graph walk keeps its own stack, because a call chain may be longer than
//! the native one could follow.

use std::collections::{BTreeMap, VecDeque};

use inf_wasmparser::{BinaryReader, ExternalKind, FunctionBody, Operator};

use crate::LinkError;
use crate::parse::{FuncSig, ParsedModule, StackPointer, TypeEntry};
use crate::provenance::{FrameForm, collect_operators, frame_form};
use crate::safety::{check_operator, is_verification_only};

/// Why a module's stack use cannot be accepted. Functions are named as
/// [`function_name`] names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StackRefusal {
    /// The deepest chain needs more bytes than the stack has.
    Exceeded {
        /// The chain in call order. Its byte counts sum to `needed`.
        chain: Vec<ChainLink>,
        needed: u64,
        available: u32,
    },
    /// These functions call each other in a cycle, and the first of them has a
    /// frame, so no finite stack holds every run. In call order; the last calls
    /// the first.
    Unbounded { cycle: Vec<String> },
    /// This function names the stack pointer but is not in canonical form, so
    /// its frame cannot be measured.
    NotCanonical { function: String },
}

/// One charge on a call chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChainLink {
    /// The stack taken before `export` is entered, by whatever wraps it. Only
    /// ever the first link.
    Reserve { export: String, bytes: u32 },
    /// A function and its frame, zero bytes for a function without one.
    Function { name: String, bytes: u32 },
}

/// Measures `module` against the stack `stack_pointer` starts, returning the
/// refusal when it does not fit and `None` when it does. A chain that needs
/// exactly the whole stack fits.
///
/// `reserves` gives, per export name, the bytes already taken when that export
/// is entered from outside. They are charged to a chain that starts at the
/// export, and not when the module itself calls the function. A name that is no
/// function export is ignored.
///
/// The three refusals are checked in a fixed order, since each needs the one
/// before it to be absent: a function that cannot be measured, then an unbounded
/// cycle, then the size.
///
/// # Errors
///
/// Returns [`LinkError::Parse`] for a body that does not decode or that calls
/// something the module does not declare, and
/// [`LinkError::UnsupportedConstruct`] for an operator the merge does not model,
/// which could be a call this pass would not see.
pub(crate) fn check(
    module: &ParsedModule,
    stack_pointer: StackPointer,
    reserves: &BTreeMap<String, u32>,
) -> Result<Option<StackRefusal>, LinkError> {
    let mut graph = CallGraph::new(module);
    let mut not_canonical = None;
    for (position, local) in module.local_funcs.iter().enumerate() {
        let func_idx = module.imported_funcs.len() + position;
        let ops = collect_operators(&FunctionBody::new(BinaryReader::new(&local.body, 0)))?;
        let Some(sig) = module.func_sig(func_idx as u32) else {
            return Err(no_such("function type", local.type_idx));
        };
        match frame_form(&ops, sig.params.len(), stack_pointer.index) {
            FrameForm::Absent => {}
            FrameForm::Canonical(frame) => graph.frames[func_idx] = frame.size,
            FrameForm::NotCanonical => not_canonical = not_canonical.or(Some(func_idx)),
        }
        graph.add_calls(module, func_idx, &ops)?;
    }
    if let Some(func_idx) = not_canonical {
        return Ok(Some(StackRefusal::NotCanonical {
            function: function_name(module, func_idx),
        }));
    }

    let components = Components::of(&graph.callees);
    if let Some(cycle) = graph.framed_cycle(&components) {
        return Ok(Some(StackRefusal::Unbounded {
            cycle: graph.names(module, &cycle),
        }));
    }

    let depths = Depths::of(&graph, &components);
    let entry_reserves = entry_reserves(module, reserves);
    let mut deepest = None;
    let mut needed = 0;
    for func_idx in 0..graph.function_count {
        let reserve = entry_reserves.get(&func_idx).map_or(0, |&(_, bytes)| bytes);
        let total = u64::from(reserve) + depths.below(&components, func_idx);
        if total > needed {
            needed = total;
            deepest = Some(func_idx);
        }
    }
    let available = stack_pointer.initial;
    let Some(entry) = deepest.filter(|_| needed > u64::from(available)) else {
        return Ok(None);
    };

    let reserve = entry_reserves
        .get(&entry)
        .map(|&(export, bytes)| ChainLink::Reserve {
            export: export.to_string(),
            bytes,
        });
    let frames = depths
        .chain_from(&graph, &components, entry)
        .into_iter()
        .filter(|&node| graph.is_function(node))
        .map(|func_idx| ChainLink::Function {
            name: function_name(module, func_idx),
            bytes: graph.frames[func_idx],
        });
    Ok(Some(StackRefusal::Exceeded {
        chain: reserve.into_iter().chain(frames).collect(),
        needed,
        available,
    }))
}

/// The largest non-zero reserve among the names each function is exported under,
/// with that name. Each name is an entry of its own, so they do not add up.
fn entry_reserves<'m>(
    module: &'m ParsedModule,
    reserves: &BTreeMap<String, u32>,
) -> BTreeMap<usize, (&'m str, u32)> {
    let mut by_function: BTreeMap<usize, (&str, u32)> = BTreeMap::new();
    for export in &module.exports {
        if export.kind != ExternalKind::Func {
            continue;
        }
        let bytes = reserves.get(&export.name).copied().unwrap_or(0);
        let largest = by_function
            .get(&(export.index as usize))
            .map_or(0, |&(_, bytes)| bytes);
        if bytes > largest {
            by_function.insert(export.index as usize, (&export.name, bytes));
        }
    }
    by_function
}

/// The name a refusal gives a function: its debug name, else a name it is
/// exported under, else its index.
fn function_name(module: &ParsedModule, func_idx: usize) -> String {
    let index = func_idx as u32;
    let exported = || {
        module
            .exports
            .iter()
            .find(|e| e.kind == ExternalKind::Func && e.index == index)
            .map(|e| e.name.as_str())
    };
    module
        .func_name(index)
        .or_else(exported)
        .map_or_else(|| format!("function {index}"), str::to_string)
}

fn no_such(what: &str, index: u32) -> LinkError {
    LinkError::Parse(format!(
        "function body or declaration references {what} {index}, which the module does not declare"
    ))
}

/// The module's calls. The nodes are the functions, numbered by function index,
/// followed by one node per signature. A `call_indirect` is an edge to its
/// signature's node, which has an edge to every function of that signature, so
/// the graph stays linear in the module's size.
struct CallGraph<'m> {
    function_count: usize,
    /// Each node's frame size: zero for an import, a signature, or a function
    /// without a frame.
    frames: Vec<u32>,
    /// Each node's successors, in the order the body names them.
    callees: Vec<Vec<usize>>,
    signature_nodes: BTreeMap<&'m FuncSig, usize>,
}

impl<'m> CallGraph<'m> {
    /// The graph of `module` with every node, and with no call added yet.
    fn new(module: &'m ParsedModule) -> CallGraph<'m> {
        let function_count = module.imported_funcs.len() + module.local_funcs.len();
        let mut callees = vec![Vec::new(); function_count];
        let mut signature_nodes = BTreeMap::new();
        for func_idx in 0..function_count {
            if let Some(sig) = module.func_sig(func_idx as u32) {
                let node = *signature_nodes.entry(sig).or_insert_with(|| {
                    callees.push(Vec::new());
                    callees.len() - 1
                });
                callees[node].push(func_idx);
            }
        }
        CallGraph {
            function_count,
            frames: vec![0; callees.len()],
            callees,
            signature_nodes,
        }
    }

    fn is_function(&self, node: usize) -> bool {
        node < self.function_count
    }

    /// Adds an edge for every call in `ops`, the body of `func_idx`.
    fn add_calls(
        &mut self,
        module: &'m ParsedModule,
        func_idx: usize,
        ops: &[Operator],
    ) -> Result<(), LinkError> {
        for op in ops {
            match op {
                Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                    let callee = *function_index as usize;
                    if !self.is_function(callee) {
                        return Err(no_such("function", *function_index));
                    }
                    self.callees[func_idx].push(callee);
                }
                Operator::CallIndirect { type_index, .. }
                | Operator::ReturnCallIndirect { type_index, .. } => {
                    let Some(TypeEntry::Func(sig)) = module.types.get(*type_index as usize) else {
                        return Err(no_such("function type", *type_index));
                    };
                    // A signature without a node is one no function has, and then
                    // the call can only trap.
                    if let Some(&node) = self.signature_nodes.get(sig) {
                        self.callees[func_idx].push(node);
                    }
                }
                _ if is_verification_only(op) => {}
                // The allow-list admits no call but the ones above.
                _ => {
                    check_operator(op)?;
                }
            }
        }
        Ok(())
    }

    /// A cycle through a function with a frame, starting at that function, or
    /// `None` when there is none. The lowest-indexed such function is chosen, and
    /// a shortest cycle through it.
    fn framed_cycle(&self, components: &Components) -> Option<Vec<usize>> {
        (0..self.function_count)
            .filter(|&func_idx| self.frames[func_idx] > 0)
            .find_map(|func_idx| {
                components
                    .is_cyclic(&self.callees, func_idx)
                    .then(|| self.path_to(components, func_idx, func_idx))
            })
    }

    /// A shortest path of at least one call from `from` to `to`, both in one
    /// component, without its last node `to`.
    fn path_to(&self, components: &Components, from: usize, to: usize) -> Vec<usize> {
        let mut reached_from: BTreeMap<usize, usize> = BTreeMap::new();
        let mut queue = VecDeque::from([from]);
        while let Some(node) = queue.pop_front() {
            for &callee in &self.callees[node] {
                if callee == to {
                    let mut path = vec![node];
                    let mut at = node;
                    while at != from {
                        at = reached_from[&at];
                        path.push(at);
                    }
                    path.reverse();
                    return path;
                }
                let is_new = callee != from
                    && components.of_node[callee] == components.of_node[from]
                    && !reached_from.contains_key(&callee);
                if is_new {
                    reached_from.insert(callee, node);
                    queue.push_back(callee);
                }
            }
        }
        unreachable!("every node of a component reaches every other")
    }

    /// The names of the functions among `nodes`, in order.
    fn names(&self, module: &ParsedModule, nodes: &[usize]) -> Vec<String> {
        nodes
            .iter()
            .filter(|&&node| self.is_function(node))
            .map(|&func_idx| function_name(module, func_idx))
            .collect()
    }
}

/// The strongly connected components of a call graph.
struct Components {
    /// The component each node belongs to.
    of_node: Vec<usize>,
    /// Each component's nodes, ascending. A component comes after every other
    /// component its nodes call.
    members: Vec<Vec<usize>>,
}

impl Components {
    /// Tarjan's algorithm, with the recursion kept in `path`.
    fn of(callees: &[Vec<usize>]) -> Components {
        const UNVISITED: usize = usize::MAX;

        let mut order = vec![UNVISITED; callees.len()];
        // The earliest-visited open node known to be reachable from each node.
        let mut lowest = vec![UNVISITED; callees.len()];
        let mut of_node = vec![UNVISITED; callees.len()];
        let mut members: Vec<Vec<usize>> = Vec::new();
        // Visited nodes whose component is not complete yet.
        let mut open: Vec<usize> = Vec::new();
        // The nodes being visited, each with the position of its next callee.
        let mut path: Vec<(usize, usize)> = Vec::new();
        let mut visited = 0;

        for start in 0..callees.len() {
            if order[start] != UNVISITED {
                continue;
            }
            path.push((start, 0));
            while let Some((node, next)) = path.pop() {
                if next == 0 {
                    order[node] = visited;
                    lowest[node] = visited;
                    visited += 1;
                    open.push(node);
                } else {
                    // Back from the callee before `next`.
                    let callee = callees[node][next - 1];
                    if of_node[callee] == UNVISITED {
                        lowest[node] = lowest[node].min(lowest[callee]);
                    }
                }
                if let Some(&callee) = callees[node].get(next) {
                    path.push((node, next + 1));
                    if order[callee] == UNVISITED {
                        path.push((callee, 0));
                    }
                    continue;
                }
                if lowest[node] == order[node] {
                    let first = open
                        .iter()
                        .rposition(|&member| member == node)
                        .expect("a node stays open until its component is complete");
                    let mut component = open.split_off(first);
                    component.sort_unstable();
                    for &member in &component {
                        of_node[member] = members.len();
                    }
                    members.push(component);
                }
            }
        }
        Components { of_node, members }
    }

    /// Whether `node` can call itself, directly or through others.
    fn is_cyclic(&self, callees: &[Vec<usize>], node: usize) -> bool {
        self.members[self.of_node[node]].len() > 1 || callees[node].contains(&node)
    }
}

/// The deepest stack use below each component, once no cycle has a frame in it.
struct Depths {
    /// The bytes the deepest chain starting in each component needs.
    bytes: Vec<u64>,
    /// The call by which that chain leaves the component: the member that makes
    /// it, and the callee. `None` when no call out of the component leads to a
    /// frame.
    onward: Vec<Option<(usize, usize)>>,
}

impl Depths {
    /// Visits callees before callers, which is the order `components` is in.
    fn of(graph: &CallGraph, components: &Components) -> Depths {
        let mut depths = Depths {
            bytes: Vec::with_capacity(components.members.len()),
            onward: Vec::with_capacity(components.members.len()),
        };
        for (component, members) in components.members.iter().enumerate() {
            let mut below = 0;
            let mut onward = None;
            for &member in members {
                for &callee in &graph.callees[member] {
                    if components.of_node[callee] == component {
                        continue;
                    }
                    let depth = depths.below(components, callee);
                    if depth > below {
                        below = depth;
                        onward = Some((member, callee));
                    }
                }
            }
            // Only a component of one node can have a frame.
            let own: u64 = members.iter().map(|&m| u64::from(graph.frames[m])).sum();
            depths.bytes.push(own + below);
            depths.onward.push(onward);
        }
        depths
    }

    /// The bytes the deepest chain starting at `node` needs.
    fn below(&self, components: &Components, node: usize) -> u64 {
        self.bytes[components.of_node[node]]
    }

    /// The nodes of the deepest chain starting at `entry`, in call order, up to
    /// the last one with a frame.
    fn chain_from(&self, graph: &CallGraph, components: &Components, entry: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut node = entry;
        while let Some((caller, callee)) = self.onward[components.of_node[node]] {
            if caller != node {
                chain.extend(graph.path_to(components, node, caller));
            }
            chain.push(caller);
            node = callee;
        }
        chain.push(node);
        chain
    }
}

#[cfg(test)]
mod tests;
