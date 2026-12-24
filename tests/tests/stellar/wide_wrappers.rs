//! Measures the 128-bit `Val` marshalling sequences against the host.
//!
//! A 128-bit integer has two forms in the `Val` ABI: a small one, whose value
//! sits in the word's 56-bit body, and an object, whose word is a handle to a
//! value the host holds and only host functions can read or make. Inference
//! passes the same integer as two `i64` words, low first, and returns it through
//! a hidden leading pointer. Every sequence here converts between the two, and
//! each is assembled by hand, uploaded and executed, as `wrappers` does for the
//! 32-bit scalars.

use soroban_env_host::xdr::{Limited, Limits, ReadXdr, ScSpecEntry, ScSpecTypeDef};
use soroban_env_host::{
    Env, Host, I128Object, I128Val, Tag, TryFromVal, U128Object, U128Val, Val,
};
use wasm_encoder::{BlockType, Encode, Function, Instruction, MemArg, ValType};

use crate::support::{
    ContractModule, Decoded, FuncDef, bool_val, call, decode, describe, fn_call_events,
    function_spec_entry, hex, host, i32_val, session, u32_val, upload, void_val, xdr,
};

// ---------------------------------------------------------------------------
// The two types under measurement
// ---------------------------------------------------------------------------

const TAG_U128_SMALL: u64 = 10;
const TAG_I128_SMALL: u64 = 11;
const TAG_U128_OBJECT: u64 = 68;
const TAG_I128_OBJECT: u64 = 69;

/// The largest `u128` the small form holds: 56 bits of body, unsigned.
const U128_SMALL_MAX: u128 = (1 << 56) - 1;
/// The largest `i128` the small form holds: 56 bits of body, two's complement.
const I128_SMALL_MAX: i128 = (1 << 55) - 1;
/// The smallest `i128` the small form holds.
const I128_SMALL_MIN: i128 = -(1 << 55);

/// The host module the integer conversions live in, as a contract imports it.
const INT_MODULE: &str = "i";

/// A 128-bit value and the type it is read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wide {
    U(u128),
    I(i128),
}

/// The form a word carries a 128-bit value in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Small,
    Object,
}

impl Wide {
    pub(crate) fn words(self) -> (u64, u64) {
        let bits = match self {
            Self::U(value) => value,
            Self::I(value) => value.cast_unsigned(),
        };
        (bits as u64, (bits >> 64) as u64)
    }

    fn signed(self) -> bool {
        matches!(self, Self::I(_))
    }

    /// The form the ABI gives this value: small exactly when it fits.
    pub(crate) fn canonical_form(self) -> Form {
        let fits = match self {
            Self::U(value) => value <= U128_SMALL_MAX,
            Self::I(value) => (I128_SMALL_MIN..=I128_SMALL_MAX).contains(&value),
        };
        if fits { Form::Small } else { Form::Object }
    }

    /// The word carrying this value in the small form, derived from the layout
    /// rather than asked of the host. Meaningless for a value that does not fit.
    fn small_payload(self) -> u64 {
        let (lo, _) = self.words();
        let tag = if self.signed() { TAG_I128_SMALL } else { TAG_U128_SMALL };
        (lo << 8) | tag
    }

    /// This value as a host object, whether or not it would have fitted.
    pub(crate) fn object(self, host: &Host) -> Val {
        let (lo, hi) = self.words();
        match self {
            Self::U(_) => host.obj_from_u128_pieces(hi, lo).expect("a u128 object").into(),
            Self::I(_) => host
                .obj_from_i128_pieces(hi.cast_signed(), lo)
                .expect("an i128 object")
                .into(),
        }
    }

    /// This value in the form the ABI gives it.
    pub(crate) fn val(self, host: &Host) -> Val {
        match self.canonical_form() {
            Form::Small => Val::from_payload(self.small_payload()),
            Form::Object => self.object(host),
        }
    }

    /// This value as the host's own conversion encodes it.
    fn host_val(self, host: &Host) -> Val {
        match self {
            Self::U(value) => U128Val::try_from_val(host, &value).expect("converts").to_val(),
            Self::I(value) => I128Val::try_from_val(host, &value).expect("converts").to_val(),
        }
    }
}

/// Reads a returned word back: the small form off the layout, an object by
/// asking the host for its two halves.
pub(crate) fn read(host: &Host, val: Val) -> (Form, Wide) {
    let payload = val.get_payload();
    let join = |hi: u64, lo: u64| (u128::from(hi) << 64) | u128::from(lo);
    match payload & 0xff {
        TAG_U128_SMALL => (Form::Small, Wide::U(u128::from(payload >> 8))),
        TAG_I128_SMALL => (Form::Small, Wide::I(i128::from(payload.cast_signed() >> 8))),
        TAG_U128_OBJECT => {
            let object = U128Object::try_from(val).expect("a u128 object");
            let hi = host.obj_to_u128_hi64(object).expect("the high half");
            let lo = host.obj_to_u128_lo64(object).expect("the low half");
            (Form::Object, Wide::U(join(hi, lo)))
        }
        TAG_I128_OBJECT => {
            let object = I128Object::try_from(val).expect("an i128 object");
            let hi = host.obj_to_i128_hi64(object).expect("the high half").cast_unsigned();
            let lo = host.obj_to_i128_lo64(object).expect("the low half");
            (Form::Object, Wide::I(join(hi, lo).cast_signed()))
        }
        _ => panic!("not a 128-bit word: {:?}", decode(val)),
    }
}

/// Zero, both sides of every edge the two forms and the two words have, and the
/// ends of the range.
pub(crate) fn u128_values() -> Vec<Wide> {
    [
        0,
        1,
        U128_SMALL_MAX - 1,
        U128_SMALL_MAX,
        U128_SMALL_MAX + 1,
        u128::from(u64::MAX),
        1 << 64,
        // Low bits that alone would fit the small form: only the high word says
        // the value does not.
        (1 << 64) | 5,
        1 << 127,
        u128::MAX - 1,
        u128::MAX,
    ]
    .map(Wide::U)
    .to_vec()
}

pub(crate) fn i128_values() -> Vec<Wide> {
    [
        0,
        1,
        -1,
        I128_SMALL_MAX,
        I128_SMALL_MAX + 1,
        I128_SMALL_MIN,
        I128_SMALL_MIN - 1,
        i128::from(i64::MAX),
        i128::from(i64::MAX) + 1,
        i128::from(i64::MIN),
        i128::from(i64::MIN) - 1,
        i128::from(u64::MAX),
        // The high word equals the low word's bits 55 and up without being its
        // sign: a range test that looked at one shift alone would call it small.
        (5 << 64) | (5 << 55),
        1 << 64,
        -(1 << 64),
        i128::MAX,
        i128::MIN,
    ]
    .map(Wide::I)
    .to_vec()
}

// ---------------------------------------------------------------------------
// The sequences under measurement
// ---------------------------------------------------------------------------

/// The function indices of one type's three host conversions.
#[derive(Clone, Copy)]
struct Conversions {
    from_pieces: u32,
    to_lo64: u32,
    to_hi64: u32,
}

const U128_CONVERSIONS: Conversions = Conversions { from_pieces: 0, to_lo64: 1, to_hi64: 2 };
const I128_CONVERSIONS: Conversions = Conversions { from_pieces: 3, to_lo64: 4, to_hi64: 5 };
/// How many functions [`importing_module`] imports, and so the index of the
/// first function it defines.
const IMPORTED: u32 = 6;

/// A module importing all six conversions, at the indices the constants above
/// give them.
fn importing_module() -> ContractModule {
    let mut module = ContractModule::new();
    // `obj_from_*_pieces`, `obj_to_*_lo64`, `obj_to_*_hi64`, unsigned then signed.
    for (field, arity) in [("3", 2), ("4", 1), ("5", 1), ("6", 2), ("7", 1), ("8", 1)] {
        module = module.import(INT_MODULE, field, vec![ValType::I64; arity], vec![ValType::I64]);
    }
    module
}

/// `[] -> [i32]`: whether parameter `index` carries the tag `tag`.
fn has_tag(index: u32, tag: u64) -> Vec<Instruction<'static>> {
    vec![
        Instruction::LocalGet(index),
        Instruction::I64Const(0xff),
        Instruction::I64And,
        Instruction::I64Const(tag.cast_signed()),
        Instruction::I64Eq,
    ]
}

/// `[] -> [lo, hi]`: the 128-bit value in parameter `index`, trapping on a word
/// that is neither form of the type.
///
/// The guard sits in the low half's object arm. The high half's object arm is
/// reached only by a word that passed it, so it needs none of its own.
fn unwrap_wide(index: u32, signed: bool) -> Vec<Instruction<'static>> {
    let (small, object, conversions) = if signed {
        (TAG_I128_SMALL, TAG_I128_OBJECT, I128_CONVERSIONS)
    } else {
        (TAG_U128_SMALL, TAG_U128_OBJECT, U128_CONVERSIONS)
    };
    let mut seq = has_tag(index, small);
    seq.extend([
        Instruction::If(BlockType::Result(ValType::I64)),
        Instruction::LocalGet(index),
        Instruction::I64Const(8),
        if signed { Instruction::I64ShrS } else { Instruction::I64ShrU },
        Instruction::Else,
        Instruction::LocalGet(index),
        Instruction::I64Const(0xff),
        Instruction::I64And,
        Instruction::I64Const(object.cast_signed()),
        Instruction::I64Ne,
        Instruction::If(BlockType::Empty),
        Instruction::Unreachable,
        Instruction::End,
        Instruction::LocalGet(index),
        Instruction::Call(conversions.to_lo64),
        Instruction::End,
    ]);
    seq.extend(has_tag(index, small));
    seq.push(Instruction::If(BlockType::Result(ValType::I64)));
    if signed {
        seq.extend([
            Instruction::LocalGet(index),
            Instruction::I64Const(63),
            Instruction::I64ShrS,
        ]);
    } else {
        seq.push(Instruction::I64Const(0));
    }
    seq.extend([
        Instruction::Else,
        Instruction::LocalGet(index),
        Instruction::Call(conversions.to_hi64),
        Instruction::End,
    ]);
    seq
}

/// `[] -> [i64]`: the word for the 128-bit value in the locals `lo` and `hi`,
/// small when it fits and an object otherwise.
fn wrap_wide(lo: u32, hi: u32, signed: bool) -> Vec<Instruction<'static>> {
    let (small, conversions) = if signed {
        (TAG_I128_SMALL, I128_CONVERSIONS)
    } else {
        (TAG_U128_SMALL, U128_CONVERSIONS)
    };
    let mut seq = if signed {
        vec![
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
            Instruction::I64Or,
            Instruction::I64Eqz,
        ]
    } else {
        vec![
            Instruction::LocalGet(lo),
            Instruction::I64Const(56),
            Instruction::I64ShrU,
            Instruction::LocalGet(hi),
            Instruction::I64Or,
            Instruction::I64Eqz,
        ]
    };
    seq.extend([
        Instruction::If(BlockType::Result(ValType::I64)),
        Instruction::LocalGet(lo),
        Instruction::I64Const(8),
        Instruction::I64Shl,
        Instruction::I64Const(small.cast_signed()),
        Instruction::I64Or,
        Instruction::Else,
        Instruction::LocalGet(hi),
        Instruction::LocalGet(lo),
        Instruction::Call(conversions.from_pieces),
        Instruction::End,
    ]);
    seq
}

/// The bytes of shadow stack a wrapper gives the inner function to write a
/// 128-bit result into.
const RESULT_FRAME: i32 = 16;

fn word_at(offset: u64) -> MemArg {
    MemArg { offset, align: 3, memory_index: 0 }
}

/// Moves the shadow-stack pointer, global 0, down over the result slot.
fn open_frame() -> Vec<Instruction<'static>> {
    vec![
        Instruction::GlobalGet(0),
        Instruction::I32Const(RESULT_FRAME),
        Instruction::I32Sub,
        Instruction::GlobalSet(0),
    ]
}

/// Loads the result slot into the locals `lo` and `hi` and gives it back.
fn close_frame(lo: u32, hi: u32) -> Vec<Instruction<'static>> {
    vec![
        Instruction::GlobalGet(0),
        Instruction::I64Load(word_at(0)),
        Instruction::LocalSet(lo),
        Instruction::GlobalGet(0),
        Instruction::I64Load(word_at(8)),
        Instruction::LocalSet(hi),
        Instruction::GlobalGet(0),
        Instruction::I32Const(RESULT_FRAME),
        Instruction::I32Add,
        Instruction::GlobalSet(0),
    ]
}

// ---------------------------------------------------------------------------
// Assembly helpers
// ---------------------------------------------------------------------------

fn encoded(seq: &[Instruction<'static>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for instruction in seq {
        instruction.encode(&mut bytes);
    }
    bytes
}

fn body(locals: &[(u32, ValType)], seq: &[Instruction<'static>]) -> Function {
    let mut func = Function::new(locals.iter().copied());
    for instruction in seq {
        func.instruction(instruction);
    }
    func.instruction(&Instruction::End);
    func
}

/// A contract whose export `f` marshals `unwraps`, one per parameter, into an
/// inner function returning a 128-bit value through its leading pointer, and
/// wraps that value.
///
/// `inner_params` are the inner function's own parameters after the pointer.
fn returning_wide(
    unwraps: Vec<Vec<Instruction<'static>>>,
    inner_params: &[ValType],
    inner: &[Instruction<'static>],
    signed: bool,
) -> Vec<u8> {
    let arity = u32::try_from(unwraps.len()).expect("a small arity");
    let (lo, hi) = (arity, arity + 1);
    let mut params = vec![ValType::I32];
    params.extend_from_slice(inner_params);

    let mut wrapper = open_frame();
    wrapper.push(Instruction::GlobalGet(0));
    wrapper.extend(unwraps.into_iter().flatten());
    wrapper.push(Instruction::Call(IMPORTED));
    wrapper.extend(close_frame(lo, hi));
    wrapper.extend(wrap_wide(lo, hi, signed));

    importing_module()
        .memory(1, "memory")
        .stack_pointer(65536)
        .func(FuncDef::internal(params, vec![], body(&[], inner)))
        .func(FuncDef::exported(
            "f",
            vec![ValType::I64; arity as usize],
            vec![ValType::I64],
            body(&[(2, ValType::I64)], &wrapper),
        ))
        .finish()
}

/// Stores the pair in the locals `lo` and `hi` through the pointer in local 0.
fn store_pair(lo: u32, hi: u32) -> Vec<Instruction<'static>> {
    vec![
        Instruction::LocalGet(0),
        Instruction::LocalGet(lo),
        Instruction::I64Store(word_at(0)),
        Instruction::LocalGet(0),
        Instruction::LocalGet(hi),
        Instruction::I64Store(word_at(8)),
    ]
}

fn identity(signed: bool) -> Vec<u8> {
    returning_wide(
        vec![unwrap_wide(0, signed)],
        &[ValType::I64, ValType::I64],
        &store_pair(1, 2),
        signed,
    )
}

/// Makes an argument on the host it will be passed to, since an object is a
/// handle into one host.
type ArgumentOn<'a> = &'a dyn Fn(&Host) -> Val;

/// Uploads `wasm` to a host of its own and invokes its `f` with the argument
/// `arg` makes there, returning the refusal.
///
/// The host is fresh because its event log accumulates and is rendered whole: a
/// shared one would let a case match the text an earlier case left behind.
fn refusal(wasm: &[u8], arg: impl Fn(&Host) -> Val) -> String {
    let host = host();
    let contract = upload(&host, wasm).expect("module uploads");
    let arg = arg(&host);
    match call(&host, contract, "f", &[arg]) {
        Ok(val) => panic!("expected a refusal, got {:?}", decode(val)),
        Err(err) => describe(&err),
    }
}

// ---------------------------------------------------------------------------
// The encoding
// ---------------------------------------------------------------------------

/// The layout this module derives is the host's: the four tags, and for every
/// value the form and, in the small form, the whole word.
#[test]
fn the_derived_words_are_the_ones_the_host_encodes() {
    assert_eq!(TAG_U128_SMALL, Tag::U128Small as u64);
    assert_eq!(TAG_I128_SMALL, Tag::I128Small as u64);
    assert_eq!(TAG_U128_OBJECT, Tag::U128Object as u64);
    assert_eq!(TAG_I128_OBJECT, Tag::I128Object as u64);

    let _guard = session();
    let host = host();
    for value in u128_values().into_iter().chain(i128_values()) {
        let encoded = value.host_val(&host);
        assert_eq!(read(&host, encoded), (value.canonical_form(), value));
        if value.canonical_form() == Form::Small {
            assert_eq!(encoded.get_payload(), value.small_payload(), "{value:?}");
        }
    }
}

#[test]
fn wide_sequences_encode_to_the_recorded_bytes() {
    let pins = [
        (
            "unwrap u128 (local 0)",
            encoded(&unwrap_wide(0, false)),
            "20 00 42 ff 01 83 42 0a 51 04 7e 20 00 42 08 88 05 20 00 42 ff 01 83 42 c4 00 52 04 \
             40 00 0b 20 00 10 01 0b 20 00 42 ff 01 83 42 0a 51 04 7e 42 00 05 20 00 10 02 0b",
        ),
        (
            "unwrap i128 (local 0)",
            encoded(&unwrap_wide(0, true)),
            "20 00 42 ff 01 83 42 0b 51 04 7e 20 00 42 08 87 05 20 00 42 ff 01 83 42 c5 00 52 04 \
             40 00 0b 20 00 10 04 0b 20 00 42 ff 01 83 42 0b 51 04 7e 20 00 42 3f 87 05 20 00 10 \
             05 0b",
        ),
        (
            "wrap u128 (locals 1, 2)",
            encoded(&wrap_wide(1, 2, false)),
            "20 01 42 38 88 20 02 84 50 04 7e 20 01 42 08 86 42 0a 84 05 20 02 20 01 10 00 0b",
        ),
        (
            "wrap i128 (locals 1, 2)",
            encoded(&wrap_wide(1, 2, true)),
            "20 01 42 37 87 20 02 85 20 01 42 3f 87 20 02 85 84 50 04 7e 20 01 42 08 86 42 0b 84 \
             05 20 02 20 01 10 03 0b",
        ),
        ("open the result slot", encoded(&open_frame()), "23 00 41 10 6b 24 00"),
        (
            "close the result slot (locals 1, 2)",
            encoded(&close_frame(1, 2)),
            "23 00 29 03 00 21 01 23 00 29 03 08 21 02 23 00 41 10 6a 24 00",
        ),
    ];
    for (name, actual, expected) in pins {
        assert_eq!(hex(&actual), expected, "{name}");
    }
}

/// The spec entry of a method taking and returning both types, as `stellar-xdr`
/// writes it and `soroban-spec` reads it back.
#[test]
fn the_spec_type_codes_are_ten_and_eleven() {
    assert_eq!(hex(&xdr(&ScSpecTypeDef::U128)), "00 00 00 0a");
    assert_eq!(hex(&xdr(&ScSpecTypeDef::I128)), "00 00 00 0b");

    let entry = function_spec_entry(
        "f",
        &[("a", ScSpecTypeDef::U128), ("b", ScSpecTypeDef::I128)],
        Some(ScSpecTypeDef::I128),
    );
    let bytes = xdr(&entry);
    assert_eq!(
        hex(&bytes),
        "00 00 00 00 00 00 00 00 00 00 00 01 66 00 00 00 00 00 00 02 \
         00 00 00 00 00 00 00 01 61 00 00 00 00 00 00 0a \
         00 00 00 00 00 00 00 01 62 00 00 00 00 00 00 0b \
         00 00 00 01 00 00 00 0b"
    );
    assert_eq!(soroban_spec::read::parse_raw(&bytes).expect("decodes"), vec![entry.clone()]);
    let mut limited = Limited::new(bytes.as_slice(), Limits::none());
    assert_eq!(ScSpecEntry::read_xdr(&mut limited).expect("decodes"), entry);
}

// ---------------------------------------------------------------------------
// Round trips
// ---------------------------------------------------------------------------

/// Every value goes in and comes back, in the form the ABI gives it.
#[test]
fn both_types_round_trip_in_both_positions() {
    let _guard = session();
    let host = host();
    for (signed, values) in [(false, u128_values()), (true, i128_values())] {
        let contract = upload(&host, &identity(signed)).expect("module uploads");
        for value in values {
            let answer = call(&host, contract, "f", &[value.val(&host)])
                .unwrap_or_else(|err| panic!("{value:?}: {}", describe(&err)));
            assert_eq!(read(&host, answer), (value.canonical_form(), value));
        }
    }
}

/// A caller may hand over an object whose value would have fitted the small
/// form. The host does not refuse it, so the unwrap must read it, and the wrap
/// gives the canonical form back.
#[test]
fn an_object_holding_a_small_value_is_delivered_and_read() {
    let _guard = session();
    for value in [Wide::U(0), Wide::U(5), Wide::I(0), Wide::I(-5), Wide::I(I128_SMALL_MIN)] {
        let host = host();
        let contract = upload(&host, &identity(value.signed())).expect("module uploads");
        let object = value.object(&host);
        assert_eq!(read(&host, object).0, Form::Object, "the fixture is an object");
        let answer = call(&host, contract, "f", &[object]).expect("invocation succeeds");
        assert_eq!(read(&host, answer), (Form::Small, value));
    }
}

/// The host does not require the small form of a result either: a contract that
/// always builds an object is accepted, and its answer compares equal to the
/// small word. The small form is the host's own conversion's choice and spares
/// the object, which is why the wrap makes it.
#[test]
fn an_object_result_holding_a_small_value_is_accepted_and_compares_equal() {
    let _guard = session();
    let host = host();
    let always_object = importing_module()
        .func(FuncDef::exported(
            "f",
            vec![],
            vec![ValType::I64],
            body(
                &[],
                &[
                    Instruction::I64Const(0),
                    Instruction::I64Const(5),
                    Instruction::Call(U128_CONVERSIONS.from_pieces),
                ],
            ),
        ))
        .finish();
    let contract = upload(&host, &always_object).expect("module uploads");
    let answer = call(&host, contract, "f", &[]).expect("invocation succeeds");
    assert_eq!(read(&host, answer), (Form::Object, Wide::U(5)));
    let small = Val::from_payload(Wide::U(5).small_payload());
    assert_eq!(host.obj_cmp(answer, small).expect("compares"), 0);
}

/// `f(a: u32, b: i128, c: bool, d: u128) -> i128`, answering `b` when `c` and
/// `d`'s bits otherwise, and trapping unless `a` is 7. Neighbours of a
/// different width on both sides of each 128-bit parameter are what show the
/// words land in their own positions.
#[test]
fn wide_parameters_marshal_beside_other_types() {
    let _guard = session();
    let host = host();
    let scalar = |index: u32, tag: i64| {
        vec![
            Instruction::LocalGet(index),
            Instruction::I64Const(0xff),
            Instruction::I64And,
            Instruction::I64Const(tag),
            Instruction::I64Ne,
            Instruction::If(BlockType::Empty),
            Instruction::Unreachable,
            Instruction::End,
            Instruction::LocalGet(index),
            Instruction::I64Const(32),
            Instruction::I64ShrU,
            Instruction::I32WrapI64,
        ]
    };
    let boolean = vec![
        Instruction::LocalGet(2),
        Instruction::I64Const(0xff),
        Instruction::I64And,
        Instruction::I32WrapI64,
    ];
    // Inner locals: 0 the pointer, 1 `a`, 2-3 `b`, 4 `c`, 5-6 `d`.
    let mut inner = vec![
        Instruction::LocalGet(1),
        Instruction::I32Const(7),
        Instruction::I32Ne,
        Instruction::If(BlockType::Empty),
        Instruction::Unreachable,
        Instruction::End,
        Instruction::LocalGet(4),
        Instruction::If(BlockType::Empty),
    ];
    inner.extend(store_pair(2, 3));
    inner.push(Instruction::Else);
    inner.extend(store_pair(5, 6));
    inner.push(Instruction::End);
    let wasm = returning_wide(
        vec![scalar(0, 4), unwrap_wide(1, true), boolean, unwrap_wide(3, false)],
        &[
            ValType::I32,
            ValType::I64,
            ValType::I64,
            ValType::I32,
            ValType::I64,
            ValType::I64,
        ],
        &inner,
        true,
    );
    let contract = upload(&host, &wasm).expect("module uploads");
    for (b, d) in [(-3i128, 9u128), (i128::MIN, 1 << 100), (-1, u128::MAX >> 1), (1 << 90, 0)] {
        for (c, expected) in [(true, b), (false, d.cast_signed())] {
            let args =
                [u32_val(7), Wide::I(b).val(&host), bool_val(c), Wide::U(d).val(&host)];
            let answer = call(&host, contract, "f", &args).expect("invocation succeeds");
            assert_eq!(read(&host, answer).1, Wide::I(expected), "b={b} c={c} d={d}");
        }
    }
}

/// A method that only takes a 128-bit value needs no memory and no result slot.
#[test]
fn a_wide_parameter_alone_needs_no_memory() {
    let _guard = session();
    let host = host();
    let mut wrapper = unwrap_wide(0, false);
    wrapper.extend([
        Instruction::Call(IMPORTED),
        Instruction::I64ExtendI32U,
        Instruction::I64Const(32),
        Instruction::I64Shl,
        Instruction::I64Const(4),
        Instruction::I64Or,
    ]);
    let wasm = importing_module()
        .func(FuncDef::internal(
            vec![ValType::I64, ValType::I64],
            vec![ValType::I32],
            body(&[], &[Instruction::LocalGet(1), Instruction::I32WrapI64]),
        ))
        .func(FuncDef::exported(
            "f",
            vec![ValType::I64],
            vec![ValType::I64],
            body(&[], &wrapper),
        ))
        .finish();
    let contract = upload(&host, &wasm).expect("module uploads");
    for (value, high) in [(Wide::U(5), 0), (Wide::U(42 << 64), 42)] {
        let answer = call(&host, contract, "f", &[value.val(&host)]).expect("invokes");
        assert_eq!(decode(answer), Decoded::U32(high));
    }
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

/// A word of any other tag traps on the guard, the other 128-bit type's two
/// forms included.
#[test]
fn an_argument_of_another_type_traps_on_the_guard() {
    let _guard = session();
    for (signed, others) in [
        (false, [Wide::I(1), Wide::I(i128::MIN)]),
        (true, [Wide::U(1), Wide::U(u128::MAX)]),
    ] {
        let wasm = identity(signed);
        let refused = |label: &str, arg: ArgumentOn<'_>| {
            let rendered = refusal(&wasm, arg);
            assert!(
                rendered.contains("Error(WasmVm, InvalidAction)")
                    && rendered.contains("UnreachableCodeReached"),
                "signed={signed} {label}: {rendered}"
            );
        };
        for arg in [void_val(), u32_val(7), i32_val(7), bool_val(true)] {
            refused(&format!("{arg:?}"), &|_| arg);
        }
        for other in others {
            refused(&format!("{other:?}"), &|host| other.val(host));
        }
    }
}

/// Without the guard the host refuses the word itself, with another error: the
/// conversion checks the tag of what it is handed. The guard is what makes a
/// mistyped 128-bit argument fail the way every other mistyped argument does.
#[test]
fn without_the_guard_the_conversion_refuses_the_word_itself() {
    let _guard = session();
    let wasm = importing_module()
        .func(FuncDef::exported(
            "f",
            vec![ValType::I64],
            vec![ValType::I64],
            body(
                &[],
                &[
                    Instruction::LocalGet(0),
                    Instruction::Call(U128_CONVERSIONS.to_lo64),
                    Instruction::Drop,
                    Instruction::I64Const(2),
                ],
            ),
        ))
        .finish();
    let control_host = host();
    let contract = upload(&control_host, &wasm).expect("module uploads");
    let control = call(&control_host, contract, "f", &[Wide::U(u128::MAX).val(&control_host)])
        .expect("invokes");
    assert_eq!(decode(control), Decoded::Void);
    // A `u128` in its small form is refused too: the conversion takes objects
    // only, so an unwrap has to tell the two forms apart before it calls.
    let cases: [(&str, ArgumentOn<'_>); 3] = [
        ("void", &|_| void_val()),
        ("a small u128", &|host| Wide::U(1).val(host)),
        ("an i128 object", &|host| Wide::I(i128::MIN).val(host)),
    ];
    for (label, arg) in cases {
        let rendered = refusal(&wasm, arg);
        assert!(
            rendered.contains("Error(Value, InvalidInput)")
                && rendered.contains("VM call trapped with HostError")
                && !rendered.contains("UnreachableCodeReached"),
            "{label}: {rendered}"
        );
    }
}

/// A word tagged as an object whose handle names none never reaches a contract.
#[test]
fn a_forged_object_handle_is_refused_before_dispatch() {
    let _guard = session();
    let host = host();
    let contract = upload(&host, &identity(false)).expect("module uploads");
    let before = fn_call_events(&host);
    let forged = Val::from_payload((0xffff_u64 << 32) | TAG_U128_OBJECT);
    let rendered = match call(&host, contract, "f", &[forged]) {
        Ok(val) => panic!("expected a refusal, got {:?}", decode(val)),
        Err(err) => describe(&err),
    };
    assert!(
        rendered.contains("Error(Value, InvalidInput)")
            && rendered.contains("unknown object reference"),
        "{rendered}"
    );
    assert_eq!(fn_call_events(&host), before, "the contract is never entered");
}

/// An import is resolved at upload, against the host's own name and signature,
/// so a wrong one is refused there even when no method calls it.
#[test]
fn an_import_the_host_does_not_define_is_refused_at_upload() {
    let _guard = session();
    let module = |module: &str, field: &str, params: Vec<ValType>| {
        ContractModule::new()
            .import(module, field, params, vec![ValType::I64])
            .func(FuncDef::exported(
                "f",
                vec![],
                vec![ValType::I64],
                body(&[], &[Instruction::I64Const(2)]),
            ))
            .finish()
    };
    upload(&host(), &module("i", "4", vec![ValType::I64])).expect("the control uploads");
    for (label, wasm, reason) in [
        ("an unknown field", module("i", "zz", vec![ValType::I64]), "MissingDefinition"),
        ("an unknown module", module("int", "4", vec![ValType::I64]), "MissingDefinition"),
        (
            "the documented name",
            module("i", "obj_to_u128_lo64", vec![ValType::I64]),
            "MissingDefinition",
        ),
        ("a second parameter", module("i", "4", vec![ValType::I64; 2]), "FuncTypeMismatch"),
        ("an i32 parameter", module("i", "4", vec![ValType::I32]), "FuncTypeMismatch"),
    ] {
        let rendered = describe(&upload(&host(), &wasm).expect_err(label));
        assert!(
            rendered.contains("Error(WasmVm, InvalidAction)") && rendered.contains(reason),
            "{label}: {rendered}"
        );
    }
}
