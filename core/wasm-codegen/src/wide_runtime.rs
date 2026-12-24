//! The routines code generation synthesizes for the 128-bit operators that
//! have no short inline sequence: `*`, `/` and `%` on `u128` and `i128`.
//!
//! Each [`WideRoutine`] is an ordinary WebAssembly function with a fixed name,
//! a fixed type and a fixed body. A module carries one only when one of its
//! bodies applies the operator the routine implements, after every function
//! derived from the source, in the order [`WideRoutine::ALL`] lists them; a
//! module that applies none of these operators is exactly what it was before
//! the routines existed.
//!
//! A routine takes its two 128-bit operands as four `i64` parameters `(a.lo,
//! a.hi, b.lo, b.hi)`, followed by an `i32` address into the caller's frame,
//! and stores its result there in the 128-bit memory layout of
//! [`crate::wide`]: a multiplication stores the wrapped product at `+0` and
//! returns `1` when the exact product does not fit the type, `0` when it does;
//! a division stores the quotient at `+0` and the remainder at `+16`.
//!
//! The bodies are deliberately plain, because they are a contract a proof
//! reads as well as code a machine runs:
//!
//! - they use their own locals only — no shadow-stack frame, no global, no call
//!   — so their bytes are the same in every module that carries them;
//! - no operand values make one trap, given an `out` address with 16 writable
//!   bytes for a product and 32 for a quotient and its remainder, which every
//!   call site provides from its own frame: none contains `unreachable`, and
//!   every `i64.div_u` and `i64.rem_u` runs only behind a test that the
//!   divisor's low word is not zero. The operator's own traps (a zero divisor,
//!   `i128::MIN / -1`, an overflowing checked product) are the call site's,
//!   made before or after the call;
//! - every one terminates: the only loop, which every non-zero divisor below
//!   2^64 skips, runs exactly 64 times when it runs. A zero divisor the call
//!   site did not exclude yields an unspecified result, not a hang.
//!
//! The signed routines compute on magnitudes and restore the signs afterwards
//! rather than calling their unsigned counterparts, which keeps every body free
//! of a function index and so independent of the module it lands in.
//!
//! Multiplication builds the 64×64→128-bit product of two words from four
//! 32×32→64-bit partial products. Division by a divisor that fits one word is
//! long division: the dividend's high word first, then its low word whole or in
//! two 32-bit digits, each step a 64-bit division. Division by a two-word
//! divisor is the restoring shift–subtract algorithm over the low 64 bits of
//! the dividend, chosen over a faster long division for the simplicity of its
//! invariant.

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, ExprId, NodeId};
use inference_ast::nodes::{Expr, OperatorKind};
use inference_type_checker::type_info::{NumberType, TypeInfoKind};
use inference_type_checker::typed_context::TypedContext;
use wasm_encoder::{BlockType, Function, Instruction, MemArg, ValType};

use crate::memory::MEMORY_INDEX;

/// The prefix of every name a routine carries in the `name` section. A
/// function of the program may not be named with it, so a routine can never
/// share its name with one.
pub(crate) const RESERVED_PREFIX: &str = "__inf_";

/// One synthesized 128-bit routine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WideRoutine {
    /// `u128 * u128`.
    MulU,
    /// `i128 * i128`.
    MulS,
    /// `u128 / u128` and `u128 % u128`.
    DivModU,
    /// `i128 / i128` and `i128 % i128`.
    DivModS,
}

impl WideRoutine {
    /// Every routine, in the order a module that needs several carries them.
    pub(crate) const ALL: [WideRoutine; 4] = [
        WideRoutine::MulU,
        WideRoutine::MulS,
        WideRoutine::DivModU,
        WideRoutine::DivModS,
    ];

    /// The routine that implements `op` on a 128-bit integer of the given
    /// signedness, or `None` for an operator that has an inline sequence.
    #[must_use = "the routine is the answer; this emits nothing"]
    pub(crate) fn for_operator(op: &OperatorKind, signed: bool) -> Option<Self> {
        match (op, signed) {
            (OperatorKind::Mul, false) => Some(WideRoutine::MulU),
            (OperatorKind::Mul, true) => Some(WideRoutine::MulS),
            (OperatorKind::Div | OperatorKind::Mod, false) => Some(WideRoutine::DivModU),
            (OperatorKind::Div | OperatorKind::Mod, true) => Some(WideRoutine::DivModS),
            (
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
                | OperatorKind::Shr,
                _,
            ) => None,
        }
    }

    /// The routine the binary expression `expr_id` calls, if it is one: a
    /// `*`, `/` or `%` with a 128-bit operand, the condition under which
    /// lowering dispatches a binary operator to its two-word path.
    #[must_use = "the routine is the answer; this emits nothing"]
    pub(crate) fn called_by(
        arena: &AstArena,
        ctx: &TypedContext,
        expr_id: ExprId,
    ) -> Option<Self> {
        let Expr::Binary { left, right, op } = &arena[expr_id].kind else {
            return None;
        };
        let number = [*left, *right].into_iter().find_map(|operand| {
            match ctx.get_node_typeinfo(NodeId::Expr(operand))?.kind {
                TypeInfoKind::Number(number @ (NumberType::U128 | NumberType::I128)) => {
                    Some(number)
                }
                _ => None,
            }
        })?;
        Self::for_operator(op, number.is_signed())
    }

    /// The bytes of the caller's frame the routine writes through its address
    /// parameter: one 128-bit value for a product, two for a quotient and its
    /// remainder.
    #[must_use = "the size decides the caller's staging region"]
    pub(crate) fn result_bytes(self) -> u32 {
        match self {
            WideRoutine::MulU | WideRoutine::MulS => crate::wide::BYTES,
            WideRoutine::DivModU | WideRoutine::DivModS => 2 * crate::wide::BYTES,
        }
    }

    /// The routine's name in the `name` section.
    #[must_use = "the name is what the `name` section records"]
    pub(crate) fn name(self) -> &'static str {
        match self {
            WideRoutine::MulU => "__inf_mul128_u",
            WideRoutine::MulS => "__inf_mul128_s",
            WideRoutine::DivModU => "__inf_divmod128_u",
            WideRoutine::DivModS => "__inf_divmod128_s",
        }
    }

    /// The routine's parameters, the same for all four: the two operands'
    /// words, then the address of the result.
    #[must_use = "the parameters are half of the routine's type"]
    pub(crate) fn params() -> Vec<ValType> {
        vec![
            ValType::I64,
            ValType::I64,
            ValType::I64,
            ValType::I64,
            ValType::I32,
        ]
    }

    /// The routine's results: a product's overflow flag, or nothing.
    #[must_use = "the results are half of the routine's type"]
    pub(crate) fn results(self) -> Vec<ValType> {
        match self {
            WideRoutine::MulU | WideRoutine::MulS => vec![ValType::I32],
            WideRoutine::DivModU | WideRoutine::DivModS => Vec::new(),
        }
    }

    /// The routine's body.
    #[must_use = "the body must be appended to the module's code"]
    pub(crate) fn body(self) -> Function {
        match self {
            WideRoutine::MulU => mul_body(false),
            WideRoutine::MulS => mul_body(true),
            WideRoutine::DivModU => divmod_body(false),
            WideRoutine::DivModS => divmod_body(true),
        }
    }

    /// The routine's position in [`Self::ALL`].
    fn ordinal(self) -> usize {
        self as usize
    }
}

/// The routines a module carries and, once they are placed, their function
/// indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WideRoutines {
    demanded: [bool; 4],
    first_index: Option<u32>,
}

impl WideRoutines {
    /// The routines the bodies of every function the module emits call.
    ///
    /// Asks every expression of every body the question lowering asks of it,
    /// [`WideRoutine::called_by`], so a body can reach no routine this did not
    /// demand.
    #[must_use = "the demand decides which routines the module carries"]
    pub(crate) fn demanded_by(ctx: &TypedContext, bodies: impl Iterator<Item = BlockId>) -> Self {
        let arena = ctx.arena();
        let mut routines = WideRoutines::default();
        for body in bodies {
            crate::compiler::Compiler::visit_body_expressions(arena, body, &mut |arena, expr_id| {
                if let Some(routine) = WideRoutine::called_by(arena, ctx, expr_id) {
                    routines.demanded[routine.ordinal()] = true;
                }
            });
        }
        routines
    }

    /// The demanded routines, in the order the module carries them.
    pub(crate) fn iter(self) -> impl Iterator<Item = WideRoutine> {
        WideRoutine::ALL
            .into_iter()
            .filter(move |routine| self.demanded[routine.ordinal()])
    }

    /// The number of demanded routines.
    #[must_use = "the count is the number of indices the routines occupy"]
    pub(crate) fn count(self) -> u32 {
        // At most four.
        #[allow(clippy::cast_possible_truncation)]
        let count = self.iter().count() as u32;
        count
    }

    /// Places the demanded routines at consecutive function indices from
    /// `first_index`, in the order [`Self::iter`] yields them.
    pub(crate) fn place_at(&mut self, first_index: u32) {
        self.first_index = Some(first_index);
    }

    /// The function index of `routine`.
    ///
    /// # Panics
    ///
    /// When `routine` was not demanded or the routines are not placed yet,
    /// which means the demand scan missed a site lowering reached.
    #[must_use = "the index is the call's target"]
    pub(crate) fn index(self, routine: WideRoutine) -> u32 {
        let first_index = self
            .first_index
            .expect("the routines are placed before any body is compiled");
        let position = self
            .iter()
            .position(|demanded| demanded == routine)
            .unwrap_or_else(|| {
                panic!(
                    "`{}` is called but was not demanded: the demand scan asks every body the \
                     question lowering asks",
                    routine.name()
                )
            });
        // At most three.
        #[allow(clippy::cast_possible_truncation)]
        let position = position as u32;
        first_index + position
    }
}

/// The parameters every routine shares, by local index.
const A_LO: u32 = 0;
const A_HI: u32 = 1;
const B_LO: u32 = 2;
const B_HI: u32 = 3;
const OUT: u32 = 4;

/// The 32-bit mask of a word's low half.
const LOW_HALF: i64 = 0xFFFF_FFFF;

/// The locals of a multiplication routine, after its parameters.
mod mul_locals {
    /// The high word of the product.
    pub(super) const P_HI: u32 = 5;
    /// Two partial products of [`super::emit_mul_high`].
    pub(super) const T1: u32 = 6;
    pub(super) const T2: u32 = 7;
    /// The low word of a cross term, and later the low word of the product.
    pub(super) const CROSS: u32 = 8;
    /// Whether the product overflowed.
    pub(super) const FLAG: u32 = 9;
    /// Whether the signed product is negative.
    pub(super) const NEGATIVE: u32 = 10;
}

/// `__inf_mul128_u` (`signed` false) or `__inf_mul128_s`.
///
/// The unsigned product of `a = a.hi·2^64 + a.lo` and `b` is
/// `a.lo·b.lo + 2^64·(a.lo·b.hi + a.hi·b.lo) + 2^128·a.hi·b.hi`. Modulo 2^128
/// its low word is the low word of `a.lo·b.lo` and its high word the sum of the
/// high word of `a.lo·b.lo` and the low words of the two cross terms. It fits
/// 128 bits exactly when `a.hi·b.hi` is zero, both cross terms fit one word,
/// and that sum carries out of none of its two additions.
///
/// The signed routine runs the same computation on the operands' magnitudes —
/// `|i128::MIN|` is `2^127`, exact as an unsigned value — and negates the
/// product when the operands' signs differ; the wrapped result is the wrapped
/// signed product either way. The product then fits `i128` when the magnitude
/// product fits 128 bits and is below `2^127`, or is exactly `2^127` and
/// negative: `i128::MIN` itself.
fn mul_body(signed: bool) -> Function {
    use mul_locals::{CROSS, FLAG, NEGATIVE, P_HI};
    let i32_locals = if signed { 2 } else { 1 };
    let mut func = Function::new([(4, ValType::I64), (i32_locals, ValType::I32)]);
    let f = &mut func;

    if signed {
        // negative = (a.hi ^ b.hi) <s 0, then both operands become magnitudes.
        f.instruction(&Instruction::LocalGet(A_HI));
        f.instruction(&Instruction::LocalGet(B_HI));
        f.instruction(&Instruction::I64Xor);
        emit_is_negative(f);
        f.instruction(&Instruction::LocalSet(NEGATIVE));
        emit_magnitude(f, A_LO, A_HI);
        emit_magnitude(f, B_LO, B_HI);
    }

    // flag = a.hi != 0 & b.hi != 0
    emit_is_nonzero(f, A_HI);
    emit_is_nonzero(f, B_HI);
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::LocalSet(FLAG));
    // p.hi = high word of a.lo·b.lo
    emit_mul_high(f, A_LO, B_LO);
    f.instruction(&Instruction::LocalSet(P_HI));
    emit_add_cross_term(f, A_LO, B_HI);
    emit_add_cross_term(f, A_HI, B_LO);
    // p.lo = a.lo·b.lo
    f.instruction(&Instruction::LocalGet(A_LO));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::LocalSet(CROSS));

    if signed {
        // flag |= p.hi <s 0 & !(negative & p == 2^127)
        f.instruction(&Instruction::LocalGet(P_HI));
        emit_is_negative(f);
        f.instruction(&Instruction::LocalGet(NEGATIVE));
        f.instruction(&Instruction::LocalGet(CROSS));
        f.instruction(&Instruction::LocalGet(P_HI));
        f.instruction(&Instruction::I64Const(i64::MIN));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64Or);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::LocalGet(FLAG));
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::LocalSet(FLAG));
        f.instruction(&Instruction::LocalGet(NEGATIVE));
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_negate(f, CROSS, P_HI);
        f.instruction(&Instruction::End);
    }

    emit_store(f, 0, CROSS);
    emit_store(f, 8, P_HI);
    f.instruction(&Instruction::LocalGet(FLAG));
    f.instruction(&Instruction::End);
    func
}

/// Adds the cross term `x·y` into the product's high word: its low word into
/// `p.hi`, recording a carry out of the addition, and its high word, which
/// lands at 2^128 and beyond, into the overflow flag.
fn emit_add_cross_term(f: &mut Function, x: u32, y: u32) {
    use mul_locals::{CROSS, FLAG, P_HI};
    // flag |= high word of x·y != 0
    emit_mul_high(f, x, y);
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::I64Ne);
    f.instruction(&Instruction::LocalGet(FLAG));
    f.instruction(&Instruction::I32Or);
    f.instruction(&Instruction::LocalSet(FLAG));
    // p.hi += x·y mod 2^64; flag |= the sum is below the addend
    f.instruction(&Instruction::LocalGet(P_HI));
    f.instruction(&Instruction::LocalGet(x));
    f.instruction(&Instruction::LocalGet(y));
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::LocalTee(CROSS));
    f.instruction(&Instruction::I64Add);
    f.instruction(&Instruction::LocalTee(P_HI));
    f.instruction(&Instruction::LocalGet(CROSS));
    f.instruction(&Instruction::I64LtU);
    f.instruction(&Instruction::LocalGet(FLAG));
    f.instruction(&Instruction::I32Or);
    f.instruction(&Instruction::LocalSet(FLAG));
}

/// `[] -> [hi]`: the high word of the 128-bit product of the words in the
/// locals `x` and `y`.
///
/// With `x = x1·2^32 + x0` and `y` alike, the product is
/// `x1·y1·2^64 + (x0·y1 + x1·y0)·2^32 + x0·y0`, every partial product fitting
/// one word. The middle column `(x0·y0 >> 32) + low(x0·y1) + low(x1·y0)` is
/// below `3·2^32` and cannot overflow; its high half carries into the high
/// word with the high halves of the two middle products.
fn emit_mul_high(f: &mut Function, x: u32, y: u32) {
    use mul_locals::{T1, T2};
    // t1 = x0·y1, t2 = x1·y0
    emit_low_half(f, x);
    emit_high_half(f, y);
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::LocalSet(T1));
    emit_high_half(f, x);
    emit_low_half(f, y);
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::LocalSet(T2));
    // x1·y1 + (t1 >> 32) + (t2 >> 32)
    emit_high_half(f, x);
    emit_high_half(f, y);
    f.instruction(&Instruction::I64Mul);
    emit_high_half(f, T1);
    f.instruction(&Instruction::I64Add);
    emit_high_half(f, T2);
    f.instruction(&Instruction::I64Add);
    // + ((x0·y0 >> 32) + low(t1) + low(t2)) >> 32
    emit_low_half(f, x);
    emit_low_half(f, y);
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::I64Const(32));
    f.instruction(&Instruction::I64ShrU);
    emit_low_half(f, T1);
    f.instruction(&Instruction::I64Add);
    emit_low_half(f, T2);
    f.instruction(&Instruction::I64Add);
    f.instruction(&Instruction::I64Const(32));
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I64Add);
}

/// `[] -> [w & 0xFFFF_FFFF]` for the word in the local `w`.
fn emit_low_half(f: &mut Function, w: u32) {
    f.instruction(&Instruction::LocalGet(w));
    f.instruction(&Instruction::I64Const(LOW_HALF));
    f.instruction(&Instruction::I64And);
}

/// `[] -> [w >>u 32]` for the word in the local `w`.
fn emit_high_half(f: &mut Function, w: u32) {
    f.instruction(&Instruction::LocalGet(w));
    f.instruction(&Instruction::I64Const(32));
    f.instruction(&Instruction::I64ShrU);
}

/// The locals of a division routine, after its parameters. The dividend's
/// parameters `(a.lo, a.hi)` turn into the quotient as the division runs.
mod divmod_locals {
    /// The partial remainder.
    pub(super) const R_LO: u32 = 5;
    pub(super) const R_HI: u32 = 6;
    /// The iterations left.
    pub(super) const COUNT: u32 = 7;
    /// The left shift that sets the divisor's top bit.
    pub(super) const SHIFT: u32 = 8;
    /// The high and low halves of the shifted divisor.
    pub(super) const V1: u32 = 9;
    pub(super) const V0: u32 = 10;
    /// The estimate of a quotient digit.
    pub(super) const DIGIT: u32 = 11;
    /// Whether the estimate is too large, 0 or 1.
    pub(super) const EXCESS: u32 = 12;
    /// Whether the quotient, and whether the remainder, are negative.
    pub(super) const QUOTIENT_NEGATIVE: u32 = 13;
    pub(super) const REMAINDER_NEGATIVE: u32 = 14;
}

/// `__inf_divmod128_u` (`signed` false) or `__inf_divmod128_s`.
///
/// The signed routine divides the magnitudes and gives the quotient the sign
/// the operands' signs disagree on and the remainder the dividend's sign — the
/// truncating division Rust's `/` and `%` perform. `i128::MIN % -1` is
/// therefore `0`, and `i128::MIN / -1` the wrapped `i128::MIN`, which the call
/// site has already trapped on.
fn divmod_body(signed: bool) -> Function {
    use divmod_locals::{QUOTIENT_NEGATIVE, R_HI, R_LO, REMAINDER_NEGATIVE};
    let mut locals = vec![(2, ValType::I64), (1, ValType::I32), (5, ValType::I64)];
    if signed {
        locals.push((2, ValType::I32));
    }
    let mut func = Function::new(locals);
    let f = &mut func;

    if signed {
        f.instruction(&Instruction::LocalGet(A_HI));
        emit_is_negative(f);
        f.instruction(&Instruction::LocalSet(REMAINDER_NEGATIVE));
        f.instruction(&Instruction::LocalGet(A_HI));
        f.instruction(&Instruction::LocalGet(B_HI));
        f.instruction(&Instruction::I64Xor);
        emit_is_negative(f);
        f.instruction(&Instruction::LocalSet(QUOTIENT_NEGATIVE));
        emit_magnitude(f, A_LO, A_HI);
        emit_magnitude(f, B_LO, B_HI);
    }

    emit_unsigned_divmod(f);

    if signed {
        f.instruction(&Instruction::LocalGet(QUOTIENT_NEGATIVE));
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_negate(f, A_LO, A_HI);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::LocalGet(REMAINDER_NEGATIVE));
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_negate(f, R_LO, R_HI);
        f.instruction(&Instruction::End);
    }

    emit_store(f, 0, A_LO);
    emit_store(f, 8, A_HI);
    emit_store(f, 16, R_LO);
    emit_store(f, 24, R_HI);
    f.instruction(&Instruction::End);
    func
}

/// Divides the dividend `(a.lo, a.hi)` by the divisor `(b.lo, b.hi)`, leaving
/// the quotient in `(a.lo, a.hi)` and the remainder in `(r.lo, r.hi)`, which
/// start at zero as every local does.
///
/// A non-zero divisor that fits one word divides the dividend's high word
/// first, which gives the quotient's high word and a partial remainder `r`
/// below the divisor. The quotient's low word is then that of `r·2^64 + a.lo`,
/// by the cheapest of three ways that applies: one 64-bit division when `r` is
/// zero, [`emit_short_division`] when the divisor is below 2^32, and
/// [`emit_normalized_division`] for every other. Any other divisor, a zero one
/// included, takes [`emit_restoring_division`].
fn emit_unsigned_divmod(f: &mut Function) {
    use divmod_locals::R_LO;
    // b.hi == 0 & b.lo != 0
    f.instruction(&Instruction::LocalGet(B_HI));
    f.instruction(&Instruction::I64Eqz);
    emit_is_nonzero(f, B_LO);
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::If(BlockType::Empty));
    // r = a.hi % b.lo; a.hi = a.hi / b.lo
    emit_divide_word(f, A_HI);
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::I64Eqz);
    f.instruction(&Instruction::If(BlockType::Empty));
    // r = a.lo % b.lo; a.lo = a.lo / b.lo
    emit_divide_word(f, A_LO);
    f.instruction(&Instruction::Else);
    // b.lo < 2^32
    emit_high_half(f, B_LO);
    f.instruction(&Instruction::I64Eqz);
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_short_division(f);
    f.instruction(&Instruction::Else);
    emit_normalized_division(f);
    f.instruction(&Instruction::End);
    f.instruction(&Instruction::End);
    f.instruction(&Instruction::Else);
    emit_restoring_division(f);
    f.instruction(&Instruction::End);
}

/// `r.lo = w % b.lo`, then `w = w / b.lo`, for the word in the local `w`. The
/// divisor must not be zero.
fn emit_divide_word(f: &mut Function, w: u32) {
    use divmod_locals::R_LO;
    f.instruction(&Instruction::LocalGet(w));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64RemU);
    f.instruction(&Instruction::LocalSet(R_LO));
    f.instruction(&Instruction::LocalGet(w));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64DivU);
    f.instruction(&Instruction::LocalSet(w));
}

/// Divides `r.lo·2^64 + a.lo` by `b.lo`, where `r.lo < b.lo < 2^32`, leaving
/// the quotient in `a.lo` and the remainder in `r.lo`.
///
/// Two equal steps, one per 32-bit digit of `a.lo`, most significant first.
/// Each brings the next digit down to the partial remainder, which then stays
/// below `b.lo·2^32` and fits one word, and divides that word. `a.lo` holds the
/// dividend's digits and the quotient's at once, a digit leaving at the top as
/// one enters at the bottom.
fn emit_short_division(f: &mut Function) {
    use divmod_locals::R_LO;
    for _ in 0..2 {
        // r = r·2^32 + (a.lo >> 32)
        emit_bring_down_digit(f);
        f.instruction(&Instruction::LocalSet(R_LO));
        // a.lo = (a.lo << 32) + r / b.lo
        f.instruction(&Instruction::LocalGet(A_LO));
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::LocalGet(R_LO));
        f.instruction(&Instruction::LocalGet(B_LO));
        f.instruction(&Instruction::I64DivU);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::LocalSet(A_LO));
        // r = r % b.lo
        f.instruction(&Instruction::LocalGet(R_LO));
        f.instruction(&Instruction::LocalGet(B_LO));
        f.instruction(&Instruction::I64RemU);
        f.instruction(&Instruction::LocalSet(R_LO));
    }
}

/// Divides `r.lo·2^64 + a.lo` by `b.lo`, where `r.lo < b.lo`, leaving the
/// quotient in `a.lo` and the remainder in `r.lo`. `b.lo` must not be zero; it
/// ends shifted.
///
/// Shifting the divisor and the dividend left by the same amount leaves the
/// quotient alone and scales the remainder, and gives a divisor
/// `v = v1·2^32 + v0` with its top bit set. The two digits of the quotient then
/// come from two equal steps, laid out in `a.lo` as [`emit_short_division`]
/// lays them out. With `d` the next digit of the dividend and `u = r·2^32 + d`
/// the number to divide, which is below `v·2^32`, a step
///
/// - estimates the digit as `q = r / v1`, leaving `r = r % v1`, so that
///   `u = q·v1·2^32 + r·2^32 + d`. `v1 >= 2^31` bounds the excess: `q` is never
///   below the digit and at most two above it;
/// - corrects it twice. `q` is too large exactly when `q·v > u`, that is when
///   `q·v0 > r·2^32 + d`; then `q` goes down by one and `r` up by `v1`, which
///   keeps the equation. `q·v0` fits one word, since `q <= 2^32 + 1`. Once `r`
///   reaches 2^32 the right side does not, so `q` is right already and the
///   comparison, which would read a wrapped right side, is masked off;
/// - leaves the remainder `u - q·v = r·2^32 + d - q·v0`, below `v`, computed
///   modulo 2^64.
///
/// The bits a shift by `s` moves from `a.lo` into `r` are `a.lo >> (64 - s)`,
/// written `(a.lo >> 1) >> (63 - s)` because WebAssembly takes a shift count
/// modulo 64 and `s` may be zero.
fn emit_normalized_division(f: &mut Function) {
    use divmod_locals::{DIGIT, R_LO, SHIFT, V0, V1};
    // s = clz(b.lo)
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64Clz);
    f.instruction(&Instruction::LocalSet(SHIFT));
    // r = (r << s) + ((a.lo >> 1) >> (63 - s))
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(SHIFT));
    f.instruction(&Instruction::I64Shl);
    f.instruction(&Instruction::LocalGet(A_LO));
    f.instruction(&Instruction::I64Const(1));
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I64Const(63));
    f.instruction(&Instruction::LocalGet(SHIFT));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I64Add);
    f.instruction(&Instruction::LocalSet(R_LO));
    // a.lo <<= s; b.lo <<= s
    for word in [A_LO, B_LO] {
        f.instruction(&Instruction::LocalGet(word));
        f.instruction(&Instruction::LocalGet(SHIFT));
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::LocalSet(word));
    }
    // v1 = b.lo >> 32; v0 = low(b.lo)
    emit_high_half(f, B_LO);
    f.instruction(&Instruction::LocalSet(V1));
    emit_low_half(f, B_LO);
    f.instruction(&Instruction::LocalSet(V0));

    for _ in 0..2 {
        // q = r / v1
        f.instruction(&Instruction::LocalGet(R_LO));
        f.instruction(&Instruction::LocalGet(V1));
        f.instruction(&Instruction::I64DivU);
        f.instruction(&Instruction::LocalSet(DIGIT));
        // r = r % v1
        f.instruction(&Instruction::LocalGet(R_LO));
        f.instruction(&Instruction::LocalGet(V1));
        f.instruction(&Instruction::I64RemU);
        f.instruction(&Instruction::LocalSet(R_LO));
        emit_correct_digit(f);
        emit_correct_digit(f);
        // r = r·2^32 + (a.lo >> 32) - q·v0
        emit_bring_down_digit(f);
        f.instruction(&Instruction::LocalGet(DIGIT));
        f.instruction(&Instruction::LocalGet(V0));
        f.instruction(&Instruction::I64Mul);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::LocalSet(R_LO));
        // a.lo = (a.lo << 32) + q
        f.instruction(&Instruction::LocalGet(A_LO));
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::LocalGet(DIGIT));
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::LocalSet(A_LO));
    }

    // r >>= s
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(SHIFT));
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::LocalSet(R_LO));
}

/// One correction of [`emit_normalized_division`]'s digit estimate:
/// `e = (r < 2^32) & (q·v0 > r·2^32 + (a.lo >> 32))`, then `q -= e` and
/// `r += v1·e`.
fn emit_correct_digit(f: &mut Function) {
    use divmod_locals::{DIGIT, EXCESS, R_LO, V0, V1};
    emit_high_half(f, R_LO);
    f.instruction(&Instruction::I64Eqz);
    f.instruction(&Instruction::LocalGet(DIGIT));
    f.instruction(&Instruction::LocalGet(V0));
    f.instruction(&Instruction::I64Mul);
    emit_bring_down_digit(f);
    f.instruction(&Instruction::I64GtU);
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::I64ExtendI32U);
    f.instruction(&Instruction::LocalSet(EXCESS));
    f.instruction(&Instruction::LocalGet(DIGIT));
    f.instruction(&Instruction::LocalGet(EXCESS));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalSet(DIGIT));
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(V1));
    f.instruction(&Instruction::LocalGet(EXCESS));
    f.instruction(&Instruction::I64Mul);
    f.instruction(&Instruction::I64Add);
    f.instruction(&Instruction::LocalSet(R_LO));
}

/// `[] -> [r.lo·2^32 + (a.lo >>u 32)]`, modulo 2^64: the partial remainder with
/// the dividend's next 32-bit digit brought down.
fn emit_bring_down_digit(f: &mut Function) {
    use divmod_locals::R_LO;
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::I64Const(32));
    f.instruction(&Instruction::I64Shl);
    emit_high_half(f, A_LO);
    f.instruction(&Instruction::I64Add);
}

/// Divides `(a.lo, a.hi)` by `(b.lo, b.hi)`, where the divisor is at least 2^64,
/// leaving the quotient in `(a.lo, a.hi)` and the remainder in `(r.lo, r.hi)`,
/// which must start at zero. On a zero divisor it terminates with an
/// unspecified result.
///
/// The restoring algorithm takes the dividend's 128 bits most significant
/// first, with the invariant `r < b` between iterations: shift the next
/// dividend bit into `r`, and when `r >= b` subtract `b` and record a quotient
/// bit. The dividend and the quotient share their two words, the dividend's
/// bits leaving at the top as the quotient's enter at the bottom. Against a
/// divisor of 2^64 or more the first 64 iterations only shift, since `r` stays
/// below 2^64, so the loop starts after them: `r` is the dividend's high word,
/// the low word is next to enter, and the 64 quotient bits so far are zero. The
/// doubled `r` never leaves 128 bits: before the `k`-th of the 128 iterations
/// `r` holds at most `k - 1` dividend bits, so it is below `2^127` until the
/// last. A zero divisor subtracts zero every time and terminates like any other.
fn emit_restoring_division(f: &mut Function) {
    use divmod_locals::{COUNT, R_HI, R_LO};
    // r.lo = a.hi; a.hi = a.lo; a.lo = 0
    f.instruction(&Instruction::LocalGet(A_HI));
    f.instruction(&Instruction::LocalSet(R_LO));
    f.instruction(&Instruction::LocalGet(A_LO));
    f.instruction(&Instruction::LocalSet(A_HI));
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::LocalSet(A_LO));
    f.instruction(&Instruction::I32Const(64));
    f.instruction(&Instruction::LocalSet(COUNT));
    f.instruction(&Instruction::Loop(BlockType::Empty));
    // (r.hi, r.lo, a.hi, a.lo) <<= 1 as one 256-bit register
    emit_shift_in(f, R_HI, R_LO);
    emit_shift_in(f, R_LO, A_HI);
    emit_shift_in(f, A_HI, A_LO);
    f.instruction(&Instruction::LocalGet(A_LO));
    f.instruction(&Instruction::I64Const(1));
    f.instruction(&Instruction::I64Shl);
    f.instruction(&Instruction::LocalSet(A_LO));
    // r >=u b
    f.instruction(&Instruction::LocalGet(R_HI));
    f.instruction(&Instruction::LocalGet(B_HI));
    f.instruction(&Instruction::I64GtU);
    f.instruction(&Instruction::LocalGet(R_HI));
    f.instruction(&Instruction::LocalGet(B_HI));
    f.instruction(&Instruction::I64Eq);
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64GeU);
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::I32Or);
    f.instruction(&Instruction::If(BlockType::Empty));
    // r -= b
    f.instruction(&Instruction::LocalGet(R_HI));
    f.instruction(&Instruction::LocalGet(B_HI));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64LtU);
    f.instruction(&Instruction::I64ExtendI32U);
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalSet(R_HI));
    f.instruction(&Instruction::LocalGet(R_LO));
    f.instruction(&Instruction::LocalGet(B_LO));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalSet(R_LO));
    // the quotient bit
    f.instruction(&Instruction::LocalGet(A_LO));
    f.instruction(&Instruction::I64Const(1));
    f.instruction(&Instruction::I64Or);
    f.instruction(&Instruction::LocalSet(A_LO));
    f.instruction(&Instruction::End);
    // count -= 1; repeat while count != 0
    f.instruction(&Instruction::LocalGet(COUNT));
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Sub);
    f.instruction(&Instruction::LocalTee(COUNT));
    f.instruction(&Instruction::BrIf(0));
    f.instruction(&Instruction::End);
}

/// `high = high << 1 | low >>u 63`: one step of shifting a multi-word register
/// left by a bit, `low` being the next less significant word.
fn emit_shift_in(f: &mut Function, high: u32, low: u32) {
    f.instruction(&Instruction::LocalGet(high));
    f.instruction(&Instruction::I64Const(1));
    f.instruction(&Instruction::I64Shl);
    f.instruction(&Instruction::LocalGet(low));
    f.instruction(&Instruction::I64Const(63));
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I64Or);
    f.instruction(&Instruction::LocalSet(high));
}

/// Replaces the 128-bit value in the locals `(lo, hi)` by its magnitude: its
/// negation when it is negative. `i128::MIN` stays put, which read unsigned is
/// its magnitude `2^127`.
fn emit_magnitude(f: &mut Function, lo: u32, hi: u32) {
    f.instruction(&Instruction::LocalGet(hi));
    emit_is_negative(f);
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_negate(f, lo, hi);
    f.instruction(&Instruction::End);
}

/// Replaces the 128-bit value in the locals `(lo, hi)` by `0 - value`, wrapped:
/// `hi = 0 - hi - (lo != 0)`, then `lo = 0 - lo`.
fn emit_negate(f: &mut Function, lo: u32, hi: u32) {
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::LocalGet(hi));
    f.instruction(&Instruction::I64Sub);
    emit_is_nonzero(f, lo);
    f.instruction(&Instruction::I64ExtendI32U);
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalSet(hi));
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::LocalGet(lo));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::LocalSet(lo));
}

/// `[] -> [w != 0]` for the word in the local `w`, as a 0/1 `i32`.
fn emit_is_nonzero(f: &mut Function, w: u32) {
    f.instruction(&Instruction::LocalGet(w));
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::I64Ne);
}

/// `[w] -> [w <s 0]`, as a 0/1 `i32`.
fn emit_is_negative(f: &mut Function) {
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::I64LtS);
}

/// Stores the word in the local `word` at `offset` past the result address.
fn emit_store(f: &mut Function, offset: u64, word: u32) {
    f.instruction(&Instruction::LocalGet(OUT));
    f.instruction(&Instruction::LocalGet(word));
    f.instruction(&Instruction::I64Store(MemArg {
        offset,
        align: 3,
        memory_index: MEMORY_INDEX,
    }));
}

#[cfg(test)]
mod tests {
    use super::WideRoutine;

    /// A routine's ordinal, which keys the demand set, is its position in
    /// [`WideRoutine::ALL`], the order a module carries routines in.
    #[test]
    fn every_routine_s_ordinal_is_its_position_in_the_carried_order() {
        for (position, routine) in WideRoutine::ALL.into_iter().enumerate() {
            assert_eq!(routine.ordinal(), position, "{routine:?}");
        }
    }
}
