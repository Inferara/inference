//! Whether a memory access stays inside a stack frame.
//!
//! The derivation proof in [`super`] says nothing about *where* an address
//! lands, and it refuses every address computed from a global, the stack pointer
//! included. This module answers the question that proof cannot: does an access
//! lie inside the frame its function, or one of that function's callers,
//! allocated?
//!
//! The summaries give each access as a displacement from a known base. When the
//! base is the frame pointer, the frame's size bounds the displacement. When it
//! is a parameter, the bound is the parameter's **window**: how many bytes lie
//! between it and the end of the frame it points into, known when every call site
//! passes a pointer into a frame. [`ParamWindows`] computes the windows and
//! checks accesses against both bounds.
//!
//! ## What the answer rests on
//!
//! - **The frame did not wrap.** A function entered with less than its frame size
//!   left on the stack gets a frame pointer near 2^32, and an address some way
//!   into that frame wraps round to low memory, where the access does not trap.
//!   Containment alone therefore admits nothing safely:
//!   [`crate::stack_budget::check`] has to show as well that the deepest call
//!   chain fits the stack, and [`crate::link_with_options`] produces no module
//!   until it has.
//! - **Every body was walked to its end.** The walk can give up on a body, and
//!   the calls it did not reach are missing from the summary, so a window may
//!   then be too large. Such a body records a store whose region is unknown,
//!   which is never contained. A window therefore holds only in a closure whose
//!   every recorded access is admitted; no access may be left out of that check.

use std::collections::{BTreeMap, BTreeSet};

use super::frame::{Exact, FrameForm, Region};
use super::{CallSite, FunctionSummary};

/// How many bytes a parameter is known to have in front of it, while the
/// fixpoint in [`ParamWindows::compute`] runs. Ordered so that `min` is the meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Window {
    /// Some call site passes something not known to point into a frame.
    Absent,
    /// Every call site seen passes a pointer into a frame, with at least this
    /// many bytes left in it.
    Bytes(u32),
    /// No call site has said anything yet.
    Unconstrained,
}

impl Window {
    /// The window `bytes` further on, `Absent` when that leaves the window.
    fn advanced(self, bytes: i64) -> Window {
        let Ok(bytes) = u32::try_from(bytes) else {
            return Window::Absent;
        };
        match self {
            Window::Bytes(size) => size
                .checked_sub(bytes)
                .map_or(Window::Absent, Window::Bytes),
            Window::Absent | Window::Unconstrained => self,
        }
    }
}

/// For every parameter of every closure function, the bytes from it to the end
/// of the frame it points into, or `None` when some caller may pass something
/// else.
///
/// Parameters are read as a function's callers inside the closure pass them, so
/// the closure root has no windows: its host caller passes what it likes. The
/// call sites are the recorded direct ones. A closure with an indirect or a tail
/// call is refused before this pass runs, and one with a body the walk gave up on
/// is refused by the access that body records (see the module documentation).
#[derive(Debug)]
pub(super) struct ParamWindows(BTreeMap<u32, Vec<Option<u32>>>);

impl ParamWindows {
    /// Computes the windows as a greatest fixpoint: each parameter starts
    /// unconstrained, and every round lowers it to the least any call site
    /// passes under the windows so far.
    ///
    /// Without recursion a round settles one more level of the call graph, so
    /// one round per function, and one to see that nothing moved, is enough.
    /// Recursion can lower a window by a byte per round for as long as the frame
    /// is large, so past that count a parameter that would still move loses its
    /// window instead. Each further round then removes at least one window for
    /// good, which bounds them. Giving up a window is always sound.
    pub(super) fn compute(summaries: &BTreeMap<u32, FunctionSummary>, root: u32) -> ParamWindows {
        let called: BTreeSet<u32> = summaries
            .values()
            .flat_map(|summary| summary.calls.iter().map(|call| call.callee))
            .collect();
        let mut windows: BTreeMap<u32, Vec<Window>> = summaries
            .iter()
            .map(|(&func_idx, summary)| {
                let start = if func_idx != root && called.contains(&func_idx) {
                    Window::Unconstrained
                } else {
                    Window::Absent
                };
                (func_idx, vec![start; summary.param_count])
            })
            .collect();

        let settling_rounds = summaries.len() + 1;
        let mut rounds = 0;
        loop {
            let mut next = lower_by_call_sites(summaries, &windows);
            if next == windows {
                break;
            }
            rounds += 1;
            if rounds > settling_rounds {
                for (after, before) in next.values_mut().zip(windows.values()) {
                    for (after, before) in after.iter_mut().zip(before) {
                        if after != before {
                            *after = Window::Absent;
                        }
                    }
                }
            }
            windows = next;
        }

        // A parameter no site constrained belongs to a function the root cannot
        // reach: along any call path from the root, the first pointer into a
        // frame has a finite window and everything else has none.
        let settled = |window: Window| match window {
            Window::Bytes(size) => Some(size),
            Window::Absent | Window::Unconstrained => None,
        };
        ParamWindows(
            windows
                .into_iter()
                .map(|(func_idx, params)| (func_idx, params.into_iter().map(settled).collect()))
                .collect(),
        )
    }

    /// The window of parameter `index` of `func_idx`.
    pub(super) fn window(&self, func_idx: u32, index: usize) -> Option<u32> {
        self.0.get(&func_idx)?.get(index).copied().flatten()
    }

    /// Whether every byte of `region`, touched by an access in `func_idx`, lies
    /// inside a stack frame: that function's own, which is `frame`, or a caller's,
    /// reached through a parameter.
    ///
    /// For an [`super::AccessKind::Extent`] the bytes are those at the address it
    /// was recorded for. A `memory.copy` records one extent per address, so the
    /// copy stays inside frames only when both are contained.
    pub(super) fn contains(&self, func_idx: u32, frame: FrameForm, region: Region) -> bool {
        match region.base {
            Exact::Unknown => false,
            Exact::Frame { offset } => match frame {
                FrameForm::Canonical(frame) => lies_within(region, offset, frame.size),
                FrameForm::Absent | FrameForm::NotCanonical => false,
            },
            Exact::Param { index, offset } => self
                .window(func_idx, index)
                .is_some_and(|size| lies_within(region, offset, size)),
        }
    }
}

/// One round of the window fixpoint: `windows` with every parameter lowered to
/// the least that any call site passes it.
fn lower_by_call_sites(
    summaries: &BTreeMap<u32, FunctionSummary>,
    windows: &BTreeMap<u32, Vec<Window>>,
) -> BTreeMap<u32, Vec<Window>> {
    let mut next = windows.clone();
    for (caller, summary) in summaries {
        let caller_windows = windows.get(caller).map_or(&[][..], Vec::as_slice);
        for call in &summary.calls {
            let Some(params) = next.get_mut(&call.callee) else {
                continue;
            };
            for (index, param) in params.iter_mut().enumerate() {
                let passed = passed_window(arg_exact(call, index), summary.frame, caller_windows);
                *param = (*param).min(passed);
            }
        }
    }
    next
}

/// The window a call site gives the callee's parameter by passing it `arg`.
fn passed_window(arg: Exact, caller_frame: FrameForm, caller_windows: &[Window]) -> Window {
    match arg {
        Exact::Unknown => Window::Absent,
        Exact::Frame { offset } => match caller_frame {
            FrameForm::Canonical(frame) => Window::Bytes(frame.size).advanced(offset),
            FrameForm::Absent | FrameForm::NotCanonical => Window::Absent,
        },
        Exact::Param { index, offset } => caller_windows
            .get(index)
            .map_or(Window::Absent, |window| window.advanced(offset)),
    }
}

/// The exact value `call` passes in the callee's parameter position `index`,
/// `Unknown` when the site records no such argument.
fn arg_exact(call: &CallSite, index: usize) -> Exact {
    call.args
        .get(index)
        .map(|arg| arg.exact)
        .unwrap_or_default()
}

/// Whether the bytes of `region`, whose address operand is `displacement` past
/// its base, all lie among the first `limit` bytes from the base.
///
/// An operand below the base is refused even when the static offset brings the
/// access back past it. WebAssembly does not wrap when it adds the offset, so
/// with the base near address 0 the operand is a huge number and the access
/// traps. At or above the base the operand is the exact sum, as long as the frame
/// itself did not wrap, which the module documentation requires.
fn lies_within(region: Region, displacement: i64, limit: u32) -> bool {
    let Some(width) = region.width else {
        return false;
    };
    let end = i128::from(displacement) + i128::from(region.offset) + i128::from(width);
    displacement >= 0 && end <= i128::from(limit)
}

#[cfg(test)]
pub(super) mod tests;
