//! The two-word lowering of `u128` and `i128`.
//!
//! WebAssembly has no 128-bit value type, so a 128-bit integer is two `i64`
//! values everywhere a value can be: on the operand stack as `[lo, hi]` with
//! `hi` on top, in two consecutive `i64` locals `(lo, hi)`, as two consecutive
//! `i64` parameters `(lo, hi)`, and in memory as 16 little-endian bytes aligned
//! to 8, `lo` at `+0` and `hi` at `+8`. `i128` uses the same bits as `u128`, in
//! two's complement; only the operators that read a sign tell the two apart.
//!
//! Every sequence here reads its operands only once all of them are on the
//! operand stack, and is done with its scratch once it has pushed its result.
//! No other expression is lowered in between — an operand, however deeply it
//! nests sequences, a call or a guard of its own, is finished before the
//! sequence that consumes it starts — so the scratch live ranges of two
//! sequences never overlap, whatever their nesting in the source, and one
//! [`WideScratch`] per function serves every 128-bit site in it. The overflow
//! guards of the 128-bit arithmetic rely on the same argument: a sum's or a
//! difference's guard reads what its sequence left in the scratch before
//! anything else can write it, and a negation's guard spills the result into
//! the scratch itself, as any sequence spills its operands.
//!
//! No sequence here traps or branches: comparisons combine their 0/1 words with
//! `i32.and`/`i32.or`, a carry or a borrow is a 0/1 comparison widened to a
//! word, and a shift picks between its two cross-word candidates with `select`.
//! Where a sum, a difference or a negation can leave its type, a sequence
//! reports it as a 0/1 `i32` on top of the result for the caller to trap on,
//! and a division's tests of its operands report the same way, on top of the
//! operands.
//!
//! Multiplication, division and remainder have no sequence here: they call
//! the routines of [`crate::wide_runtime`].

use wasm_encoder::{Function, Instruction, MemArg, ValType};

use crate::memory::MEMORY_INDEX;

/// The byte offset of the high word of a 128-bit value in memory.
const HIGH_WORD_OFFSET: u64 = 8;

/// The bytes a 128-bit value occupies in memory.
pub(crate) const BYTES: u32 = 16;

/// The alignment of a 128-bit value in memory: that of its widest access.
pub(crate) const ALIGN: u32 = 8;

/// The scratch locals a function's 128-bit sequences write.
///
/// `a_lo`/`a_hi` and `b_lo`/`b_hi` hold the two operands of a binary sequence,
/// or the one value a unary one or a store spills; a sequence may overwrite a
/// word it has no further use for with a word of its result. `address` holds
/// the address a load or a store reads both words through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WideScratch {
    a_lo: u32,
    a_hi: u32,
    b_lo: u32,
    b_hi: u32,
    address: u32,
}

impl WideScratch {
    /// The number of locals the scratch declares — the amount every index after
    /// it shifts by.
    pub(crate) const LOCALS: u32 = 5;

    /// The scratch laid out consecutively from `base`: four `i64` locals, then
    /// one `i32`.
    #[must_use = "constructs the scratch the function's 128-bit sequences write"]
    pub(crate) fn at(base: u32) -> Self {
        WideScratch {
            a_lo: base,
            a_hi: base + 1,
            b_lo: base + 2,
            b_hi: base + 3,
            address: base + 4,
        }
    }

    /// The scratch's local declarations, in the order its indices run.
    #[must_use = "the declarations must be appended to the function's locals vector"]
    pub(crate) fn declarations() -> [(u32, ValType); 2] {
        [(4, ValType::I64), (1, ValType::I32)]
    }
}

/// The memory argument of one of the two words, at `offset` from the address.
fn word_memarg(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 3,
        memory_index: MEMORY_INDEX,
    }
}

/// The two `i64.const` that push the 128-bit two's-complement pattern `bits`,
/// low word first. The one place a 128-bit value is split into its words.
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn const_words(bits: u128) -> [Instruction<'static>; 2] {
    let (lo, hi) = (bits as u64, (bits >> 64) as u64);
    [
        Instruction::I64Const(lo.cast_signed()),
        Instruction::I64Const(hi.cast_signed()),
    ]
}

/// `[] -> [lo, hi]`: pushes the 128-bit two's-complement pattern `bits`.
pub(crate) fn emit_const(func: &mut Function, bits: u128) {
    for word in const_words(bits) {
        func.instruction(&word);
    }
}

/// `[addr] -> [lo, hi]`: the 128-bit value stored at `addr`.
pub(crate) fn emit_load(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalTee(scratch.address));
    func.instruction(&Instruction::I64Load(word_memarg(0)));
    func.instruction(&Instruction::LocalGet(scratch.address));
    func.instruction(&Instruction::I64Load(word_memarg(HIGH_WORD_OFFSET)));
}

/// `[n.lo, n.hi, d.lo, d.hi] -> [n.lo, n.hi, d.lo, d.hi, d == 0]`: whether a
/// division's divisor is zero, as a 0/1 `i32` on top of its operands.
pub(crate) fn emit_zero_divisor_test(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalTee(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Or);
    func.instruction(&Instruction::I64Eqz);
}

/// `[n.lo, n.hi, d.lo, d.hi] -> [n.lo, n.hi, d.lo, d.hi, n == MIN & d == -1]`:
/// whether a signed division is the one whose quotient, `2^127`, leaves
/// `i128`, as a 0/1 `i32` on top of its operands. `n == MIN` is
/// `(n.lo | (n.hi ^ i64::MIN)) == 0`, `d == -1` is `(d.lo & d.hi) == -1`.
pub(crate) fn emit_min_over_minus_one_test(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalTee(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::LocalGet(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::I64Const(i64::MIN));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::I64Or);
    func.instruction(&Instruction::I64Eqz);
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64And);
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::I64Eq);
    func.instruction(&Instruction::I32And);
}

/// `[] -> [lo, hi]`: the 128-bit value stored at `offset` past the address the
/// local `base` holds. Reading the address from a local twice needs no scratch.
pub(crate) fn emit_load_at(func: &mut Function, base: u32, offset: u64) {
    func.instruction(&Instruction::LocalGet(base));
    func.instruction(&Instruction::I64Load(word_memarg(offset)));
    func.instruction(&Instruction::LocalGet(base));
    func.instruction(&Instruction::I64Load(word_memarg(offset + HIGH_WORD_OFFSET)));
}

/// `[addr, lo, hi] -> []`: stores the value at `addr`, low word first.
pub(crate) fn emit_store(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalTee(scratch.address));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::I64Store(word_memarg(0)));
    func.instruction(&Instruction::LocalGet(scratch.address));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Store(word_memarg(HIGH_WORD_OFFSET)));
}

/// `[addr, word] -> []`: stores one word of a value at `addr`, the low word
/// when `high` is false.
///
/// For a site that produces the two words one at a time and can push the same
/// address twice, which needs no scratch: an `@` leaf, whose two draws are
/// independent values.
pub(crate) fn emit_store_word(func: &mut Function, high: bool) {
    let offset = if high { HIGH_WORD_OFFSET } else { 0 };
    func.instruction(&Instruction::I64Store(word_memarg(offset)));
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [a == b]`, or `a != b` when `negate` is set:
/// `((a.lo ^ b.lo) | (a.hi ^ b.hi)) == 0`.
pub(crate) fn emit_equality(func: &mut Function, scratch: WideScratch, negate: bool) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::I64Or);
    if negate {
        func.instruction(&Instruction::I64Const(0));
        func.instruction(&Instruction::I64Ne);
    } else {
        func.instruction(&Instruction::I64Eqz);
    }
}

/// One of the four ordering comparisons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    Lt,
    Le,
    Gt,
    Ge,
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [a <op> b]`.
///
/// The high words decide unless they are equal, compared at the type's
/// signedness; the low words then decide, unsigned at every type, because they
/// hold the value's low 64 bits and carry no sign of their own:
/// `(a.hi <op'> b.hi) | ((a.hi == b.hi) & (a.lo <op> b.lo))`, where `<op'>` is
/// the strict form of `<op>`.
pub(crate) fn emit_ordering(
    func: &mut Function,
    scratch: WideScratch,
    comparison: Comparison,
    signed: bool,
) {
    emit_save_operands(func, scratch);
    emit_saved_ordering(func, scratch, comparison, signed);
}

/// `[a.lo, a.hi, b.lo, b.hi] -> []`: saves both operands of a binary sequence
/// into the four word slots.
fn emit_save_operands(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalSet(scratch.a_lo));
}

/// `[] -> [a <op> b]`, comparing the operands [`emit_save_operands`] saved, as
/// [`emit_ordering`] describes.
fn emit_saved_ordering(
    func: &mut Function,
    scratch: WideScratch,
    comparison: Comparison,
    signed: bool,
) {
    let (high, low) = match (comparison, signed) {
        (Comparison::Lt, true) => (Instruction::I64LtS, Instruction::I64LtU),
        (Comparison::Lt, false) => (Instruction::I64LtU, Instruction::I64LtU),
        (Comparison::Le, true) => (Instruction::I64LtS, Instruction::I64LeU),
        (Comparison::Le, false) => (Instruction::I64LtU, Instruction::I64LeU),
        (Comparison::Gt, true) => (Instruction::I64GtS, Instruction::I64GtU),
        (Comparison::Gt, false) => (Instruction::I64GtU, Instruction::I64GtU),
        (Comparison::Ge, true) => (Instruction::I64GtS, Instruction::I64GeU),
        (Comparison::Ge, false) => (Instruction::I64GtU, Instruction::I64GeU),
    };
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&high);
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Eq);
    func.instruction(&Instruction::LocalGet(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&low);
    func.instruction(&Instruction::I32And);
    func.instruction(&Instruction::I32Or);
}

/// One of the three bitwise binary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bitwise {
    And,
    Or,
    Xor,
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [a <op> b]`, one word at a time.
pub(crate) fn emit_bitwise(func: &mut Function, scratch: WideScratch, bitwise: Bitwise) {
    let instruction = match bitwise {
        Bitwise::And => Instruction::I64And,
        Bitwise::Or => Instruction::I64Or,
        Bitwise::Xor => Instruction::I64Xor,
    };
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&instruction);
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&instruction);
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
}

/// `[lo, hi] -> [!lo, !hi]`, the bitwise complement.
pub(crate) fn emit_complement(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
}

/// `[x] -> [lo, hi]`: the 64-bit value `x` extended to 128 bits, by its sign
/// when `signed` is set and by zeros otherwise.
pub(crate) fn emit_extend(func: &mut Function, scratch: WideScratch, signed: bool) {
    if signed {
        func.instruction(&Instruction::LocalTee(scratch.a_lo));
        func.instruction(&Instruction::LocalGet(scratch.a_lo));
        func.instruction(&Instruction::I64Const(63));
        func.instruction(&Instruction::I64ShrS);
    } else {
        func.instruction(&Instruction::I64Const(0));
    }
}

/// `[lo, hi] -> [lo]`: the low 64 bits, which is every narrower type's
/// truncation of the value before its own re-narrowing.
pub(crate) fn emit_truncate(func: &mut Function) {
    func.instruction(&Instruction::Drop);
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [r.lo, r.hi]`: the sum `r = a + b`, wrapped
/// to 128 bits.
///
/// `r.lo = a.lo + b.lo`, and the carry out of it is `r.lo <u b.lo`, because a
/// word sum that wrapped is below both of its operands;
/// `r.hi = a.hi + b.hi + carry`.
///
/// Leaves `r.lo` in `a_lo`, and `a.hi`, `b.lo` and `b.hi` where they were
/// saved, which is what [`emit_checked_add`] reads.
pub(crate) fn emit_add(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::I64Add);
    func.instruction(&Instruction::LocalTee(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Add);
    func.instruction(&Instruction::LocalGet(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    emit_word_carry(func);
    func.instruction(&Instruction::I64Add);
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [r.lo, r.hi, overflowed]`: [`emit_add`], and
/// whether the sum leaves the type — `u128` when `signed` is clear, `i128`
/// when it is set — as a 0/1 `i32`.
///
/// Unsigned, the sum overflows exactly when it wraps below `a`, which is the
/// two-word comparison `r <u a`: `r.hi <u a.hi`, or `r.hi == a.hi` and the low
/// words carried. The carry is the one [`emit_add`] computed, `r.lo <u b.lo`,
/// since `r.lo <u a.lo` and it are the same fact.
///
/// Signed, the sum overflows exactly when `a` and `b` have one sign and `r`
/// the other, and the sign of a two's-complement value is the top bit of its
/// high word: `((a.hi ^ r.hi) & (b.hi ^ r.hi)) <s 0`.
pub(crate) fn emit_checked_add(func: &mut Function, scratch: WideScratch, signed: bool) {
    emit_add(func, scratch);
    if signed {
        func.instruction(&Instruction::LocalTee(scratch.b_lo));
        func.instruction(&Instruction::LocalGet(scratch.a_hi));
        func.instruction(&Instruction::LocalGet(scratch.b_lo));
        func.instruction(&Instruction::I64Xor);
        func.instruction(&Instruction::LocalGet(scratch.b_hi));
        func.instruction(&Instruction::LocalGet(scratch.b_lo));
        func.instruction(&Instruction::I64Xor);
        func.instruction(&Instruction::I64And);
        emit_is_negative(func);
    } else {
        func.instruction(&Instruction::LocalTee(scratch.b_hi));
        func.instruction(&Instruction::LocalGet(scratch.b_hi));
        func.instruction(&Instruction::LocalGet(scratch.a_hi));
        func.instruction(&Instruction::I64LtU);
        func.instruction(&Instruction::LocalGet(scratch.b_hi));
        func.instruction(&Instruction::LocalGet(scratch.a_hi));
        func.instruction(&Instruction::I64Eq);
        func.instruction(&Instruction::LocalGet(scratch.a_lo));
        func.instruction(&Instruction::LocalGet(scratch.b_lo));
        func.instruction(&Instruction::I64LtU);
        func.instruction(&Instruction::I32And);
        func.instruction(&Instruction::I32Or);
    }
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [r.lo, r.hi]`: the difference `r = a - b`,
/// wrapped to 128 bits.
///
/// `r.lo = a.lo - b.lo`, and the borrow out of it is `a.lo <u b.lo`;
/// `r.hi = a.hi - b.hi - borrow`.
///
/// Leaves both operands in the four word slots, which is what
/// [`emit_checked_sub`] reads.
pub(crate) fn emit_sub(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalTee(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::LocalGet(scratch.a_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::LocalGet(scratch.a_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    emit_word_carry(func);
    func.instruction(&Instruction::I64Sub);
}

/// `[a.lo, a.hi, b.lo, b.hi] -> [r.lo, r.hi, overflowed]`: [`emit_sub`], and
/// whether the difference leaves the type — `u128` when `signed` is clear,
/// `i128` when it is set — as a 0/1 `i32`.
///
/// Unsigned, the difference overflows exactly when `a <u b`, the two-word
/// comparison of the operands [`emit_sub`] left saved. Signed, it overflows
/// exactly when `a` and `b` have different signs and `r` has the sign of `b`:
/// `((a.hi ^ b.hi) & (a.hi ^ r.hi)) <s 0`.
pub(crate) fn emit_checked_sub(func: &mut Function, scratch: WideScratch, signed: bool) {
    emit_sub(func, scratch);
    if signed {
        func.instruction(&Instruction::LocalTee(scratch.a_lo));
        func.instruction(&Instruction::LocalGet(scratch.a_hi));
        func.instruction(&Instruction::LocalGet(scratch.b_hi));
        func.instruction(&Instruction::I64Xor);
        func.instruction(&Instruction::LocalGet(scratch.a_hi));
        func.instruction(&Instruction::LocalGet(scratch.a_lo));
        func.instruction(&Instruction::I64Xor);
        func.instruction(&Instruction::I64And);
        emit_is_negative(func);
    } else {
        emit_saved_ordering(func, scratch, Comparison::Lt, false);
    }
}

/// `[x.lo, x.hi] -> [r.lo, r.hi]`: the negation `r = 0 - x`, wrapped to 128
/// bits: [`emit_sub`] with a left operand of zero, which needs no slot of its
/// own — `r.lo = 0 - x.lo`, `r.hi = 0 - x.hi - (0 <u x.lo)`.
pub(crate) fn emit_negate(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    emit_word_carry(func);
    func.instruction(&Instruction::I64Sub);
}

/// `[x.lo, x.hi] -> [x.lo, x.hi, x == i128::MIN]`, the last a 0/1 `i32`.
///
/// `i128::MIN` is the one value whose negation `i128` cannot hold, and the one
/// value other than zero that negation maps to itself, so asking it of a
/// negation's result asks it of the operand.
pub(crate) fn emit_is_min(func: &mut Function, scratch: WideScratch) {
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalTee(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::LocalGet(scratch.b_lo));
    func.instruction(&Instruction::LocalGet(scratch.b_hi));
    func.instruction(&Instruction::I64Const(i64::MIN));
    func.instruction(&Instruction::I64Xor);
    func.instruction(&Instruction::I64Or);
    func.instruction(&Instruction::I64Eqz);
}

/// One of the three shifts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shift {
    /// `<<`, at either type.
    Left,
    /// `>>` at `u128`: zeros shift in.
    RightLogical,
    /// `>>` at `i128`: copies of the sign bit shift in.
    RightArithmetic,
}

/// `[v.lo, v.hi, c.lo, c.hi] -> [r.lo, r.hi]`: `v` shifted by the count `c`.
///
/// The count is taken modulo 128, as every width takes its count modulo its
/// bit width: `n = c.lo & 127`, the high word of the count ignored. Every
/// instruction below reads `n` either modulo 64 — WebAssembly's own `i64`
/// shifts mask their count so — or through `n & 64`, so the count's low word
/// is used unmasked and only its low seven bits can matter.
///
/// A shift by `n < 64` moves bits within each word and across into the other,
/// and one by `n >= 64` moves the source word whole into the other word, by
/// `n - 64`, which is `n` modulo 64. Both candidates are computed and `select`
/// picks one by `n & 64`, so the sequence does not branch. The bits a
/// small shift moves across the words are shifted in two steps, by one and
/// then by `63 - n`, rather than in one by `64 - n`: a single step of 64 is no
/// shift at all, where `n == 0` needs none of them to cross. `63 - n` is
/// `n ^ 63` modulo 64.
pub(crate) fn emit_shift(func: &mut Function, scratch: WideScratch, shift: Shift) {
    let (lo, hi, count) = (scratch.a_lo, scratch.a_hi, scratch.b_lo);
    // The count's high word never matters; its low word is `n`.
    func.instruction(&Instruction::Drop);
    func.instruction(&Instruction::LocalSet(count));
    func.instruction(&Instruction::LocalSet(hi));
    func.instruction(&Instruction::LocalSet(lo));
    match shift {
        Shift::Left => {
            // r.lo: `lo << n` when small, zero when big.
            func.instruction(&Instruction::LocalGet(lo));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&Instruction::I64Shl);
            func.instruction(&Instruction::I64Const(0));
            emit_shift_is_small(func, count);
            func.instruction(&Instruction::Select);
            // r.hi: `(hi << n) | (lo >>u (64 - n))` when small, `lo << n`
            // when big.
            func.instruction(&Instruction::LocalGet(hi));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&Instruction::I64Shl);
            func.instruction(&Instruction::LocalGet(lo));
            emit_crossing_bits(func, count, &Instruction::I64ShrU);
            func.instruction(&Instruction::I64Or);
            func.instruction(&Instruction::LocalGet(lo));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&Instruction::I64Shl);
            emit_shift_is_small(func, count);
            func.instruction(&Instruction::Select);
        }
        Shift::RightLogical | Shift::RightArithmetic => {
            let shift_hi = if shift == Shift::RightArithmetic {
                Instruction::I64ShrS
            } else {
                Instruction::I64ShrU
            };
            // r.lo: `(lo >>u n) | (hi << (64 - n))` when small, `hi >> n`
            // when big.
            func.instruction(&Instruction::LocalGet(lo));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&Instruction::I64ShrU);
            func.instruction(&Instruction::LocalGet(hi));
            emit_crossing_bits(func, count, &Instruction::I64Shl);
            func.instruction(&Instruction::I64Or);
            func.instruction(&Instruction::LocalGet(hi));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&shift_hi);
            emit_shift_is_small(func, count);
            func.instruction(&Instruction::Select);
            // r.hi: `hi >> n` when small, the fill — zero, or the sign of
            // `hi` repeated — when big.
            func.instruction(&Instruction::LocalGet(hi));
            func.instruction(&Instruction::LocalGet(count));
            func.instruction(&shift_hi);
            if shift == Shift::RightArithmetic {
                func.instruction(&Instruction::LocalGet(hi));
                func.instruction(&Instruction::I64Const(63));
                func.instruction(&Instruction::I64ShrS);
            } else {
                func.instruction(&Instruction::I64Const(0));
            }
            emit_shift_is_small(func, count);
            func.instruction(&Instruction::Select);
        }
    }
}

/// `[w] -> [w <toward> (64 - n)]`: the bits of the word `w` that a shift by
/// `n < 64` moves into the other word, `toward` being the direction they
/// travel, and zero when `n` is zero.
fn emit_crossing_bits(func: &mut Function, count: u32, toward: &Instruction<'static>) {
    func.instruction(&Instruction::I64Const(1));
    func.instruction(toward);
    func.instruction(&Instruction::LocalGet(count));
    func.instruction(&Instruction::I64Const(63));
    func.instruction(&Instruction::I64Xor);
    func.instruction(toward);
}

/// `[] -> [n & 64 == 0]`: whether a shift by the count in `count` stays below
/// 64, as the 0/1 `i32` a `select` keeps its first operand on.
fn emit_shift_is_small(func: &mut Function, count: u32) {
    func.instruction(&Instruction::LocalGet(count));
    func.instruction(&Instruction::I64Const(64));
    func.instruction(&Instruction::I64And);
    func.instruction(&Instruction::I64Eqz);
}

/// `[x, y] -> [x <u y]` as a word: the carry out of a word sum `x` of `y` and
/// something else, or the borrow out of the word difference `x - y`, as the
/// 0 or 1 the next word adds or subtracts.
fn emit_word_carry(func: &mut Function) {
    func.instruction(&Instruction::I64LtU);
    func.instruction(&Instruction::I64ExtendI32U);
}

/// `[w] -> [w <s 0]`: whether the top bit of the word `w` is set, as a 0/1
/// `i32`.
fn emit_is_negative(func: &mut Function) {
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::I64LtS);
}

/// A small interpreter for the instructions the 128-bit sequences and their
/// guards are built from, so this crate's unit tests can compare what a
/// sequence computes against Rust's own `u128` and `i128` without a runtime,
/// under Miri included.
///
/// A sequence is emitted into a function of its own, which the stock
/// validator checks against the stack signature the sequence documents, and
/// is then decoded. Decoding accepts only instructions that can neither trap
/// nor branch, plus the `if`/`unreachable`/`end` of a guard's trap; anything
/// else fails the test that emitted it, naming the instruction.
///
/// A WebAssembly integer has no signedness of its own, so the machine moves
/// words between their signed and unsigned readings as the instruction reading
/// them does; the casts below are those reinterpretations.
#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub(crate) mod machine {
    use super::WideScratch;
    use wasm_encoder::{
        CodeSection, ExportKind, ExportSection, Function, FunctionSection, Module, TypeSection,
        ValType,
    };

    /// One operand-stack or local value.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Value {
        I32(i32),
        I64(i64),
    }

    /// How a run ended: the operand stack it left, bottom first, or a trap.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Outcome {
        Stack(Vec<Value>),
        Trapped,
    }

    impl Outcome {
        /// The 128-bit value the stack's bottom two words hold, low first,
        /// and the 0/1 flag above them if there is one.
        pub(crate) fn wide(&self) -> Option<(u128, Option<bool>)> {
            let Outcome::Stack(stack) = self else {
                return None;
            };
            let (lo, hi) = match stack[..2] {
                [Value::I64(lo), Value::I64(hi)] => (lo, hi),
                ref other => panic!("not two words: {other:?}"),
            };
            let flag = match stack[2..] {
                [] => None,
                [Value::I32(0)] => Some(false),
                [Value::I32(1)] => Some(true),
                ref other => panic!("not a canonical 0/1 flag: {other:?}"),
            };
            Some((u128::from(hi as u64) << 64 | u128::from(lo as u64), flag))
        }
    }

    /// The two `i64` words of `v`, low first.
    pub(crate) fn words(v: u128) -> [i64; 2] {
        [v as u64 as i64, (v >> 64) as u64 as i64]
    }

    #[derive(Clone, Copy, Debug)]
    enum Op {
        LocalGet(u32),
        LocalSet(u32),
        LocalTee(u32),
        I64Const(i64),
        I32Const(i32),
        Binary64(fn(i64, i64) -> i64),
        Compare64(fn(i64, i64) -> bool),
        Binary32(fn(i32, i32) -> i32),
        I64Eqz,
        I64ExtendI32U,
        Select,
        Drop,
        If,
        Unreachable,
        End,
    }

    /// The shift amount WebAssembly's `i64` shifts read: the count modulo 64.
    fn amount(count: i64) -> u32 {
        (count as u64 & 63) as u32
    }

    /// An emitted sequence, decoded.
    pub(crate) struct Sequence {
        ops: Vec<Op>,
        params: usize,
    }

    impl Sequence {
        /// Emits `emit` into a function that pushes its `params` `i64`
        /// parameters, hands the sequence the 128-bit scratch declared right
        /// after them, and returns `results`; validates the module; decodes
        /// the body.
        pub(crate) fn emit(
            params: u32,
            results: &[ValType],
            emit: impl FnOnce(&mut Function, WideScratch),
        ) -> Self {
            let mut types = TypeSection::new();
            types
                .ty()
                .function(vec![ValType::I64; params as usize], results.to_vec());
            let mut functions = FunctionSection::new();
            functions.function(0);
            let mut exports = ExportSection::new();
            exports.export("sequence", ExportKind::Func, 0);
            let mut func = Function::new(WideScratch::declarations());
            for param in 0..params {
                func.instruction(&wasm_encoder::Instruction::LocalGet(param));
            }
            emit(&mut func, WideScratch::at(params));
            func.instruction(&wasm_encoder::Instruction::End);
            let mut code = CodeSection::new();
            code.function(&func);
            let mut module = Module::new();
            module.section(&types);
            module.section(&functions);
            module.section(&exports);
            module.section(&code);
            let wasm = module.finish();
            wasmparser::Validator::new()
                .validate_all(&wasm)
                .unwrap_or_else(|e| panic!("the sequence does not validate at {results:?}: {e}"));
            Self {
                ops: decode(&wasm),
                params: params as usize,
            }
        }

        /// How many `i64` parameters the sequence's function pushes for it.
        pub(crate) fn params(&self) -> usize {
            self.params
        }

        /// How many `if`s the sequence holds: a guard's trap, and nothing
        /// else, is one.
        pub(crate) fn ifs(&self) -> usize {
            self.ops.iter().filter(|op| matches!(op, Op::If)).count()
        }

        /// How many `unreachable`s the sequence holds.
        pub(crate) fn unreachables(&self) -> usize {
            self.ops
                .iter()
                .filter(|op| matches!(op, Op::Unreachable))
                .count()
        }

        /// Runs the sequence on `args` twice, over two different patterns
        /// left in its scratch by whatever ran before it, and returns how it
        /// ended — which must not depend on the pattern, or the sequence read
        /// a scratch word before writing it.
        pub(crate) fn run(&self, args: &[i64]) -> Outcome {
            let first = self.run_over(args, 0x5A5A_5A5A_5A5A_5A5A);
            let second = self.run_over(args, -0x0123_4567_89AB_CDEF);
            assert_eq!(
                first, second,
                "the sequence read its scratch before writing it"
            );
            first
        }

        fn run_over(&self, args: &[i64], stale: i64) -> Outcome {
            assert_eq!(args.len(), self.params, "argument count");
            let mut locals: Vec<Value> = args.iter().map(|&a| Value::I64(a)).collect();
            for (count, ty) in WideScratch::declarations() {
                for _ in 0..count {
                    locals.push(match ty {
                        ValType::I64 => Value::I64(stale),
                        ValType::I32 => Value::I32(stale as i32),
                        other => panic!("the 128-bit scratch declares no {other:?}"),
                    });
                }
            }
            let mut stack: Vec<Value> = Vec::new();
            let mut pc = 0;
            while pc < self.ops.len() {
                match self.ops[pc] {
                    Op::LocalGet(i) => stack.push(locals[i as usize]),
                    Op::LocalSet(i) => locals[i as usize] = pop(&mut stack),
                    Op::LocalTee(i) => locals[i as usize] = *stack.last().expect("a value"),
                    Op::I64Const(v) => stack.push(Value::I64(v)),
                    Op::I32Const(v) => stack.push(Value::I32(v)),
                    Op::Binary64(f) => {
                        let b = pop_i64(&mut stack);
                        let a = pop_i64(&mut stack);
                        stack.push(Value::I64(f(a, b)));
                    }
                    Op::Compare64(f) => {
                        let b = pop_i64(&mut stack);
                        let a = pop_i64(&mut stack);
                        stack.push(Value::I32(i32::from(f(a, b))));
                    }
                    Op::Binary32(f) => {
                        let b = pop_i32(&mut stack);
                        let a = pop_i32(&mut stack);
                        stack.push(Value::I32(f(a, b)));
                    }
                    Op::I64Eqz => {
                        let a = pop_i64(&mut stack);
                        stack.push(Value::I32(i32::from(a == 0)));
                    }
                    Op::I64ExtendI32U => {
                        let a = pop_i32(&mut stack);
                        stack.push(Value::I64(i64::from(a as u32)));
                    }
                    Op::Select => {
                        let condition = pop_i32(&mut stack);
                        let b = pop(&mut stack);
                        let a = pop(&mut stack);
                        stack.push(if condition != 0 { a } else { b });
                    }
                    Op::Drop => {
                        pop(&mut stack);
                    }
                    Op::If => {
                        if pop_i32(&mut stack) == 0 {
                            let mut depth = 1;
                            while depth > 0 {
                                pc += 1;
                                match self.ops[pc] {
                                    Op::If => depth += 1,
                                    Op::End => depth -= 1,
                                    Op::LocalGet(_)
                                    | Op::LocalSet(_)
                                    | Op::LocalTee(_)
                                    | Op::I64Const(_)
                                    | Op::I32Const(_)
                                    | Op::Binary64(_)
                                    | Op::Compare64(_)
                                    | Op::Binary32(_)
                                    | Op::I64Eqz
                                    | Op::I64ExtendI32U
                                    | Op::Select
                                    | Op::Drop
                                    | Op::Unreachable => {}
                                }
                            }
                        }
                    }
                    Op::Unreachable => return Outcome::Trapped,
                    Op::End => {}
                }
                pc += 1;
            }
            Outcome::Stack(stack)
        }
    }

    fn pop(stack: &mut Vec<Value>) -> Value {
        stack
            .pop()
            .expect("the validator saw the stack hold a value here")
    }

    fn pop_i64(stack: &mut Vec<Value>) -> i64 {
        match pop(stack) {
            Value::I64(v) => v,
            Value::I32(v) => panic!("expected an i64, found the i32 {v}"),
        }
    }

    fn pop_i32(stack: &mut Vec<Value>) -> i32 {
        match pop(stack) {
            Value::I32(v) => v,
            Value::I64(v) => panic!("expected an i32, found the i64 {v}"),
        }
    }

    /// The one function body of `wasm`, without its closing `end`.
    fn decode(wasm: &[u8]) -> Vec<Op> {
        use wasmparser::{Operator, Parser, Payload};

        let mut ops = Vec::new();
        for payload in Parser::new(0).parse_all(wasm) {
            let Payload::CodeSectionEntry(body) = payload.expect("the module parses") else {
                continue;
            };
            for op in body.get_operators_reader().expect("a body") {
                let op = match op.expect("an operator") {
                    Operator::LocalGet { local_index } => Op::LocalGet(local_index),
                    Operator::LocalSet { local_index } => Op::LocalSet(local_index),
                    Operator::LocalTee { local_index } => Op::LocalTee(local_index),
                    Operator::I64Const { value } => Op::I64Const(value),
                    Operator::I32Const { value } => Op::I32Const(value),
                    Operator::I64Add => Op::Binary64(i64::wrapping_add),
                    Operator::I64Sub => Op::Binary64(i64::wrapping_sub),
                    Operator::I64And => Op::Binary64(|a, b| a & b),
                    Operator::I64Or => Op::Binary64(|a, b| a | b),
                    Operator::I64Xor => Op::Binary64(|a, b| a ^ b),
                    Operator::I64Shl => Op::Binary64(|a, b| a << amount(b)),
                    Operator::I64ShrS => Op::Binary64(|a, b| a >> amount(b)),
                    Operator::I64ShrU => Op::Binary64(|a, b| ((a as u64) >> amount(b)) as i64),
                    Operator::I64Eq => Op::Compare64(|a, b| a == b),
                    Operator::I64Ne => Op::Compare64(|a, b| a != b),
                    Operator::I64LtS => Op::Compare64(|a, b| a < b),
                    Operator::I64LtU => Op::Compare64(|a, b| (a as u64) < (b as u64)),
                    Operator::I64GtS => Op::Compare64(|a, b| a > b),
                    Operator::I64GtU => Op::Compare64(|a, b| (a as u64) > (b as u64)),
                    Operator::I64LeU => Op::Compare64(|a, b| (a as u64) <= (b as u64)),
                    Operator::I64GeU => Op::Compare64(|a, b| (a as u64) >= (b as u64)),
                    Operator::I32And => Op::Binary32(|a, b| a & b),
                    Operator::I32Or => Op::Binary32(|a, b| a | b),
                    Operator::I64Eqz => Op::I64Eqz,
                    Operator::I64ExtendI32U => Op::I64ExtendI32U,
                    Operator::Select => Op::Select,
                    Operator::Drop => Op::Drop,
                    Operator::If { .. } => Op::If,
                    Operator::Unreachable => Op::Unreachable,
                    Operator::End => Op::End,
                    other => panic!(
                        "`{other:?}` is outside the instructions a 128-bit sequence may use: it can \
                         trap or branch, or no sequence here was expected to need it"
                    ),
                };
                ops.push(op);
            }
        }
        assert!(matches!(ops.pop(), Some(Op::End)), "a body ends with `end`");
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::machine::{Outcome, Sequence, Value, words};
    use super::*;

    #[test]
    fn the_scratch_declares_exactly_the_locals_it_hands_out() {
        let scratch = WideScratch::at(7);
        let declared: u32 = WideScratch::declarations()
            .iter()
            .map(|(count, _)| count)
            .sum();
        assert_eq!(declared, WideScratch::LOCALS);
        assert_eq!(
            [
                scratch.a_lo,
                scratch.a_hi,
                scratch.b_lo,
                scratch.b_hi,
                scratch.address
            ],
            [7, 8, 9, 10, 11]
        );
        assert_eq!(
            WideScratch::declarations(),
            [(4, ValType::I64), (1, ValType::I32)],
            "the four word slots come first, then the address"
        );
    }

    const TWO_WORDS: [ValType; 2] = [ValType::I64, ValType::I64];
    const TWO_WORDS_AND_FLAG: [ValType; 3] = [ValType::I64, ValType::I64, ValType::I32];

    /// The arithmetic sequences, each with the operand count and result
    /// signature its documentation gives it.
    fn sequences() -> Vec<(&'static str, Sequence)> {
        let binary = |results: &[ValType], emit: fn(&mut Function, WideScratch)| {
            Sequence::emit(4, results, emit)
        };
        let unary = |results: &[ValType], emit: fn(&mut Function, WideScratch)| {
            Sequence::emit(2, results, emit)
        };
        vec![
            ("add", binary(&TWO_WORDS, emit_add)),
            ("sub", binary(&TWO_WORDS, emit_sub)),
            (
                "checked add, unsigned",
                binary(&TWO_WORDS_AND_FLAG, |f, s| emit_checked_add(f, s, false)),
            ),
            (
                "checked add, signed",
                binary(&TWO_WORDS_AND_FLAG, |f, s| emit_checked_add(f, s, true)),
            ),
            (
                "checked sub, unsigned",
                binary(&TWO_WORDS_AND_FLAG, |f, s| emit_checked_sub(f, s, false)),
            ),
            (
                "checked sub, signed",
                binary(&TWO_WORDS_AND_FLAG, |f, s| emit_checked_sub(f, s, true)),
            ),
            (
                "shl",
                binary(&TWO_WORDS, |f, s| emit_shift(f, s, Shift::Left)),
            ),
            (
                "shr, logical",
                binary(&TWO_WORDS, |f, s| emit_shift(f, s, Shift::RightLogical)),
            ),
            (
                "shr, arithmetic",
                binary(&TWO_WORDS, |f, s| emit_shift(f, s, Shift::RightArithmetic)),
            ),
            ("negate", unary(&TWO_WORDS, emit_negate)),
            ("is min", unary(&TWO_WORDS_AND_FLAG, emit_is_min)),
        ]
    }

    /// Every sequence validates at the stack signature it documents, and is
    /// made only of instructions that cannot trap or branch: no `if`, no
    /// `unreachable`, and — decoding refuses them — no `br`, no division and
    /// no remainder. A guard's trap is the guard's, emitted after these.
    #[test]
    fn every_arithmetic_sequence_validates_at_its_arity_and_neither_branches_nor_traps() {
        let sequences = sequences();
        assert_eq!(sequences.len(), 11);
        for (name, sequence) in sequences {
            assert_eq!(sequence.ifs(), 0, "{name}");
            assert_eq!(sequence.unreachables(), 0, "{name}");
        }
    }

    /// The patterns every sequence is measured on: 0, 1, 2^32±1, 2^63±1,
    /// 2^64±1, 2^127±1, the maxima and minima of both types, -1, and each
    /// word all ones over the other zero.
    fn edges() -> Vec<u128> {
        let mut values = vec![0u128, 1, 2, u128::MAX, u128::MAX - 1];
        for k in [32, 63, 64, 127] {
            let p = 1u128 << k;
            values.extend([p - 1, p, p + 1]);
        }
        values.extend([u128::from(u64::MAX) << 64, 5 << 64 | u128::from(u64::MAX)]);
        values
    }

    /// What each binary sequence must leave for `(a, b)`: the result's bits
    /// and, for a checked one, whether the operation left the type. The casts
    /// read one 128-bit pattern at both signednesses.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss
    )]
    fn binary_oracle(name: &str, a: u128, b: u128) -> (u128, Option<bool>) {
        let (sa, sb) = (a as i128, b as i128);
        let n = (b as u64 & 127) as u32;
        match name {
            "add" => (a.wrapping_add(b), None),
            "sub" => (a.wrapping_sub(b), None),
            "checked add, unsigned" => (a.wrapping_add(b), Some(a.checked_add(b).is_none())),
            "checked add, signed" => (a.wrapping_add(b), Some(sa.checked_add(sb).is_none())),
            "checked sub, unsigned" => (a.wrapping_sub(b), Some(a.checked_sub(b).is_none())),
            "checked sub, signed" => (a.wrapping_sub(b), Some(sa.checked_sub(sb).is_none())),
            "shl" => (a << n, None),
            "shr, logical" => (a >> n, None),
            "shr, arithmetic" => ((sa >> n) as u128, None),
            other => panic!("no oracle for {other}"),
        }
    }

    /// What each unary sequence must leave for `a`.
    fn unary_oracle(name: &str, a: u128) -> (u128, Option<bool>) {
        match name {
            "negate" => (a.wrapping_neg(), None),
            "is min" => (a, Some(a == 1 << 127)),
            other => panic!("no oracle for {other}"),
        }
    }

    /// Runs every sequence on `(a, b)` and compares it with its oracle.
    fn check_pair(sequences: &[(&'static str, Sequence)], a: u128, b: u128) {
        for (name, sequence) in sequences {
            let [a_lo, a_hi] = words(a);
            let (outcome, want) = if sequence.params() == 2 {
                (sequence.run(&[a_lo, a_hi]), unary_oracle(name, a))
            } else {
                let [b_lo, b_hi] = words(b);
                (
                    sequence.run(&[a_lo, a_hi, b_lo, b_hi]),
                    binary_oracle(name, a, b),
                )
            };
            assert_eq!(outcome.wide(), Some(want), "{name} on {a:#x}, {b:#x}");
        }
    }

    /// A handful of vectors named for what they reach — a carry out of the
    /// low word, a borrow into the high word, a shift across the boundary —
    /// small enough to run under Miri.
    #[test]
    fn the_sequences_carry_borrow_and_cross_the_word_boundary() {
        let sequences = sequences();
        let low = u128::from(u64::MAX);
        for (a, b) in [
            (low, 1),
            (1 << 64, 1),
            (u128::MAX, 1),
            (1 << 127, 1 << 127),
            ((1 << 127) - 1, 1),
            (1 << 127, 64),
            (0x8000_0000_0000_0001_8000_0000_0000_0001, 63),
            (0x8000_0000_0000_0001_8000_0000_0000_0001, 65),
            (5 << 64 | 1, 5 << 64 | 2),
            (1, 1 << 64 | 3),
        ] {
            check_pair(&sequences, a, b);
            check_pair(&sequences, b, a);
        }
        let negate = Sequence::emit(2, &TWO_WORDS, emit_negate);
        let [lo, hi] = words(1 << 64);
        assert_eq!(
            negate.run(&[lo, hi]),
            Outcome::Stack(vec![
                Value::I64(0),
                Value::I64(-1),
            ])
        );
    }

    /// Every sequence against Rust over the edge cross product, a
    /// pseudo-random stream, and every shift count that matters.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn every_sequence_computes_what_rust_computes() {
        let sequences = sequences();
        let edges = edges();
        let mut counts: Vec<u128> =
            vec![0, 1, 31, 32, 63, 64, 65, 100, 127, 128, 129, 255, 1 << 64];
        counts.extend([1 << 64 | 63, 7 << 100 | 64, u128::MAX]);
        for &a in &edges {
            for &b in edges.iter().chain(&counts) {
                check_pair(&sequences, a, b);
            }
        }
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..500 {
            let a = u128::from(next()) << 64 | u128::from(next());
            let b = u128::from(next()) << 64 | u128::from(next());
            check_pair(&sequences, a, b);
            check_pair(&sequences, a, b & 255);
        }
    }
}
