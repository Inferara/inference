//! Stack frames: whether a function handles the shadow stack the way `infc`
//! does, and which values point into the frame.
//!
//! `infc` emits one prologue and one epilogue:
//!
//! ```text
//! global.get $sp; i32.const N; i32.sub; local.tee $fp; global.set $sp
//! local.get $fp; i32.const N; i32.add; global.set $sp
//! ```
//!
//! [`frame_form`] accepts a function that names the stack pointer only when it
//! uses these two sequences and no other access to the pointer, runs the
//! prologue at most once, and runs the epilogue directly before every normal
//! exit. Then `$fp` holds "stack pointer on entry, minus `N`" at every point
//! after the prologue. That does not depend on the path taken, so no loop and no
//! dead code can lose it, and it is kept outside the flow state.
//!
//! The same check shows that the function gives the stack pointer back as it
//! found it, provided that every function it calls does too.
//!
//! [`Exact`] follows the values that are a constant distance from the frame
//! pointer, or from one of the function's own parameters, and [`Region`] says
//! which bytes an access touches in those terms. [`super::containment`] decides
//! from them whether an access stays inside a frame.

use inf_wasmparser::Operator;

use super::{Prov, Value};
use crate::safety::{check_operator, is_numeric, is_verification_only, opens_control_frame};

/// What a function does with the module's stack pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FrameForm {
    /// It never names the stack pointer, so it has no frame. Also the form of
    /// every function in a module without a recognized stack pointer.
    #[default]
    Absent,
    /// It allocates one frame and releases it, exactly as `infc` does.
    Canonical(Frame),
    /// It names the stack pointer in some other way, so neither its frame nor
    /// the value it leaves in the pointer is known.
    NotCanonical,
}

/// The stack frame of a function in canonical form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The local holding the frame's lowest address, from the prologue on.
    pub pointer: u32,
    /// The frame's size in bytes, never zero.
    pub size: u32,
}

/// Classifies how the function whose operators are `ops` uses the global
/// `stack_pointer`. `ops` is the whole stream, the final `end` included, and the
/// function's first `param_count` locals are its parameters.
///
/// The body may be the program's own as well as a library's, so it need not have
/// passed the allow-list that guards a library's closure.
pub(crate) fn frame_form(ops: &[Operator], param_count: usize, stack_pointer: u32) -> FrameForm {
    let Some(first_use) = ops.iter().position(|op| names_global(op, stack_pointer)) else {
        return FrameForm::Absent;
    };
    match canonical_frame(ops, first_use, param_count, stack_pointer) {
        Some(frame) => FrameForm::Canonical(frame),
        None => FrameForm::NotCanonical,
    }
}

/// The frame of a body in canonical form, or `None` for any other body.
/// `first_use` is where the body first names the stack pointer, which in
/// canonical form is where the prologue starts.
fn canonical_frame(
    ops: &[Operator],
    first_use: usize,
    param_count: usize,
    stack_pointer: u32,
) -> Option<Frame> {
    let (before, from_prologue) = ops.split_at(first_use);
    let (frame, body) = strip_prologue(from_prologue, stack_pointer)?;
    let pointer_is_param = (frame.pointer as usize) < param_count;
    if pointer_is_param || !runs_once_into_prologue(before, frame.pointer) {
        return None;
    }
    restores_on_every_exit(body, frame, stack_pointer).then_some(frame)
}

/// Splits a prologue off the front of `ops`, returning the frame it allocates
/// and the operators after it.
fn strip_prologue<'o, 'a>(
    ops: &'o [Operator<'a>],
    stack_pointer: u32,
) -> Option<(Frame, &'o [Operator<'a>])> {
    let [
        Operator::GlobalGet { global_index: read },
        Operator::I32Const { value },
        Operator::I32Sub,
        Operator::LocalTee { local_index },
        Operator::GlobalSet {
            global_index: written,
        },
        rest @ ..,
    ] = ops
    else {
        return None;
    };
    let size = u32::try_from(*value).ok().filter(|&size| size > 0)?;
    let frame = Frame {
        pointer: *local_index,
        size,
    };
    (*read == stack_pointer && *written == stack_pointer).then_some((frame, rest))
}

/// Splits an epilogue releasing `frame` off the front of `ops`, returning the
/// operators after it.
fn strip_epilogue<'o, 'a>(
    ops: &'o [Operator<'a>],
    frame: Frame,
    stack_pointer: u32,
) -> Option<&'o [Operator<'a>]> {
    let [
        Operator::LocalGet { local_index },
        Operator::I32Const { value },
        Operator::I32Add,
        Operator::GlobalSet { global_index },
        rest @ ..,
    ] = ops
    else {
        return None;
    };
    let releases = *local_index == frame.pointer
        && u32::try_from(*value) == Ok(frame.size)
        && *global_index == stack_pointer;
    releases.then_some(rest)
}

/// Whether control can only fall through `before`, reaching the prologue after
/// it at most once, outside every block, and with nothing done that the frame
/// proof would have to account for.
///
/// `infc` normalizes narrow parameters and checks enum tags here. Operators are
/// allowed by name, so a kind this pass does not know keeps the body out of
/// canonical form.
fn runs_once_into_prologue(before: &[Operator], frame_pointer: u32) -> bool {
    use Operator::*;

    let mut nesting = 0usize;
    for op in before {
        let allowed = match op {
            LocalGet { local_index } | LocalSet { local_index } | LocalTee { local_index } => {
                *local_index != frame_pointer
            }
            // `before` ends at the first use of the stack pointer, so these name
            // another global.
            GlobalGet { .. } | GlobalSet { .. } => true,
            I32Const { .. } | I64Const { .. } | Drop | Select | Nop | Unreachable => true,
            Block { .. } | Loop { .. } | If { .. } | Else => true,
            End => nesting > 0,
            _ => is_numeric(op),
        };
        if !allowed {
            return false;
        }
        nesting = nesting_after(op, nesting);
    }
    nesting == 0
}

/// Whether `body`, the operators after the prologue, releases `frame` directly
/// before every normal exit, touches the stack pointer nowhere else, and never
/// overwrites the frame pointer.
///
/// A `return` and the function's final `end` are the only exits accepted. The
/// final `end` may also follow `unreachable`, which nothing falls through. A
/// branch to the function's own label is a `return` in disguise, and every other
/// way out (a tail call, a throw) is outside the operators the merge models, so
/// all of those disqualify the body.
fn restores_on_every_exit(body: &[Operator], frame: Frame, stack_pointer: u32) -> bool {
    let mut nesting = 0usize;
    let mut rest = body;
    while let [op, tail @ ..] = rest {
        if let Some(released) = strip_epilogue(rest, frame, stack_pointer) {
            match released {
                [Operator::Return, after @ ..] => {
                    rest = after;
                    continue;
                }
                [Operator::End] => return nesting == 0,
                _ => return false,
            }
        }
        if nesting == 0 && matches!(rest, [Operator::Unreachable, Operator::End]) {
            return true;
        }

        let allowed = match op {
            Operator::Return => false,
            Operator::End => nesting > 0,
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                *local_index != frame.pointer
            }
            Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                stays_inside(*relative_depth, nesting)
            }
            Operator::BrTable { targets } => {
                stays_inside(targets.default(), nesting)
                    && targets
                        .targets()
                        .all(|target| target.is_ok_and(|depth| stays_inside(depth, nesting)))
            }
            _ => is_verification_only(op) || check_operator(op).is_ok(),
        };
        if !allowed || names_global(op, stack_pointer) {
            return false;
        }
        nesting = nesting_after(op, nesting);
        rest = tail;
    }
    false
}

/// Whether a branch of `relative_depth` under `nesting` open blocks targets one
/// of them, rather than the function label outside them all.
fn stays_inside(relative_depth: u32, nesting: usize) -> bool {
    (relative_depth as usize) < nesting
}

/// The number of open blocks after `op`, given the number before it. An `else`
/// closes one arm and opens the other, so it leaves the count alone.
fn nesting_after(op: &Operator, nesting: usize) -> usize {
    if opens_control_frame(op) {
        nesting + 1
    } else if matches!(op, Operator::End) {
        nesting.saturating_sub(1)
    } else {
        nesting
    }
}

/// Whether `op` reads or writes the global `index`, the atomic forms included.
fn names_global(op: &Operator, index: u32) -> bool {
    use Operator::*;
    match op {
        GlobalGet { global_index }
        | GlobalSet { global_index }
        | GlobalAtomicGet { global_index, .. }
        | GlobalAtomicSet { global_index, .. }
        | GlobalAtomicRmwAdd { global_index, .. }
        | GlobalAtomicRmwSub { global_index, .. }
        | GlobalAtomicRmwAnd { global_index, .. }
        | GlobalAtomicRmwOr { global_index, .. }
        | GlobalAtomicRmwXor { global_index, .. }
        | GlobalAtomicRmwXchg { global_index, .. }
        | GlobalAtomicRmwCmpxchg { global_index, .. } => *global_index == index,
        _ => false,
    }
}

/// Where a value points when it is a known distance from a known base.
///
/// The value equals `base + offset` modulo 2^32, the arithmetic WebAssembly does.
/// `offset` itself is not reduced: it is the sum of the constants added, each
/// read as a signed 32-bit number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Exact {
    /// Nothing is known. Never contained in anything.
    #[default]
    Unknown,
    /// The function's frame pointer, plus `offset` bytes.
    Frame { offset: i64 },
    /// The function's own parameter `index`, plus `offset` bytes.
    Param { index: usize, offset: i64 },
}

impl Exact {
    /// The must-join across control-flow paths: known only when both paths
    /// agree.
    pub(super) fn join(self, other: Exact) -> Exact {
        if self == other { self } else { Exact::Unknown }
    }

    /// The value moved by `delta` bytes, `Unknown` when the distance no longer
    /// fits.
    fn displaced(self, delta: i64) -> Exact {
        let moved = |offset: i64| offset.checked_add(delta);
        match self {
            Exact::Unknown => Exact::Unknown,
            Exact::Frame { offset } => {
                moved(offset).map_or(Exact::Unknown, |offset| Exact::Frame { offset })
            }
            Exact::Param { index, offset } => {
                moved(offset).map_or(Exact::Unknown, |offset| Exact::Param { index, offset })
            }
        }
    }
}

/// `a + b` for `i32.add`: exact when one side is and the other is a modeled
/// constant.
pub(super) fn add_exact(a: Value, b: Value) -> Exact {
    match (i32_constant(a.prov), i32_constant(b.prov)) {
        (None, Some(delta)) => a.exact.displaced(i64::from(delta)),
        (Some(delta), None) => b.exact.displaced(i64::from(delta)),
        _ => Exact::Unknown,
    }
}

/// `minuend - subtrahend` for `i32.sub`: exact when the minuend is and the
/// subtrahend is a modeled constant.
pub(super) fn sub_exact(minuend: Value, subtrahend: Value) -> Exact {
    match i32_constant(subtrahend.prov) {
        Some(delta) => minuend.exact.displaced(-i64::from(delta)),
        None => Exact::Unknown,
    }
}

/// The value of a modeled constant on an `i32` operand.
///
/// [`Prov::Const`] folds in 64 bits whatever the operator's width, so only its
/// low 32 bits are the operand's.
pub(super) fn i32_constant(prov: Prov) -> Option<i32> {
    match prov {
        Prov::Const(Some(value)) => Some(value as i32),
        _ => None,
    }
}

/// The bytes a memory operand touches: `width` of them, starting `offset` past
/// the address operand `base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Region {
    pub(super) base: Exact,
    /// The instruction's own static offset. WebAssembly adds it to the address
    /// without wrapping.
    pub(super) offset: u64,
    /// `None` when the size is not a constant this pass models.
    pub(super) width: Option<u32>,
}

impl Region {
    /// A region nothing is known about, which is contained in nothing.
    pub(super) const UNKNOWN: Region = Region {
        base: Exact::Unknown,
        offset: 0,
        width: None,
    };
}

#[cfg(test)]
mod tests;
