//! Address-provenance analysis for Tier-B soundness.
//!
//! Tier B's contract is that a merged external touches the single shared memory
//! *only through addresses the caller passes in*, its own stack frames apart (see
//! "Stack frames" below) — never an address it fabricates from a constant or
//! reads from its own global. Such a
//! fabricated address would alias the host program's own linear memory at a
//! fixed offset, a silent miscompile the static merge cannot detect by section
//! inspection alone (the body validates and the export signature matches).
//!
//! This module proves the contract by a **sound, flow-sensitive,
//! interprocedural** abstract interpretation over the whole closure. The single
//! trusted source of addresses is the **closure root's** parameters — whatever
//! pointer the caller passes the satisfied export, the caller owns. Every memory
//! access, in the root or any function it transitively calls, must address
//! memory through a value that provably derives from a *trusted* parameter, or
//! inside a stack frame of the closure, on every reachable control-flow path.
//! Anything not proven safe rejects the whole closure, as Tier C
//! ([`LinkError::RequiresRelocatableBuild`]) or, when a stack frame is behind it,
//! as [`LinkError::LibraryFrameRefused`]. Fail closed.
//!
//! For a bulk-memory op (`memory.fill`/`memory.copy`/`memory.init`) the **size /
//! extent** operand carries a caller-derivation requirement of its own. Such an
//! op touches the contiguous region `[address, address + size)`, so proving only
//! the start caller-relative is not enough: a constant or global extent would let
//! the op clobber or read an unbounded span above a caller pointer
//! (`memory.fill(base, v, 0x8000)` scorches host memory the caller never
//! exposed) — the same unbounded-clobber the rejected counted-loop form achieves,
//! one instruction at a time. Requiring the extent to be caller-derived keeps the
//! realistic caller-owns-`(ptr, len)` pattern linkable while closing that escape.
//!
//! The extent requirement is the address requirement **minus one clause**, not a
//! copy of it: both demand a proven odd coefficient and a support inside the
//! trusted parameter set, and only the address additionally demands that the odd
//! coefficient rest on a *single* parameter where an internal call site may have
//! correlated two. In a function some internal `call` targets,
//! `memory.fill(dst, v, n + m)` therefore still links while
//! `memory.fill(n + m, v, len)` does not — the same two-odd form, admitted as an
//! extent and refused as an address. "Address masks and extent masks are checked
//! differently" below argues why the weaker rule is the right one; reading the
//! two as one requirement makes that section look like an unexplained exception
//! rather than the deliberate asymmetry it is.
//!
//! ## What this proves, and what it does not
//!
//! The property proved here is **derivation**, not **containment**: every
//! address is shown to *flow from* a caller-supplied parameter — concretely,
//! that it is a bijective function of one of them, so the external cannot pin it
//! to a location of its own choosing. Nothing here shows that an address stays
//! *inside the region the caller meant to grant* — and nothing here can, because
//! no caller says how large that region is. The lattice records which parameters
//! a value depends on and the *parity* of their coefficients, never a magnitude;
//! it cannot represent "how far from `p`". (A second lattice beside it can, but
//! only the closure's own stack frames have a known size to compare the distance
//! with; see "Stack frames" below.)
//!
//! So all of these pass **this** analysis, by design:
//!
//! ```text
//! store at p + 1048576          ; a constant displacement, unbounded
//! store at p + q                ; two parameters summed - no constant at all
//! store at p + (q << 2)         ; a scaled index, equally unbounded
//! ptr = p; loop { store ptr; ptr += 4 }   ; walks off the end of any buffer
//! ```
//!
//! `Param + Param` is a deliberate, test-pinned admission (`a6`, `a13` in
//! `provenance/tests.rs`): the caller supplied both operands, so under the derivation
//! property their sum is the caller's business. That is also why bounding the
//! *constant* displacement would buy nothing — the cheapest way to address
//! arbitrarily far from `p` uses no constant.
//!
//! `p + p` is **not** in that list, though an earlier revision admitted it. Two
//! copies of one parameter sum to `2p`, and thirty-two chained doublings reach
//! `2^32 * p == 0` — a fixed absolute address built from `i32.add` alone. What
//! separates it from `p + q` is not magnitude but *coefficient parity*, which is
//! why the lattice tracks that and rejects a sum whose two operands may share a
//! parameter.
//!
//! Derivation alone therefore bounds nothing: a body this module admits can
//! address anywhere in the shared linear memory. Containment is a separate
//! proof, [`crate::containment`], which [`crate::tier`] runs on every closure
//! admitted here whenever the link carries the `external fn` declarations (the
//! checked mode the compiler always links under). It tracks each address as an
//! offset range from one declared pointer parameter, holds every access to the
//! byte size of that parameter's declared type, and rejects each shape in the
//! list above unless the body itself bounds it. The two analyses are kept
//! apart on purpose: this one answers *whose* address a value is, with parity
//! and no magnitudes, and that one answers *how far* from it, with magnitudes
//! and one root per value.
//!
//! In the unchecked mode (`contracts: None`) no declaration reaches the
//! linker, so there are no sizes to hold a body to and only derivation is
//! proved. What limits the damage there is the end of the memory, an
//! *accidental backstop* and not a guarantee: it never covered the regions the
//! program itself occupies, and it weakens as soon as the memory is larger than
//! what the program uses. A merge that admits a Tier-B closure unchecked into
//! more than one page says so: [`crate::LinkWarning::TierBInMultiPageMemory`].
//!
//! ### The constant region above the stack
//!
//! The main module's linear memory is the shadow stack at `[0, stack_size)`
//! and, when the program declares module-scope compound constants, a data
//! region at `[stack_size, stack_size + data_bytes)` that one active data
//! segment initializes and that the merge carries into the output unchanged.
//! Nothing in the program writes the region, since a `const` is immutable.
//!
//! A Tier-B external writes through what it was handed, so the declared path
//! into the region would be a `mut` parameter whose argument is data-resident —
//! and the compiler never passes one. Analysis rule A047 refuses a compound
//! argument at a `mut` `external fn` parameter unless it is rooted at a `mut`
//! binding, and a `const` is not one; the repair it offers copies the constant
//! into a `mut` binding on the stack, and that copy is what the external then
//! writes. Should a data-resident argument reach a parameter not declared
//! `mut`, the write-set check — in the checked mode the compiler always links
//! under — refuses a closure that stores through that parameter.
//!
//! That closes the declared write path. The undeclared ones, a scalar `i32`
//! used as an address or a displacement past a granted buffer, are what the
//! containment proof refuses: a scalar grants no memory and an array or struct
//! grants exactly its own bytes, so neither can reach a constant, whichever
//! region the argument happens to live in.
//!
//! ## The lattice
//!
//! Every value the analysis does not treat as opaque is an **affine form** in
//! the enclosing function's parameters,
//!
//! ```text
//! v  =  k0*p0 + k1*p1 + ... + c        (all k_i and c compile-time constants)
//! ```
//!
//! and the tags record just enough about that form to decide whether the module
//! could pin `v` to a location of its own choosing.
//!
//! - [`Prov::Param`] — an affine form in which **at least one** coefficient is
//!   **odd**. An odd number is a unit modulo `2^32`/`2^64`, so `v` is a
//!   *bijection* in that parameter: whatever the other operands do, moving that
//!   parameter moves `v`, and no choice of constants can flatten it. This is the
//!   only tag a memory address may carry. The carried [`Linear`] records which
//!   parameters may hold the odd coefficient, every parameter the form may
//!   mention at all, and whether the odd coefficient is known to sit on a
//!   *single* parameter.
//! - [`Prov::Scaled`] — an affine form in which **every** coefficient is
//!   **even**: `p*4` and `p << 2` land here, and so does `p*0 == 0`. An even
//!   coefficient may be zero, so a `Scaled` value can be a fixed constant and is
//!   never a legal address on its own. Its worth is as an *addend*: even plus
//!   odd is odd, so `Param + Scaled` stays `Param`, which is exactly the LLVM
//!   scaled-index idiom `base + index * elem_size`.
//! - [`Prov::Const`] — a compile-time constant (caller-independent), carrying
//!   the value itself when it is modeled and `None` when only constancy is
//!   known. The value is carried because a multiplier's or a shift count's
//!   *parity* decides whether the product keeps an odd coefficient. `Const`
//!   exists so a `Param + Const` (a struct-field or array-element offset) can
//!   stay `Param` while a `Param + NotParam` cannot — a `NotParam` addend is
//!   only *not provably param-derived*, so it may secretly hold a negated
//!   parameter (`C - p`) that cancels the `Param` operand back to a
//!   caller-independent constant (`(C - p) + p == C`). A constant used
//!   *directly* as a memory address is still rejected (it is not `Param`).
//! - [`Prov::NotParam`] — not provably an affine form in the parameters at all:
//!   a global, a call result, a loaded value, the table space, a division,
//!   remainder, bitwise or rotate op, every unary op, a product of two
//!   non-constants, a shift by a non-constant, or any source the analysis cannot
//!   classify. The fail-closed default for an uninitialized local, a stack
//!   underflow, and any unmodeled situation.
//!
//! The lattice join is the must-join: a value keeps a tag only when it carries
//! that tag on *all* incoming paths, and widens to `NotParam` otherwise. Joining
//! two `Param`s unions their masks — on every path some parameter in the union
//! carries the odd coefficient — and keeps the single-odd knowledge only when
//! both paths had it.
//!
//! ### Why parity, and why the odd supports must be disjoint
//!
//! The lattice has no value identity, so it cannot tell `p + q` (two parameters)
//! from `p + p` (one parameter twice). It does not have to: it tracks the parity
//! of each coefficient, and that is what the two cases differ in. `p + q` leaves
//! both coefficients at 1; `p + p` makes the coefficient 2, and repeated
//! doubling drives it to `2^32 == 0`. So `add` unions two `Param` operands only
//! when their odd supports are **disjoint** — then no coefficient can pair up and
//! turn even — and fails closed to `NotParam` when they might overlap. The
//! bitwise, division, remainder, right-shift, rotate and comparison operators
//! (`xor`, `and`, `div`, …) need no such condition and yield `NotParam` for every
//! operand pair: each can cancel the caller contribution whatever the other
//! operand is.
//!
//! `sub` belongs to neither group. Subtracting a proven `Const` leaves the affine
//! form intact, so `Param - Const` and `Scaled - Const` keep their tags and
//! `Const - Const` folds. What falls through to `NotParam` is `Param - Param` —
//! unconditionally, with no disjointness test to rescue it, since `b - b` is an
//! exact cancellation rather than a parity accident — and `Const - Param`, which
//! negates the caller contribution into a `C - p` that a later `add` must not
//! re-promote. `sub_prov` enumerates the arms and argues each.
//!
//! ### Correlated parameters: why one odd coefficient is not always enough
//!
//! An odd coefficient makes `v` a bijection in one of *this function's*
//! parameters. That buys something only if moving that parameter is something
//! the host can do — that is, if the parameter is itself a bijection in one of
//! the host's own arguments. Bijections compose, so the argument chains through
//! call sites, but only while exactly **one** parameter carries the odd
//! coefficient.
//!
//! With two it breaks, and the counterexample is short. Take a root `r(a, b)`
//! that stores at `a + b + 4096` and, somewhere inside, calls itself as
//! `r(a, -a)`. Both arguments are caller-derived — `-a` is a bijection in `a` —
//! so both of `r`'s parameters are justified at that site, and both odd
//! coefficients look sound in isolation. Yet the recursive invocation stores at
//! `a + (-a) + 4096 == 4096`: a fixed absolute address, for every host input.
//! The two odd coefficients cancelled because the call site made the two
//! parameters *correlated*.
//!
//! So summing two odd coefficients is admitted only where the parameters are
//! independent coordinates the host chose separately, which is precisely the
//! closure root entered **only** from the host. A function some internal `call`
//! targets — the root included, once a self- or mutually-recursive call re-enters
//! it — has parameters an internal caller may have correlated, and there every
//! address must trace its odd coefficient to a *single* parameter. Even
//! coefficients stay unrestricted even then: odd plus even is odd no matter how
//! the parameters correlate, so `base + index*4` remains linkable in a helper.
//!
//! ### Why the mask join is a union, and verification is `⊆`
//!
//! A `select(p0, p1)` or a two-armed `if` yields `p0` on one path and `p1` on the
//! other; at runtime the address is *either* parameter. The merged value derives
//! from `{p0} ∪ {p1}`, and it is a safe address only when **every** parameter it
//! might resolve to is caller-supplied — so verification requires the access's
//! mask to be a **subset** of the trusted-parameter set, not merely to intersect
//! it. (An `add(p0, p1)` would be safe with only one operand trusted, since
//! `caller_base + anything` stays caller-relative; using the stricter `⊆` rule
//! there is a sound over-approximation that keeps a single, uniform check.)
//!
//! The subset check covers the **whole** support, the even-coefficient part
//! included, and that part is load-bearing rather than tidiness. The bijection
//! argument for `Param + Scaled` assumes the even addend is an affine form in
//! parameters the analysis has justified. Let an *unjustified* parameter through
//! and it collapses: a caller that hands a helper `(ptr, (C - ptr) >> 2)` and
//! sees it address `p0 + (p1 << 2)` has pinned the access to a four-byte window
//! around `C`, because `p1` there is not an affine form in anything.
//!
//! ### Address masks and extent masks are checked differently
//!
//! The single-odd-coefficient rule above is an **address** rule. A bulk-memory
//! extent is held to the weaker original rule — non-empty and within the trusted
//! set — so `memory.fill(dst, v, n + m)` still links in a called helper. That
//! asymmetry is deliberate: the extent requirement is hardening, not a
//! guarantee. It stops the one-instruction unbounded clobber, and it cannot stop
//! more than that, because a helper holding a single trusted pointer can already
//! scorch the same span one `i32.store` at a time in a loop — a form this
//! analysis admits by design (see "what this proves, and what it does not").
//! Tightening the extent to a single parameter would reject real
//! `(base, off, len)` helpers while closing nothing.
//!
//! ### Why `add` is not symmetric in `Param`
//!
//! `add` propagates `Param` only when the *other* operand is a `Param` or a
//! proven `Const`, never when it is a general `NotParam`. Tagging `Param + X`
//! as `Param` whenever either operand is `Param` is **unsound**: `NotParam` means
//! "not provably parameter-derived", *not* "constant". A `NotParam` operand may
//! hold `C - p` (the round-2 `sub` rule correctly demotes `const - param` to
//! `NotParam`), and `(C - p) + p == C` is a fixed, caller-independent absolute
//! address. Restricting the non-`Param` addend to a proven `Const` closes this:
//! `caller_base + fixed_offset` provably still varies with the caller's pointer.
//!
//! ## Control flow
//!
//! The analysis is a structured forward abstract interpretation over the WASM
//! structured-control tree (`block`/`loop`/`if`/`else`/`end` and the four
//! Inference non-det blocks), with [`State::join`] of the per-local state at
//! every merge point (`end`, `else`, branch target) and a loop fixpoint over
//! back-edges. A local is `Param` at a use only if `Param` on *every* reaching
//! path, so a `Param` tag written on one branch or one loop iteration cannot
//! survive a merge with a path that leaves it `NotParam`.
//!
//! ## Interprocedural policy (the sound call-graph fixpoint)
//!
//! Each function is summarised *once* against a fixed seed: parameter `i` seeds
//! `Param({i})`. From that single pass the analysis records, per function, the
//! parameter dependence of every memory access and, per call site, the dependence
//! of every argument (each in the calling function's own parameter terms). A
//! greatest-fixpoint pass over the call graph then computes, for every function
//! `g`, the set `trusted[g]` of `g`'s parameters that are provably caller-derived:
//!
//! - `trusted[root]` is **all** of the root's parameters (the caller owns them).
//! - a parameter `j` of `g` is trusted iff at *every* recorded call site
//!   `f → g` the argument in position `j` is [`is_live`] in `f` — an affine form
//!   with an odd coefficient, resting only on parameters `f` itself has
//!   justified, and (where `f`'s own parameters may be correlated) on a single
//!   one of them.
//!
//! The root is not exempt from the second clause. Its *external* caller — the
//! host that invokes the exported function — justifies all of its parameters, so
//! a root with no internal call site keeps them all; but a self- or
//! mutually-recursive call re-enters the root with arguments the host never
//! chose, and that site is checked like any other.
//!
//! Starting from "all parameters trusted" and iteratively removing any parameter
//! contradicted at a call site converges (a finite lattice, monotone descent),
//! handling self- and mutual recursion. The greatest fixpoint is sound here
//! because the property is inductive on the call chain: every real invocation is
//! reached from the host entry in finitely many calls, the host entry is the base
//! case, and each site preserves the property. A function reachable only through
//! a table (no direct call site) keeps its default-untrusted parameters, so a
//! dereference of an unjustified parameter is rejected. Call/`call_indirect`
//! results are always `NotParam`. Finally every memory access is verified with
//! the same [`is_live`] predicate against its function's `trusted` set; an
//! access that fails rejects the whole closure, unless it stays inside a stack
//! frame.
//!
//! ## Stack frames: the second way to be admitted
//!
//! A library function with a stack frame addresses it through the
//! `__stack_pointer` global, so the derivation proof cannot accept it. What such
//! an access can offer instead is *containment*. Beside its [`Prov`], every value
//! carries an [`Exact`]: whether it is a constant distance from the function's
//! frame pointer or from one of its own parameters, and which distance. Each
//! [`Access`] and [`CallSite`] records it, each summary records the function's
//! [`FrameForm`], and [`containment`] decides from those which accesses lie
//! inside a frame.
//!
//! That is enough to admit an access only together with three facts established
//! elsewhere, none of which can be dropped on its own:
//!
//! - the library uses the program's stack pointer. Two pointers into one memory
//!   would put the library's frames on top of the program's;
//! - every function of the closure hands the pointer back as it found it
//!   ([`uses_shared_stack`]), or the program would look for its own frame in the
//!   wrong place after the call;
//! - the deepest call chain fits the stack ([`crate::stack_budget`]), or a frame
//!   could wrap below address 0.
//!
//! [`Prov`] is computed without looking at [`Exact`]. A loop's fixpoint does not
//! wait for [`Exact`] either: its header keeps an exact base only for a local the
//! loop never writes, which no iteration can change.
//!
//! Unlike [`Prov`], an [`Exact`] can rest on a fact about the whole function. A
//! canonical function's frame pointer, and a parameter that nothing writes, hold
//! one value wherever they are read, so `local.get` takes it from
//! [`fixed_locals`] even where the flow state has lost the local.
//!
//! ## Reads, writes, and the root write set
//!
//! Derivation is proved for every memory operand alike, but *what* the operand
//! does is recorded too, because one consumer needs more than a verdict. A `mut`
//! on an `external fn` parameter declares that the foreign body may store
//! through the address that parameter denotes, and the link is what checks the
//! declaration — so the analysis must be able to say which root parameters a
//! closure writes through, not merely that every address is caller-derived.
//!
//! A store into the closure's own stack frame is not such a write: no caller can
//! observe it, so [`verify_param_addressing`] sets every contained access aside
//! before it attributes the rest.
//!
//! [`AccessKind`] therefore separates a `Load` from a `Store`, and
//! [`attribution`] maps each store's dependence back to the closure root's own
//! parameter indices — the coordinate space a declaration is written in. Nothing
//! about the derivation proof changes: both kinds are held to exactly the same
//! [`is_live`] rule, correlation clause included, so the split is invisible to
//! every verdict this module reached before it. Only the bulk-memory extent is
//! still checked more weakly, for the reason argued above.
//!
//! ### The second obligation on `support`
//!
//! The two masks were introduced to serve the derivation property, which turns on
//! [`Linear::odd`]. The write set makes a different claim and reads the *other*
//! mask: it is a may-write, so every possible contributor counts, and
//! [`Linear::support`] is the one that over-approximates them. [`attribution`]
//! argues why at length.
//!
//! What that lands on the rules below is a second reason to preserve `support`.
//! They already do — no rule keeps a `Param` tag while dropping a contributor
//! from `support` — but it is now load-bearing twice over, so a future rule that
//! narrowed `support` to tighten the subset check would silently narrow the write
//! set with it.
//!
//! ### What the write set does not say
//!
//! It bounds which root parameter a store's address *derives from*, and says
//! nothing about which bytes are written — for exactly the reason the derivation
//! property says nothing about containment. A store at `p + 1048576` is
//! attributed to `p` and lands nowhere near what the caller granted. "The write
//! stayed inside the region" is the claim [`crate::containment`] proves, over
//! the same closure, and a consumer that needs it must rest on that proof and
//! not on this set.

use inf_wasmparser::{BinaryReader, BlockType, FunctionBody, Operator};

use crate::parse::{FuncSig, ParsedModule};
use crate::{FrameRefusal, LinkError};

mod attribution;
mod containment;
mod frame;
mod refusal;

pub(crate) use attribution::RootWriteSet;
use containment::ParamWindows;
use frame::{Exact, Frame, Region, add_exact, i32_constant, sub_exact};
pub(crate) use frame::{FrameForm, frame_form};

/// A set of a single function's parameter indices, as a 64-bit bitset.
///
/// WebAssembly permits more parameters than 64, but a function with that many is
/// neither produced by Inference codegen nor a realistic shared-memory helper.
/// **No index at 64 or above is representable**: its bit is simply absent, so
/// every consumer must be fail-closed under that truncation. The masks are read
/// with two opposite polarities, so the argument belongs at each consumer rather
/// than here:
///
/// - [`TrustModel::trusted`] reads an absent bit as *untrusted*, and
///   [`summarize_function`] seeds a parameter at 64 or above as
///   [`Prov::NotParam`], so a value deriving solely from it never becomes
///   `Param` and a dereference through it is rejected — a sound over-rejection
///   at the high-arity tail.
/// - [`Linear::support`] reads a present bit as *the form may mention this
///   parameter*, where the same truncation would read as *not mentioned*. The
///   write-set attribution built on it closes that with a variant of its own
///   rather than a mask; see [`attribution`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ParamMask(u64);

impl ParamMask {
    /// The empty mask: derives from no parameter.
    const EMPTY: ParamMask = ParamMask(0);

    /// The mask of the single parameter `index`, or the empty mask when `index`
    /// exceeds the representable range (so a high-arity parameter is never
    /// trusted).
    fn single(index: usize) -> ParamMask {
        if index < 64 {
            ParamMask(1 << index)
        } else {
            ParamMask::EMPTY
        }
    }

    /// The mask of the parameters `0..count`, saturating at the 64-bit range.
    fn first_n(count: usize) -> ParamMask {
        if count >= 64 {
            ParamMask(u64::MAX)
        } else if count == 0 {
            ParamMask::EMPTY
        } else {
            ParamMask((1u64 << count) - 1)
        }
    }

    fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn union(self, other: ParamMask) -> ParamMask {
        ParamMask(self.0 | other.0)
    }

    /// Whether every parameter in `self` is also in `other` (`self ⊆ other`).
    fn is_subset_of(self, other: ParamMask) -> bool {
        self.0 & !other.0 == 0
    }

    /// Whether the two masks share a parameter. Two affine forms whose odd
    /// supports intersect may hold odd coefficients on the *same* parameter,
    /// where summing them turns the coefficient even.
    fn intersects(self, other: ParamMask) -> bool {
        self.0 & other.0 != 0
    }

    fn without(self, index: usize) -> ParamMask {
        if index < 64 {
            ParamMask(self.0 & !(1 << index))
        } else {
            self
        }
    }

    /// Whether `index` is in the mask. An index past the representable range is
    /// never present, matching [`ParamMask::single`].
    fn contains(self, index: usize) -> bool {
        index < 64 && self.0 & (1 << index) != 0
    }

    /// The parameter indices in the mask, ascending.
    fn indices(self) -> impl Iterator<Item = usize> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let index = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(index)
        })
    }
}

/// Upper bound on declared locals, mirroring `inf_wasmparser`'s
/// `MAX_WASM_FUNCTION_LOCALS` (the validator's own cap, which the driver's
/// pre-link validation already enforces for the CLI path). Re-stated here as a
/// private constant because that limit is not re-exported from the parser, and
/// the locals cap below combines it with the body length so the public library
/// API is self-defending even without the driver's validation gate. Each
/// declared local costs at least one byte in the locals encoding, so a body of
/// `B` bytes can never legitimately declare more than `B` locals; a count
/// exceeding `min(this, B)` is a malformed/adversarial group, rejected as a
/// clean [`LinkError::Parse`] rather than a multi-gigabyte allocation.
const MAX_WASM_FUNCTION_LOCALS: usize = 50_000;

/// Maximum structured-block nesting the analysis recurses into before failing
/// closed. The function-size cap bounds total operators, but a deeply-nested
/// body recurses one stack frame per level (`interpret` → `run_block` →
/// `interpret`), so past this depth the body is conservatively rejected (Tier C)
/// rather than risk an abort. The bound is kept well under what the smallest
/// stack the analysis runs on (a 2 MiB test thread) can hold, so the guard fires
/// long before a real overflow.
pub(crate) const MAX_ANALYSIS_DEPTH: usize = 256;

/// Absolute ceiling on a single `loop`'s fixpoint rounds, clamping
/// [`fixpoint_round_cap`]'s lattice-height bound.
///
/// The height bound is what *precision* needs; this is what *termination cost*
/// allows. Every round re-interprets the whole loop body, and nested loops
/// multiply, so an unclamped bound would let an adversarial body with hundreds
/// of live slots and many parameters spin for millions of body walks. Real code
/// stabilises in a handful of rounds and never approaches either bound.
const MAX_FIXPOINT_ROUNDS: usize = 1024;

/// The number of rounds a `loop`'s fixpoint may take before the analysis stops
/// trusting its own state and rejects.
///
/// `State::join` is decreasing, so a round that does not terminate the fixpoint
/// must lower at least one of the `slots` (locals plus header stack) strictly in
/// the value lattice. The longest strictly-decreasing chain one slot can walk is
/// the taller of these, for `p` representable parameters:
///
/// - `Param`: `odd` grows (`p - 1` steps), `support` grows (`p - 1` steps),
///   `single_odd` clears (1 step), then `NotParam` (1) — at most `2p`;
/// - `Scaled`: the support grows from empty (`p` steps), then `NotParam` (1);
/// - `Const`: a known value to an unknown one, then `NotParam` (2).
///
/// so `2p + 2` covers every slot with room to spare, and `slots * (2p + 2) + 2`
/// rounds cover every slot descending in turn. Parameters past the mask's 64-bit
/// range never enter a mask, so `p` saturates at 64.
fn fixpoint_round_cap(slots: usize, param_count: usize) -> usize {
    let representable_params = param_count.min(64);
    let per_slot = representable_params.saturating_mul(2).saturating_add(2);
    slots
        .saturating_mul(per_slot)
        .saturating_add(2)
        .min(MAX_FIXPOINT_ROUNDS)
}

/// How an affine form depends on the enclosing function's parameters.
///
/// The form is `Σ kᵢ·pᵢ + c` for compile-time constants `kᵢ` and `c`. `odd`
/// over-approximates `{ i : kᵢ is odd }` and is non-empty whenever the form is
/// tagged [`Prov::Param`], so at least one parameter in it provably carries an
/// odd coefficient. `support` over-approximates every parameter the form
/// mentions, odd and even coefficients alike (`odd ⊆ support`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Linear {
    odd: ParamMask,
    support: ParamMask,
    /// Whether the odd coefficient provably rests on exactly *one* parameter
    /// (whose index lies somewhere in `odd`). Two summed `Param` operands clear
    /// it: their odd coefficients then sit on two parameters, which a correlating
    /// call site can cancel against each other.
    single_odd: bool,
}

impl Linear {
    /// The dependence of a bare `local.get` of parameter `index`: coefficient 1
    /// on that one parameter, so a single odd coefficient and nothing else.
    fn of_param(index: usize) -> Linear {
        let m = ParamMask::single(index);
        Linear {
            odd: m,
            support: m,
            single_odd: true,
        }
    }

    /// The dependence carrying no proven odd coefficient: the fail-closed value
    /// recorded for a `Scaled`, `Const` or `NotParam` operand, which can never
    /// satisfy [`is_live`].
    fn opaque(support: ParamMask) -> Linear {
        Linear {
            odd: ParamMask::EMPTY,
            support,
            single_odd: false,
        }
    }

    /// The must-join across control-flow paths: the odd coefficient sits in the
    /// union of the two odd supports, the form may mention the union of the two
    /// supports, and it rests on a single parameter only when it did on both
    /// paths (on either path exactly one parameter is odd, though which one may
    /// differ — that is enough, since the bijection argument names no index).
    fn join(self, other: Linear) -> Linear {
        Linear {
            odd: self.odd.union(other.odd),
            support: self.support.union(other.support),
            single_odd: self.single_odd && other.single_odd,
        }
    }
}

/// The provenance lattice for a value (an operand-stack slot or a local).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prov {
    /// An affine form in this function's parameters with **at least one odd**
    /// coefficient, so the value is a bijection in that parameter and cannot
    /// have been flattened to a caller-independent constant. `Linear::odd` is
    /// always non-empty.
    Param(Linear),
    /// An affine form in this function's parameters whose coefficients are
    /// **all even** — `p*4`, `p << 2`, and also `p*0 == 0`. Never a legal
    /// address on its own (an even coefficient may be zero), but a legal addend
    /// to a `Param`: even plus odd stays odd. The mask is the form's support.
    Scaled(ParamMask),
    /// The value provably is a compile-time constant (a `*.const` literal, or an
    /// `add`/`sub`/`mul`/`shl` of two `Const`s). `Some` carries the value —
    /// needed because a multiplier's or shift count's parity decides the
    /// product's tag — and `None` records constancy whose value is not modeled
    /// (a float literal, or two different constants merged at a join).
    /// Caller-independent: never a valid memory address on its own, but a valid
    /// *offset* to add to a `Param` base.
    Const(Option<i64>),
    /// The value derives from a global, call result, load, a
    /// parameter-cancelling operator, a product or shift the analysis cannot
    /// resolve to an affine form, or any source it cannot classify. The
    /// fail-closed default.
    NotParam,
}

impl Prov {
    /// The must-join: a value keeps its tag only when both incoming paths carry
    /// it, and widens to `NotParam` otherwise. Two `Const`s of the same value
    /// stay that constant; two differing ones stay a constant of unmodeled
    /// value. Used to merge a local (or a stack slot) across control-flow paths.
    fn join(self, other: Prov) -> Prov {
        match (self, other) {
            (Prov::Param(a), Prov::Param(b)) => Prov::Param(a.join(b)),
            (Prov::Scaled(a), Prov::Scaled(b)) => Prov::Scaled(a.union(b)),
            (Prov::Const(a), Prov::Const(b)) if a == b => Prov::Const(a),
            (Prov::Const(_), Prov::Const(_)) => Prov::Const(None),
            _ => Prov::NotParam,
        }
    }

    /// The parameter dependence recorded for this value at an access or a call
    /// argument. Only a `Param` carries a proven odd coefficient; every other
    /// tag yields an empty `odd` and so can never be live.
    fn dependence(self) -> Linear {
        match self {
            Prov::Param(l) => l,
            Prov::Scaled(m) => Linear::opaque(m),
            Prov::Const(_) | Prov::NotParam => Linear::opaque(ParamMask::EMPTY),
        }
    }
}

/// What is known about one value: an operand-stack slot or a local.
///
/// The two parts are independent. No transfer function of [`Prov`] reads
/// `exact`, which is what keeps every verdict resting on `prov` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Value {
    prov: Prov,
    exact: Exact,
}

impl Value {
    /// A value nothing is known about, the fail-closed default.
    const OPAQUE: Value = Value::of(Prov::NotParam);

    /// A value with provenance `prov` and no exact base.
    const fn of(prov: Prov) -> Value {
        Value {
            prov,
            exact: Exact::Unknown,
        }
    }

    /// The must-join of both parts.
    fn join(self, other: Value) -> Value {
        Value {
            prov: self.prov.join(other.prov),
            exact: self.exact.join(other.exact),
        }
    }
}

/// Whether `dep` provably moves with the host's arguments, given the parameters
/// `trust` justifies in the function that computed it.
///
/// Three conditions, each closing a different escape:
///
/// - a proven **odd coefficient** (`odd` non-empty), so the form is a bijection
///   in some parameter and no constant folding can flatten it — this is what a
///   `Const`, a `Scaled` (`p*0`) and a `NotParam` all fail;
/// - the whole **support** within `trust`, so every parameter the form leans on,
///   including the even-coefficient ones, is itself known to move with the host;
/// - where the parameters may be **correlated** — any function an internal call
///   site targets, the closure root included once recursion re-enters it — the
///   odd coefficient resting on a *single* parameter, so two odd coefficients a
///   caller correlated cannot cancel each other.
fn is_live(dep: Linear, trust: ParamMask, correlated: bool) -> bool {
    !dep.odd.is_empty() && dep.support.is_subset_of(trust) && (!correlated || dep.single_odd)
}

/// The abstract state at a program point: what is known about every local and
/// every operand-stack slot in the current block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    /// One value per local, length = the (capped) local count.
    locals: Vec<Value>,
    /// The abstract operand stack within the current structured block.
    stack: Vec<Value>,
}

impl State {
    /// Elementwise must-join of two states. The `locals` vectors always share
    /// one length. When the two operand stacks have equal height (the case at
    /// every real merge point a valid body produces) they join elementwise;
    /// when they differ the merged stack is widened to all-opaque of the
    /// taller height — failing closed, never accepting a stale `Param`.
    fn join(&self, other: &State) -> State {
        let locals = self
            .locals
            .iter()
            .zip(&other.locals)
            .map(|(a, b)| a.join(*b))
            .collect();

        let stack = if self.stack.len() == other.stack.len() {
            self.stack
                .iter()
                .zip(&other.stack)
                .map(|(a, b)| a.join(*b))
                .collect()
        } else {
            vec![Value::OPAQUE; self.stack.len().max(other.stack.len())]
        };

        State { locals, stack }
    }

    /// The state at a loop's header, given the state `self` it is entered with
    /// and the operators `body` it runs.
    ///
    /// The header keeps an exact base only for a local the body does not write.
    /// Such a local holds the same value on every iteration, so its base needs no
    /// fixpoint; see [`State::join_back_edge`].
    fn into_loop_header(mut self, body: &[Operator]) -> State {
        for op in body {
            if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } = op
                && let Some(local) = self.locals.get_mut(*local_index as usize)
            {
                local.exact = Exact::Unknown;
            }
        }
        for slot in &mut self.stack {
            slot.exact = Exact::Unknown;
        }
        self
    }

    /// Joins a back-edge into the loop header `self`, which
    /// [`State::into_loop_header`] built.
    ///
    /// Provenance is joined as at any merge. The header's exact bases stand: they
    /// belong to locals the loop leaves alone, whatever a widened state on the
    /// back-edge still knows about them. The loop's fixpoint therefore turns on
    /// provenance only.
    fn join_back_edge(&self, back_edge: &State) -> State {
        let mut joined = self.join(back_edge);
        for (local, header) in joined.locals.iter_mut().zip(&self.locals) {
            local.exact = header.exact;
        }
        joined
    }
}

/// A direct `call` site recorded during a function's summary pass: the callee's
/// global function index and what is known about each argument, expressed in the
/// *calling* function's own terms.
#[derive(Debug, Clone)]
struct CallSite {
    callee: u32,
    args: Vec<Value>,
}

/// The dependence `call` passes in the callee's parameter position `index`.
///
/// A call site whose recorded argument count disagrees with the callee's arity
/// yields the default dependence, which has no odd coefficient and empty
/// support. That single policy is what keeps the two fixpoints consistent:
/// [`compute_trusted_params`] must treat such an argument as *unjustified* and
/// [`attribution`] must treat it as *contributing nothing*, and those agree only
/// while both read the argument through here.
fn arg_dep(call: &CallSite, index: usize) -> Linear {
    call.args
        .get(index)
        .map(|arg| arg.prov.dependence())
        .unwrap_or_default()
}

/// What a recorded memory operand is, which decides how strictly it is checked
/// and whether it contributes to the closure's write set.
///
/// `Load` and `Store` are both addresses and are held to exactly the same
/// [`is_live`] rule, correlation clause included: the derivation proof does not
/// care which direction the bytes move. They are separated because
/// [`attribution`] does — only a store can change what a caller observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessKind {
    /// A linear-memory address a body reads from.
    Load,
    /// A linear-memory address a body writes to. The only kind the write set
    /// attributes back to root parameters.
    Store,
    /// The size operand of a bulk-memory op, which bounds the region touched
    /// rather than naming it. Held to the address rule minus the correlation
    /// clause, so a helper may still combine two caller-supplied lengths; see
    /// "Address masks and extent masks are checked differently". An extent names
    /// no location, so it attributes nothing: the address it accompanies is
    /// recorded separately with the kind that says whether the region is written.
    Extent,
}

/// One recorded memory operand: what it is, where its value comes from, and
/// which bytes it touches.
#[derive(Debug, Clone, Copy)]
struct Access {
    kind: AccessKind,
    /// The provenance of the operand itself: the address or, for an extent, the
    /// size.
    prov: Prov,
    /// The bytes at the address or, for an extent, at the address the extent
    /// belongs to.
    region: Region,
    /// For an extent of a `memory.copy`, the bytes at the other of its two
    /// addresses. No proof reads it; it tells a refused copy between a frame and
    /// the program's memory from any other refused size.
    copies_with: Option<Region>,
    /// Where the operand is: the index of its operator in the function body,
    /// and whether it belongs to the source address of a `memory.copy` rather
    /// than to an operator's first or only address. `None` for the access that
    /// stands for a body the walk could not follow.
    site: Option<(usize, bool)>,
}

/// The memory operands of a closure proven to stay inside its own stack
/// frames, as `(function index, operator index, is the source of a copy)`.
///
/// An operand is here only when every visit the walk made to it was contained
/// in a frame. [`crate::containment`] reads it: these are the accesses no
/// `external fn` declaration grants or withholds.
pub(crate) type FramedSites = std::collections::BTreeSet<(u32, usize, bool)>;

impl Access {
    /// The operand's dependence on the parameters of the function it is in.
    fn dep(&self) -> Linear {
        self.prov.dependence()
    }
}

/// What a closure whose every access was admitted does with memory.
#[derive(Debug)]
pub(crate) struct Addressing {
    /// The root parameters it may store through. Stores into the closure's own
    /// stack frames are not among them.
    pub write_set: RootWriteSet,
    /// Whether every access lies inside one of the closure's own stack frames and
    /// nothing asks for the memory's size or changes it, so that the closure
    /// touches none of the program's memory.
    pub stays_in_frames: bool,
    /// The operands that touch only the closure's own stack frames.
    pub framed: FramedSites,
}

/// The flow-sensitive summary of one function, computed *once* with each
/// parameter `i` seeded `Param({i})`. The interprocedural fixpoint reads these
/// summaries; nothing in them depends on which parameters are trusted, so the
/// per-function abstract interpretation never re-runs.
#[derive(Debug, Default, Clone)]
struct FunctionSummary {
    /// The number of leading locals that are parameters.
    param_count: usize,
    /// How the function uses the stack pointer.
    frame: FrameForm,
    /// Whether the body holds a `memory.fill`, which is how a bulk-memory build
    /// zeroes a frame. Read only to explain a refusal.
    fills_memory: bool,
    /// Whether the body holds a `memory.size` or a `memory.grow`. Neither accesses
    /// an address, so neither is in [`Self::accesses`], but both answer about the
    /// program's memory.
    names_memory_size: bool,
    /// One entry per memory operand the analysis must justify: every address
    /// (`memory.copy` records one each for its dest and src) and, for a
    /// bulk-memory op, its **size / extent** as well, once per address so that
    /// each entry carries the bytes touched there. Such an op touches the
    /// whole region `[address, address + size)`, so a caller-bounded start is
    /// not enough — a constant size could clobber an unbounded region above a
    /// caller pointer. A dependence with no proven odd coefficient can never
    /// satisfy [`is_live`], so it rejects unconditionally.
    accesses: Vec<Access>,
    /// One entry per direct `call` site, in body order.
    calls: Vec<CallSite>,
    /// The index of the operator being stepped, which each recorded access
    /// takes as its site. Meaningful only while the body is walked.
    cursor: usize,
}

/// Verifies that every memory access across the whole closure either addresses
/// memory through a value derived from the closure **root's** parameters,
/// propagated across internal `call`s that pass param-derived arguments, or stays
/// inside a stack frame of the closure.
///
/// # Errors
///
/// For an access that does neither, [`LinkError::LibraryFrameRefused`] when a
/// stack frame is behind the address, and otherwise
/// [`LinkError::RequiresRelocatableBuild`] naming `field`. [`LinkError::Parse`]
/// for a body that does not decode.
///
/// `func_indices` are the global function indices of the closure (as produced by
/// [`crate::closure::compute`], ascending); `root` is the satisfied export, whose
/// parameters are the trusted caller pointers. Each function is summarised once,
/// then a greatest-fixpoint over the call graph computes which of every
/// function's parameters are trusted, every access is checked against its
/// function's trusted set, and finally a least fixpoint attributes each store
/// outside the frames back to the root's own parameters.
///
/// # Preconditions
///
/// Every function in `func_indices` is direct-call reachable from `root`, which
/// is what [`crate::closure::compute`] produces: it walks a worklist from the
/// root, and its only non-`call` enqueue (`ref.func`) marks the closure as
/// naming the table space, so [`crate::tier::classify`] rejects such a closure
/// before it reaches here. (`return_call` also enqueues, but the safety
/// allow-list rejects the tail-call family before that arm is reached.)
///
/// The walk records only the calls it reaches, so a function called from dead
/// code alone is in `func_indices` but not reachable through the recorded calls.
/// The attribution's own assertion below is stated against the recorded calls
/// rather than unconditionally for exactly that reason.
#[must_use = "the closure's write set is what an `external fn` declaration is checked against"]
pub(crate) fn verify_param_addressing(
    module: &ParsedModule,
    func_indices: &[u32],
    root: u32,
    field: &str,
) -> Result<Addressing, LinkError> {
    let base = module.local_func_base();
    let stack_pointer = module.stack_pointer().map(|pointer| pointer.index);

    // 1. Summarise every closure function once (param i seeded Param({i})).
    //    `summaries` is keyed by global function index, so both fixpoints walk
    //    the closure in one deterministic order.
    let mut summaries: std::collections::BTreeMap<u32, FunctionSummary> =
        std::collections::BTreeMap::new();
    let mut root_param_count = None;
    for &func_idx in func_indices {
        let param_count = module
            .func_sig(func_idx)
            .map(|sig| sig.params.len())
            .ok_or_else(|| {
                LinkError::Parse(format!(
                    "closure function {func_idx} has no function type for provenance analysis"
                ))
            })?;
        if func_idx == root {
            root_param_count = Some(param_count);
        }
        let local = module
            .local_funcs
            .get((func_idx - base) as usize)
            .ok_or_else(|| {
                LinkError::Parse(format!(
                    "closure function {func_idx} is out of range for provenance analysis"
                ))
            })?;
        summaries.insert(
            func_idx,
            summarize_function(module, stack_pointer, &local.body, param_count)?,
        );
    }

    // The root's arity names the coordinate space the write set is phrased in.
    // A root outside its own closure is structurally impossible for every
    // producer of `func_indices`; fail closed rather than attribute into an
    // empty parameter space.
    let root_param_count = root_param_count.ok_or_else(|| {
        LinkError::Parse(format!(
            "closure root {root} is not among the functions given for provenance analysis"
        ))
    })?;

    // 2. Greatest fixpoints: trusted[g] starts as all of g's params, root keeps
    //    them all, and any param contradicted at a reachable call site is removed
    //    until the assignment stabilises. The windows descend the same way.
    let trust_model = compute_trusted_params(&summaries, root);
    let windows = ParamWindows::compute(&summaries, root);

    // 3. Admit every recorded operand: it derives from the root's parameters, or
    //    the bytes it stands for lie inside a stack frame. No operand may be left
    //    out, because the windows hold only if all of them pass.
    let is_admitted = |func_idx: u32, summary: &FunctionSummary, access: &Access| {
        trust_model.justifies(func_idx, access)
            || windows.contains(func_idx, summary.frame, access.region)
    };
    let refused = summaries
        .iter()
        .flat_map(|(&func_idx, summary)| {
            summary
                .accesses
                .iter()
                .map(move |access| (func_idx, summary, access))
        })
        .filter(|&(func_idx, summary, access)| !is_admitted(func_idx, summary, access))
        // A refused address says more about the cause than the size beside it.
        .min_by_key(|(_, _, access)| access.kind == AccessKind::Extent);
    if let Some((func_idx, _, access)) = refused {
        return Err(
            refusal::frame_refusal(&summaries, &windows, root, func_idx, access)
                .map(|(function, reason)| LinkError::LibraryFrameRefused {
                    module: module.logical_module.clone(),
                    field: field.to_string(),
                    function: module.display_name(function),
                    reason,
                })
                .unwrap_or_else(|| {
                    reject(
                        field,
                        "accesses memory at an address not derived from the exported function's \
                         parameters (a constant, a module-internal address, or an argument a \
                         caller never supplied); a relocatable build is required to place its \
                         data safely",
                    )
                }),
        );
    }

    // 4. Set the accesses to the closure's own frames aside, since no caller can
    //    observe them, and attribute every remaining store back to the root's own
    //    parameters.
    //
    //    An operand is framed only when every visit to it was contained: one a
    //    loop reaches with a frame address on one trip and a caller's on
    //    another stays with the accesses a declaration answers for.
    let mut framed = FramedSites::new();
    let mut unframed = FramedSites::new();
    for (&func_idx, summary) in &summaries {
        for access in &summary.accesses {
            let Some((at, copy_source)) = access.site else {
                continue;
            };
            if windows.contains(func_idx, summary.frame, access.region) {
                framed.insert((func_idx, at, copy_source));
            } else {
                unframed.insert((func_idx, at, copy_source));
            }
        }
    }
    framed.retain(|site| !unframed.contains(site));
    for (&func_idx, summary) in &mut summaries {
        let frame = summary.frame;
        summary
            .accesses
            .retain(|access| !windows.contains(func_idx, frame, access.region));
    }
    let stays_in_frames = summaries
        .values()
        .all(|summary| summary.accesses.is_empty() && !summary.names_memory_size);
    let write_set = attribution::root_write_set(&summaries, root, root_param_count);

    // No store can be left unattributed once every access above has passed;
    // `summaries_are_rooted` documents the argument and why the guard is written
    // against the precondition rather than unconditionally.
    debug_assert!(
        !write_set.is_unattributed() || !summaries_are_rooted(&summaries, root),
        "a closure whose every access is provably caller-derived cannot leave a store \
         unattributed"
    );

    Ok(Addressing {
        write_set,
        stays_in_frames,
        framed,
    })
}

/// Checks that every function of a closure gives the stack pointer it shares
/// with the program back as it found it, and returns whether any of them moves
/// it.
///
/// A closure that touches no memory needs this as much as one that does: its
/// functions still write the pointer that places the program's own frames.
///
/// `false` for a module without a recognized stack pointer, whose globals are
/// all its own.
///
/// # Errors
///
/// Returns [`LinkError::LibraryFrameRefused`] for the first function that names
/// the pointer but is not in canonical form, and [`LinkError::Parse`] for a body
/// that does not decode.
pub(crate) fn uses_shared_stack(
    module: &ParsedModule,
    func_indices: &[u32],
    field: &str,
) -> Result<bool, LinkError> {
    let Some(stack_pointer) = module.stack_pointer() else {
        return Ok(false);
    };
    let base = module.local_func_base();
    let mut uses_stack = false;
    for &func_idx in func_indices {
        let (Some(sig), Some(local)) = (
            module.func_sig(func_idx),
            module.local_funcs.get((func_idx - base) as usize),
        ) else {
            return Err(LinkError::Parse(format!(
                "closure function {func_idx} is out of range or has no function type"
            )));
        };
        let ops = collect_operators(&FunctionBody::new(BinaryReader::new(&local.body, 0)))?;
        match frame_form(&ops, sig.params.len(), stack_pointer.index) {
            FrameForm::Absent => {}
            FrameForm::Canonical(_) => uses_stack = true,
            FrameForm::NotCanonical => {
                return Err(LinkError::LibraryFrameRefused {
                    module: module.logical_module.clone(),
                    field: field.to_string(),
                    function: module.display_name(func_idx),
                    reason: FrameRefusal::NotCanonical,
                });
            }
        }
    }
    Ok(uses_stack)
}

/// Whether every summarised function is reachable from `root` along direct
/// `call` edges — [`verify_param_addressing`]'s precondition, checked to keep its
/// attribution assertion honest about inputs that violate it.
///
/// The assertion that guard serves is that a closure surviving
/// [`verify_param_addressing`]'s access loop cannot leave a store unattributed:
///
/// - the loop returns on the first access failing [`is_live`], which demands a
///   non-empty `odd`, and every [`Linear`] constructor maintains `odd ⊆ support`
///   — so a surviving store has non-empty support;
/// - `is_live` also demands `support ⊆ trusted[g]`, and every `i` in `trusted[g]`
///   has a non-empty `origin[g][i]`. That holds by induction on `g`'s direct-call
///   distance from the root: the root's own parameters are seeded `{j}`, and a
///   `g` at distance `n` has a call site from some `f` at distance `n - 1` whose
///   argument in position `i` is live in `f` — so its support is non-empty and
///   inside `trusted[f]`, and the transfer carries `f`'s non-empty origins into
///   `origin[g][i]`.
///
/// The induction's base case is the reachability this function tests, which fails
/// for functions called only from code the walk found dead: two mutually
/// recursive ones justify each other's parameters optimistically while nothing seeds
/// their origins. Guarding the assertion with this predicate makes such an input
/// yield a verdict rather than a panic.
///
/// The `unattributed` flag itself stays for a future relaxation that admits
/// table-reached closures, where the base case genuinely disappears. It is not
/// dead in release either: widening the write set to every root parameter makes a
/// declaration check fail, turning an unprovable attribution into a rejected
/// link. `debug_assert!` type-checks its body in a release build, so this
/// function is not `cfg`-gated — the branch is eliminated, not the function.
fn summaries_are_rooted(
    summaries: &std::collections::BTreeMap<u32, FunctionSummary>,
    root: u32,
) -> bool {
    let mut reached: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(func_idx) = queue.pop_front() {
        if !reached.insert(func_idx) {
            continue;
        }
        if let Some(summary) = summaries.get(&func_idx) {
            queue.extend(summary.calls.iter().map(|call| call.callee));
        }
    }
    summaries.keys().all(|idx| reached.contains(idx))
}

/// Which parameters of each closure function are caller-derived, and which
/// functions an internal call site may have handed correlated arguments.
#[derive(Debug, Default)]
struct TrustModel {
    trusted: std::collections::BTreeMap<u32, ParamMask>,
    /// Every function some internal `call` targets. Their parameters are not
    /// independent host coordinates, so an address there must rest its odd
    /// coefficient on a single parameter.
    correlated: std::collections::BTreeSet<u32>,
}

impl TrustModel {
    /// The trusted parameters of `func_idx`, empty for a function the fixpoint
    /// never reached (fail closed).
    fn trusted_of(&self, func_idx: u32) -> ParamMask {
        self.trusted
            .get(&func_idx)
            .copied()
            .unwrap_or(ParamMask::EMPTY)
    }

    fn is_correlated(&self, func_idx: u32) -> bool {
        self.correlated.contains(&func_idx)
    }

    /// Whether `access`, recorded in `func_idx`, derives from the root's
    /// parameters.
    ///
    /// The correlation clause applies only to addresses. A load and a store are
    /// both addresses and are held to the identical rule; only an extent is
    /// checked more weakly.
    fn justifies(&self, func_idx: u32, access: &Access) -> bool {
        let correlation_applies = self.is_correlated(func_idx)
            && matches!(access.kind, AccessKind::Load | AccessKind::Store);
        is_live(
            access.dep(),
            self.trusted_of(func_idx),
            correlation_applies,
        )
    }
}

/// Computes, for every summarised function, the subset of its parameters that are
/// provably caller-derived (the *greatest* fixpoint), together with the set of
/// functions an internal call site targets.
///
/// The root has an implicit **external** call site — the host that calls the
/// exported function and supplies its pointer arguments — that justifies all of
/// the root's parameters. Every other function is justified only by the *internal*
/// `call` sites inside the closure. A parameter of a function `g` is trusted only
/// when it is justified at the external site (root only) *and* at every internal
/// call site `f → g`: the argument in that position must be [`is_live`] in `f`.
/// The root is **not** exempt from its own internal call sites — a self- or
/// mutually-recursive call re-enters it with arguments the host never chose.
///
/// The same traversal records which functions have an internal call site at all.
/// That is what marks a function's parameters *correlated*: a caller free to pass
/// `(a, -a)` breaks the independence that lets two odd coefficients be summed, so
/// the verifier holds every address in such a function to a single odd
/// coefficient. The root is included the moment recursion re-enters it.
///
/// Starting from "all parameters trusted" and removing any parameter a reachable
/// call site contradicts is monotone (a parameter never re-enters once removed)
/// over a finite lattice, so the iteration converges — handling self- and mutual
/// recursion. A non-root function with no internal call site (reachable only
/// through a table, or unreachable directly) is left with the empty trusted set,
/// so a dereference of its parameter is rejected.
fn compute_trusted_params(
    summaries: &std::collections::BTreeMap<u32, FunctionSummary>,
    root: u32,
) -> TrustModel {
    // Correlation does not depend on the fixpoint, so the call sites are walked
    // once here and the result reused on every round and by the verifier.
    let correlated: std::collections::BTreeSet<u32> = summaries
        .values()
        .flat_map(|summary| summary.calls.iter().map(|call| call.callee))
        .collect();

    // Optimistic seed: every function starts all-trusted and the fixpoint pares
    // each one down against the current assignment until it stabilises.
    let mut trusted: std::collections::BTreeMap<u32, ParamMask> = summaries
        .iter()
        .map(|(&idx, summary)| (idx, ParamMask::first_n(summary.param_count)))
        .collect();

    loop {
        let mut changed = false;
        let mut next = trusted.clone();
        for (&callee, summary) in summaries {
            // The root's external caller justifies all params and always counts as
            // a caller; a non-root is justified only by internal call sites.
            let mut justified = ParamMask::first_n(summary.param_count);
            let has_caller = callee == root || correlated.contains(&callee);

            for (&caller, caller_summary) in summaries {
                let caller_trust = trusted.get(&caller).copied().unwrap_or(ParamMask::EMPTY);
                let caller_correlated = correlated.contains(&caller);
                for call in &caller_summary.calls {
                    if call.callee != callee {
                        continue;
                    }
                    for j in 0..summary.param_count {
                        if !is_live(arg_dep(call, j), caller_trust, caller_correlated) {
                            justified = justified.without(j);
                        }
                    }
                }
            }

            let result = if has_caller {
                justified
            } else {
                ParamMask::EMPTY
            };
            if next.get(&callee).copied() != Some(result) {
                next.insert(callee, result);
                changed = true;
            }
        }
        trusted = next;
        if !changed {
            break;
        }
    }

    TrustModel {
        trusted,
        correlated,
    }
}

/// Builds the Tier-C rejection error naming `field` with a single `reason`.
fn reject(field: &str, reason: &str) -> LinkError {
    LinkError::RequiresRelocatableBuild {
        field: field.to_string(),
        reasons: vec![reason.to_string()],
    }
}

/// Abstractly interprets one function body once, seeding each parameter `i` with
/// `Param({i})`, and returns its [`FunctionSummary`]: the address mask of every
/// memory access and the argument masks of every direct call site, both with
/// their exact bases, and how the body uses the module's `stack_pointer` global,
/// if it has a recognized one. A hard parse failure or adversarial deep nesting
/// surfaces as an `Err`; an address the pass cannot prove parameter-derived is
/// recorded as an empty access mask (which the verifier then rejects), never as
/// a silent success.
fn summarize_function(
    module: &ParsedModule,
    stack_pointer: Option<u32>,
    body: &[u8],
    param_count: usize,
) -> Result<FunctionSummary, LinkError> {
    let func_body = FunctionBody::new(BinaryReader::new(body, 0));

    let local_count = count_and_cap_locals(&func_body, param_count, body.len())?;
    let mut locals = vec![Value::OPAQUE; local_count];
    for (i, slot) in locals.iter_mut().take(param_count).enumerate() {
        // A parameter past the mask's 64-bit range has no representable
        // identity, so it stays the opaque default rather than seeding a
        // `Param` whose odd support cannot name it.
        if i < 64 {
            slot.prov = Prov::Param(Linear::of_param(i));
        }
        slot.exact = Exact::Param {
            index: i,
            offset: 0,
        };
    }

    let ops = collect_operators(&func_body)?;
    let frame = stack_pointer.map_or(FrameForm::Absent, |stack_pointer| {
        frame_form(&ops, param_count, stack_pointer)
    });
    let fixed_locals = fixed_locals(&ops, param_count, local_count, frame);

    // A function body's operator stream ends with the function-terminating `End`.
    // That `End` closes the implicit function frame, not a structured block, so
    // the analyzed region excludes it; analyzing it as a block terminator would
    // spuriously reject every body.
    let body_end = match ops.last() {
        Some(Operator::End) => ops.len() - 1,
        // A body without a trailing `End` is malformed; the parser would have
        // already rejected it, but fail closed rather than under-run the slice.
        _ => ops.len(),
    };

    let mut summary = FunctionSummary {
        param_count,
        frame,
        fills_memory: ops
            .iter()
            .any(|op| matches!(op, Operator::MemoryFill { .. })),
        names_memory_size: ops.iter().any(|op| {
            matches!(op, Operator::MemorySize { .. } | Operator::MemoryGrow { .. })
        }),
        ..FunctionSummary::default()
    };
    let mut interp = Interp {
        module,
        ops: &ops,
        fixed_locals: &fixed_locals,
        summary: &mut summary,
    };
    let entry = State {
        locals,
        stack: Vec::new(),
    };
    // The whole function body is one region. Deep nesting or a bracket mismatch
    // makes `interpret` return `None`; that is a hard fail-closed signal (the body
    // is recorded as having an unprovable access so the closure rejects). Branches
    // that exit the function body do not feed any access, so the region result is
    // not inspected further.
    if interp.interpret(0, body_end, entry, 0)?.is_none() {
        // Record an unprovable access so the verifier rejects this function even
        // if it had no explicit memory op (a deep-nesting / structural reject).
        // A body the pass could not walk may write anywhere, so it is recorded as
        // a store: the closure rejects either way, but a write set built from a
        // partially-walked body must never read as read-only.
        summary.accesses.push(Access {
            kind: AccessKind::Store,
            prov: Prov::NotParam,
            region: Region::UNKNOWN,
            copies_with: None,
            site: None,
        });
    }
    Ok(summary)
}

/// The exact value of each local that has the same one wherever the body reads
/// it, and `Unknown` for every other local.
///
/// Two kinds of local qualify: a parameter no operator writes, and the frame
/// pointer of a function in canonical form, which the body cannot read before the
/// prologue sets it.
fn fixed_locals(
    ops: &[Operator],
    param_count: usize,
    local_count: usize,
    frame: FrameForm,
) -> Vec<Exact> {
    let mut fixed = vec![Exact::Unknown; local_count];
    for (index, slot) in fixed.iter_mut().take(param_count).enumerate() {
        *slot = Exact::Param { index, offset: 0 };
    }
    for op in ops {
        if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } = op
            && let Some(slot) = fixed.get_mut(*local_index as usize)
        {
            *slot = Exact::Unknown;
        }
    }
    if let FrameForm::Canonical(Frame { pointer, .. }) = frame
        && let Some(slot) = fixed.get_mut(pointer as usize)
    {
        *slot = Exact::Frame { offset: 0 };
    }
    fixed
}

/// Single-function convenience used by the unit tests: runs [`summarize_function`]
/// over one body, treating that function as its own closure root (all parameters
/// trusted), and reports whether every memory access is provably parameter-derived.
///
/// The modeled root is entered only by the host, so its parameters are
/// independent coordinates and the correlation clause of [`is_live`] does not
/// apply. A body that recursed into itself would need the whole-closure
/// [`verify_param_addressing`] to see that call site.
#[cfg(test)]
fn function_is_param_addressing(
    module: &ParsedModule,
    body: &[u8],
    param_count: usize,
) -> Result<bool, LinkError> {
    let stack_pointer = module.stack_pointer().map(|pointer| pointer.index);
    let summary = summarize_function(module, stack_pointer, body, param_count)?;
    let trusted = ParamMask::first_n(param_count);
    Ok(summary
        .accesses
        .iter()
        .all(|access| is_live(access.dep(), trusted, false)))
}

/// Collects the body's operator stream into an owned vector. The body length is
/// already bounded by the parser's function-size cap, so this is a bounded
/// allocation; an owned stream lets the structured walk re-run loop body regions
/// to a fixpoint without re-decoding.
pub(crate) fn collect_operators<'a>(
    body: &FunctionBody<'a>,
) -> Result<Vec<Operator<'a>>, LinkError> {
    body.get_operators_reader()
        .map_err(|e| LinkError::Parse(e.to_string()))?
        .into_iter()
        .map(|op| op.map_err(|e| LinkError::Parse(e.to_string())))
        .collect()
}

/// Counts the total local slots (parameters + declared locals) and rejects an
/// over-declared count *before* any per-local allocation. The declared-locals
/// vector lists `(count, type)` groups; parameters are not in it, so they are
/// added explicitly. A single malformed group can claim `u32::MAX` locals, so
/// the running sum is capped against both the WASM cap and the body length
/// (locals cost ≥ 1 byte each) and rejected early as a clean [`LinkError`].
pub(crate) fn count_and_cap_locals(
    body: &FunctionBody,
    param_count: usize,
    body_len: usize,
) -> Result<usize, LinkError> {
    let cap = MAX_WASM_FUNCTION_LOCALS.min(body_len);

    let mut reader = body
        .get_locals_reader()
        .map_err(|e| LinkError::Parse(e.to_string()))?;
    let groups = reader.get_count();
    let mut declared: usize = 0;
    for _ in 0..groups {
        let (n, _ty) = reader.read().map_err(|e| LinkError::Parse(e.to_string()))?;
        declared = declared.saturating_add(n as usize);
        if declared > cap {
            return Err(too_many_locals());
        }
    }
    let total = param_count.saturating_add(declared);
    if total > cap.saturating_add(param_count) {
        return Err(too_many_locals());
    }
    Ok(total)
}

fn too_many_locals() -> LinkError {
    LinkError::Parse("function declares too many locals for provenance analysis".to_string())
}

/// The structured abstract interpreter over one function's operator stream.
struct Interp<'a, 'b> {
    /// The source module, for resolving callee signatures (to pop/push the right
    /// number of `NotParam` call results).
    module: &'b ParsedModule,
    /// The full operator stream of the function under analysis.
    ops: &'b [Operator<'a>],
    /// What [`fixed_locals`] knows about each local, read by `local.get`.
    fixed_locals: &'b [Exact],
    /// The summary being built: every memory access records its address mask and
    /// every direct `call` records its argument masks here. Loop bodies are
    /// re-interpreted to a fixpoint, so an access inside a loop can be recorded
    /// more than once; recording the *same or weaker* mask on a re-run is sound
    /// (the verifier rejects on any empty/non-subset access), so the duplicates
    /// are harmless.
    summary: &'b mut FunctionSummary,
}

/// The control-flow effect of interpreting a structured region: where control
/// arrives at the region's end, and how branches targeting outer blocks
/// contribute their state.
struct RegionResult {
    /// The state at the region's normal fall-through end, if it is reachable.
    /// `None` when every path out of the region branched away or terminated.
    fallthrough: Option<State>,
    /// Per-outer-frame branch accumulators: `branch_acc[d]` joins the state of
    /// every branch that targeted the frame `d` levels *outside* this region
    /// (relative depth `d + region_depth`). Index 0 is the immediately enclosing
    /// frame. Threaded outward so an enclosing `end` can merge them.
    branch_acc: Vec<Option<State>>,
}

impl<'a, 'b> Interp<'a, 'b> {
    /// Interprets `[start, end)` from `entry`. Returns `Ok(None)` the moment a
    /// memory access addresses a `NotParam` value (the whole analysis must
    /// reject), or `Ok(Some(region))` describing where control leaves the region.
    ///
    /// The region is assumed to be one structured block's body: every `block`/
    /// `loop`/`if`/non-det block opened inside it is matched by an `end` inside
    /// it, and the region's own terminating `end`/`else` (the enclosing block's)
    /// lies at `end`.
    fn interpret(
        &mut self,
        start: usize,
        end: usize,
        entry: State,
        depth: usize,
    ) -> Result<Option<RegionResult>, LinkError> {
        if depth > MAX_ANALYSIS_DEPTH {
            // Fail closed on adversarial deep nesting rather than overflow the
            // analysis stack: report an unsafe access so the closure is rejected.
            return Ok(None);
        }

        let mut state = entry;
        let mut reachable = true;
        // branch_acc[d]: branches targeting the frame d levels outside this
        // region (the enclosing block is d = 0). Grown on demand.
        let mut branch_acc: Vec<Option<State>> = Vec::new();

        let mut i = start;
        while i < end {
            let op = &self.ops[i];

            match op {
                Operator::Block { blockty }
                | Operator::Forall { blockty }
                | Operator::Exists { blockty }
                | Operator::Assume { blockty }
                | Operator::Unique { blockty } => {
                    let body_end = self.match_end(i, end)?;
                    if reachable {
                        let outcome = self.run_block(*blockty, i + 1, body_end, &state, depth)?;
                        let Some((exit, inner_acc)) = outcome else {
                            return Ok(None);
                        };
                        match exit {
                            Some(exit) => state = exit,
                            None => reachable = false,
                        }
                        merge_outer(&mut branch_acc, inner_acc);
                    }
                    i = body_end + 1;
                    continue;
                }
                Operator::Loop { blockty } => {
                    let body_end = self.match_end(i, end)?;
                    if reachable {
                        let outcome = self.run_loop(*blockty, i + 1, body_end, &state, depth)?;
                        let Some((exit, inner_acc)) = outcome else {
                            return Ok(None);
                        };
                        match exit {
                            Some(exit) => state = exit,
                            None => reachable = false,
                        }
                        merge_outer(&mut branch_acc, inner_acc);
                    }
                    i = body_end + 1;
                    continue;
                }
                Operator::If { blockty } => {
                    let if_end = self.match_end(i, end)?;
                    if reachable {
                        let outcome = self.run_if(*blockty, i + 1, if_end, &state, depth)?;
                        let Some((exit, inner_acc)) = outcome else {
                            return Ok(None);
                        };
                        match exit {
                            Some(exit) => state = exit,
                            None => reachable = false,
                        }
                        merge_outer(&mut branch_acc, inner_acc);
                    }
                    i = if_end + 1;
                    continue;
                }
                Operator::Else | Operator::End => {
                    // The region terminator of the enclosing block. The caller
                    // (`run_block`/`run_if`/`run_loop`) drove `end` to exactly
                    // this region's bound, so an `end`/`else` at `end` is consumed
                    // by the caller, not here. Reaching one before `end` means the
                    // bracket matcher disagreed with the stream; fail closed.
                    return Ok(None);
                }
                _ => {
                    if reachable {
                        self.summary.cursor = i;
                        // Borrow the disjoint fields explicitly so the
                        // straight-line step can record into `summary` while `op`
                        // and the shared fields stay borrowed immutably.
                        match Self::step_straight_line(
                            self.module,
                            self.fixed_locals,
                            self.summary,
                            op,
                            &mut state,
                            &mut branch_acc,
                        )? {
                            StepOutcome::Continue => {}
                            StepOutcome::Unreachable => reachable = false,
                        }
                    }
                    i += 1;
                }
            }
        }

        let fallthrough = if reachable { Some(state) } else { None };
        Ok(Some(RegionResult {
            fallthrough,
            branch_acc,
        }))
    }

    /// Interprets a `block`/non-det block body `[body_start, body_end)` opened in
    /// state `outer`, returning the post-block state, `None` when nothing reaches
    /// the code after the block, and the branch accumulators for frames *outside*
    /// the block. Returns `None` for the pair on an unsafe access.
    ///
    /// A forward branch targeting this block (relative depth 0 inside it) merges
    /// with the block's normal fall-through at `end`. The block's params are the
    /// top `param_arity` operand slots of `outer`; its results are `result_arity`
    /// slots left on `outer`'s stack below the params.
    #[allow(clippy::type_complexity)]
    fn run_block(
        &mut self,
        blockty: BlockType,
        body_start: usize,
        body_end: usize,
        outer: &State,
        depth: usize,
    ) -> Result<Option<(Option<State>, Vec<Option<State>>)>, LinkError> {
        let (param_arity, result_arity) = self.block_arity(blockty);
        let entry = self.block_entry_state(outer, param_arity);

        let Some(region) = self.interpret(body_start, body_end, entry, depth + 1)? else {
            return Ok(None);
        };

        // The block's exit = join of the normal fall-through end-state and every
        // forward branch that targeted this block (its own branch_acc[0]).
        let mut self_acc = region.branch_acc;
        let target0 = if self_acc.is_empty() {
            None
        } else {
            self_acc.remove(0)
        };
        let exit_inner = join_opt(region.fallthrough, target0);

        // `None` when every path branched further out or terminated, and then the
        // code after the block never runs.
        let exit = exit_inner
            .map(|inner| self.block_exit_state(outer, &inner, param_arity, result_arity));

        // self_acc now holds branches targeting frames *outside* this block, with
        // depth shifted down by one (the block frame was index 0).
        Ok(Some((exit, self_acc)))
    }

    /// Interprets a `loop` body to a fixpoint over its back-edges. A branch
    /// targeting the loop (relative depth 0 inside it) re-enters the loop header,
    /// so the header entry state is the join of the loop's outer entry and every
    /// back-edge, iterated until it stabilizes (monotone descent toward
    /// `NotParam`, bounded by the slot count).
    #[allow(clippy::type_complexity)]
    fn run_loop(
        &mut self,
        blockty: BlockType,
        body_start: usize,
        body_end: usize,
        outer: &State,
        depth: usize,
    ) -> Result<Option<(Option<State>, Vec<Option<State>>)>, LinkError> {
        let (param_arity, result_arity) = self.block_arity(blockty);
        let mut header_in = self
            .block_entry_state(outer, param_arity)
            .into_loop_header(&self.ops[body_start..body_end]);

        let max_rounds = fixpoint_round_cap(
            header_in.locals.len() + header_in.stack.len(),
            self.summary.param_count,
        );
        let mut final_region;
        let mut rounds = 0;
        loop {
            let Some(region) =
                self.interpret(body_start, body_end, header_in.clone(), depth + 1)?
            else {
                return Ok(None);
            };

            // Back-edges target the loop header (its own branch_acc[0]).
            let back = region.branch_acc.first().cloned().flatten();
            let next_header = match back {
                Some(b) => header_in.join_back_edge(&b),
                None => header_in.clone(),
            };

            final_region = region;
            rounds += 1;
            if next_header == header_in {
                break;
            }
            if rounds >= max_rounds {
                // The cap was not reached by descending the lattice, so the
                // states seen so far are more precise than the fixpoint and
                // must not be trusted. Reject rather than accept a `Param` the
                // next round would have demoted.
                return Ok(None);
            }
            header_in = next_header;
        }

        // The loop's normal exit is its body's fall-through end (a loop's label
        // is a back-edge, so forward exits leave via the fall-through `end`).
        // `infc` ends every loop body with a branch back to the header, so most
        // loops have none and are left by a branch to an enclosing block.
        let exit = final_region
            .fallthrough
            .take()
            .map(|inner| self.block_exit_state(outer, &inner, param_arity, result_arity));

        // Drop the loop's own frame (index 0); the rest are outer branches.
        let mut self_acc = final_region.branch_acc;
        if !self_acc.is_empty() {
            self_acc.remove(0);
        }
        Ok(Some((exit, self_acc)))
    }

    /// Interprets an `if` (and optional `else`) over `[body_start, if_end)`,
    /// where `if_end` is the `if`'s matching `end`. The condition has already
    /// been consumed (it is popped from `outer`'s stack as the `if`'s param
    /// model). Both arms are interpreted from the same entry state; the `if`'s
    /// exit is the join of the true-arm end, the false/implicit-else-arm end, and
    /// any forward branch targeting the `if` block.
    #[allow(clippy::type_complexity)]
    fn run_if(
        &mut self,
        blockty: BlockType,
        body_start: usize,
        if_end: usize,
        outer: &State,
        depth: usize,
    ) -> Result<Option<(Option<State>, Vec<Option<State>>)>, LinkError> {
        let (param_arity, result_arity) = self.block_arity(blockty);

        // The `if` consumes the condition (1 slot) plus `param_arity` block
        // params from `outer`'s stack. Pop the condition first, then build the
        // block entry state from the remaining stack.
        let mut after_cond = outer.clone();
        after_cond.stack.pop(); // the i32 condition
        let entry = self.block_entry_state(&after_cond, param_arity);

        // Split the arms at the `else` matching this `if` (if any).
        let else_idx = self.find_else(body_start, if_end);
        let (true_range, false_range) = match else_idx {
            Some(e) => ((body_start, e), Some((e + 1, if_end))),
            None => ((body_start, if_end), None),
        };

        let Some(true_region) =
            self.interpret(true_range.0, true_range.1, entry.clone(), depth + 1)?
        else {
            return Ok(None);
        };

        let false_region = match false_range {
            Some((fs, fe)) => {
                let Some(r) = self.interpret(fs, fe, entry.clone(), depth + 1)? else {
                    return Ok(None);
                };
                r
            }
            None => {
                // No `else`: the implicit false arm is the entry state unchanged
                // (the block body did not run), contributing `entry` as its
                // fall-through with no branches.
                RegionResult {
                    fallthrough: Some(entry.clone()),
                    branch_acc: Vec::new(),
                }
            }
        };

        // Merge both arms' branch accumulators; the `if` block is each arm's
        // frame 0, so its own branches fold into the exit join.
        let mut merged_acc = true_region.branch_acc;
        merge_outer(&mut merged_acc, false_region.branch_acc);
        let target0 = if merged_acc.is_empty() {
            None
        } else {
            merged_acc.remove(0)
        };

        // The `if` exit = join of the true-arm fall-through, the false-arm
        // fall-through, and any branch targeting the `if`.
        let arms = join_opt(true_region.fallthrough, false_region.fallthrough);
        let exit_inner = join_opt(arms, target0);

        let exit = exit_inner
            .map(|inner| self.block_exit_state(&after_cond, &inner, param_arity, result_arity));

        Ok(Some((exit, merged_acc)))
    }

    /// Applies one straight-line (non-structured-control) operator to `state`,
    /// reporting whether control continues or becomes unreachable. A memory
    /// access records its address mask into `summary` (an empty mask for an
    /// unprovable address, which the verifier later rejects); a direct `call`
    /// records its argument masks. Branches record their state into `branch_acc`
    /// at their target's relative depth.
    ///
    /// An associated function (no `self`) so the caller can hand it the disjoint
    /// borrows it needs — `module` and `fixed_locals` immutably, `summary`
    /// mutably, and the borrowed `op` — without re-borrowing the whole
    /// interpreter.
    fn step_straight_line(
        module: &ParsedModule,
        fixed_locals: &[Exact],
        summary: &mut FunctionSummary,
        op: &Operator,
        state: &mut State,
        branch_acc: &mut Vec<Option<State>>,
    ) -> Result<StepOutcome, LinkError> {
        use Operator::*;

        match op {
            // -- Locals --
            LocalGet { local_index } => {
                let value = read_local(&state.locals, fixed_locals, *local_index);
                state.stack.push(value);
            }
            LocalSet { local_index } => {
                let v = pop(state);
                set_local(&mut state.locals, *local_index, v);
            }
            LocalTee { local_index } => {
                let v = state.stack.last().copied().unwrap_or(Value::OPAQUE);
                set_local(&mut state.locals, *local_index, v);
            }

            // -- Constant literals: caller-independent constants (a valid offset
            //    to add to a Param base, never a valid address on their own).
            //    The integer value rides along because a multiplier's or shift
            //    count's parity decides whether a product keeps an odd
            //    coefficient; a float literal can be neither, so it records
            //    constancy alone. --
            I32Const { value } => {
                let constant = Prov::Const(Some(i64::from(*value)));
                state.stack.push(Value::of(constant));
            }
            I64Const { value } => {
                state.stack.push(Value::of(Prov::Const(Some(*value))));
            }
            F32Const { .. } | F64Const { .. } => {
                state.stack.push(Value::of(Prov::Const(None)));
            }

            // -- Sources that are neither parameter-derived nor proven constant:
            //    a global is runtime-mutable; an uzumaki is non-deterministic. --
            I32Uzumaki { .. } | I64Uzumaki { .. } | GlobalGet { .. } => {
                state.stack.push(Value::OPAQUE);
            }

            // -- A global write consumes its operand and nothing else. The value
            //    is discarded rather than tracked into the global: every
            //    `global.get` above reads `NotParam`, so a parameter stored into
            //    a global and read back can never be laundered into an address.
            //    The pop is what matters — it leaves every operand below exactly
            //    where WebAssembly leaves it, so an address already on the stack
            //    keeps its provenance across the write. It contributes nothing to
            //    the write set, which is about linear memory, not globals. --
            GlobalSet { .. } => {
                pop(state);
            }

            // -- Loads: pop the address, record its mask, push NotParam contents.
            //    `f32.load`/`f64.load` are listed for exhaustiveness only: the
            //    Inference language has no float types and `safety::check_operator`
            //    rejects every float instruction before a body reaches this pass,
            //    so no input can produce a float access here. --
            I32Load { memarg }
            | I64Load { memarg }
            | F32Load { memarg }
            | F64Load { memarg }
            | I32Load8S { memarg }
            | I32Load8U { memarg }
            | I32Load16S { memarg }
            | I32Load16U { memarg }
            | I64Load8S { memarg }
            | I64Load8U { memarg }
            | I64Load16S { memarg }
            | I64Load16U { memarg }
            | I64Load32S { memarg }
            | I64Load32U { memarg } => {
                let addr = pop(state);
                record_address(
                    summary,
                    AccessKind::Load,
                    addr,
                    memarg.offset,
                    access_width(op),
                    false,
                );
                state.stack.push(Value::OPAQUE);
            }

            // -- Stores: pop value then address, record the address mask.
            //    `f32.store`/`f64.store` are unreachable for the same reason as
            //    the float loads above. --
            I32Store { memarg }
            | I64Store { memarg }
            | F32Store { memarg }
            | F64Store { memarg }
            | I32Store8 { memarg }
            | I32Store16 { memarg }
            | I64Store8 { memarg }
            | I64Store16 { memarg }
            | I64Store32 { memarg } => {
                pop(state); // the stored value
                let addr = pop(state);
                record_address(
                    summary,
                    AccessKind::Store,
                    addr,
                    memarg.offset,
                    access_width(op),
                    false,
                );
            }

            // -- Bulk memory: both the address AND the extent operand must be
            //    parameter-derived. A bulk-memory op touches the contiguous
            //    region `[address, address + size)`, so a caller-bounded *start*
            //    is not enough: a constant or global `size` lets the op clobber
            //    or read an unbounded region above a caller pointer (e.g.
            //    `memory.fill(base, v, 0x8000)` scorches host memory the caller
            //    never exposed). The extent therefore carries the same
            //    caller-derivation requirement as an address — a `Param` size
            //    (`fill(ptr, v, len)` with a trusted `len`) is admitted, a
            //    `Const`/`NotParam` size (empty mask) fails the subset check and
            //    rejects the whole closure. --
            MemoryFill { .. } => {
                // Stack: [dest, value, size]. The size bounds the clobbered
                // extent, so it must be caller-derived; the value is the fill
                // byte (neither an address nor an extent) and is discarded. The
                // destination is written.
                let size = pop(state);
                let width = constant_size(size);
                pop(state); // value (the fill byte)
                let dest = pop(state);
                record_extent(summary, size, dest, width, None, false);
                record_address(summary, AccessKind::Store, dest, 0, width, false);
            }
            MemoryCopy { .. } => {
                // Stack: [dest, src, size]; both dest and src are addresses and
                // the size bounds the copied extent, so all three must be
                // trusted. Each is recorded as its own access, the size once per
                // address; the verifier rejects if any is empty or not a subset
                // of the trusted set.
                // The copy reads `src` and writes `dest`, so only `dest`
                // contributes to the write set.
                let size = pop(state);
                let width = constant_size(size);
                let src = pop(state);
                let dest = pop(state);
                record_extent(summary, size, dest, width, Some(src), false);
                record_extent(summary, size, src, width, Some(dest), true);
                record_address(summary, AccessKind::Store, dest, 0, width, false);
                record_address(summary, AccessKind::Load, src, 0, width, true);
            }
            MemoryInit { .. } => {
                // Stack: [dest, offset, size]; dest is the written address and
                // size bounds the written extent (both caller-derived). The
                // offset is a data-segment offset, not a linear-memory address,
                // so it is discarded. (memory.init also implies a data segment ->
                // already Tier C; this is defense-in-depth on the destination and
                // extent, and why the region gets no width even for a constant
                // size.)
                let size = pop(state);
                pop(state); // offset (into the data segment, not linear memory)
                let dest = pop(state);
                record_extent(summary, size, dest, None, None, false);
                record_address(summary, AccessKind::Store, dest, 0, None, false);
            }

            // -- memory.size / memory.grow yield page counts, never addresses --
            MemorySize { .. } => {
                state.stack.push(Value::OPAQUE);
            }
            MemoryGrow { .. } => {
                pop(state); // delta
                state.stack.push(Value::OPAQUE);
            }

            // -- Parametric --
            Drop => {
                pop(state);
            }
            Select | TypedSelect { .. } => {
                // Pops condition + two values, pushes their join. Param only if
                // both value operands are Param.
                pop(state); // condition
                let a = pop(state);
                let b = pop(state);
                state.stack.push(a.join(b));
            }

            // -- Calls: record the per-argument provenance masks so the
            //    interprocedural fixpoint can decide which callee parameters are
            //    trusted, then pop the callee's params and push NotParam results
            //    (a call result is never trusted). --
            Call { function_index } => {
                let sig = module.func_sig(*function_index).cloned();
                if let Some(sig) = sig.as_ref() {
                    let args = top_args(state, sig.params.len());
                    summary.calls.push(CallSite {
                        callee: *function_index,
                        args,
                    });
                }
                apply_call(sig.as_ref(), state);
            }
            ReturnCall { .. } => {
                // Tail call terminates this path locally. Unreachable in
                // practice: `safety::check_operator` rejects the tail-call family
                // as unmodeled before a body reaches this pass, so no input can
                // produce a callee whose accesses this arm would drop.
                return Ok(StepOutcome::Unreachable);
            }
            CallIndirect { type_index, .. } => {
                // An indirect call dispatches through the table; its result is
                // never trusted, and no callee parameter can be justified through
                // it (the callee is not statically known). Pop the table index and
                // the callee params, push NotParam results.
                pop(state); // the table index operand
                let sig = type_sig(module, *type_index).cloned();
                apply_call(sig.as_ref(), state);
            }
            ReturnCallIndirect { .. } => {
                return Ok(StepOutcome::Unreachable);
            }

            // -- Branches: record state at the target, end reachability where the
            //    branch is unconditional. --
            Br { relative_depth } => {
                accumulate(branch_acc, *relative_depth, state);
                return Ok(StepOutcome::Unreachable);
            }
            BrIf { relative_depth } => {
                pop(state); // the i32 condition
                accumulate(branch_acc, *relative_depth, state);
                // The false edge falls through; reachability continues.
            }
            BrTable { targets } => {
                pop(state); // the i32 index
                accumulate(branch_acc, targets.default(), state);
                for target in targets.targets() {
                    let target = target.map_err(|e| LinkError::Parse(e.to_string()))?;
                    accumulate(branch_acc, target, state);
                }
                return Ok(StepOutcome::Unreachable);
            }
            Return | Unreachable => {
                return Ok(StepOutcome::Unreachable);
            }
            Nop => {}

            // -- Arithmetic: `add`, the constrained `sub`, and scaling by a
            //    constant propagate an affine form; every other binary and every
            //    unary op produces NotParam (each can cancel the caller
            //    contribution). An exact base survives only `i32.add` and
            //    `i32.sub` of a modeled constant: a value of another width is no
            //    address in a 32-bit memory. --
            _ if is_add(op) => {
                let a = pop(state);
                let b = pop(state);
                let exact = match op {
                    I32Add => add_exact(a, b),
                    _ => Exact::Unknown,
                };
                let prov = add_prov(a.prov, b.prov);
                state.stack.push(Value { prov, exact });
            }
            _ if is_sub(op) => {
                // WASM stack for `b - a` is [b, a] with `a` (subtrahend) on top.
                let a = pop(state); // subtrahend (top)
                let b = pop(state); // minuend
                let exact = match op {
                    I32Sub => sub_exact(b, a),
                    _ => Exact::Unknown,
                };
                let prov = sub_prov(b.prov, a.prov);
                state.stack.push(Value { prov, exact });
            }
            I32Mul | I64Mul => {
                let a = pop(state);
                let b = pop(state);
                state.stack.push(Value::of(mul_prov(a.prov, b.prov)));
            }
            // The two shift widths are separate arms because WebAssembly reduces
            // the count modulo the operand width, and which width applies decides
            // whether a count is a no-op.
            I32Shl => {
                // WASM stack for `v << s` is [v, s] with the count on top.
                let count = pop(state);
                let value = pop(state);
                state
                    .stack
                    .push(Value::of(shl_prov(value.prov, count.prov, 32)));
            }
            I64Shl => {
                let count = pop(state);
                let value = pop(state);
                state
                    .stack
                    .push(Value::of(shl_prov(value.prov, count.prov, 64)));
            }
            _ if is_other_binary(op) => {
                pop(state);
                pop(state);
                state.stack.push(Value::OPAQUE);
            }
            _ if is_unary(op) => {
                pop(state);
                state.stack.push(Value::OPAQUE);
            }

            // -- Any operator whose precise stack effect the analysis does not
            //    model: widen the stack to empty so later pops read the
            //    fail-closed NotParam default.
            //
            //    The safety allow-list is a *different* list from the arms above,
            //    and it does admit operators that have no arm here: the table
            //    accessors (`table.get`/`set`/`grow`/`size`/`fill`), `ref.func`,
            //    and `data.drop`. Each of those sets `uses_tables` or
            //    `uses_data_segments`, so `tier::classify` rejects the closure as
            //    Tier C before this pass runs, and no closure this pass analyzes
            //    contains one. That is a property of two lists kept apart, so it is
            //    enforced rather than asserted: the provenance test
            //    `every_admitted_operator_reaching_provenance_is_modeled` fails
            //    if an operator the allow-list admits without a Tier-C flag falls
            //    through to this arm.
            //
            //    The arm stays as defense in depth. Were it reached, the cleared
            //    stack would make a parameter-derived address already on it read
            //    `NotParam`, so the failure is over-rejection, never an admitted
            //    unproven address. `global.set` used to arrive here, and a store
            //    with one between its address and its value was refused for it. --
            _ => {
                state.stack.clear();
            }
        }

        Ok(StepOutcome::Continue)
    }

    /// The `(param_arity, result_arity)` of a block type: how many operand slots
    /// it consumes at entry and leaves at `end`. A `FuncType` index is resolved
    /// against the module's type section; an unresolvable one fails closed to
    /// `(0, 0)` (the surrounding stack is then widened by the result model).
    fn block_arity(&self, blockty: BlockType) -> (usize, usize) {
        match blockty {
            BlockType::Empty => (0, 0),
            BlockType::Type(_) => (0, 1),
            BlockType::FuncType(t) => match type_sig(self.module, t) {
                Some(sig) => (sig.params.len(), sig.results.len()),
                None => (0, 0),
            },
        }
    }

    /// The entry state of a structured block: `outer`'s locals, with the top
    /// `param_arity` operand slots carried in as the block's initial stack.
    fn block_entry_state(&self, outer: &State, param_arity: usize) -> State {
        let take = param_arity.min(outer.stack.len());
        let params = outer.stack[outer.stack.len() - take..].to_vec();
        State {
            locals: outer.locals.clone(),
            stack: params,
        }
    }

    /// The state after a structured block exits normally: `outer`'s stack with
    /// the block's params popped and `result_arity` result slots pushed (each the
    /// inner end-state's corresponding result slot, or `NotParam` if the inner
    /// stack is shorter than the declared result arity), and the block's merged
    /// locals.
    fn block_exit_state(
        &self,
        outer: &State,
        inner_end: &State,
        param_arity: usize,
        result_arity: usize,
    ) -> State {
        let mut stack = outer.stack.clone();
        for _ in 0..param_arity.min(stack.len()) {
            stack.pop();
        }
        let results = result_tail(&inner_end.stack, result_arity);
        stack.extend(results);
        State {
            locals: inner_end.locals.clone(),
            stack,
        }
    }

    /// Finds the index of the `else` matching the `if` whose body is
    /// `[body_start, if_end)`, skipping nested structured blocks. `None` when the
    /// `if` has no `else`.
    fn find_else(&self, body_start: usize, if_end: usize) -> Option<usize> {
        let mut nesting = 0usize;
        let mut i = body_start;
        while i < if_end {
            match &self.ops[i] {
                Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Forall { .. }
                | Operator::Exists { .. }
                | Operator::Assume { .. }
                | Operator::Unique { .. } => nesting += 1,
                Operator::End => {
                    // An `End` here closes a nested block; the `if`'s own `End` is
                    // at `if_end`, outside this range.
                    nesting = nesting.saturating_sub(1);
                }
                Operator::Else if nesting == 0 => return Some(i),
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// Returns the index of the `End` (or, for an `if`, the matching `End`)
    /// closing the structured block opened at `open`, searching within
    /// `[open, limit)`. Fails closed to `limit - 1` semantics by returning a
    /// `Parse` error if the bracket is unbalanced (a valid body never is).
    fn match_end(&self, open: usize, limit: usize) -> Result<usize, LinkError> {
        let mut nesting = 0usize;
        let mut i = open;
        while i < limit {
            match &self.ops[i] {
                Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Forall { .. }
                | Operator::Exists { .. }
                | Operator::Assume { .. }
                | Operator::Unique { .. } => nesting += 1,
                Operator::End => {
                    nesting -= 1;
                    if nesting == 0 {
                        return Ok(i);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        Err(LinkError::Parse(
            "unbalanced structured control flow in function body".to_string(),
        ))
    }
}

/// The outcome of stepping one straight-line operator.
enum StepOutcome {
    /// Control continues to the next operator.
    Continue,
    /// Control becomes unreachable for the rest of the block (`br`/`return`/
    /// `unreachable`/tail call).
    Unreachable,
}

/// Records one memory address operand into `summary`, as a read (`kind` =
/// [`AccessKind::Load`]) or a write ([`AccessKind::Store`]).
///
/// Both kinds are verified identically; the distinction exists so the write set
/// can attribute a store, and only a store, back to a root parameter. Passing
/// [`AccessKind::Extent`] here would be a category error — use
/// [`record_extent`].
///
/// `memarg.offset` is deliberately no part of the dependence: a `param + N`
/// effective address still varies with the caller's pointer and can never reach a
/// caller-independent host location, so the offset cannot turn a trusted base
/// into an untrusted one. It is recorded as part of the region the access
/// touches, `width` bytes from there. A dependence with no proven odd coefficient
/// is recorded as-is; the verifier rejects it.
fn record_address(
    summary: &mut FunctionSummary,
    kind: AccessKind,
    addr: Value,
    offset: u64,
    width: Option<u32>,
    copy_source: bool,
) {
    debug_assert!(
        matches!(kind, AccessKind::Load | AccessKind::Store),
        "an address is either read or written"
    );
    summary.accesses.push(Access {
        kind,
        prov: addr.prov,
        region: Region {
            base: addr.exact,
            offset,
            width,
        },
        copies_with: None,
        site: Some((summary.cursor, copy_source)),
    });
}

/// Records a bulk-memory op's size operand, which bounds the region touched
/// rather than naming it and so skips the correlation clause of [`is_live`].
///
/// `addr` is the address the size applies to, and `copies_with` the other address
/// of a `memory.copy`. A size is not caller-derived when it is a constant, and
/// then the region it bounds there is what can vouch for it.
fn record_extent(
    summary: &mut FunctionSummary,
    size: Value,
    addr: Value,
    width: Option<u32>,
    copies_with: Option<Value>,
    copy_source: bool,
) {
    let region_at = |addr: Value| Region {
        base: addr.exact,
        offset: 0,
        width,
    };
    summary.accesses.push(Access {
        kind: AccessKind::Extent,
        prov: size.prov,
        region: region_at(addr),
        copies_with: copies_with.map(region_at),
        site: Some((summary.cursor, copy_source)),
    });
}

/// The byte count a bulk-memory op's size operand holds, when it is a modeled
/// constant. A size is unsigned.
fn constant_size(size: Value) -> Option<u32> {
    i32_constant(size.prov).map(i32::cast_unsigned)
}

/// The number of bytes a load or store touches, `None` for any other operator.
fn access_width(op: &Operator) -> Option<u32> {
    use Operator::*;
    match op {
        I32Load8S { .. }
        | I32Load8U { .. }
        | I64Load8S { .. }
        | I64Load8U { .. }
        | I32Store8 { .. }
        | I64Store8 { .. } => Some(1),
        I32Load16S { .. }
        | I32Load16U { .. }
        | I64Load16S { .. }
        | I64Load16U { .. }
        | I32Store16 { .. }
        | I64Store16 { .. } => Some(2),
        I32Load { .. }
        | F32Load { .. }
        | I64Load32S { .. }
        | I64Load32U { .. }
        | I32Store { .. }
        | F32Store { .. }
        | I64Store32 { .. } => Some(4),
        I64Load { .. } | F64Load { .. } | I64Store { .. } | F64Store { .. } => Some(8),
        _ => None,
    }
}

/// The top `count` operand-stack slots, deepest-first (so index `j` is the `j`-th
/// call argument). Underflow slots default to opaque (fail closed).
fn top_args(state: &State, count: usize) -> Vec<Value> {
    let depth = state.stack.len();
    (0..count)
        .map(|j| {
            // Argument j sits `count - j` slots below the top of the stack.
            depth
                .checked_sub(count - j)
                .and_then(|idx| state.stack.get(idx))
                .copied()
                .unwrap_or(Value::OPAQUE)
        })
        .collect()
}

/// Pops a callee's parameters and pushes one opaque value per result, modeling a
/// `call`/`call_indirect` whose results are never trusted. With no resolvable
/// signature the stack is cleared (fail closed: later pops read opaque values).
fn apply_call(sig: Option<&FuncSig>, state: &mut State) {
    match sig {
        Some(sig) => {
            for _ in 0..sig.params.len() {
                pop(state);
            }
            for _ in 0..sig.results.len() {
                state.stack.push(Value::OPAQUE);
            }
        }
        None => state.stack.clear(),
    }
}

/// The function signature a type index names, if it is a function type in the
/// module's type section.
pub(crate) fn type_sig(module: &ParsedModule, type_index: u32) -> Option<&FuncSig> {
    match module.types.get(type_index as usize)? {
        crate::parse::TypeEntry::Func(sig) => Some(sig),
        crate::parse::TypeEntry::Other => None,
    }
}

/// Pops the top of the operand stack, reading the fail-closed opaque value on
/// underflow (which a valid body never produces, but the analysis must survive).
fn pop(state: &mut State) -> Value {
    state.stack.pop().unwrap_or(Value::OPAQUE)
}

/// The value of a local, reading the fail-closed opaque value for an
/// out-of-range index (which a valid body never produces). An exact base that
/// `fixed_locals` knows takes precedence over the flow state's, which control
/// flow may have widened.
fn read_local(locals: &[Value], fixed_locals: &[Exact], index: u32) -> Value {
    let value = locals.get(index as usize).copied().unwrap_or(Value::OPAQUE);
    match fixed_locals.get(index as usize).copied() {
        None | Some(Exact::Unknown) => value,
        Some(exact) => Value { exact, ..value },
    }
}

/// Writes `value` to a local, ignoring an out-of-range index.
fn set_local(locals: &mut [Value], index: u32, value: Value) {
    if let Some(slot) = locals.get_mut(index as usize) {
        *slot = value;
    }
}

/// Joins two optional states: `Some` only when at least one is `Some`, and the
/// `join` of both when both are present.
fn join_opt(a: Option<State>, b: Option<State>) -> Option<State> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.join(&b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Records a branch's `state` into `acc` at relative `depth`, joining with any
/// branch already targeting that frame. Grows `acc` to cover the depth.
fn accumulate(acc: &mut Vec<Option<State>>, depth: u32, state: &State) {
    let d = depth as usize;
    if acc.len() <= d {
        acc.resize(d + 1, None);
    }
    acc[d] = match acc[d].take() {
        Some(existing) => Some(existing.join(state)),
        None => Some(state.clone()),
    };
}

/// Merges an inner region's outer-frame branch accumulators (already shifted so
/// index 0 is the frame enclosing the inner region) into `outer`, joining
/// per-depth.
fn merge_outer(outer: &mut Vec<Option<State>>, inner: Vec<Option<State>>) {
    if outer.len() < inner.len() {
        outer.resize(inner.len(), None);
    }
    for (slot, contrib) in outer.iter_mut().zip(inner) {
        if let Some(contrib) = contrib {
            *slot = match slot.take() {
                Some(existing) => Some(existing.join(&contrib)),
                None => Some(contrib),
            };
        }
    }
}

/// The top `result_arity` slots of `stack` (the block's result values), padded
/// with opaque values when the stack is shorter than the declared arity (fail
/// closed).
fn result_tail(stack: &[Value], result_arity: usize) -> Vec<Value> {
    if stack.len() >= result_arity {
        stack[stack.len() - result_arity..].to_vec()
    } else {
        let mut v = vec![Value::OPAQUE; result_arity - stack.len()];
        v.extend_from_slice(stack);
        v
    }
}

/// The provenance of `a + b`. Adding two affine forms adds their coefficients,
/// so the rule is entirely about what that does to parity. `add` is commutative,
/// so the rule is symmetric in its operands.
///
/// - `Param + Param` with **disjoint** odd supports: no coefficient can pair up,
///   so every odd one survives and the sum keeps at least one (`a6`/`a13`). The
///   result carries the union of both, and no longer rests on a single
///   parameter — two odd coefficients are what a correlating call site can
///   cancel, which is why `single_odd` clears here.
/// - `Param + Param` with odd supports that **may overlap**: the two odd
///   coefficients may sit on the same parameter, where they sum to an even one.
///   `p + p == 2p`, and thirty-two of those reach `2^32*p == 0`. `NotParam`.
/// - `Param + Scaled` / `Scaled + Param`: odd plus even is odd, whatever the
///   parameters are and however they correlate. The odd support is unchanged and
///   the scaled operand's support joins the total — this is the scaled-index
///   idiom `base + index * elem_size`. `Param`.
/// - `Param + Const` / `Const + Param`: `caller_base + fixed_offset` provably
///   still varies with the caller's pointer (the struct-field / array-element
///   case `a2`/`a5`). The `Param` dependence carries through unchanged.
/// - `Param + NotParam`: **unsound to keep `Param`.** `NotParam` means *not
///   provably parameter-derived*, not *constant*; it may hold `C - p`, and
///   `(C - p) + p == C` is a fixed, caller-independent absolute address. Demote
///   to `NotParam`.
/// - `Scaled + Scaled` / `Scaled + Const`: even plus even stays even. `Scaled`.
/// - `Const + Const`: a constant, folded when both values are modeled.
/// - anything else: `NotParam`.
fn add_prov(a: Prov, b: Prov) -> Prov {
    match (a, b) {
        (Prov::Param(x), Prov::Param(y)) => {
            if x.odd.intersects(y.odd) {
                Prov::NotParam
            } else {
                Prov::Param(Linear {
                    odd: x.odd.union(y.odd),
                    support: x.support.union(y.support),
                    single_odd: false,
                })
            }
        }
        (Prov::Param(l), Prov::Scaled(m)) | (Prov::Scaled(m), Prov::Param(l)) => {
            Prov::Param(Linear {
                support: l.support.union(m),
                ..l
            })
        }
        (Prov::Param(l), Prov::Const(_)) | (Prov::Const(_), Prov::Param(l)) => Prov::Param(l),
        (Prov::Scaled(x), Prov::Scaled(y)) => Prov::Scaled(x.union(y)),
        (Prov::Scaled(m), Prov::Const(_)) | (Prov::Const(_), Prov::Scaled(m)) => Prov::Scaled(m),
        (Prov::Const(x), Prov::Const(y)) => Prov::Const(fold(x, y, i64::wrapping_add)),
        _ => Prov::NotParam,
    }
}

/// The provenance of `a * b`, modeled only where one operand is a constant: a
/// product of two non-constants is not an affine form at all.
///
/// The constant's **parity** decides everything. An odd multiplier is a unit
/// modulo `2^32`/`2^64`, so it preserves the parity of every coefficient and the
/// form stays a bijection in the same parameter. An even one turns every
/// coefficient even — including all the way to zero for `p * 0`, which is why
/// the result may no longer address memory. A constant whose value is not
/// modeled decides nothing, so it fails closed.
///
/// A `Const` operand therefore never simply passes the other operand through: it
/// either folds into the coefficients or, with an even value, demotes the form.
fn mul_prov(a: Prov, b: Prov) -> Prov {
    match (a, b) {
        (Prov::Const(Some(x)), Prov::Const(Some(y))) => Prov::Const(Some(x.wrapping_mul(y))),
        (Prov::Const(_), Prov::Const(_)) => Prov::Const(None),
        (Prov::Param(l), Prov::Const(Some(k))) | (Prov::Const(Some(k)), Prov::Param(l)) => {
            if k % 2 == 0 {
                Prov::Scaled(l.support)
            } else {
                Prov::Param(l)
            }
        }
        // Every coefficient is already even, and even times any compile-time
        // constant stays even, so the value of the multiplier does not matter.
        (Prov::Scaled(m), Prov::Const(_)) | (Prov::Const(_), Prov::Scaled(m)) => Prov::Scaled(m),
        _ => Prov::NotParam,
    }
}

/// The provenance of `value << count` on a `bits`-wide operand.
///
/// A shift by a constant is a multiply by `2^(count mod bits)`, and
/// WebAssembly's modulo is the whole subtlety: a count of 32 on an `i32` shifts
/// by **zero**, leaving the value untouched. Tagging that `Scaled` would assert
/// "every coefficient is even" about a form whose coefficients are unchanged,
/// and a later `Param + Scaled` would then re-promote a cancelling pair. So a
/// count reducing to zero keeps the form exactly as it was, and only a genuine
/// shift produces the even coefficients `Scaled` claims.
///
/// A non-constant count decides nothing about parity and fails closed.
fn shl_prov(value: Prov, count: Prov, bits: u32) -> Prov {
    let Prov::Const(Some(raw)) = count else {
        return Prov::NotParam;
    };
    let shift = (raw as u64) % u64::from(bits);
    if shift == 0 {
        return value;
    }
    match value {
        Prov::Const(Some(v)) => Prov::Const(Some(v.wrapping_shl(shift as u32))),
        Prov::Const(None) => Prov::Const(None),
        Prov::Param(l) => Prov::Scaled(l.support),
        Prov::Scaled(m) => Prov::Scaled(m),
        Prov::NotParam => Prov::NotParam,
    }
}

/// Folds two modeled constants with `op`, yielding an unmodeled constant when
/// either value is itself unmodeled. The fold is 64-bit even for a 32-bit
/// operator; only the low bits are ever read back (a multiplier's parity, a
/// shift count modulo the operand width), and those agree with the narrower
/// result.
fn fold(a: Option<i64>, b: Option<i64>, op: fn(i64, i64) -> i64) -> Option<i64> {
    Some(op(a?, b?))
}

/// The provenance of `b - a` (minuend `b`, subtrahend `a`).
///
/// - `Param - Const`: `caller_base - fixed_offset` provably still varies with the
///   caller's pointer (a struct field below the pointer, `a7`). The `Param` mask
///   carries through unchanged.
/// - `Param - NotParam`: **unsound to keep `Param`**, the exact mirror of the
///   `add` cancellation. `NotParam` means *not provably parameter-derived*, not
///   *constant*; the subtrahend may itself hold `p - C`, and `p - (p - C) == C`
///   is a fixed, caller-independent absolute address. Demote to `NotParam`.
/// - `Param - Param`: may be `b - b == 0`, a caller-independent constant
///   (`n1`/`n6`). `NotParam`.
/// - `Const - Const`: a constant. `Const`.
/// - `Scaled - Const`: negating nothing and shifting by a constant leaves every
///   coefficient even. `Scaled`.
/// - anything else (including `Const - Param`, which negates the caller
///   contribution to `C - p` that a later `add` must not re-promote): `NotParam`.
///
/// `Const - Param` stays `NotParam` even though negation preserves parity and
/// the `add` rule would now catch the `(C - p) + p` cancellation on its own. The
/// looser rule buys no real pattern and would flip `cancel6`'s rejection of a
/// bare `C - p` address, so the conservative classification stands.
fn sub_prov(b: Prov, a: Prov) -> Prov {
    match (b, a) {
        (Prov::Param(l), Prov::Const(_)) => Prov::Param(l),
        (Prov::Scaled(m), Prov::Const(_)) => Prov::Scaled(m),
        (Prov::Const(x), Prov::Const(y)) => Prov::Const(fold(x, y, i64::wrapping_sub)),
        _ => Prov::NotParam,
    }
}

/// Whether `op` is an `add`.
fn is_add(op: &Operator) -> bool {
    use Operator::*;
    matches!(op, I32Add | I64Add | F32Add | F64Add)
}

/// Whether `op` is a `sub`.
fn is_sub(op: &Operator) -> bool {
    use Operator::*;
    matches!(op, I32Sub | I64Sub | F32Sub | F64Sub)
}

/// Whether `op` is a two-operand numeric instruction *other than* add, sub, and
/// the integer multiply and left shift: a divide, remainder, bitwise op, right
/// shift, rotate, float multiply/min/max/copysign, or any comparison. Each can
/// cancel the caller contribution to a caller-independent value, so its result
/// is unconditionally `NotParam`.
///
/// Integer `mul` and `shl` are the exceptions and are handled by their own
/// transfer functions: scaling an affine form by a constant is still an affine
/// form, and the constant's parity says whether it can still address memory.
/// `shr` is not among them — it is not a multiply, and it is exactly how a
/// module would divide a parameter back out. Float `mul` is not among them
/// either, since parity means nothing for a float.
fn is_other_binary(op: &Operator) -> bool {
    use Operator::*;
    matches!(
        op,
        // comparisons
        I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS | I32GeU
            | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS
            | I64GeU | F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge | F64Eq | F64Ne | F64Lt
            | F64Gt | F64Le | F64Ge
        // i32 / i64 divisive, bitwise, right shift, rotate
            | I32DivS | I32DivU | I32RemS | I32RemU | I32And | I32Or | I32Xor
            | I32ShrS | I32ShrU | I32Rotl | I32Rotr | I64DivS | I64DivU | I64RemS
            | I64RemU | I64And | I64Or | I64Xor | I64ShrS | I64ShrU | I64Rotl | I64Rotr
        // float multiplicative / min / max / copysign
            | F32Mul | F32Div | F32Min | F32Max | F32Copysign | F64Mul | F64Div | F64Min | F64Max
            | F64Copysign
    )
}

/// Whether `op` is a single-operand numeric instruction: a unary arithmetic, a
/// test, a conversion, a reinterpret, an extend, or a saturating truncation.
/// Every unary op produces `NotParam`: the tagless lattice cannot distinguish a
/// value-preserving width conversion from a value-destroying op like `eqz`
/// (which yields `0`/`1`), so all unary ops fail closed.
fn is_unary(op: &Operator) -> bool {
    use Operator::*;
    matches!(
        op,
        I32Eqz
            | I64Eqz
            | I32Clz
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
            | I32WrapI64
            | I32TruncF32S
            | I32TruncF32U
            | I32TruncF64S
            | I32TruncF64U
            | I64ExtendI32S
            | I64ExtendI32U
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

#[cfg(test)]
mod differential;
#[cfg(test)]
mod tests;
