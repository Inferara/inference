//! Containment analysis for Tier B: every access stays inside what was granted.
//!
//! [`crate::provenance`] proves **derivation**: each address a merged external
//! computes flows from a parameter of the call. That is not **containment**. A
//! body that stores at `p + 1048576`, at `p + q`, or walks `p` forward forever
//! derives every address from its caller and still lands wherever it likes in
//! the shared memory. This module closes that gap (issue #420).
//!
//! ## What is granted
//!
//! An `external fn` parameter of array or struct type is an address, and its
//! declared type says how many bytes stand behind it: `[i32; 16]` grants the 64
//! bytes `[p, p + 64)`, a struct grants its laid-out size. A scalar parameter
//! (`i32`, `bool`, an enum tag, ...) grants nothing; it is a number. The front
//! end lowers each declaration to one `Option<u32>` per WebAssembly parameter
//! and hands the list to the linker beside the write-set contract
//! ([`crate::ImportWriteSet::param_regions`]).
//!
//! ## What is proved
//!
//! For every load, store and bulk-memory operation in the closure, on every
//! path: the bytes touched lie inside the region of **one** declared pointer
//! parameter of the closure root. Reads are held to the same rule as writes.
//!
//! The proof is an abstract interpretation over a numeric domain. A value is
//!
//! ```text
//! v  ==  base + o   (mod 2^N)        for some integer  o  in  [lo, hi],  o == r (mod m)
//! ```
//!
//! where `base` is either nothing (a plain number) or the entry value of one
//! declared pointer parameter, and `lo`/`hi` are either constants or affine in
//! the entry value of one scalar root parameter (`4*n - 4`). Exactly one
//! `base` is ever carried, with coefficient one: `p + p`, `p * 3` and `p + q`
//! for two pointers have no base at all, so no access through them can be
//! justified. That is the occurrence-multiplicity requirement of #420, met by
//! construction rather than by counting.
//!
//! The offset `o` is a mathematical integer, never reduced modulo `2^N`, so
//! the relation survives wrapping arithmetic unchanged. An access is admitted
//! only when `0 <= lo` and `hi + memarg.offset + width <= size`; the region is
//! real memory, so `base + o` then does not wrap and the bytes are the ones
//! the caller granted.
//!
//! Four ingredients make loops provable:
//!
//! - **Branch refinement.** A comparison remembers its operands, and the edge
//!   out of an `if` or `br_if` narrows them: after `i <u 16` holds, `i` is in
//!   `[0, 15]`.
//! - **Widening to thresholds.** A loop counter is not sent straight to
//!   infinity. The bounds the body compares against (and one stride below
//!   them) are tried first, then the type's own range, so `i != n` and
//!   `ptr != end` loops close on `n - 1` and `end - stride`.
//! - **Strides.** The congruence `o == r (mod m)` is what turns `ptr != end`
//!   into `ptr <= end - 4` for a pointer bumped by four.
//! - **Ties between locals.** An optimizer strength-reduces `p[i]` into a
//!   pointer bumped by four beside a counter falling by one, and then neither
//!   local is compared with anything that bounds the pointer. Two locals that
//!   step by constants around a loop are tied by `a == q*b + c` ([`Rel`]),
//!   and the counter's exit test bounds the pointer through the tie. This is
//!   the loop `rustc` emits for `while i < n { total += *p.offset(i) }`.
//!
//! ## The closure's own stack frames
//!
//! A library function with a frame addresses it through `__stack_pointer`,
//! which is no parameter and has no declared region. Those accesses are not
//! this module's to judge: [`crate::provenance`] proves each one stays inside
//! a frame of the closure and reports the operands it admitted that way
//! ([`FramedSites`]). They are skipped here, and every other access is held to
//! the declared regions as if the function had no frame. A value read back
//! from a frame is unknown, so a caller's pointer spilled and reloaded is
//! refused rather than trusted.
//!
//! ## Length parameters and the entry guard
//!
//! `sum_n(p: [i32; 16], n: i32)` reads `p[0..n)`. No analysis can show that
//! inside 64 bytes for every `n`; it is true exactly when `n <= 16`. Rather
//! than refuse every `(pointer, length)` external, the analysis **solves for
//! the condition**: when an access is in range only under a bound on a scalar
//! root parameter, it records that bound, restarts under the assumption, and
//! on success returns it as an [`EntryGuard`]. The merge then prepends the
//! guard to the root body, so the merged function traps before its first
//! instruction when the condition does not hold, and reports what it inserted
//! ([`crate::LinkWarning::ContainmentGuardInserted`]).
//!
//! Two refinements keep the guard from refusing more than it must. A body
//! that clamps a count (`n > 0 ? n : 0`) behaves differently on each side of
//! zero, so when a proof needs a scalar non-negative the negative half is
//! proved separately and the two ranges are joined when they meet: `sum_n` is
//! guarded by `n <= 4`, and a negative count, which reads nothing, still runs.
//! And an access no region can hold, one through a scalar, is not always
//! fatal: when only some arguments reach it, the guard cuts those off. The
//! same `sum_n` declared over `p: i32` links guarded by `n <= 0`, the calls in
//! which it touches no memory.
//!
//! The guard is a box: an inclusive signed range per scalar parameter. It is
//! sufficient, not always necessary. A bound found on one path constrains
//! every call, so a guarded function may trap for an argument its original
//! body would have handled without touching memory out of range. That is a
//! refusal, never an escape.
//!
//! ## What is assumed of the caller
//!
//! - The granted region `[p, p + size)` is inside linear memory.
//! - Its one-past-the-end address is representable: `p + size < 2^32`. This is
//!   what makes an unsigned comparison of two addresses into one region agree
//!   with the comparison of their offsets. Inference places compound values in
//!   the shadow stack and the constant region at the bottom of memory, so the
//!   condition fails only for an object ending on the last byte of a 4 GiB
//!   memory.
//!
//! ## What is rejected, by design
//!
//! Recursion inside the closure, an address read from memory, a global or a
//! call result, a pointer rebuilt through an operator the domain does not
//! model (`and`-masking for alignment, a variable shift), and any loop whose
//! bound is neither a constant nor a scalar root parameter. Each is a refusal
//! to prove, reported as [`crate::LinkError::ExternEscapesDeclaredRegion`].

use std::collections::BTreeSet;

use inf_wasmparser::{BinaryReader, BlockType, FunctionBody, MemArg, Operator, ValType};

use crate::LinkError;
use crate::parse::ParsedModule;
use crate::provenance::{
    FramedSites, MAX_ANALYSIS_DEPTH, collect_operators, count_and_cap_locals, type_sig,
};

/// The inclusive signed range a scalar root parameter must lie in for the
/// closure to stay inside its declared regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardedParam {
    /// WebAssembly parameter index of the root.
    pub param: u32,
    /// Smallest admitted value, when the range is bounded below.
    pub min: Option<i32>,
    /// Largest admitted value, when the range is bounded above.
    pub max: Option<i32>,
}

/// The condition on a root's scalar parameters under which containment was
/// proved. Empty when it holds for every argument.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct EntryGuard {
    /// One entry per constrained parameter, ascending by index.
    pub(crate) params: Vec<GuardedParam>,
}

impl EntryGuard {
    pub(crate) fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    /// The guard that holds exactly when both `self` and `other` do.
    pub(crate) fn intersect(&self, other: &EntryGuard) -> EntryGuard {
        let mut by_param: std::collections::BTreeMap<u32, GuardedParam> =
            self.params.iter().map(|g| (g.param, *g)).collect();
        for g in &other.params {
            by_param
                .entry(g.param)
                .and_modify(|have| {
                    have.min = match (have.min, g.min) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    have.max = match (have.max, g.max) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                })
                .or_insert(*g);
        }
        EntryGuard {
            params: by_param.into_values().collect(),
        }
    }
}

/// Why containment could not be proved.
#[derive(Debug)]
pub(crate) enum ContainmentError {
    /// Some access may leave the declared regions; the text says which and why.
    Escape(String),
    /// The body could not be decoded at all.
    Link(LinkError),
}

impl From<LinkError> for ContainmentError {
    fn from(e: LinkError) -> Self {
        ContainmentError::Link(e)
    }
}

/// How many times the analysis may restart under a tightened assumption.
const MAX_ATTEMPTS: usize = 12;
/// Operator steps one attempt may take across the whole closure before it is
/// abandoned as too costly to prove.
const STEP_BUDGET: u64 = 4_000_000;
/// Loop rounds during which a moving bound with no threshold to go to is
/// joined rather than widened.
const PLAIN_JOIN_ROUNDS: usize = 2;
/// Loop rounds after which every unstable value is sent to top.
const FORCE_TOP_ROUNDS: usize = 48;
/// Loop rounds after which the attempt fails.
const MAX_LOOP_ROUNDS: usize = 64;
/// Distinct thresholds one function activation remembers per local.
const MAX_THRESHOLDS: usize = 96;
/// Call depth of the abstract inlining.
const MAX_CALL_DEPTH: usize = 32;

const I32_MIN: i64 = i32::MIN as i64;
const I32_MAX: i64 = i32::MAX as i64;
const U32_MAX: i64 = u32::MAX as i64;

/// `c + k * sym(s)`: a constant, or a constant plus a multiple of the entry
/// value of scalar root parameter `s`. `k == 0` is a constant and then `s == 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Lin {
    k: i64,
    s: u32,
    c: i64,
}

/// The value range each symbol is known to lie in at a program point.
type Syms = Vec<(i64, i64)>;

impl Lin {
    fn konst(c: i64) -> Lin {
        Lin { k: 0, s: 0, c }
    }

    fn sym(s: u32) -> Lin {
        Lin { k: 1, s, c: 0 }
    }

    fn is_const(self) -> bool {
        self.k == 0
    }

    fn range_of(self, syms: &Syms) -> (i128, i128) {
        if self.k == 0 {
            return (i128::from(self.c), i128::from(self.c));
        }
        let (lo, hi) = syms
            .get(self.s as usize)
            .copied()
            .unwrap_or((I32_MIN, I32_MAX));
        let a = i128::from(self.k) * i128::from(lo) + i128::from(self.c);
        let b = i128::from(self.k) * i128::from(hi) + i128::from(self.c);
        (a.min(b), a.max(b))
    }

    fn min(self, syms: &Syms) -> i128 {
        self.range_of(syms).0
    }

    fn max(self, syms: &Syms) -> i128 {
        self.range_of(syms).1
    }

    fn add_const(self, d: i64) -> Option<Lin> {
        Some(Lin {
            c: self.c.checked_add(d)?,
            ..self
        })
    }

    /// `self + other` when the sum is still affine in one symbol.
    fn add(self, other: Lin) -> Option<Lin> {
        let c = self.c.checked_add(other.c)?;
        if self.k == 0 {
            return Some(Lin { c, ..other });
        }
        if other.k == 0 {
            return Some(Lin { c, ..self });
        }
        if self.s != other.s {
            return None;
        }
        let k = self.k.checked_add(other.k)?;
        Some(if k == 0 {
            Lin::konst(c)
        } else {
            Lin { k, s: self.s, c }
        })
    }

    fn mul(self, f: i64) -> Option<Lin> {
        if f == 0 {
            return Some(Lin::konst(0));
        }
        Some(Lin {
            k: self.k.checked_mul(f)?,
            s: self.s,
            c: self.c.checked_mul(f)?,
        })
    }

    fn neg(self) -> Option<Lin> {
        self.mul(-1)
    }
}

/// Whether `a <= b` for every symbol valuation in `syms`.
fn le(a: Lin, b: Lin, syms: &Syms) -> bool {
    if a.k != 0 && b.k != 0 && a.s != b.s {
        return a.max(syms) <= b.min(syms);
    }
    // One symbol at most: the difference is affine in it, so the endpoints of
    // its range decide.
    let s = if a.k != 0 { a.s } else { b.s };
    let k = i128::from(a.k) - i128::from(b.k);
    let c = i128::from(a.c) - i128::from(b.c);
    if k == 0 {
        return c <= 0;
    }
    let (lo, hi) = syms.get(s as usize).copied().unwrap_or((I32_MIN, I32_MAX));
    k * i128::from(lo) + c <= 0 && k * i128::from(hi) + c <= 0
}

fn fits_i64(v: i128) -> Option<i64> {
    i64::try_from(v).ok()
}

fn gcd(a: u64, b: u64) -> u64 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `o == r (mod m)`. `m == 0` states `o == r` exactly; otherwise `0 <= r < m`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Cong {
    m: u64,
    r: i64,
}

impl Cong {
    const ANY: Cong = Cong { m: 1, r: 0 };

    fn exact(c: i64) -> Cong {
        Cong { m: 0, r: c }
    }

    fn make(m: u64, r: i128) -> Cong {
        match m {
            0 => fits_i64(r).map_or(Cong::ANY, Cong::exact),
            1 => Cong::ANY,
            _ => Cong {
                m,
                r: r.rem_euclid(i128::from(m)) as i64,
            },
        }
    }

    fn join(self, other: Cong) -> Cong {
        let d = (i128::from(self.r) - i128::from(other.r)).unsigned_abs();
        let d = u64::try_from(d).unwrap_or(1);
        let m = gcd(gcd(self.m, other.m), d);
        Cong::make(m, i128::from(self.r))
    }

    fn add(self, other: Cong) -> Cong {
        Cong::make(
            gcd(self.m, other.m),
            i128::from(self.r) + i128::from(other.r),
        )
    }

    fn neg(self) -> Cong {
        Cong::make(self.m, -i128::from(self.r))
    }

    fn mul(self, f: i64) -> Cong {
        if f == 0 {
            return Cong::exact(0);
        }
        match self.m.checked_mul(f.unsigned_abs()) {
            Some(m) => Cong::make(m, i128::from(self.r) * i128::from(f)),
            None => Cong::ANY,
        }
    }

    /// Whether every value this congruence admits is `== r (mod m)`.
    fn implies(self, m: u64, r: i64) -> bool {
        if m <= 1 {
            return true;
        }
        let same_residue = (i128::from(self.r) - i128::from(r)).rem_euclid(i128::from(m)) == 0;
        (self.m == 0 || self.m.is_multiple_of(m)) && same_residue
    }

    /// The congruence kept when the offset is replaced by another
    /// representative modulo `2^bits`.
    fn modulo_pow2(self, bits: u32) -> Cong {
        if self.m != 0 && self.m.is_power_of_two() && self.m.trailing_zeros() <= bits {
            self
        } else {
            Cong::ANY
        }
    }
}

/// An abstract value; see the module documentation for what it states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Val {
    /// The declared pointer parameter of the root this value is an address
    /// into, if any.
    base: Option<u32>,
    /// Lower bound of the offset; `None` is unbounded.
    lo: Option<Lin>,
    /// Upper bound of the offset; `None` is unbounded.
    hi: Option<Lin>,
    cong: Cong,
}

impl Val {
    const TOP: Val = Val {
        base: None,
        lo: None,
        hi: None,
        cong: Cong::ANY,
    };

    fn konst(c: i64) -> Val {
        Val {
            base: None,
            lo: Some(Lin::konst(c)),
            hi: Some(Lin::konst(c)),
            cong: Cong::exact(c),
        }
    }

    fn range(lo: i64, hi: i64) -> Val {
        Val {
            base: None,
            lo: Some(Lin::konst(lo)),
            hi: Some(Lin::konst(hi)),
            cong: Cong::ANY,
        }
    }

    fn symbol(s: u32) -> Val {
        Val {
            base: None,
            lo: Some(Lin::sym(s)),
            hi: Some(Lin::sym(s)),
            cong: Cong::ANY,
        }
    }

    fn region(param: u32) -> Val {
        Val {
            base: Some(param),
            ..Val::konst(0)
        }
    }

    /// The single offset this value has, when it has exactly one.
    fn exact(&self) -> Option<Lin> {
        match (self.lo, self.hi) {
            (Some(a), Some(b)) if a == b => Some(a),
            _ => None,
        }
    }

    /// The one number this value is, when it is a number: an address a
    /// known distance past its base is not the constant of that distance.
    fn exact_const(&self) -> Option<i64> {
        if self.base.is_some() {
            return None;
        }
        self.exact().filter(|l| l.is_const()).map(|l| l.c)
    }

    /// The constant as the machine reads it in an unsigned operation `bits`
    /// wide. The analysis tracks a value up to a multiple of `2^bits`, so
    /// the tracked integer is reduced first: `2^32 + 1` divides like `1`.
    fn unsigned_const(&self, bits: u32) -> Option<u64> {
        let n = self.exact_const()? as u64;
        Some(if bits >= 64 {
            n
        } else {
            n & ((1u64 << bits) - 1)
        })
    }
}

fn add_lo(a: Option<Lin>, b: Option<Lin>, syms: &Syms) -> Option<Lin> {
    let (a, b) = (a?, b?);
    a.add(b)
        .or_else(|| fits_i64(a.min(syms) + b.min(syms)).map(Lin::konst))
}

fn add_hi(a: Option<Lin>, b: Option<Lin>, syms: &Syms) -> Option<Lin> {
    let (a, b) = (a?, b?);
    a.add(b)
        .or_else(|| fits_i64(a.max(syms) + b.max(syms)).map(Lin::konst))
}

fn val_add(a: Val, b: Val, syms: &Syms) -> Val {
    let base = match (a.base, b.base) {
        (Some(_), Some(_)) => return Val::TOP,
        (x, y) => x.or(y),
    };
    Val {
        base,
        lo: add_lo(a.lo, b.lo, syms),
        hi: add_hi(a.hi, b.hi, syms),
        cong: a.cong.add(b.cong),
    }
}

fn val_neg(a: Val) -> Val {
    if a.base.is_some() {
        return Val::TOP;
    }
    Val {
        base: None,
        lo: a.hi.and_then(Lin::neg),
        hi: a.lo.and_then(Lin::neg),
        cong: a.cong.neg(),
    }
}

/// `a - b`. Two addresses into the same region subtract to a plain number.
fn val_sub(a: Val, b: Val, syms: &Syms) -> Val {
    match (a.base, b.base) {
        (Some(x), Some(y)) if x == y => {
            let a0 = Val { base: None, ..a };
            let b0 = Val { base: None, ..b };
            val_add(a0, val_neg(b0), syms)
        }
        (_, Some(_)) => Val::TOP,
        _ => val_add(a, val_neg(b), syms),
    }
}

fn val_mul_const(a: Val, f: i64) -> Val {
    if f == 0 {
        return Val::konst(0);
    }
    if a.base.is_some() {
        return if f == 1 { a } else { Val::TOP };
    }
    let lo = a.lo.and_then(|l| l.mul(f));
    let hi = a.hi.and_then(|l| l.mul(f));
    let (lo, hi) = if f < 0 { (hi, lo) } else { (lo, hi) };
    Val {
        base: None,
        lo,
        hi,
        cong: a.cong.mul(f),
    }
}

/// The offsets of `v` as concrete integers, where bounded.
fn concrete(v: &Val, syms: &Syms) -> (Option<i128>, Option<i128>) {
    (v.lo.map(|l| l.min(syms)), v.hi.map(|l| l.max(syms)))
}

fn within(v: &Val, syms: &Syms, lo: i128, hi: i128) -> bool {
    matches!(concrete(v, syms), (Some(a), Some(b)) if a >= lo && b <= hi)
}

/// A plain number re-expressed so that its offset *is* its value under the
/// given signedness and width. `None` when that cannot be stated.
fn normalize(v: Val, signed: bool, bits: u32, syms: &Syms) -> Option<(Val, bool)> {
    if v.base.is_some() {
        return None;
    }
    let (tlo, thi): (i128, i128) = match (signed, bits) {
        (true, 32) => (i128::from(I32_MIN), i128::from(I32_MAX)),
        (false, 32) => (0, i128::from(U32_MAX)),
        (true, _) => (i128::from(i64::MIN), i128::from(i64::MAX)),
        (false, _) => (0, i128::from(u64::MAX)),
    };
    if within(&v, syms, tlo, thi) {
        return Some((v, false));
    }
    // The value is some representative of its residue class; its true value
    // lies in the type's range, and nothing narrower is known.
    let (lo, hi) = (fits_i64(tlo)?, fits_i64(thi)?);
    Some((
        Val {
            base: None,
            lo: Some(Lin::konst(lo)),
            hi: Some(Lin::konst(hi)),
            cong: v.cong.modulo_pow2(bits),
        },
        true,
    ))
}

fn min_bound(a: Option<Lin>, b: Option<Lin>, syms: &Syms) -> Option<Lin> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => Some(if le(a, b, syms) {
            a
        } else if le(b, a, syms) || b.is_const() {
            b
        } else {
            a
        }),
    }
}

fn max_bound(a: Option<Lin>, b: Option<Lin>, syms: &Syms) -> Option<Lin> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => Some(if le(b, a, syms) {
            a
        } else if le(a, b, syms) || b.is_const() {
            b
        } else {
            a
        }),
    }
}

/// An upper bound valid for `a` under `sa` and for `b` under `sb`.
///
/// Either operand is such a bound when it dominates the other. The constant
/// fallback is as sound and sometimes more useful: with `plain` set (a number,
/// not an address) a symbolic bound that can leave the 32-bit range says
/// nothing a comparison can use, since a value described that way may have
/// wrapped, so the constant is preferred when it stays in range.
fn join_hi(a: Option<Lin>, sa: &Syms, b: Option<Lin>, sb: &Syms, plain: bool) -> Option<Lin> {
    let (a, b) = (a?, b?);
    if le(b, a, sb) && !(a != b && plain && a.max(sa) > i128::from(U32_MAX)) {
        return Some(a);
    }
    let fallback = fits_i64(a.max(sa).max(b.max(sb))).map(Lin::konst);
    if le(b, a, sb) {
        return match fallback {
            Some(c) if i128::from(c.c) <= i128::from(I32_MAX) => Some(c),
            _ => Some(a),
        };
    }
    if le(a, b, sa) {
        return match fallback {
            Some(c)
                if plain
                    && b.max(sa).max(b.max(sb)) > i128::from(U32_MAX)
                    && i128::from(c.c) <= i128::from(I32_MAX) =>
            {
                Some(c)
            }
            _ => Some(b),
        };
    }
    fallback
}

fn join_lo(a: Option<Lin>, sa: &Syms, b: Option<Lin>, sb: &Syms, plain: bool) -> Option<Lin> {
    let (a, b) = (a?, b?);
    if le(a, b, sb) && !(a != b && plain && a.min(sa) < i128::from(I32_MIN)) {
        return Some(a);
    }
    let fallback = fits_i64(a.min(sa).min(b.min(sb))).map(Lin::konst);
    if le(a, b, sb) {
        return match fallback {
            Some(c) if i128::from(c.c) >= i128::from(I32_MIN) => Some(c),
            _ => Some(a),
        };
    }
    if le(b, a, sa) {
        return match fallback {
            Some(c)
                if plain
                    && b.min(sa).min(b.min(sb)) < i128::from(I32_MIN)
                    && i128::from(c.c) >= i128::from(I32_MIN) =>
            {
                Some(c)
            }
            _ => Some(b),
        };
    }
    fallback
}

fn join_val(a: Val, sa: &Syms, b: Val, sb: &Syms) -> Val {
    if a.base != b.base {
        return Val::TOP;
    }
    let plain = a.base.is_none();
    tighten(Val {
        base: a.base,
        lo: join_lo(a.lo, sa, b.lo, sb, plain),
        hi: join_hi(a.hi, sa, b.hi, sb, plain),
        cong: a.cong.join(b.cong),
    })
}

/// Moves constant bounds inward onto the value's stride: an offset that is a
/// multiple of four and at most fifteen is at most twelve.
fn tighten(mut v: Val) -> Val {
    let Ok(m) = i64::try_from(v.cong.m) else {
        return v;
    };
    if m <= 1 {
        return v;
    }
    if let Some(hi) = v.hi.filter(|l| l.is_const()) {
        let down = (i128::from(hi.c) - i128::from(v.cong.r)).rem_euclid(i128::from(m));
        v.hi = fits_i64(i128::from(hi.c) - down).map(Lin::konst);
    }
    if let Some(lo) = v.lo.filter(|l| l.is_const()) {
        let up = (i128::from(v.cong.r) - i128::from(lo.c)).rem_euclid(i128::from(m));
        v.lo = fits_i64(i128::from(lo.c) + up).map(Lin::konst);
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// One side of a remembered comparison: its value then, and the local it was
/// read from when that local has not been written since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Operand {
    val: Val,
    local: Option<u32>,
}

/// A comparison whose outcome a later branch tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cond {
    op: CmpOp,
    signed: bool,
    bits: u32,
    lhs: Operand,
    rhs: Operand,
    negated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    val: Val,
    local: Option<u32>,
    cond: Option<Cond>,
    /// `(l, d)` when this value is local `l` as it stands plus the constant
    /// `d`, added without wrapping in the abstract offset. An assignment of
    /// such a value back to `l` is a step of an induction variable, which is
    /// what keeps a [`Rel`] alive across it.
    shift: Option<(u32, i64)>,
}

impl Slot {
    fn plain(val: Val) -> Slot {
        Slot {
            val,
            local: None,
            cond: None,
            shift: None,
        }
    }

    const TOP: Slot = Slot {
        val: Val::TOP,
        local: None,
        cond: None,
        shift: None,
    };

    /// The local this value is a constant step away from, and the step.
    fn stepped(&self) -> Option<(u32, i64)> {
        self.shift.or(self.local.map(|l| (l, 0)))
    }

    fn operand(&self) -> Operand {
        Operand {
            val: self.val,
            local: self.local,
        }
    }

    fn forget_locals(&mut self) {
        self.local = None;
        self.cond = None;
        self.shift = None;
    }
}

/// A linear tie between two locals: `offset(a) == q * offset(b) + c`, over
/// the abstract offsets and without wrapping.
///
/// This is what an optimizer leaves behind when it strength-reduces an indexed
/// loop: a pointer bumped by four while a counter falls by one. Neither local
/// is bounded by anything the body compares it to, but the pair is tied, and
/// the counter's exit test bounds the pointer through the tie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rel {
    a: u32,
    b: u32,
    q: i64,
    c: Lin,
}

/// Relations one state carries at most.
const MAX_RELS: usize = 16;

impl Rel {
    /// Whether the two locals' values, when both are single values, satisfy
    /// the relation.
    fn holds_exactly(&self, locals: &[Val]) -> bool {
        let (Some(a), Some(b)) = (locals.get(self.a as usize), locals.get(self.b as usize)) else {
            return false;
        };
        if b.base.is_some() {
            return false;
        }
        match (a.exact(), b.exact()) {
            (Some(x), Some(y)) => y.mul(self.q).and_then(|t| t.add(self.c)) == Some(x),
            _ => false,
        }
    }

    /// The relation two locals stepping by constants satisfy, given their
    /// values at two successive visits of a loop header.
    fn between(a: u32, b: u32, first: &[Val], second: &[Val]) -> Option<Rel> {
        let at = |vals: &[Val], i: u32| vals.get(i as usize).copied();
        let (a0, b0, a1, b1) = (at(first, a)?, at(first, b)?, at(second, a)?, at(second, b)?);
        if a0.base != a1.base || b0.base.is_some() || b1.base.is_some() {
            return None;
        }
        let step = |x: Val, y: Val| {
            let d = x.exact()?.neg().and_then(|n| y.exact()?.add(n))?;
            (d.is_const() && d.c != 0).then_some(d.c)
        };
        let (da, db) = (step(a0, a1)?, step(b0, b1)?);
        if da % db != 0 {
            return None;
        }
        let q = da / db;
        // c = a0 - q*b0
        let c = b0.exact()?.mul(q)?.neg().and_then(|t| a0.exact()?.add(t))?;
        Some(Rel { a, b, q, c })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    locals: Vec<Val>,
    stack: Vec<Slot>,
    syms: Syms,
    rels: Vec<Rel>,
}

impl State {
    fn pop(&mut self) -> Slot {
        self.stack.pop().unwrap_or(Slot::TOP)
    }

    fn push(&mut self, val: Val) {
        self.stack.push(Slot::plain(val));
    }

    /// What local `index` holds: its own range, met with what every relation
    /// defining it says given the other local's range.
    fn local(&self, index: u32) -> Val {
        let mut val = self.locals.get(index as usize).copied().unwrap_or(Val::TOP);
        for rel in self.rels.iter().filter(|r| r.a == index) {
            let Some(b) = self.locals.get(rel.b as usize) else {
                continue;
            };
            let term = |bound: Option<Lin>, low: bool| -> Option<Lin> {
                let l = bound?;
                l.mul(rel.q).and_then(|t| t.add(rel.c)).or_else(|| {
                    // Two different symbols: fall back to a number.
                    let scaled = l.mul(rel.q)?;
                    let n = if low {
                        scaled.min(&self.syms) + rel.c.min(&self.syms)
                    } else {
                        scaled.max(&self.syms) + rel.c.max(&self.syms)
                    };
                    fits_i64(n).map(Lin::konst)
                })
            };
            let (lo, hi) = if rel.q >= 0 {
                (term(b.lo, true), term(b.hi, false))
            } else {
                (term(b.hi, true), term(b.lo, false))
            };
            val.lo = max_bound(val.lo, lo, &self.syms);
            val.hi = min_bound(val.hi, hi, &self.syms);
        }
        val
    }

    /// Assigns the value in `slot` to local `index`. A relation over that
    /// local survives only when the value is the local itself moved by a
    /// constant.
    fn assign_local(&mut self, index: u32, slot: &Slot) {
        match slot.stepped() {
            Some((l, d)) if l == index => {
                self.rels.retain_mut(|rel| {
                    let adjusted = if rel.a == index {
                        rel.c.add_const(d)
                    } else if rel.b == index {
                        d.checked_mul(rel.q)
                            .and_then(i64::checked_neg)
                            .and_then(|t| rel.c.add_const(t))
                    } else {
                        Some(rel.c)
                    };
                    adjusted.is_some_and(|c| {
                        rel.c = c;
                        true
                    })
                });
            }
            _ => self.rels.retain(|rel| rel.a != index && rel.b != index),
        }
        self.set_local(index, slot.val);
    }

    fn current(&self, operand: Operand) -> Val {
        operand.local.map_or(operand.val, |l| self.local(l))
    }

    /// Records a write to local `index`: nothing on the stack is a copy of it
    /// any longer.
    fn set_local(&mut self, index: u32, val: Val) {
        for slot in &mut self.stack {
            if slot.local == Some(index) {
                slot.local = None;
            }
            if slot.shift.is_some_and(|(l, _)| l == index) {
                slot.shift = None;
            }
            if let Some(cond) = &mut slot.cond {
                for operand in [&mut cond.lhs, &mut cond.rhs] {
                    if operand.local == Some(index) {
                        operand.local = None;
                    }
                }
            }
        }
        if let Some(slot) = self.locals.get_mut(index as usize) {
            *slot = val;
        }
    }

    /// Narrows local `index` to `val` without changing what it holds, so the
    /// copies of it on the stack narrow with it.
    fn narrow_local(&mut self, index: u32, val: Val) {
        if let Some(slot) = self.locals.get_mut(index as usize) {
            *slot = val;
        }
        for slot in &mut self.stack {
            if slot.local == Some(index) {
                slot.val = val;
            }
        }
    }

    fn join_with(&self, other: &State, widen: Option<&Widening>) -> State {
        let merge = |a: Val, b: Val, thresholds: &[Lin]| match widen {
            Some(w) => w.widen(a, &self.syms, b, &other.syms, thresholds),
            None => join_val(a, &self.syms, b, &other.syms),
        };
        let locals = self
            .locals
            .iter()
            .zip(&other.locals)
            .enumerate()
            .map(|(i, (a, b))| {
                let thresholds = widen
                    .and_then(|w| w.per_local.get(&(i as u32)))
                    .map_or(&[][..], Vec::as_slice);
                merge(*a, *b, thresholds)
            })
            .collect();
        // Aligned at the top: only the slots a label carries are meaningful
        // across paths, and those are the topmost ones on both.
        let n = self.stack.len().min(other.stack.len());
        let sa = &self.stack[self.stack.len() - n..];
        let sb = &other.stack[other.stack.len() - n..];
        let stack = sa
            .iter()
            .zip(sb)
            .map(|(a, b)| Slot {
                val: merge(a.val, b.val, &[]),
                local: if a.local == b.local { a.local } else { None },
                cond: if a.cond == b.cond { a.cond } else { None },
                shift: if a.shift == b.shift { a.shift } else { None },
            })
            .collect();
        let syms = self
            .syms
            .iter()
            .zip(&other.syms)
            .map(|(a, b)| (a.0.min(b.0), a.1.max(b.1)))
            .collect();
        // A relation survives a merge when each side either carries it or
        // satisfies it outright. At a loop header, two successive visits with
        // locals stepping by constants also propose the relation that ties
        // them; it is kept only while the next trip round re-establishes it.
        // A relation is over offsets, so it says something about the merged
        // local only where both sides measure it from the same base: one
        // that is an address on one side and a number on the other merges to
        // an unknown value, which the relation must not then bound.
        let holds = |st: &State, rel: &Rel| st.rels.contains(rel) || rel.holds_exactly(&st.locals);
        let base = |st: &State, i: u32| st.locals.get(i as usize).map(|v| v.base);
        let same_bases = |rel: &Rel| {
            base(self, rel.a) == base(other, rel.a)
                && base(self, rel.b) == Some(None)
                && base(other, rel.b) == Some(None)
        };
        let mut rels: Vec<Rel> = self
            .rels
            .iter()
            .chain(&other.rels)
            .filter(|rel| same_bases(rel) && holds(self, rel) && holds(other, rel))
            .copied()
            .collect();
        if widen.is_some() {
            let n = u32::try_from(self.locals.len()).unwrap_or(0);
            for a in 0..n {
                for b in 0..n {
                    if a != b
                        && let Some(rel) = Rel::between(a, b, &self.locals, &other.locals)
                    {
                        rels.push(rel);
                    }
                }
            }
        }
        let mut seen: Vec<Rel> = Vec::new();
        for rel in rels {
            if seen.len() < MAX_RELS && !seen.contains(&rel) {
                seen.push(rel);
            }
        }
        State {
            locals,
            stack,
            syms,
            rels: seen,
        }
    }

    fn join(&self, other: &State) -> State {
        self.join_with(other, None)
    }
}

/// How a loop header merges the state coming around its back edge.
///
/// A bound that the back edge does not move is kept. One that it does move is
/// sent, in order of preference, to:
///
/// 1. a bound the body compares that very local against (or one step short of
///    it), when that covers both states — the loop's own exit test is the best
///    guess at where the value stops;
/// 2. for the first rounds, the plain join, which settles anything that is
///    simply assigned a few different values;
/// 3. the 32-bit range, for a plain number;
/// 4. nothing.
///
/// Every choice is a guess the next round re-checks, so none of them is
/// trusted: a bound that is not inductive is moved again.
struct Widening<'t> {
    per_local: &'t std::collections::HashMap<u32, Vec<Lin>>,
    regions: &'t [Option<u32>],
    round: usize,
    /// Symbol ranges under which a symbolic bound would have covered both
    /// states. Collected as soft hints: worth assuming only if the proof fails
    /// without them.
    wanted: std::cell::RefCell<Vec<Hint>>,
}

impl Widening<'_> {
    /// The bounds to try, in two groups: those the body compares the local
    /// against, then those the region itself suggests.
    fn candidates(&self, v: &Val, thresholds: &[Lin]) -> (Vec<Lin>, Vec<Lin>) {
        let stride = match v.cong.m {
            0 | 1 => None,
            m => i64::try_from(m).ok(),
        };
        let mut own: Vec<Lin> = Vec::new();
        let mut push = |l: Option<Lin>| {
            if let Some(l) = l {
                own.push(l);
            }
        };
        for &t in thresholds {
            push(Some(t));
            push(t.add_const(-1));
            push(t.add_const(1));
            if let Some(m) = stride {
                push(t.add_const(-m));
                push(t.add_const(m));
            }
        }
        let mut region: Vec<Lin> = Vec::new();
        if let Some(size) = v
            .base
            .and_then(|b| self.regions.get(b as usize).copied().flatten())
        {
            let size = Lin::konst(i64::from(size));
            region.push(Lin::konst(0));
            region.extend(stride.and_then(|m| size.add_const(-m)));
            region.push(size);
        }
        own.sort();
        own.dedup();
        region.sort();
        region.dedup();
        (own, region)
    }

    /// Notes what `sym` would have to satisfy for `lower <= upper` to hold,
    /// when exactly one side is symbolic.
    fn want(&self, lower: Lin, upper: Lin, syms: &Syms) {
        let Some(diff) = lower.neg().and_then(|n| upper.add(n)) else {
            return;
        };
        // Only the first trip round the loop compares the values the code
        // computes; later rounds compare earlier guesses.
        if self.round > 1 {
            return;
        }
        let Some(mut hint) = solve_ge(diff, 0) else {
            return;
        };
        // An assumption the proof may or may not need: start with the mildest
        // one, that a symbol used as a bound is not negative.
        let (lo, _) = syms.get(hint.sym as usize).copied().unwrap_or((0, 0));
        if lo < 0 {
            if hint.min.is_none() {
                return;
            }
            hint = Hint {
                sym: hint.sym,
                min: Some(0),
                max: None,
            };
        }
        self.wanted.borrow_mut().push(hint);
    }

    fn widen(&self, a: Val, sa: &Syms, b: Val, sb: &Syms, thresholds: &[Lin]) -> Val {
        if a.base != b.base {
            return Val::TOP;
        }
        let plain = a.base.is_none();
        let cong = a.cong.join(b.cong);
        let stable_hi =
            matches!((a.hi, b.hi), (Some(x), Some(y)) if le(y, x, sb)) || a.hi.is_none();
        let stable_lo =
            matches!((a.lo, b.lo), (Some(x), Some(y)) if le(x, y, sb)) || a.lo.is_none();
        let (candidates, region) = if stable_hi && stable_lo {
            (Vec::new(), Vec::new())
        } else {
            self.candidates(&Val { cong, ..a }, thresholds)
        };
        // Constants before symbolic bounds, tightest first on each side.
        let ordered = |rev: bool| -> Vec<Lin> {
            let mut consts: Vec<Lin> = candidates
                .iter()
                .copied()
                .filter(|t| t.is_const())
                .collect();
            let mut syms: Vec<Lin> = candidates
                .iter()
                .copied()
                .filter(|t| !t.is_const())
                .collect();
            if rev {
                consts.reverse();
                syms.reverse();
            }
            consts.extend(syms);
            let mut region = region.clone();
            if rev {
                region.reverse();
            }
            consts.extend(region);
            consts
        };

        let hi = if stable_hi {
            a.hi
        } else if let (Some(x), Some(y)) = (a.hi, b.hi) {
            let found = ordered(false).into_iter().find(|&t| {
                let fits = le(x, t, sa) && le(y, t, sb);
                if !fits && !t.is_const() {
                    self.want(x, t, sa);
                    self.want(y, t, sb);
                }
                fits
            });
            found.or_else(|| {
                if self.round <= PLAIN_JOIN_ROUNDS {
                    join_hi(Some(x), sa, Some(y), sb, plain)
                } else if self.round <= FORCE_TOP_ROUNDS && plain {
                    let t = Lin::konst(I32_MAX);
                    (le(x, t, sa) && le(y, t, sb)).then_some(t)
                } else {
                    None
                }
            })
        } else {
            None
        };
        let lo = if stable_lo {
            a.lo
        } else if let (Some(x), Some(y)) = (a.lo, b.lo) {
            let found = ordered(true).into_iter().find(|&t| {
                let fits = le(t, x, sa) && le(t, y, sb);
                if !fits && !t.is_const() {
                    self.want(t, x, sa);
                    self.want(t, y, sb);
                }
                fits
            });
            found.or_else(|| {
                if self.round <= PLAIN_JOIN_ROUNDS {
                    join_lo(Some(x), sa, Some(y), sb, plain)
                } else if self.round <= FORCE_TOP_ROUNDS && plain {
                    let t = Lin::konst(I32_MIN);
                    (le(t, x, sa) && le(t, y, sb)).then_some(t)
                } else {
                    None
                }
            })
        } else {
            None
        };
        tighten(Val {
            base: a.base,
            lo,
            hi,
            cong,
        })
    }
}

/// A narrowing of one symbol's admitted range that would make a failed check
/// pass.
#[derive(Debug, Clone, Copy)]
struct Hint {
    sym: u32,
    min: Option<i64>,
    max: Option<i64>,
}

fn floor_div(a: i128, b: i128) -> i128 {
    a.div_euclid(b) - if b < 0 && a.rem_euclid(b) != 0 { 1 } else { 0 }
}

fn ceil_div(a: i128, b: i128) -> i128 {
    -floor_div(-a, b)
}

/// The range of `sym` for which `k*sym + c <= bound`.
fn solve_le(l: Lin, bound: i128) -> Option<Hint> {
    if l.k == 0 {
        return None;
    }
    let (k, c) = (i128::from(l.k), i128::from(l.c));
    if k > 0 {
        Some(Hint {
            sym: l.s,
            min: None,
            max: Some(fits_i64(floor_div(bound - c, k))?),
        })
    } else {
        Some(Hint {
            sym: l.s,
            min: Some(fits_i64(ceil_div(bound - c, k))?),
            max: None,
        })
    }
}

/// The range of `sym` for which `k*sym + c >= bound`.
fn solve_ge(l: Lin, bound: i128) -> Option<Hint> {
    let neg = Lin {
        k: l.k.checked_neg()?,
        s: l.s,
        c: l.c.checked_neg()?,
    };
    solve_le(neg, -bound)
}

/// State shared by every function activation of one attempt.
struct Attempt<'m> {
    module: &'m ParsedModule,
    closure: &'m BTreeSet<u32>,
    regions: &'m [Option<u32>],
    /// Why a parameter with no region has none, for the rejection message.
    no_grant: &'static str,
    steps: u64,
    failures: Vec<String>,
    /// How many checks failed, whether or not their reason was kept.
    failed: usize,
    hints: Vec<Hint>,
    /// Narrowings nothing demanded but that might let a loop bound be found:
    /// tried only when the demanded ones change nothing.
    soft_hints: Vec<Hint>,
    /// The range each symbol is assumed to lie in on entry to the root.
    assumed: &'m Syms,
    /// Non-zero while a loop is still being iterated to its fixed point. The
    /// states seen then are narrower than the ones the loop settles on, so
    /// nothing is checked against them and no activation entered from them is
    /// remembered as verified; the settled body is walked once more for that.
    settling: u32,
    call_stack: Vec<u32>,
    /// The operands [`crate::provenance`] proved stay inside the closure's
    /// own stack frames. No parameter's region is asked to hold them.
    framed: &'m FramedSites,
    /// The operator being stepped, and whether the operand being checked is
    /// the source address of a `memory.copy`: the key into `framed`.
    site: (usize, bool),
    /// Regions open right now, summed over the whole call stack.
    nesting: usize,
    verified: std::collections::HashSet<(u32, Vec<Val>, Syms)>,
}

impl Attempt<'_> {
    fn fail(&mut self, reason: String) {
        self.failed += 1;
        self.failures.push(reason);
        if self.failures.len() > 4 {
            self.failures.remove(0);
        }
    }

    /// Records the narrowing of a symbol's entry range that a failed check
    /// asks for.
    ///
    /// The check failed at a point where the symbol is already known to lie
    /// in `syms`, which may be narrower than the entry assumption. Only values
    /// in that narrower range are known to violate, so where the range sits on
    /// an end of the assumption, the bound is relaxed to cut off exactly those.
    fn hint(&mut self, hint: Option<Hint>, syms: &Syms) {
        let Some(mut hint) = hint else { return };
        if self.settling > 0 {
            return;
        }
        let idx = hint.sym as usize;
        if let (Some(&(lo, hi)), Some(&(alo, ahi))) = (syms.get(idx), self.assumed.get(idx)) {
            if let Some(max) = hint.max
                && hi == ahi
            {
                hint.max = Some(max.max(lo.saturating_sub(1)));
            }
            if let Some(min) = hint.min
                && lo == alo
            {
                hint.min = Some(min.min(hi.saturating_add(1)));
            }
            // A bound that no value on this path meets would "repair" the
            // access only by making the path unreachable. That is a guard
            // when the path is one end of the assumed range (handled above),
            // and otherwise no repair at all.
            if hint.max.is_some_and(|max| max < lo) && hi != ahi {
                return;
            }
            if hint.min.is_some_and(|min| min > hi) && lo != alo {
                return;
            }
        }
        self.hints.push(hint);
    }

    /// Asks for the path an unrepairable access sits on to be made
    /// unreachable, when a bound on one scalar can do that.
    ///
    /// An access through something that is no declared region cannot be put
    /// inside one by any bound. But a body often reaches such an access only
    /// for some arguments, a positive count say, and is contained for the
    /// rest because it then touches nothing. The path's own range for a scalar
    /// says which arguments reach it; when that range is one end of the
    /// assumed one, cutting it off is a guard.
    fn exclude_path(&mut self, syms: &Syms) {
        if self.settling > 0 {
            return;
        }
        for (idx, (&(lo, hi), &(alo, ahi))) in syms.iter().zip(self.assumed).enumerate() {
            let sym = u32::try_from(idx).unwrap_or(u32::MAX);
            let hint = if lo > alo && hi == ahi {
                Hint {
                    sym,
                    min: None,
                    max: Some(lo - 1),
                }
            } else if hi < ahi && lo == alo {
                Hint {
                    sym,
                    min: Some(hi + 1),
                    max: None,
                }
            } else {
                continue;
            };
            self.hints.push(hint);
            return;
        }
    }

    /// Asks for the symbol behind a plain number to be non-negative, when
    /// that number is exactly a positive multiple of one symbol.
    fn hint_nonneg(&mut self, v: &Val, syms: &Syms) {
        if let Some(l) = v.exact()
            && !l.is_const()
            && v.base.is_none()
        {
            let _ = syms;
            self.soft_hints
                .extend(solve_ge(l, 0).filter(|h| h.min.is_some()));
        }
    }

    fn region_size(&self, param: u32) -> Option<i64> {
        self.regions
            .get(param as usize)
            .copied()
            .flatten()
            .map(i64::from)
    }

    /// Checks that the `len` bytes at `addr + offset` are inside the region
    /// `addr` points into, recording a failure (and a hint, when a bound on a
    /// scalar parameter would repair it) otherwise.
    fn check_access(
        &mut self,
        what: &str,
        addr: Val,
        offset: u64,
        len: Val,
        syms: &Syms,
        func: u32,
    ) {
        if self.settling > 0 || self.framed.contains(&(func, self.site.0, self.site.1)) {
            return;
        }
        let Some(param) = addr.base else {
            let through = match addr.exact().filter(|l| !l.is_const()) {
                Some(l) => format!("parameter {}, {}", l.s, self.no_grant),
                None => "a value that is not an address inside any parameter's declared type"
                    .to_string(),
            };
            self.exclude_path(syms);
            self.fail(format!(
                "function {func}: {what} addresses memory through {through}"
            ));
            return;
        };
        let Some(size) = self.region_size(param) else {
            self.exclude_path(syms);
            self.fail(format!(
                "function {func}: {what} addresses memory through parameter {param}, {}",
                self.no_grant
            ));
            return;
        };
        let mut ok = true;

        match addr.lo {
            Some(lo) if le(Lin::konst(0), lo, syms) => {}
            Some(lo) => {
                ok = false;
                self.hint(solve_ge(lo, 0), syms);
            }
            None => ok = false,
        }

        // The extent, as an unsigned count of bytes.
        let len_hi = match normalize(len, false, 32, syms) {
            Some((v, false)) => v.hi,
            _ => {
                // A length that may be negative as a signed number is a huge
                // unsigned one. Ask for it to be non-negative.
                ok = false;
                self.hint(len.lo.and_then(|lo| solve_ge(lo, 0)), syms);
                len.hi
            }
        };
        let end = i64::try_from(offset)
            .ok()
            .and_then(|off| add_hi(addr.hi, Some(Lin::konst(off)), syms))
            .and_then(|e| match len_hi {
                Some(l) => e
                    .add(l)
                    .or_else(|| fits_i64(e.max(syms) + l.max(syms)).map(Lin::konst)),
                None => None,
            });
        match end {
            Some(end) if le(end, Lin::konst(size), syms) => {}
            Some(end) => {
                ok = false;
                self.hint(solve_le(end, i128::from(size)), syms);
            }
            None => ok = false,
        }

        if ok {
            return;
        }
        let reach = match end {
            Some(e) if e.is_const() && e.c < I32_MAX => format!("may reach byte {} of", e.c),
            Some(e) if e.is_const() => "has no upper bound within".to_string(),
            Some(_) => "reaches a byte offset that depends on a scalar parameter of".to_string(),
            None => "has no upper bound within".to_string(),
        };
        let from = match addr.lo {
            Some(l) if le(Lin::konst(0), l, syms) => String::new(),
            Some(l) if l.is_const() => format!(", starting {} bytes before it", -l.c),
            _ => ", and may start before it".to_string(),
        };
        self.fail(format!(
            "function {func}: {what} {reach} parameter {param}'s {size} declared bytes{from}"
        ));
    }
}

/// One function body under analysis.
struct Interp<'a, 'b, 'm> {
    attempt: &'b mut Attempt<'m>,
    ops: &'b [Operator<'a>],
    func: u32,
    /// For each local, the bounds the body has compared it against. A loop
    /// header tries these first when that local's range moves.
    thresholds: std::collections::HashMap<u32, Vec<Lin>>,
    depth: usize,
}

struct RegionResult {
    fallthrough: Option<State>,
    branch_acc: Vec<Option<State>>,
}

enum Step {
    Continue,
    Unreachable,
}

/// The analysis gave up on this attempt for a reason no hint repairs.
struct Abort;

type Flow<T> = Result<T, Abort>;

fn join_opt(a: Option<State>, b: Option<State>) -> Option<State> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.join(&b)),
        (a, b) => a.or(b),
    }
}

fn accumulate(acc: &mut Vec<Option<State>>, depth: u32, state: &State) {
    let d = depth as usize;
    if acc.len() <= d {
        acc.resize(d + 1, None);
    }
    acc[d] = join_opt(acc[d].take(), Some(state.clone()));
}

fn merge_outer(outer: &mut Vec<Option<State>>, inner: Vec<Option<State>>) {
    if outer.len() < inner.len() {
        outer.resize(inner.len(), None);
    }
    for (slot, contrib) in outer.iter_mut().zip(inner) {
        *slot = join_opt(slot.take(), contrib);
    }
}

fn opens_block(op: &Operator) -> bool {
    matches!(
        op,
        Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::Forall { .. }
            | Operator::Exists { .. }
            | Operator::Assume { .. }
            | Operator::Unique { .. }
    )
}

impl<'a, 'b, 'm> Interp<'a, 'b, 'm> {
    fn abort<T>(&mut self, reason: String) -> Flow<T> {
        self.attempt.fail(reason);
        Err(Abort)
    }

    /// A bare value used as a condition is a comparison with zero.
    fn note_truthiness(&mut self, slot: &Slot) {
        if slot.cond.is_none() {
            self.note_comparison(slot, &Slot::plain(Val::konst(0)));
        }
    }

    /// Remembers that `a` was compared against `b`: if `a` is a local and `b`
    /// a single value, that value is where a loop over the local may stop.
    fn note_comparison(&mut self, a: &Slot, b: &Slot) {
        for (subject, bound) in [(a, b), (b, a)] {
            if let (Some(local), Some(l)) = (subject.local, bound.val.exact()) {
                let known = self.thresholds.entry(local).or_default();
                if known.len() < MAX_THRESHOLDS && !known.contains(&l) {
                    known.push(l);
                }
            }
        }
    }

    fn match_end(&mut self, open: usize, limit: usize) -> Flow<usize> {
        let mut nesting = 0usize;
        for (i, op) in self.ops.iter().enumerate().take(limit).skip(open) {
            if opens_block(op) {
                nesting += 1;
            } else if matches!(op, Operator::End) {
                nesting = nesting.saturating_sub(1);
                if nesting == 0 {
                    return Ok(i);
                }
            }
        }
        self.abort(format!(
            "function {}: unbalanced structured control flow",
            self.func
        ))
    }

    fn find_else(&self, start: usize, end: usize) -> Option<usize> {
        let mut nesting = 0usize;
        for (i, op) in self.ops.iter().enumerate().take(end).skip(start) {
            if opens_block(op) {
                nesting += 1;
            } else if matches!(op, Operator::End) {
                nesting = nesting.saturating_sub(1);
            } else if matches!(op, Operator::Else) && nesting == 0 {
                return Some(i);
            }
        }
        None
    }

    fn block_arity(&self, blockty: BlockType) -> (usize, usize) {
        match blockty {
            BlockType::Empty => (0, 0),
            BlockType::Type(_) => (0, 1),
            BlockType::FuncType(t) => match type_sig(self.attempt.module, t) {
                Some(sig) => (sig.params.len(), sig.results.len()),
                None => (0, 0),
            },
        }
    }

    fn entry_state(outer: &State, param_arity: usize) -> State {
        let take = param_arity.min(outer.stack.len());
        State {
            locals: outer.locals.clone(),
            stack: outer.stack[outer.stack.len() - take..].to_vec(),
            syms: outer.syms.clone(),
            rels: outer.rels.clone(),
        }
    }

    /// The state after a block: the outer stack below the block's parameters,
    /// with every remembered local forgotten (the block may have written it),
    /// then the block's results.
    fn exit_state(
        outer: &State,
        inner: Option<&State>,
        param_arity: usize,
        result_arity: usize,
    ) -> State {
        let keep = outer.stack.len().saturating_sub(param_arity);
        let mut stack: Vec<Slot> = outer.stack[..keep].to_vec();
        for slot in &mut stack {
            slot.forget_locals();
        }
        match inner {
            Some(inner) => {
                let have = inner.stack.len().min(result_arity);
                stack.extend(std::iter::repeat_n(Slot::TOP, result_arity - have));
                stack.extend_from_slice(&inner.stack[inner.stack.len() - have..]);
                State {
                    locals: inner.locals.clone(),
                    stack,
                    syms: inner.syms.clone(),
                    rels: inner.rels.clone(),
                }
            }
            // No path reaches the end of the block. What follows is dead code;
            // model it with nothing known.
            None => {
                stack.extend(std::iter::repeat_n(Slot::TOP, result_arity));
                State {
                    locals: vec![Val::TOP; outer.locals.len()],
                    stack,
                    syms: outer.syms.clone(),
                    rels: Vec::new(),
                }
            }
        }
    }

    /// Walks one region. Every region open at once, across every activation
    /// of the abstract inlining, is one frame of this recursion on the host
    /// stack, so the limit is on their total and not on one function's own
    /// nesting: thirty-two calls each a few hundred blocks deep would
    /// otherwise overflow the stack of an ordinary thread.
    fn interpret(
        &mut self,
        start: usize,
        end: usize,
        entry: State,
        depth: usize,
    ) -> Flow<RegionResult> {
        if self.attempt.nesting >= MAX_ANALYSIS_DEPTH {
            return self.abort(
                "the closure's calls and structured control flow nest too deeply to analyze"
                    .to_string(),
            );
        }
        self.attempt.nesting += 1;
        let result = self.interpret_region(start, end, entry, depth);
        self.attempt.nesting -= 1;
        result
    }

    fn interpret_region(
        &mut self,
        start: usize,
        end: usize,
        entry: State,
        depth: usize,
    ) -> Flow<RegionResult> {
        if depth > MAX_ANALYSIS_DEPTH {
            return self.abort(format!(
                "function {}: structured control flow is nested too deeply to analyze",
                self.func
            ));
        }
        let mut state = entry;
        let mut reachable = true;
        let mut branch_acc: Vec<Option<State>> = Vec::new();

        let mut i = start;
        while i < end {
            self.attempt.steps += 1;
            if self.attempt.steps > STEP_BUDGET {
                return self.abort(
                    "the closure is too large for the containment analysis to finish".to_string(),
                );
            }
            let op = &self.ops[i];
            match op {
                Operator::Block { blockty }
                | Operator::Forall { blockty }
                | Operator::Exists { blockty }
                | Operator::Assume { blockty }
                | Operator::Unique { blockty } => {
                    let body_end = self.match_end(i, end)?;
                    if reachable {
                        let (pa, ra) = self.block_arity(*blockty);
                        let inner_entry = Self::entry_state(&state, pa);
                        let mut region = self.interpret(i + 1, body_end, inner_entry, depth + 1)?;
                        let target0 = if region.branch_acc.is_empty() {
                            None
                        } else {
                            region.branch_acc.remove(0)
                        };
                        let inner = join_opt(region.fallthrough, target0);
                        reachable = inner.is_some();
                        state = Self::exit_state(&state, inner.as_ref(), pa, ra);
                        merge_outer(&mut branch_acc, region.branch_acc);
                    }
                    i = body_end + 1;
                }
                Operator::Loop { blockty } => {
                    let body_end = self.match_end(i, end)?;
                    if reachable {
                        let (pa, ra) = self.block_arity(*blockty);
                        let (inner, acc) = self.run_loop(i + 1, body_end, &state, pa, depth)?;
                        reachable = inner.is_some();
                        state = Self::exit_state(&state, inner.as_ref(), pa, ra);
                        merge_outer(&mut branch_acc, acc);
                    }
                    i = body_end + 1;
                }
                Operator::If { blockty } => {
                    let if_end = self.match_end(i, end)?;
                    if reachable {
                        let (pa, ra) = self.block_arity(*blockty);
                        let cond_slot = state.pop();
                        let cond = truthiness(&cond_slot);
                        let outer = state.clone();
                        let entry = Self::entry_state(&outer, pa);
                        let else_idx = self.find_else(i + 1, if_end);
                        let (true_end, false_range) = match else_idx {
                            Some(e) => (e, Some((e + 1, if_end))),
                            None => (if_end, None),
                        };
                        let mut acc: Vec<Option<State>> = Vec::new();
                        let mut exits: Option<State> = None;
                        if let Some(st) = self.refine(&entry, &cond, true) {
                            let r = self.interpret(i + 1, true_end, st, depth + 1)?;
                            exits = join_opt(exits, r.fallthrough);
                            merge_outer(&mut acc, r.branch_acc);
                        }
                        if let Some(st) = self.refine(&entry, &cond, false) {
                            match false_range {
                                Some((fs, fe)) => {
                                    let r = self.interpret(fs, fe, st, depth + 1)?;
                                    exits = join_opt(exits, r.fallthrough);
                                    merge_outer(&mut acc, r.branch_acc);
                                }
                                None => exits = join_opt(exits, Some(st)),
                            }
                        }
                        let target0 = if acc.is_empty() { None } else { acc.remove(0) };
                        let inner = join_opt(exits, target0);
                        reachable = inner.is_some();
                        state = Self::exit_state(&outer, inner.as_ref(), pa, ra);
                        merge_outer(&mut branch_acc, acc);
                    }
                    i = if_end + 1;
                }
                Operator::Else | Operator::End => {
                    return self.abort(format!(
                        "function {}: unbalanced structured control flow",
                        self.func
                    ));
                }
                _ => {
                    if reachable {
                        self.attempt.site = (i, false);
                        match self.step(op, &mut state, &mut branch_acc)? {
                            Step::Continue => {}
                            Step::Unreachable => reachable = false,
                        }
                    }
                    i += 1;
                }
            }
        }

        Ok(RegionResult {
            fallthrough: reachable.then_some(state),
            branch_acc,
        })
    }

    #[allow(clippy::type_complexity)]
    fn run_loop(
        &mut self,
        body_start: usize,
        body_end: usize,
        outer: &State,
        param_arity: usize,
        depth: usize,
    ) -> Flow<(Option<State>, Vec<Option<State>>)> {
        let mut header = Self::entry_state(outer, param_arity);
        // A loop header is reached again with different values in its locals,
        // so nothing remembered about them on entry may be kept.
        for slot in &mut header.stack {
            slot.forget_locals();
        }
        let mut rounds = 0usize;
        loop {
            self.attempt.settling += 1;
            let settled = self.interpret(body_start, body_end, header.clone(), depth + 1);
            self.attempt.settling -= 1;
            let mut region = settled?;
            let back = if region.branch_acc.is_empty() {
                None
            } else {
                region.branch_acc.remove(0)
            };
            rounds += 1;
            let next = match &back {
                None => header.clone(),
                Some(b) => {
                    let widening = Widening {
                        per_local: &self.thresholds,
                        regions: self.attempt.regions,
                        round: rounds,
                        wanted: std::cell::RefCell::new(Vec::new()),
                    };
                    let next = header.join_with(b, Some(&widening));
                    self.attempt.soft_hints.extend(widening.wanted.into_inner());
                    next
                }
            };
            if next == header {
                // The header is stable. Walk the body once more from it, this
                // time checking every access against the settled state.
                let mut region = self.interpret(body_start, body_end, header, depth + 1)?;
                if !region.branch_acc.is_empty() {
                    region.branch_acc.remove(0);
                }
                return Ok((region.fallthrough, region.branch_acc));
            }
            if rounds >= MAX_LOOP_ROUNDS {
                return self.abort(format!(
                    "function {}: a loop did not reach a fixed point",
                    self.func
                ));
            }
            header = next;
        }
    }

    /// The state on the edge where `cond` has the given truth value, or `None`
    /// when that edge cannot be taken.
    fn refine(&mut self, state: &State, cond: &Cond, truth: bool) -> Option<State> {
        let mut st = state.clone();
        let truth = truth ^ cond.negated;
        // Canonical form: `x REL y` with REL one of <, <=, ==, !=.
        let (rel, flip) = match (cond.op, truth) {
            (CmpOp::Eq, true) | (CmpOp::Ne, false) => (CmpOp::Eq, false),
            (CmpOp::Eq, false) | (CmpOp::Ne, true) => (CmpOp::Ne, false),
            (CmpOp::Lt, true) | (CmpOp::Ge, false) => (CmpOp::Lt, false),
            (CmpOp::Lt, false) | (CmpOp::Ge, true) => (CmpOp::Le, true),
            (CmpOp::Le, true) | (CmpOp::Gt, false) => (CmpOp::Le, false),
            (CmpOp::Le, false) | (CmpOp::Gt, true) => (CmpOp::Lt, true),
        };
        let (xo, yo) = if flip {
            (cond.rhs, cond.lhs)
        } else {
            (cond.lhs, cond.rhs)
        };
        let (x0, y0) = (st.current(xo), st.current(yo));

        // Bring both sides into a form where comparing offsets is comparing
        // values.
        let signed = cond.signed || rel_is_equality(rel);
        let (mut x, mut y, x_kept, y_kept) = match (x0.base, y0.base) {
            (None, None) => {
                let (Some((x, xr)), Some((y, yr))) = (
                    normalize(x0, signed, cond.bits, &st.syms),
                    normalize(y0, signed, cond.bits, &st.syms),
                ) else {
                    return Some(st);
                };
                (x, y, !xr, !yr)
            }
            (Some(a), Some(b)) if a == b && (!cond.signed || rel_is_equality(rel)) => {
                let Some(size) = self.attempt.region_size(a).map(i128::from) else {
                    return Some(st);
                };
                // Offsets that differ as numbers may still be one address
                // modulo 2^32, so ordering and equality say something about
                // them only inside the region. Inequality needs no such
                // care: equal offsets are always equal addresses.
                if rel != CmpOp::Ne
                    && !(within(&x0, &st.syms, 0, size) && within(&y0, &st.syms, 0, size))
                {
                    return Some(st);
                }
                (x0, y0, true, true)
            }
            _ => return Some(st),
        };

        match rel {
            CmpOp::Lt | CmpOp::Le => {
                let d = i64::from(rel == CmpOp::Lt);
                x.hi = min_bound(x.hi, y.hi.and_then(|h| h.add_const(-d)), &st.syms);
                y.lo = max_bound(y.lo, x.lo.and_then(|l| l.add_const(d)), &st.syms);
            }
            CmpOp::Eq => {
                let lo = max_bound(x.lo, y.lo, &st.syms);
                let hi = min_bound(x.hi, y.hi, &st.syms);
                (x.lo, x.hi, y.lo, y.hi) = (lo, hi, lo, hi);
            }
            _ => {
                if let (Some(a), Some(b)) = (x.exact(), y.exact())
                    && a == b
                {
                    return None;
                }
                // `k*sym + c != 0` removes one value of the symbol, which a
                // range can only express at its ends.
                if x_kept
                    && y_kept
                    && let (Some(a), Some(b)) = (x.exact(), y.exact())
                    && let Some(diff) = b.neg().and_then(|nb| a.add(nb))
                    && !diff.is_const()
                    && i128::from(diff.c).rem_euclid(i128::from(diff.k)) == 0
                    && let Some(range) = st.syms.get_mut(diff.s as usize)
                {
                    let excluded = -i128::from(diff.c) / i128::from(diff.k);
                    if i128::from(range.0) == excluded {
                        range.0 += 1;
                    }
                    if i128::from(range.1) == excluded {
                        range.1 -= 1;
                    }
                    if range.0 > range.1 {
                        return None;
                    }
                }
                trim_unequal(&mut x, &y);
                trim_unequal(&mut y, &x);
            }
        }

        let (x, y) = (tighten(x), tighten(y));
        let i32_range = (i128::from(I32_MIN), i128::from(I32_MAX));
        for (orig, new, kept, operand) in [(x0, x, x_kept, xo), (y0, y, y_kept, yo)] {
            // A side re-read as an unsigned number still says something about
            // the signed one it came from once the comparison has confined it
            // to the non-negative half, where the two readings agree.
            let agrees = within(&orig, &st.syms, i32_range.0, i32_range.1)
                && within(&new, &st.syms, 0, i32_range.1);
            if !kept && !agrees {
                self.attempt.hint_nonneg(&orig, &st.syms);
            }
            let kept = kept || agrees;
            if let (Some(lo), Some(hi)) = (new.lo, new.hi)
                && let Some(below) = lo.add_const(-1)
                && le(hi, below, &st.syms)
            {
                return None;
            }
            // A range between a number and a bound in a symbol is non-empty
            // only for some values of the symbol: `1 <= x <= n` says `n >= 1`.
            if let (Some(lo), Some(hi)) = (new.lo, new.hi)
                && let Some(width) = lo.neg().and_then(|n| hi.add(n))
                && !width.is_const()
                && let Some(needed) = solve_ge(width, 0)
                && let Some(range) = st.syms.get_mut(needed.sym as usize)
            {
                if let Some(min) = needed.min {
                    range.0 = range.0.max(min);
                }
                if let Some(max) = needed.max {
                    range.1 = range.1.min(max);
                }
                if range.0 > range.1 {
                    return None;
                }
            }
            // A side that is exactly a symbol keeps that form; what was learned
            // goes into the symbol's own range instead.
            let symbolic = orig
                .exact()
                .filter(|l| !l.is_const() && orig.base.is_none());
            match symbolic {
                Some(l) if kept => {
                    let other = if operand == xo { y0 } else { x0 };
                    narrow_symbol(&mut st.syms, l, &new, rel, &other)?;
                }
                Some(_) => {}
                None => {
                    if let Some(local) = operand.local {
                        if !kept {
                            // `new` states the value under another
                            // representative modulo 2^N, and a relation
                            // over this local is about the old one: met with
                            // it, a bound from each would be combined.
                            st.rels.retain(|rel| rel.a != local && rel.b != local);
                        }
                        st.narrow_local(local, new);
                    }
                }
            }
        }
        Some(st)
    }

    fn step(
        &mut self,
        op: &Operator,
        state: &mut State,
        branch_acc: &mut Vec<Option<State>>,
    ) -> Flow<Step> {
        use Operator::*;
        let func = self.func;
        match op {
            LocalGet { local_index } => {
                let val = state.local(*local_index);
                state.stack.push(Slot {
                    val,
                    local: Some(*local_index),
                    cond: None,
                    shift: None,
                });
            }
            LocalSet { local_index } => {
                let v = state.pop();
                state.assign_local(*local_index, &v);
            }
            LocalTee { local_index } => {
                let v = state.pop();
                // On the stack during the assignment, so that a remembered
                // comparison over this local is detached from it: the
                // comparison is about the value the local held before.
                state.stack.push(Slot {
                    val: v.val,
                    local: None,
                    cond: v.cond,
                    shift: None,
                });
                state.assign_local(*local_index, &v);
                if let Some(top) = state.stack.last_mut() {
                    top.local = Some(*local_index);
                }
            }
            I32Const { value } => state.push(Val::konst(i64::from(*value))),
            I64Const { value } => state.push(Val::konst(*value)),
            F32Const { .. } | F64Const { .. } => state.push(Val::TOP),
            I32Uzumaki { .. } | I64Uzumaki { .. } | GlobalGet { .. } => state.push(Val::TOP),
            GlobalSet { .. } | Drop => {
                state.pop();
            }

            I32Load { memarg } | F32Load { memarg } => self.load(state, memarg, 4, Val::TOP),
            I64Load { memarg } | F64Load { memarg } => self.load(state, memarg, 8, Val::TOP),
            I32Load8S { memarg } | I64Load8S { memarg } => {
                self.load(state, memarg, 1, Val::range(-128, 127));
            }
            I32Load8U { memarg } | I64Load8U { memarg } => {
                self.load(state, memarg, 1, Val::range(0, 255));
            }
            I32Load16S { memarg } | I64Load16S { memarg } => {
                self.load(state, memarg, 2, Val::range(-32768, 32767));
            }
            I32Load16U { memarg } | I64Load16U { memarg } => {
                self.load(state, memarg, 2, Val::range(0, 65535));
            }
            I64Load32S { memarg } => self.load(state, memarg, 4, Val::range(I32_MIN, I32_MAX)),
            I64Load32U { memarg } => self.load(state, memarg, 4, Val::range(0, U32_MAX)),

            I32Store { memarg } | F32Store { memarg } | I64Store32 { memarg } => {
                self.store(state, memarg, 4);
            }
            I64Store { memarg } | F64Store { memarg } => self.store(state, memarg, 8),
            I32Store8 { memarg } | I64Store8 { memarg } => self.store(state, memarg, 1),
            I32Store16 { memarg } | I64Store16 { memarg } => self.store(state, memarg, 2),

            MemoryFill { .. } => {
                let size = state.pop().val;
                state.pop();
                let dest = state.pop().val;
                self.attempt
                    .check_access("a `memory.fill`", dest, 0, size, &state.syms, func);
            }
            MemoryCopy { .. } => {
                let size = state.pop().val;
                let src = state.pop().val;
                let dest = state.pop().val;
                self.attempt.check_access(
                    "the destination of a `memory.copy`",
                    dest,
                    0,
                    size,
                    &state.syms,
                    func,
                );
                self.attempt.site.1 = true;
                self.attempt.check_access(
                    "the source of a `memory.copy`",
                    src,
                    0,
                    size,
                    &state.syms,
                    func,
                );
            }
            MemoryInit { .. } => {
                let size = state.pop().val;
                state.pop();
                let dest = state.pop().val;
                self.attempt
                    .check_access("a `memory.init`", dest, 0, size, &state.syms, func);
            }
            MemorySize { .. } => state.push(Val::range(0, 65536)),
            MemoryGrow { .. } => {
                state.pop();
                state.push(Val::TOP);
            }

            Select | TypedSelect { .. } => {
                let c = state.pop();
                let b = state.pop();
                let a = state.pop();
                self.note_truthiness(&c);
                let cond = truthiness(&c);
                let pick = |st: &State, s: &Slot| s.local.map_or(s.val, |l| st.local(l));
                let on_true = self.refine(state, &cond, true);
                let on_false = self.refine(state, &cond, false);
                let val = match (&on_true, &on_false) {
                    (Some(t), Some(f)) => join_val(pick(t, &a), &t.syms, pick(f, &b), &f.syms),
                    (Some(t), None) => pick(t, &a),
                    (None, Some(f)) => pick(f, &b),
                    (None, None) => Val::TOP,
                };
                state.push(val);
            }

            Call { function_index } => {
                let Some(sig) = self.attempt.module.func_sig(*function_index).cloned() else {
                    return self.abort(format!(
                        "function {func}: a call names function {function_index}, which has no \
                         signature"
                    ));
                };
                let n = sig.params.len();
                let mut args = vec![Val::TOP; n];
                for slot in args.iter_mut().rev() {
                    *slot = state.pop().val;
                }
                self.call(*function_index, args, &state.syms)?;
                for _ in 0..sig.results.len() {
                    state.push(Val::TOP);
                }
            }
            CallIndirect { .. } | ReturnCall { .. } | ReturnCallIndirect { .. } => {
                return self.abort(format!(
                    "function {func}: an indirect or tail call cannot be followed"
                ));
            }

            Br { relative_depth } => {
                accumulate(branch_acc, *relative_depth, state);
                return Ok(Step::Unreachable);
            }
            BrIf { relative_depth } => {
                let c = state.pop();
                self.note_truthiness(&c);
                let cond = truthiness(&c);
                if let Some(taken) = self.refine(state, &cond, true) {
                    accumulate(branch_acc, *relative_depth, &taken);
                }
                match self.refine(state, &cond, false) {
                    Some(rest) => *state = rest,
                    None => return Ok(Step::Unreachable),
                }
            }
            BrTable { targets } => {
                state.pop();
                accumulate(branch_acc, targets.default(), state);
                for target in targets.targets() {
                    let Ok(target) = target else {
                        return self.abort(format!("function {func}: malformed `br_table`"));
                    };
                    accumulate(branch_acc, target, state);
                }
                return Ok(Step::Unreachable);
            }
            Return | Unreachable => return Ok(Step::Unreachable),
            Nop => {}

            I32Add | I64Add => {
                let b = state.pop();
                let a = state.pop();
                let shift = match (a.stepped(), b.stepped()) {
                    (Some((l, d)), _) if b.val.base.is_none() => b
                        .val
                        .exact_const()
                        .and_then(|k| d.checked_add(k))
                        .map(|d| (l, d)),
                    (_, Some((l, d))) if a.val.base.is_none() => a
                        .val
                        .exact_const()
                        .and_then(|k| d.checked_add(k))
                        .map(|d| (l, d)),
                    _ => None,
                };
                state.stack.push(Slot {
                    shift,
                    ..Slot::plain(val_add(a.val, b.val, &state.syms))
                });
            }
            I32Sub | I64Sub => {
                let b = state.pop();
                let a = state.pop();
                let shift = match a.stepped() {
                    Some((l, d)) if b.val.base.is_none() => b
                        .val
                        .exact_const()
                        .and_then(|k| d.checked_sub(k))
                        .map(|d| (l, d)),
                    _ => None,
                };
                state.stack.push(Slot {
                    shift,
                    ..Slot::plain(val_sub(a.val, b.val, &state.syms))
                });
            }
            I32Mul | I64Mul => {
                let b = state.pop().val;
                let a = state.pop().val;
                let v = match (a.exact_const(), b.exact_const()) {
                    (_, Some(f)) => val_mul_const(a, f),
                    (Some(f), _) => val_mul_const(b, f),
                    _ => Val::TOP,
                };
                state.push(v);
            }
            I32Shl | I64Shl => {
                let bits = if matches!(op, I32Shl) { 32 } else { 64 };
                let count = state.pop().val;
                let a = state.pop().val;
                let v = match count.exact_const() {
                    Some(n) => {
                        let shift = (n as u64) % bits;
                        if shift >= 62 {
                            Val::TOP
                        } else {
                            val_mul_const(a, 1i64 << shift)
                        }
                    }
                    None => Val::TOP,
                };
                state.push(v);
            }
            I32ShrU | I64ShrU | I32DivU | I64DivU => {
                let bits = if matches!(op, I32ShrU | I32DivU) {
                    32
                } else {
                    64
                };
                let b = state.pop().val;
                let a = state.pop().val;
                let divisor = match (op, b.unsigned_const(bits)) {
                    (I32ShrU | I64ShrU, Some(n)) => {
                        let shift = n % u64::from(bits);
                        (shift < 62).then(|| 1i128 << shift)
                    }
                    (_, Some(d)) if d > 0 => Some(i128::from(d)),
                    _ => None,
                };
                let v = match (divisor, normalize(a, false, bits, &state.syms)) {
                    (Some(d), Some((a, _))) => match concrete(&a, &state.syms) {
                        (Some(lo), Some(hi)) => {
                            match (fits_i64(lo.div_euclid(d)), fits_i64(hi.div_euclid(d))) {
                                (Some(lo), Some(hi)) => Val::range(lo, hi),
                                _ => Val::TOP,
                            }
                        }
                        _ => Val::TOP,
                    },
                    _ => Val::TOP,
                };
                state.push(v);
            }
            I32RemU | I64RemU => {
                let bits = if matches!(op, I32RemU) { 32 } else { 64 };
                let b = state.pop().val;
                state.pop();
                let last = b
                    .unsigned_const(bits)
                    .and_then(|d| i64::try_from(d.checked_sub(1)?).ok());
                state.push(last.map_or(Val::TOP, |m| Val::range(0, m)));
            }
            I32And | I64And => {
                let b = state.pop().val;
                let a = state.pop().val;
                // `x & mask` with a non-negative mask is a number in
                // `[0, mask]` whatever `x` is.
                let bits = if matches!(op, I32And) { 32 } else { 64 };
                let mask = [a.unsigned_const(bits), b.unsigned_const(bits)]
                    .into_iter()
                    .flatten()
                    .filter_map(|m| i64::try_from(m).ok())
                    .min();
                state.push(mask.map_or(Val::TOP, |m| Val::range(0, m)));
            }

            I32Eqz | I64Eqz => {
                let bits = if matches!(op, I32Eqz) { 32 } else { 64 };
                let a = state.pop();
                let cond = match a.cond {
                    Some(c) => Cond {
                        negated: !c.negated,
                        ..c
                    },
                    None => Cond {
                        op: CmpOp::Eq,
                        signed: true,
                        bits,
                        lhs: a.operand(),
                        rhs: Operand {
                            val: Val::konst(0),
                            local: None,
                        },
                        negated: false,
                    },
                };
                self.note_comparison(&a, &Slot::plain(Val::konst(0)));
                state.stack.push(Slot {
                    val: Val::range(0, 1),
                    local: None,
                    cond: Some(cond),
                    shift: None,
                });
            }

            I32WrapI64 => {
                // The relation modulo 2^64 holds modulo 2^32 as well.
                let a = state.pop().val;
                state.push(a);
            }
            I64ExtendI32S | I64ExtendI32U => {
                let signed = matches!(op, I64ExtendI32S);
                let a = state.pop().val;
                let v = match a.base {
                    None => match normalize(a, signed, 32, &state.syms) {
                        Some((v, replaced)) => {
                            if replaced && !signed {
                                self.attempt.hint_nonneg(&a, &state.syms);
                            }
                            v
                        }
                        None => Val::TOP,
                    },
                    Some(p) if !signed => match self.attempt.region_size(p) {
                        Some(size) if within(&a, &state.syms, 0, i128::from(size)) => a,
                        _ => Val::TOP,
                    },
                    Some(_) => Val::TOP,
                };
                state.push(v);
            }

            _ => {
                if let Some((cmp, signed, bits)) = comparison(op) {
                    let b = state.pop();
                    let a = state.pop();
                    self.note_comparison(&a, &b);
                    state.stack.push(Slot {
                        val: Val::range(0, 1),
                        local: None,
                        shift: None,
                        cond: Some(Cond {
                            op: cmp,
                            signed,
                            bits,
                            lhs: a.operand(),
                            rhs: b.operand(),
                            negated: false,
                        }),
                    });
                } else if is_binary(op) {
                    state.pop();
                    state.pop();
                    state.push(Val::TOP);
                } else if is_unary(op) {
                    state.pop();
                    state.push(Val::TOP);
                } else {
                    return self.abort(format!(
                        "function {func}: an operator the containment analysis does not model"
                    ));
                }
            }
        }
        Ok(Step::Continue)
    }

    fn load(&mut self, state: &mut State, memarg: &MemArg, width: i64, result: Val) {
        let addr = state.pop().val;
        self.attempt.check_access(
            &format!("a {width}-byte load"),
            addr,
            memarg.offset,
            Val::konst(width),
            &state.syms,
            self.func,
        );
        state.push(result);
    }

    fn store(&mut self, state: &mut State, memarg: &MemArg, width: i64) {
        state.pop();
        let addr = state.pop().val;
        self.attempt.check_access(
            &format!("a {width}-byte store"),
            addr,
            memarg.offset,
            Val::konst(width),
            &state.syms,
            self.func,
        );
    }

    fn call(&mut self, callee: u32, args: Vec<Val>, syms: &Syms) -> Flow<()> {
        if !self.attempt.closure.contains(&callee) {
            return self.abort(format!(
                "function {}: a call leaves the merged closure",
                self.func
            ));
        }
        if self.attempt.call_stack.contains(&callee) {
            return self.abort(format!(
                "function {callee} is recursive, and the containment analysis does not follow \
                 recursion"
            ));
        }
        if self.depth >= MAX_CALL_DEPTH {
            return self.abort("the closure's call chain is too deep to analyze".to_string());
        }
        let key = (callee, args, syms.clone());
        if self.attempt.settling == 0 && self.attempt.verified.contains(&key) {
            return Ok(());
        }
        analyze_function(self.attempt, callee, &key.1, syms, self.depth + 1)?;
        if self.attempt.settling == 0 {
            self.attempt.verified.insert(key);
        }
        Ok(())
    }
}

fn rel_is_equality(rel: CmpOp) -> bool {
    matches!(rel, CmpOp::Eq | CmpOp::Ne)
}

/// When `x != y` and `y` is a single value sitting on one end of `x`'s range,
/// that end moves inward: by `x`'s stride when `y` is on it, by one otherwise.
fn trim_unequal(x: &mut Val, y: &Val) {
    let Some(e) = y.exact() else {
        return;
    };
    let on_stride = x.cong.m > 1 && y.cong.implies(x.cong.m, x.cong.r);
    let step = if on_stride {
        i64::try_from(x.cong.m).unwrap_or(1)
    } else {
        1
    };
    if x.hi == Some(e) {
        x.hi = e.add_const(-step);
    }
    if x.lo == Some(e) {
        x.lo = e.add_const(step);
    }
}

/// Narrows the range of the symbol behind `l` (`k*sym + c`) by what the
/// refined value `new` now says about it. `None` when the range empties.
fn narrow_symbol(syms: &mut Syms, l: Lin, new: &Val, rel: CmpOp, other: &Val) -> Option<()> {
    let idx = l.s as usize;
    let (mut lo, mut hi) = syms.get(idx).copied()?;
    let mut apply = |h: Option<Hint>| {
        if let Some(h) = h {
            if let Some(m) = h.min {
                lo = lo.max(m);
            }
            if let Some(m) = h.max {
                hi = hi.min(m);
            }
        }
    };
    if let Some(b) = new.hi
        && b != l
    {
        apply(solve_le(l, b.max(syms)));
    }
    if let Some(b) = new.lo
        && b != l
    {
        apply(solve_ge(l, b.min(syms)));
    }
    if rel == CmpOp::Ne
        && let Some(d) = other.exact_const()
    {
        // `k*sym + c != d` removes one value; an interval can only express
        // that at its ends.
        let num = i128::from(d) - i128::from(l.c);
        let k = i128::from(l.k);
        if num.rem_euclid(k) == 0 {
            let excluded = num.div_euclid(k);
            if i128::from(lo) == excluded {
                lo += 1;
            }
            if i128::from(hi) == excluded {
                hi -= 1;
            }
        }
    }
    if lo > hi {
        return None;
    }
    syms[idx] = (lo, hi);
    Some(())
}

/// The condition a branch tests when it consumes `slot`.
fn truthiness(slot: &Slot) -> Cond {
    slot.cond.unwrap_or(Cond {
        op: CmpOp::Ne,
        signed: true,
        bits: 32,
        lhs: slot.operand(),
        rhs: Operand {
            val: Val::konst(0),
            local: None,
        },
        negated: false,
    })
}

fn comparison(op: &Operator) -> Option<(CmpOp, bool, u32)> {
    use Operator::*;
    Some(match op {
        I32Eq => (CmpOp::Eq, true, 32),
        I32Ne => (CmpOp::Ne, true, 32),
        I32LtS => (CmpOp::Lt, true, 32),
        I32LtU => (CmpOp::Lt, false, 32),
        I32GtS => (CmpOp::Gt, true, 32),
        I32GtU => (CmpOp::Gt, false, 32),
        I32LeS => (CmpOp::Le, true, 32),
        I32LeU => (CmpOp::Le, false, 32),
        I32GeS => (CmpOp::Ge, true, 32),
        I32GeU => (CmpOp::Ge, false, 32),
        I64Eq => (CmpOp::Eq, true, 64),
        I64Ne => (CmpOp::Ne, true, 64),
        I64LtS => (CmpOp::Lt, true, 64),
        I64LtU => (CmpOp::Lt, false, 64),
        I64GtS => (CmpOp::Gt, true, 64),
        I64GtU => (CmpOp::Gt, false, 64),
        I64LeS => (CmpOp::Le, true, 64),
        I64LeU => (CmpOp::Le, false, 64),
        I64GeS => (CmpOp::Ge, true, 64),
        I64GeU => (CmpOp::Ge, false, 64),
        _ => return None,
    })
}

/// Two-operand numeric operators the domain gives no meaning to.
fn is_binary(op: &Operator) -> bool {
    use Operator::*;
    matches!(
        op,
        I32DivS
            | I32RemS
            | I32Or
            | I32Xor
            | I32ShrS
            | I32Rotl
            | I32Rotr
            | I64DivS
            | I64RemS
            | I64Or
            | I64Xor
            | I64ShrS
            | I64Rotl
            | I64Rotr
            | F32Eq
            | F32Ne
            | F32Lt
            | F32Gt
            | F32Le
            | F32Ge
            | F64Eq
            | F64Ne
            | F64Lt
            | F64Gt
            | F64Le
            | F64Ge
            | F32Add
            | F32Sub
            | F32Mul
            | F32Div
            | F32Min
            | F32Max
            | F32Copysign
            | F64Add
            | F64Sub
            | F64Mul
            | F64Div
            | F64Min
            | F64Max
            | F64Copysign
    )
}

/// One-operand numeric operators the domain gives no meaning to.
fn is_unary(op: &Operator) -> bool {
    use Operator::*;
    matches!(
        op,
        I32Clz
            | I32Ctz
            | I32Popcnt
            | I64Clz
            | I64Ctz
            | I64Popcnt
            | F32Abs
            | F32Neg
            | F32Ceil
            | F32Floor
            | F32Trunc
            | F32Nearest
            | F32Sqrt
            | F64Abs
            | F64Neg
            | F64Ceil
            | F64Floor
            | F64Trunc
            | F64Nearest
            | F64Sqrt
            | I32TruncF32S
            | I32TruncF32U
            | I32TruncF64S
            | I32TruncF64U
            | I64TruncF32S
            | I64TruncF32U
            | I64TruncF64S
            | I64TruncF64U
            | F32ConvertI32S
            | F32ConvertI32U
            | F32ConvertI64S
            | F32ConvertI64U
            | F32DemoteF64
            | F64ConvertI32S
            | F64ConvertI32U
            | F64ConvertI64S
            | F64ConvertI64U
            | F64PromoteF32
            | I32ReinterpretF32
            | I64ReinterpretF64
            | F32ReinterpretI32
            | F64ReinterpretI64
            | I32Extend8S
            | I32Extend16S
            | I64Extend8S
            | I64Extend16S
            | I64Extend32S
            | I32TruncSatF32S
            | I32TruncSatF32U
            | I32TruncSatF64S
            | I32TruncSatF64U
            | I64TruncSatF32S
            | I64TruncSatF32U
            | I64TruncSatF64S
            | I64TruncSatF64U
    )
}

/// Analyzes one activation of `func` entered with `args`.
fn analyze_function(
    attempt: &mut Attempt<'_>,
    func: u32,
    args: &[Val],
    syms: &Syms,
    depth: usize,
) -> Flow<()> {
    let module = attempt.module;
    let base = module.local_func_base();
    let Some(local) = func
        .checked_sub(base)
        .and_then(|i| module.local_funcs.get(i as usize))
    else {
        attempt.fail(format!("function {func} has no body in its module"));
        return Err(Abort);
    };
    let body = FunctionBody::new(BinaryReader::new(&local.body, 0));
    let decoded = count_and_cap_locals(&body, args.len(), local.body.len())
        .and_then(|count| collect_operators(&body).map(|ops| (count, ops)));
    let Ok((local_count, ops)) = decoded else {
        attempt.fail(format!("function {func} could not be decoded"));
        return Err(Abort);
    };

    // Parameters hold their arguments; every other local starts at zero.
    let mut locals = vec![Val::konst(0); local_count];
    for (slot, arg) in locals.iter_mut().zip(args) {
        *slot = *arg;
    }
    let body_end = match ops.last() {
        Some(Operator::End) => ops.len() - 1,
        _ => ops.len(),
    };

    attempt.call_stack.push(func);
    let mut interp = Interp {
        attempt,
        ops: &ops,
        func,
        thresholds: std::collections::HashMap::new(),
        depth,
    };
    let entry = State {
        locals,
        stack: Vec::new(),
        syms: syms.clone(),
        rels: Vec::new(),
    };
    let outcome = interp.interpret(0, body_end, entry, 0).map(|_| ());
    attempt.call_stack.pop();
    outcome
}

/// Proves that every memory access of the closure rooted at `root` stays
/// inside the region one of the root's declared pointer parameters grants.
///
/// `regions[i]` is the byte size the declaration gives WebAssembly parameter
/// `i` of the root, or `None` for a scalar. `func_indices` is the closure.
///
/// On success returns the condition on the root's scalar parameters the proof
/// rests on; the caller must enforce it at the root's entry.
pub(crate) fn verify_containment(
    module: &ParsedModule,
    func_indices: &[u32],
    root: u32,
    regions: Option<&[Option<u32>]>,
    framed: &FramedSites,
) -> Result<EntryGuard, ContainmentError> {
    let (regions, no_grant): (&[Option<u32>], _) = match regions {
        Some(regions) => (
            regions,
            "whose declared type is a scalar and grants no memory",
        ),
        None => (
            &[],
            "and the contract list describes no such import, so nothing grants it memory",
        ),
    };
    let sig = module.func_sig(root).ok_or_else(|| {
        LinkError::Parse(format!(
            "closure root {root} has no function type for containment analysis"
        ))
    })?;
    let closure: BTreeSet<u32> = func_indices.iter().copied().collect();
    let params = sig.params.len();

    // A scalar `i32` root parameter is a symbol; a declared pointer is a
    // region; anything else is unknown.
    let is_symbol =
        |i: usize| sig.params[i] == ValType::I32 && regions.get(i).copied().flatten().is_none();
    let args: Vec<Val> = (0..params)
        .map(|i| {
            let index = u32::try_from(i).unwrap_or(u32::MAX);
            if sig.params[i] != ValType::I32 {
                Val::TOP
            } else if regions.get(i).copied().flatten().is_some() {
                Val::region(index)
            } else {
                Val::symbol(index)
            }
        })
        .collect();

    let full: Syms = vec![(I32_MIN, I32_MAX); params];

    // Proves containment over a box of scalar arguments, narrowing the box by
    // what failed checks ask for. Returns the box the proof holds on.
    let prove = |start: Syms| -> Result<Syms, String> {
        let mut assumed = start;
        let mut last_failure = String::new();
        for _ in 0..MAX_ATTEMPTS {
            let assumed_now = assumed.clone();
            let mut attempt = Attempt {
                module,
                closure: &closure,
                regions,
                steps: 0,
                failures: Vec::new(),
                failed: 0,
                assumed: &assumed_now,
                settling: 0,
                hints: Vec::new(),
                soft_hints: Vec::new(),
                call_stack: Vec::new(),
                framed,
                site: (0, false),
                nesting: 0,
                verified: std::collections::HashSet::new(),
                no_grant,
            };
            let aborted = analyze_function(&mut attempt, root, &args, &assumed, 0).is_err();
            if !aborted && attempt.failed == 0 {
                return Ok(assumed);
            }
            last_failure = attempt.failures.last().cloned().unwrap_or_default();

            // Tighten the assumption by every bound a failed check asked for.
            // When none of them narrows it, nothing a guard could enforce
            // repairs the closure.
            let mut next = assumed.clone();
            for hint in &attempt.hints {
                let Some(range) = next.get_mut(hint.sym as usize) else {
                    continue;
                };
                if let Some(m) = hint.min {
                    range.0 = range.0.max(m);
                }
                if let Some(m) = hint.max {
                    range.1 = range.1.min(m);
                }
            }
            if next == assumed {
                // Nothing was demanded that narrows the assumption. Try the
                // mildest of what was merely wanted, one symbol at a time.
                let mut mildest: std::collections::BTreeMap<u32, i64> =
                    std::collections::BTreeMap::new();
                for hint in &attempt.soft_hints {
                    if let Some(min) = hint.min {
                        mildest
                            .entry(hint.sym)
                            .and_modify(|m| *m = (*m).min(min))
                            .or_insert(min);
                    }
                }
                for (sym, min) in mildest {
                    if let Some(range) = next.get_mut(sym as usize) {
                        range.0 = range.0.max(min);
                    }
                }
            }
            if next == assumed {
                break;
            }
            if let Some(i) = next.iter().position(|r| r.0 > r.1) {
                return Err(format!(
                    "no value of parameter {i} keeps every access inside the declared regions \
                     ({last_failure})"
                ));
            }
            assumed = next;
        }
        Err(last_failure)
    };

    // Whether a scalar is negative often decides which path a body takes
    // before any access, where no failed check can ask about it. So when the
    // proof fails over every argument, retry with one scalar non-negative,
    // then with all of them; the first failure is the one reported.
    let symbols: Vec<usize> = (0..params).filter(|&i| is_symbol(i)).collect();
    let non_negative = |which: &[usize]| {
        let mut start = full.clone();
        for &i in which {
            start[i].0 = 0;
        }
        start
    };
    let mut proved = match prove(full.clone()) {
        Ok(proved) => proved,
        Err(first) => symbols
            .iter()
            .map(|&i| vec![i])
            .chain((symbols.len() > 1).then(|| symbols.clone()))
            .find_map(|which| prove(non_negative(&which)).ok())
            .ok_or(ContainmentError::Escape(first))?,
    };

    // A proof that needed a scalar to be non-negative says nothing about the
    // negative half, and a body commonly handles that half by itself: a count
    // clamped at zero runs no iteration at all. Prove the half separately and,
    // when it holds right up to -1, the two ranges are one. Every other
    // scalar keeps the narrower of its two ranges, on which both proofs hold.
    for i in 0..params {
        if !is_symbol(i) || proved[i].0 != 0 {
            continue;
        }
        let mut below = proved.clone();
        below[i] = (I32_MIN, -1);
        if let Ok(mut below) = prove(below)
            && below[i].1 == -1
        {
            below[i].1 = proved[i].1;
            proved = below;
        }
    }

    let params = (0..params)
        .filter(|&i| is_symbol(i) && proved[i] != full[i])
        .map(|i| GuardedParam {
            param: u32::try_from(i).unwrap_or(u32::MAX),
            min: (proved[i].0 != I32_MIN).then_some(proved[i].0 as i32),
            max: (proved[i].1 != I32_MAX).then_some(proved[i].1 as i32),
        })
        .collect();
    Ok(EntryGuard { params })
}

#[cfg(test)]
mod tests;
