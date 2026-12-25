//! Why a closure with a stack frame was refused, in terms its author can act on.
//!
//! The proofs in [`super`] and [`super::containment`] only fail; they do not say
//! what the library did. This pass runs after a failure and looks for the cause
//! by following the refused pointer back through the closure's call sites. It
//! decides no verdict: when it finds no frame behind the pointer, the refusal is
//! the ordinary one about an address the program never supplied.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::containment::ParamWindows;
use super::frame::{Exact, Frame, FrameForm};
use super::{Access, AccessKind, FunctionSummary, Prov};
use crate::FrameRefusal;

/// The largest frame `infc` zeroes store by store in a build without bulk
/// memory. It zeroes a larger one in a loop, whose addresses are not constants.
/// This is `BULK_UNROLL_LIMIT_BYTES` in `core/wasm-codegen/src/memory.rs`.
const UNROLLED_ZERO_FILL_LIMIT: u32 = 128;

/// The function to blame for refusing `access`, recorded in `func_idx`, and what
/// it did, or `None` when no stack frame is behind the refusal.
///
/// `access` must be a refused address, or a refused size in a closure whose
/// addresses were all admitted.
pub(super) fn frame_refusal(
    summaries: &BTreeMap<u32, FunctionSummary>,
    windows: &ParamWindows,
    root: u32,
    func_idx: u32,
    access: &Access,
) -> Option<(u32, FrameRefusal)> {
    let frame = frame_of(summaries, func_idx);
    if access.kind == AccessKind::Extent {
        let form = summaries.get(&func_idx)?.frame;
        let other = access
            .copies_with
            .filter(|&other| windows.contains(func_idx, form, other))?;
        let largest = frame.map_or(0, |frame| frame.size).max(other.width?);
        return Some((
            func_idx,
            FrameRefusal::BulkCopy {
                exceeds_unrolled_copy: largest > UNROLLED_ZERO_FILL_LIMIT,
            },
        ));
    }

    let sources = match access.region.base {
        Exact::Frame { .. } => return Some((func_idx, FrameRefusal::OutsideFrame)),
        Exact::Param { index, .. } => {
            Sources::of(summaries, root, [Pointer::passed(func_idx, index)])
        }
        Exact::Unknown => match access.prov {
            Prov::Param(dep) => Sources::of(
                summaries,
                root,
                dep.support
                    .indices()
                    .map(|index| Pointer::moved(func_idx, index, func_idx)),
            ),
            Prov::NotParam if frame.is_some() => Sources {
                computed_in: Some(func_idx),
                ..Sources::default()
            },
            Prov::NotParam | Prov::Const(_) | Prov::Scaled(_) => return None,
        },
    };

    if let Some(function) = sources.computed_in {
        return Some((function, computed_address(summaries, function)));
    }
    match (sources.frame, sources.program) {
        (true, true) => Some((func_idx, FrameRefusal::MixedPointer)),
        (true, false) => Some((func_idx, FrameRefusal::OutsideFrame)),
        (false, _) => None,
    }
}

/// The reason for an address `function` computed at run time. In a function with
/// a frame too large to zero store by store, the loop that zeroes it is the first
/// such address, and no change to the source's own indexing would help.
fn computed_address(summaries: &BTreeMap<u32, FunctionSummary>, function: u32) -> FrameRefusal {
    let fills_memory = summaries
        .get(&function)
        .is_some_and(|summary| summary.fills_memory);
    match frame_of(summaries, function) {
        Some(Frame { size, .. }) if size > UNROLLED_ZERO_FILL_LIMIT && !fills_memory => {
            FrameRefusal::LargeFrame { bytes: size }
        }
        _ => FrameRefusal::RunTimeAddress,
    }
}

fn frame_of(summaries: &BTreeMap<u32, FunctionSummary>, func_idx: u32) -> Option<Frame> {
    match summaries.get(&func_idx)?.frame {
        FrameForm::Canonical(frame) => Some(frame),
        FrameForm::Absent | FrameForm::NotCanonical => None,
    }
}

/// A parameter whose origin is sought.
#[derive(Debug, Clone, Copy)]
struct Pointer {
    func_idx: u32,
    index: usize,
    /// The function that moved the pointer by an amount known only at run time,
    /// on the way from this parameter to the refused access.
    moved_in: Option<u32>,
}

impl Pointer {
    fn passed(func_idx: u32, index: usize) -> Pointer {
        Pointer {
            func_idx,
            index,
            moved_in: None,
        }
    }

    fn moved(func_idx: u32, index: usize, moved_in: u32) -> Pointer {
        Pointer {
            func_idx,
            index,
            moved_in: Some(moved_in),
        }
    }
}

/// Where the values of some parameters may come from.
#[derive(Debug, Clone, Copy, Default)]
struct Sources {
    /// A caller passes a pointer into a stack frame at a known distance.
    frame: bool,
    /// The program passes the pointer, through the closure root.
    program: bool,
    /// This function computes a pointer into a stack frame at a distance known
    /// only at run time.
    computed_in: Option<u32>,
}

impl Sources {
    /// Follows `pointers` back through every call site that passes them on.
    fn of(
        summaries: &BTreeMap<u32, FunctionSummary>,
        root: u32,
        pointers: impl IntoIterator<Item = Pointer>,
    ) -> Sources {
        let mut sources = Sources::default();
        let mut queue: VecDeque<Pointer> = pointers.into_iter().collect();
        // One function that moved the pointer is as good as another, so a
        // parameter is followed at most twice.
        let mut seen: BTreeSet<(u32, usize, bool)> = BTreeSet::new();
        while let Some(pointer) = queue.pop_front() {
            if !seen.insert((pointer.func_idx, pointer.index, pointer.moved_in.is_some())) {
                continue;
            }
            sources.program |= pointer.func_idx == root;
            for (&caller, summary) in summaries {
                for call in summary
                    .calls
                    .iter()
                    .filter(|call| call.callee == pointer.func_idx)
                {
                    let Some(arg) = call.args.get(pointer.index) else {
                        continue;
                    };
                    match (arg.exact, arg.prov) {
                        (Exact::Frame { .. }, _) => match pointer.moved_in {
                            Some(function) => {
                                sources.computed_in.get_or_insert(function);
                            }
                            None => sources.frame = true,
                        },
                        (Exact::Param { index, .. }, _) => queue.push_back(Pointer {
                            func_idx: caller,
                            index,
                            moved_in: pointer.moved_in,
                        }),
                        (Exact::Unknown, Prov::Param(dep)) => {
                            let moved_in = pointer.moved_in.unwrap_or(caller);
                            queue.extend(
                                dep.support
                                    .indices()
                                    .map(|index| Pointer::moved(caller, index, moved_in)),
                            );
                        }
                        (Exact::Unknown, Prov::NotParam)
                            if frame_of(summaries, caller).is_some() =>
                        {
                            sources.computed_in.get_or_insert(caller);
                        }
                        (Exact::Unknown, _) => {}
                    }
                }
            }
        }
        sources
    }
}
