//! The `Val` word, and the instruction sequences that move a scalar across it.
//!
//! A Soroban contract method takes and returns 64-bit words. Every word is a
//! tagged union: its low byte is a tag naming what the word holds, and the
//! remaining bits are that tag's body. The scalars this ABI admits take eight
//! tags — a `bool` two because its tag is its value, a 128-bit integer two
//! because it has two forms — and one more tag carries nothing:
//!
//! | Tag | Value | Body |
//! |---|---|---|
//! | `False` | 0 | none — the tag *is* the value |
//! | `True` | 1 | none — the tag *is* the value |
//! | `Void` | 2 | none |
//! | `U32Val` | 4 | the 32-bit payload in bits 32..64 |
//! | `I32Val` | 5 | the 32-bit payload in bits 32..64, two's complement |
//! | `U128Small` | 10 | the value in bits 8..64 |
//! | `I128Small` | 11 | the value in bits 8..64, two's complement |
//! | `U128Object` | 68 | a handle to a value the host holds |
//! | `I128Object` | 69 | a handle to a value the host holds |
//!
//! # 128-bit integers
//!
//! Inference passes a 128-bit integer as two `i64` words, low first, and returns
//! one by storing it through a hidden leading pointer. The word it crosses in is
//! the small form when the value fits its 56 bits and an object otherwise. A
//! caller may send an object whatever the value is, so an unwrap reads both
//! forms; the wrap writes the small one whenever it can, as the host's own
//! conversion does. Objects are read and made by the host functions `host.rs`
//! names, and those take the high word first.
//!
//! Every sequence below was executed against `soroban-env-host` 28.0.2 and is
//! recorded byte for byte in `tests/tests/stellar/MEASURED_ABI.md`. The tests at
//! the bottom of this module pin the same bytes, so the two records cannot drift
//! apart silently.
//!
//! # Why an unwrap traps rather than reporting
//!
//! A tag the wrapper did not expect is a caller error with no channel to report
//! it on: the method's result is one `Val`, and every `Val` is a legitimate
//! value of some type. The host renders the resulting trap as
//! `VM call trapped: UnreachableCodeReached` and carries no further
//! discrimination — measured identical for a wrong tag, a wrong argument type
//! and an out-of-range boolean — so a caller learns that the call trapped and
//! nothing more. That is what `soroban-sdk` produces too.

use std::fmt;

use inference_compiler_interface::STELLAR_RESULT_SLOT_BYTES;
use inference_wasm_codegen::{AbiReturn, AbiType};
use wasm_encoder::{BlockType, Encode, Instruction, MemArg};
use wasmparser::ValType;

use crate::host::{HostFunction, HostImports};

/// The low byte of a `Val`, which names what the rest of the word holds.
const TAG_MASK: i64 = 0xff;

/// Tag `True`. Also the largest tag a boolean may carry, which is what the
/// boolean unwrap's guard compares against.
const TAG_TRUE: i64 = 1;

/// Tag `Void`, the whole word: an empty body means the tag alone is the value.
const TAG_VOID: i64 = 2;

/// Tag `U32Val`.
const TAG_U32: i64 = 4;

/// Tag `I32Val`.
const TAG_I32: i64 = 5;

/// Tag `U128Small`.
const TAG_U128_SMALL: i64 = 10;

/// Tag `I128Small`.
const TAG_I128_SMALL: i64 = 11;

/// Tag `U128Object`.
const TAG_U128_OBJECT: i64 = 68;

/// Tag `I128Object`.
const TAG_I128_OBJECT: i64 = 69;

/// Where a 32-bit payload sits inside the word.
const BODY_SHIFT: i64 = 32;

/// Where a small 128-bit integer sits inside the word: directly above the tag.
const SMALL_SHIFT: i64 = 8;

/// A scalar the Val ABI can carry across a contract boundary.
///
/// The scalar set. Everything else the source can declare at an export — a
/// 64-bit integer, a narrow integer, a struct, an array, an enum — is refused
/// rather than encoded: the wide and compound types because nothing here maps
/// them yet, and the narrow ones because they need a truncation-or-refuse rule
/// this layer has no authority to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValScalar {
    U32,
    I32,
    Bool,
    Wide(WideInt),
}

/// A 128-bit integer type, whose values cross the boundary in two forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WideInt {
    U128,
    I128,
}

impl fmt::Display for WideInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::U128 => "u128",
            Self::I128 => "i128",
        })
    }
}

impl WideInt {
    fn small_tag(self) -> i64 {
        match self {
            Self::U128 => TAG_U128_SMALL,
            Self::I128 => TAG_I128_SMALL,
        }
    }

    fn object_tag(self) -> i64 {
        match self {
            Self::U128 => TAG_U128_OBJECT,
            Self::I128 => TAG_I128_OBJECT,
        }
    }

    fn to_lo64(self) -> HostFunction {
        match self {
            Self::U128 => HostFunction::U128ToLo64,
            Self::I128 => HostFunction::I128ToLo64,
        }
    }

    fn to_hi64(self) -> HostFunction {
        match self {
            Self::U128 => HostFunction::U128ToHi64,
            Self::I128 => HostFunction::I128ToHi64,
        }
    }

    /// The host functions an unwrap of this type calls.
    pub(crate) fn unwrap_functions(self) -> [HostFunction; 2] {
        [self.to_lo64(), self.to_hi64()]
    }

    /// The host function a wrap of this type calls.
    pub(crate) fn wrap_function(self) -> HostFunction {
        match self {
            Self::U128 => HostFunction::U128FromPieces,
            Self::I128 => HostFunction::I128FromPieces,
        }
    }
}

impl ValScalar {
    /// The scalar `ty` maps to, or `None` when the Val ABI cannot carry it.
    ///
    /// No wildcard arm: a type added to the descriptor does not compile here
    /// until it is classified, as the source-level gate in code generation
    /// classifies it.
    pub(crate) fn from_abi(ty: &AbiType) -> Option<Self> {
        match ty {
            AbiType::U32 => Some(Self::U32),
            AbiType::I32 => Some(Self::I32),
            AbiType::Bool => Some(Self::Bool),
            AbiType::U128 => Some(Self::Wide(WideInt::U128)),
            AbiType::I128 => Some(Self::Wide(WideInt::I128)),
            AbiType::I8
            | AbiType::U8
            | AbiType::I16
            | AbiType::U16
            | AbiType::I64
            | AbiType::U64
            | AbiType::Enum { .. }
            | AbiType::Struct { .. }
            | AbiType::Array { .. } => None,
        }
    }

    /// The WebAssembly parameters Inference passes one value of this type in.
    pub(crate) fn inner_params(self) -> &'static [ValType] {
        match self {
            Self::U32 | Self::I32 | Self::Bool => &[ValType::I32],
            Self::Wide(_) => &[ValType::I64, ValType::I64],
        }
    }

    /// The 128-bit type this is, if it is one.
    pub(crate) fn wide(self) -> Option<WideInt> {
        match self {
            Self::Wide(wide) => Some(wide),
            Self::U32 | Self::I32 | Self::Bool => None,
        }
    }
}

/// What one exported function gives back across the boundary: a scalar, or
/// nothing at all, which the ABI still encodes as a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValReturn {
    Void,
    Scalar(ValScalar),
}

impl ValReturn {
    /// The return this ABI gives back for `ret`, or `None` when it cannot carry
    /// it.
    ///
    /// A 128-bit integer arrives through a hidden pointer, which the wrapper
    /// supplies and reads back. A compound arrives the same way and is `None`:
    /// the pointer could be read, but nothing maps what it points at to a `Val`.
    pub(crate) fn from_abi(ret: &AbiReturn) -> Option<Self> {
        match ret {
            AbiReturn::Unit => Some(Self::Void),
            AbiReturn::Scalar(ty) => ValScalar::from_abi(ty).map(Self::Scalar),
            AbiReturn::Sret(ty) => {
                ValScalar::from_abi(ty).filter(|scalar| scalar.wide().is_some()).map(Self::Scalar)
            }
        }
    }

    /// The 128-bit type this return gives back through the hidden pointer.
    pub(crate) fn wide(self) -> Option<WideInt> {
        match self {
            Self::Scalar(scalar) => scalar.wide(),
            Self::Void => None,
        }
    }
}

/// The instructions that turn the `Val` in local `local` into the WebAssembly
/// parameters the inner function expects it in — one `i32`, or two `i64` words
/// for a 128-bit integer — trapping when the word does not hold what the
/// signature declared.
///
/// The guard is an empty-blocktype `if` consuming only its own condition, so the
/// operands earlier unwraps left on the stack survive it — which is what lets a
/// multi-parameter wrapper unwrap its arguments in order without a scratch
/// local.
pub(crate) fn unwrap_parameter(
    scalar: ValScalar,
    local: u32,
    imports: &HostImports,
) -> Vec<Instruction<'static>> {
    match scalar {
        ValScalar::U32 => unwrap_tagged_payload(local, TAG_U32),
        ValScalar::I32 => unwrap_tagged_payload(local, TAG_I32),
        ValScalar::Wide(wide) => unwrap_wide(wide, local, imports),
        ValScalar::Bool => vec![
            Instruction::LocalGet(local),
            Instruction::I64Const(TAG_MASK),
            Instruction::I64And,
            Instruction::I64Const(TAG_TRUE),
            Instruction::I64GtU,
            Instruction::If(BlockType::Empty),
            Instruction::Unreachable,
            Instruction::End,
            Instruction::LocalGet(local),
            Instruction::I64Const(TAG_MASK),
            Instruction::I64And,
            Instruction::I32WrapI64,
        ],
    }
}

/// The `U32Val`/`I32Val` unwrap, which differ only in the tag they demand.
///
/// `shr_u` then `wrap` leaves the raw 32-bit pattern, which for `I32Val` is
/// already the two's-complement `i32`; no sign extension is wanted or emitted.
fn unwrap_tagged_payload(local: u32, tag: i64) -> Vec<Instruction<'static>> {
    vec![
        Instruction::LocalGet(local),
        Instruction::I64Const(TAG_MASK),
        Instruction::I64And,
        Instruction::I64Const(tag),
        Instruction::I64Ne,
        Instruction::If(BlockType::Empty),
        Instruction::Unreachable,
        Instruction::End,
        Instruction::LocalGet(local),
        Instruction::I64Const(BODY_SHIFT),
        Instruction::I64ShrU,
        Instruction::I32WrapI64,
    ]
}

/// `[] -> [i64]`: whether the word in `local` holds `wide` in the small form.
fn is_small(wide: WideInt, local: u32) -> [Instruction<'static>; 5] {
    [
        Instruction::LocalGet(local),
        Instruction::I64Const(TAG_MASK),
        Instruction::I64And,
        Instruction::I64Const(wide.small_tag()),
        Instruction::I64Eq,
    ]
}

/// The 128-bit unwrap: the low word, then the high one, each taken out of the
/// word itself when the form is small and asked of the host when it is not.
///
/// The tag guard sits in the low word's object arm and nowhere else. The high
/// word's object arm is reached only by a word that passed it. The host's
/// conversion would refuse a wrong tag too, with an error of its own; the guard
/// is what makes a mistyped 128-bit argument fail as every other one does.
fn unwrap_wide(wide: WideInt, local: u32, imports: &HostImports) -> Vec<Instruction<'static>> {
    let mut sequence = Vec::new();
    sequence.extend(is_small(wide, local));
    sequence.extend([
        Instruction::If(BlockType::Result(wasm_encoder::ValType::I64)),
        Instruction::LocalGet(local),
        Instruction::I64Const(SMALL_SHIFT),
        match wide {
            WideInt::U128 => Instruction::I64ShrU,
            WideInt::I128 => Instruction::I64ShrS,
        },
        Instruction::Else,
        Instruction::LocalGet(local),
        Instruction::I64Const(TAG_MASK),
        Instruction::I64And,
        Instruction::I64Const(wide.object_tag()),
        Instruction::I64Ne,
        Instruction::If(BlockType::Empty),
        Instruction::Unreachable,
        Instruction::End,
        Instruction::LocalGet(local),
        Instruction::Call(imports.index_of(wide.to_lo64())),
        Instruction::End,
    ]);
    sequence.extend(is_small(wide, local));
    sequence.push(Instruction::If(BlockType::Result(wasm_encoder::ValType::I64)));
    match wide {
        WideInt::U128 => sequence.push(Instruction::I64Const(0)),
        // The word's top bit is the value's sign.
        WideInt::I128 => sequence.extend([
            Instruction::LocalGet(local),
            Instruction::I64Const(63),
            Instruction::I64ShrS,
        ]),
    }
    sequence.extend([
        Instruction::Else,
        Instruction::LocalGet(local),
        Instruction::Call(imports.index_of(wide.to_hi64())),
        Instruction::End,
    ]);
    sequence
}

/// The sixteen bytes of shadow stack a wrapper lends the function it calls to
/// store a 128-bit result in, and the two locals the result is read into.
///
/// They come off the same downward-growing stack the function's own frame does,
/// so moving the pointer down first is what keeps the two apart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResultSlot {
    /// The global index of `__stack_pointer`.
    pub(crate) stack_pointer: u32,
    /// The local the low word is read into.
    pub(crate) lo: u32,
    /// The local the high word is read into.
    pub(crate) hi: u32,
}

impl ResultSlot {
    /// `[] -> [i32]`: reserves the slot and leaves its address, which is the
    /// inner function's leading argument.
    pub(crate) fn open(self) -> [Instruction<'static>; 5] {
        [
            Instruction::GlobalGet(self.stack_pointer),
            Instruction::I32Const(STELLAR_RESULT_SLOT_BYTES.cast_signed()),
            Instruction::I32Sub,
            Instruction::GlobalSet(self.stack_pointer),
            Instruction::GlobalGet(self.stack_pointer),
        ]
    }

    /// `[] -> []`: reads the result into the two locals and gives the slot back.
    ///
    /// The address is read from the global again rather than kept in a local:
    /// the inner function restores the pointer before it returns.
    fn close(self) -> [Instruction<'static>; 10] {
        let word_at = |offset| MemArg {
            offset,
            align: 3,
            memory_index: 0,
        };
        [
            Instruction::GlobalGet(self.stack_pointer),
            Instruction::I64Load(word_at(0)),
            Instruction::LocalSet(self.lo),
            Instruction::GlobalGet(self.stack_pointer),
            Instruction::I64Load(word_at(8)),
            Instruction::LocalSet(self.hi),
            Instruction::GlobalGet(self.stack_pointer),
            Instruction::I32Const(STELLAR_RESULT_SLOT_BYTES.cast_signed()),
            Instruction::I32Add,
            Instruction::GlobalSet(self.stack_pointer),
        ]
    }
}

/// `[] -> [i64]`: the word for the 128-bit integer in `slot`'s two locals.
///
/// A `u128` fits the small form when bits 56 to 127 are zero. An `i128` fits
/// when bits 55 to 127 all agree, which takes two comparisons with the high
/// word: with the low word's sign, and with its bits 55 and up. Either alone
/// admits values the small form would change.
fn wrap_wide(
    wide: WideInt,
    slot: ResultSlot,
    imports: &HostImports,
) -> Vec<Instruction<'static>> {
    let ResultSlot { lo, hi, .. } = slot;
    let mut sequence = match wide {
        WideInt::U128 => vec![
            Instruction::LocalGet(lo),
            Instruction::I64Const(56),
            Instruction::I64ShrU,
            Instruction::LocalGet(hi),
        ],
        WideInt::I128 => vec![
            Instruction::LocalGet(lo),
            Instruction::I64Const(55),
            Instruction::I64ShrS,
            Instruction::LocalGet(hi),
            Instruction::I64Xor,
            Instruction::LocalGet(lo),
            Instruction::I64Const(63),
            Instruction::I64ShrS,
            Instruction::LocalGet(hi),
            Instruction::I64Xor,
        ],
    };
    sequence.extend([
        Instruction::I64Or,
        Instruction::I64Eqz,
        Instruction::If(BlockType::Result(wasm_encoder::ValType::I64)),
        Instruction::LocalGet(lo),
        Instruction::I64Const(SMALL_SHIFT),
        Instruction::I64Shl,
        Instruction::I64Const(wide.small_tag()),
        Instruction::I64Or,
        Instruction::Else,
        Instruction::LocalGet(hi),
        Instruction::LocalGet(lo),
        Instruction::Call(imports.index_of(wide.wrap_function())),
        Instruction::End,
    ]);
    sequence
}

/// The instructions that turn what the inner function left on the stack into the
/// `Val` word the host reads back.
///
/// A 128-bit integer is not left on the stack but stored in `slot`, which this
/// closes; see [`wrap_wide`].
///
/// The boolean case normalizes before it tags, and that is not defensive. A
/// returned `bool` is only guaranteed nonzero, and `True` is tag 1 with an empty
/// body, so extending an arbitrary truthy `i32` produces a word the host refuses
/// at invoke time: `42` lands on no tag at all, and `257` lands on `True` with a
/// dirty body. Both were measured as `Error(Value, UnexpectedType)`. Dropping
/// these two instructions ships a contract that uploads cleanly and then fails
/// every call that returns a truthy value other than exactly 1.
pub(crate) fn wrap_return(
    ret: ValReturn,
    slot: Option<ResultSlot>,
    imports: &HostImports,
) -> Vec<Instruction<'static>> {
    match ret {
        ValReturn::Void => vec![Instruction::I64Const(TAG_VOID)],
        ValReturn::Scalar(ValScalar::U32) => wrap_tagged_payload(TAG_U32),
        ValReturn::Scalar(ValScalar::I32) => wrap_tagged_payload(TAG_I32),
        ValReturn::Scalar(ValScalar::Bool) => vec![
            Instruction::I32Const(0),
            Instruction::I32Ne,
            Instruction::I64ExtendI32U,
        ],
        ValReturn::Scalar(ValScalar::Wide(wide)) => {
            let slot = slot.expect("a 128-bit return is given a slot when it is laid out");
            let mut sequence = slot.close().to_vec();
            sequence.extend(wrap_wide(wide, slot, imports));
            sequence
        }
    }
}

/// The `U32Val`/`I32Val` wrap, which differ only in the tag they write.
fn wrap_tagged_payload(tag: i64) -> Vec<Instruction<'static>> {
    vec![
        Instruction::I64ExtendI32U,
        Instruction::I64Const(BODY_SHIFT),
        Instruction::I64Shl,
        Instruction::I64Const(tag),
        Instruction::I64Or,
    ]
}

/// The encoding of `instructions`, with no body prologue and no trailing `end`.
pub(crate) fn encode(instructions: &[Instruction<'static>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for instruction in instructions {
        instruction.encode(&mut bytes);
    }
    bytes
}

/// How an inadmissible source type is named back to the user: the spelling the
/// source would have used, so the message quotes something the reader wrote.
///
/// A struct or an enum is named by the label the descriptor carries, which is
/// the spelling at the position that used it rather than a canonical identity —
/// good enough for a diagnostic, and the only thing available here.
pub(crate) fn render_type(ty: &AbiType) -> String {
    match ty {
        AbiType::Bool => "bool".to_string(),
        AbiType::I8 => "i8".to_string(),
        AbiType::U8 => "u8".to_string(),
        AbiType::I16 => "i16".to_string(),
        AbiType::U16 => "u16".to_string(),
        AbiType::I32 => "i32".to_string(),
        AbiType::U32 => "u32".to_string(),
        AbiType::I64 => "i64".to_string(),
        AbiType::U64 => "u64".to_string(),
        AbiType::I128 => "i128".to_string(),
        AbiType::U128 => "u128".to_string(),
        AbiType::Enum { name } | AbiType::Struct { name } => name.clone(),
        AbiType::Array { elem, len } => format!("[{}; {len}]", render_type(elem)),
    }
}

/// How a return type is named back to the user.
pub(crate) fn render_return(ret: &AbiReturn) -> String {
    match ret {
        AbiReturn::Unit => "()".to_string(),
        AbiReturn::Scalar(ty) | AbiReturn::Sret(ty) => render_type(ty),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The measured bytes, as `MEASURED_ABI.md` records them. Written as hex
    /// text rather than as a byte array so that a reviewer can compare a golden
    /// against that document by eye, one line at a time.
    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn u32_parameter_unwrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(ValScalar::U32, 0, &HostImports::default()))),
            "20 00 42 ff 01 83 42 04 52 04 40 00 0b 20 00 42 20 88 a7"
        );
    }

    #[test]
    fn i32_parameter_unwrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(ValScalar::I32, 0, &HostImports::default()))),
            "20 00 42 ff 01 83 42 05 52 04 40 00 0b 20 00 42 20 88 a7"
        );
    }

    #[test]
    fn bool_parameter_unwrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(ValScalar::Bool, 0, &HostImports::default()))),
            "20 00 42 ff 01 83 42 01 56 04 40 00 0b 20 00 42 ff 01 83 a7"
        );
    }

    /// The two tagged unwraps differ in exactly one byte, the tag. Pinning that
    /// separately keeps a future edit to the shared helper from moving both
    /// goldens together in a way each one alone would still accept.
    #[test]
    fn the_two_tagged_unwraps_differ_only_in_the_tag_byte() {
        let u32_bytes = encode(&unwrap_parameter(ValScalar::U32, 0, &HostImports::default()));
        let i32_bytes = encode(&unwrap_parameter(ValScalar::I32, 0, &HostImports::default()));
        let differing: Vec<usize> = u32_bytes
            .iter()
            .zip(&i32_bytes)
            .enumerate()
            .filter(|(_, (left, right))| left != right)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(differing, vec![7]);
        assert_eq!(u32_bytes[7], 4);
        assert_eq!(i32_bytes[7], 5);
    }

    /// Every `local.get` in an unwrap names the local the caller asked for, so a
    /// second parameter reads the second word rather than re-reading the first.
    #[test]
    fn an_unwrap_reads_the_local_it_was_given() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(ValScalar::U32, 1, &HostImports::default()))),
            "20 01 42 ff 01 83 42 04 52 04 40 00 0b 20 01 42 20 88 a7"
        );
        assert_eq!(
            hex(&encode(&unwrap_parameter(ValScalar::Bool, 3, &HostImports::default()))),
            "20 03 42 ff 01 83 42 01 56 04 40 00 0b 20 03 42 ff 01 83 a7"
        );
    }

    #[test]
    fn u32_return_wrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&wrap_return(ValReturn::Scalar(ValScalar::U32), None, &HostImports::default()))),
            "ad 42 20 86 42 04 84"
        );
    }

    #[test]
    fn i32_return_wrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&wrap_return(ValReturn::Scalar(ValScalar::I32), None, &HostImports::default()))),
            "ad 42 20 86 42 05 84"
        );
    }

    /// `41 00 47` is the normalization the host requires and the obvious test
    /// cannot see; `ad` alone would be the broken form.
    #[test]
    fn bool_return_wrap_matches_the_measured_bytes_including_the_normalization() {
        let bytes = encode(&wrap_return(ValReturn::Scalar(ValScalar::Bool), None, &HostImports::default()));
        assert_eq!(hex(&bytes), "41 00 47 ad");
        assert_eq!(
            &bytes[..3],
            &[0x41, 0x00, 0x47],
            "the normalization must precede the extension, not follow it"
        );
    }

    #[test]
    fn void_return_wrap_matches_the_measured_bytes() {
        assert_eq!(hex(&encode(&wrap_return(ValReturn::Void, None, &HostImports::default()))), "42 02");
    }

    /// Every host function, numbered as the measured byte runs number them.
    fn every_import() -> HostImports {
        HostImports::new([WideInt::U128, WideInt::I128].into_iter().flat_map(|wide| {
            wide.unwrap_functions()
                .into_iter()
                .chain([wide.wrap_function()])
        }))
    }

    /// The slot the measured byte runs use: global 0, locals 1 and 2.
    const MEASURED_SLOT: ResultSlot = ResultSlot {
        stack_pointer: 0,
        lo: 1,
        hi: 2,
    };

    #[test]
    fn u128_parameter_unwrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(
                ValScalar::Wide(WideInt::U128),
                0,
                &every_import()
            ))),
            "20 00 42 ff 01 83 42 0a 51 04 7e 20 00 42 08 88 05 20 00 42 ff 01 83 42 c4 00 52 \
             04 40 00 0b 20 00 10 01 0b 20 00 42 ff 01 83 42 0a 51 04 7e 42 00 05 20 00 10 02 0b"
        );
    }

    #[test]
    fn i128_parameter_unwrap_matches_the_measured_bytes() {
        assert_eq!(
            hex(&encode(&unwrap_parameter(
                ValScalar::Wide(WideInt::I128),
                0,
                &every_import()
            ))),
            "20 00 42 ff 01 83 42 0b 51 04 7e 20 00 42 08 87 05 20 00 42 ff 01 83 42 c5 00 52 \
             04 40 00 0b 20 00 10 04 0b 20 00 42 ff 01 83 42 0b 51 04 7e 20 00 42 3f 87 05 20 00 \
             10 05 0b"
        );
    }

    #[test]
    fn the_result_slot_opens_with_the_measured_bytes() {
        assert_eq!(hex(&encode(&MEASURED_SLOT.open())), "23 00 41 10 6b 24 00 23 00");
    }

    /// The slot's close, then the wrap proper.
    #[test]
    fn a_128_bit_return_wrap_matches_the_measured_bytes() {
        let close = "23 00 29 03 00 21 01 23 00 29 03 08 21 02 23 00 41 10 6a 24 00";
        for (wide, wrap) in [
            (
                WideInt::U128,
                "20 01 42 38 88 20 02 84 50 04 7e 20 01 42 08 86 42 0a 84 05 20 02 20 01 10 00 0b",
            ),
            (
                WideInt::I128,
                "20 01 42 37 87 20 02 85 20 01 42 3f 87 20 02 85 84 50 04 7e 20 01 42 08 86 42 0b \
                 84 05 20 02 20 01 10 03 0b",
            ),
        ] {
            assert_eq!(
                hex(&encode(&wrap_return(
                    ValReturn::Scalar(ValScalar::Wide(wide)),
                    Some(MEASURED_SLOT),
                    &every_import()
                ))),
                format!("{close} {wrap}"),
                "{wide}"
            );
        }
    }

    #[test]
    fn only_the_admitted_scalars_map_to_a_val() {
        assert_eq!(ValScalar::from_abi(&AbiType::U32), Some(ValScalar::U32));
        assert_eq!(ValScalar::from_abi(&AbiType::I32), Some(ValScalar::I32));
        assert_eq!(ValScalar::from_abi(&AbiType::Bool), Some(ValScalar::Bool));
        assert_eq!(
            ValScalar::from_abi(&AbiType::U128),
            Some(ValScalar::Wide(WideInt::U128))
        );
        assert_eq!(
            ValScalar::from_abi(&AbiType::I128),
            Some(ValScalar::Wide(WideInt::I128))
        );
        for ty in [
            AbiType::I8,
            AbiType::U8,
            AbiType::I16,
            AbiType::U16,
            AbiType::I64,
            AbiType::U64,
            AbiType::Enum {
                name: "Colour".to_string(),
            },
            AbiType::Struct {
                name: "Point".to_string(),
            },
            AbiType::Array {
                elem: Box::new(AbiType::U32),
                len: 4,
            },
        ] {
            assert_eq!(ValScalar::from_abi(&ty), None, "{ty:?} must not map");
        }
    }

    #[test]
    fn a_compound_return_maps_to_no_val_return() {
        assert_eq!(ValReturn::from_abi(&AbiReturn::Unit), Some(ValReturn::Void));
        assert_eq!(
            ValReturn::from_abi(&AbiReturn::Scalar(AbiType::Bool)),
            Some(ValReturn::Scalar(ValScalar::Bool))
        );
        assert_eq!(
            ValReturn::from_abi(&AbiReturn::Sret(AbiType::Struct {
                name: "Point".to_string()
            })),
            None
        );
        assert_eq!(
            ValReturn::from_abi(&AbiReturn::Sret(AbiType::Array {
                elem: Box::new(AbiType::U128),
                len: 2
            })),
            None
        );
    }

    /// The hidden pointer is how both a compound and a 128-bit integer come
    /// back; only the second is a value a `Val` can hold.
    #[test]
    fn a_128_bit_return_maps_through_the_hidden_pointer() {
        for (ty, wide) in [(AbiType::U128, WideInt::U128), (AbiType::I128, WideInt::I128)] {
            assert_eq!(
                ValReturn::from_abi(&AbiReturn::Sret(ty)),
                Some(ValReturn::Scalar(ValScalar::Wide(wide)))
            );
        }
        assert_eq!(ValReturn::from_abi(&AbiReturn::Sret(AbiType::U32)), None);
    }

    #[test]
    fn a_type_is_rendered_as_the_source_spells_it() {
        assert_eq!(render_type(&AbiType::U64), "u64");
        assert_eq!(
            render_type(&AbiType::Struct {
                name: "geom::Point".to_string()
            }),
            "geom::Point"
        );
        assert_eq!(
            render_type(&AbiType::Array {
                elem: Box::new(AbiType::Array {
                    elem: Box::new(AbiType::I32),
                    len: 2
                }),
                len: 3
            }),
            "[[i32; 2]; 3]"
        );
        assert_eq!(render_return(&AbiReturn::Unit), "()");
        assert_eq!(
            render_return(&AbiReturn::Sret(AbiType::Array {
                elem: Box::new(AbiType::U32),
                len: 8
            })),
            "[u32; 8]"
        );
    }
}
