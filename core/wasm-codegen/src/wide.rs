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
//! operand stack, and is done with its scratch before it pushes its result. No
//! other expression is lowered in between, so the scratch live ranges of two
//! sequences never overlap, whatever their nesting in the source, and one
//! [`WideScratch`] per function serves every 128-bit site in it.
//!
//! No sequence here traps or branches: comparisons combine their 0/1 words with
//! `i32.and`/`i32.or`.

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
/// or the one value a unary one or a store spills; `address` holds the address
/// a load or a store reads both words through.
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
    func.instruction(&Instruction::LocalSet(scratch.b_hi));
    func.instruction(&Instruction::LocalSet(scratch.b_lo));
    func.instruction(&Instruction::LocalSet(scratch.a_hi));
    func.instruction(&Instruction::LocalSet(scratch.a_lo));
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

#[cfg(test)]
mod tests {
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
}
