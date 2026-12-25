//! The compiler's exact compile-time integer.
//!
//! Every pass that computes with a source value before the program runs — the
//! module-constant evaluator, the analysis rules that fold literals, the range
//! analysis, the code generator and the specification translator — computes with
//! [`ConstInt`]. It holds every integer in `-(2^128 - 1)..=2^128 - 1`: every
//! value of every integer type, and the negation of each.
//!
//! Exact arithmetic is checked: a sum, difference or product outside that range
//! is `None`, which a caller reports as a result beyond the 128-bit range rather
//! than as a figure. The result a machine operator leaves is a different
//! question, answered by the `wrapping_*_at` operations, which compute on
//! two's-complement bits and keep a type's low bits. They never go through the
//! exact result, which for two 128-bit operands need not fit.

use core::cmp::Ordering;
use core::fmt;
use core::ops::Neg;

use crate::type_info::NumberType;

/// An integer in `-(2^128 - 1)..=2^128 - 1`, held as a sign and a magnitude.
///
/// Zero is never negative, so two equal values have one representation and the
/// derived equality is the integers' equality.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstInt {
    negative: bool,
    magnitude: u128,
}

impl ConstInt {
    pub const ZERO: ConstInt = ConstInt {
        negative: false,
        magnitude: 0,
    };

    /// The largest value: `2^128 - 1`.
    pub const MAX: ConstInt = ConstInt {
        negative: false,
        magnitude: u128::MAX,
    };

    /// The smallest value: `-(2^128 - 1)`.
    pub const MIN: ConstInt = ConstInt {
        negative: true,
        magnitude: u128::MAX,
    };

    /// The value with this sign and magnitude, with a negative zero read as
    /// zero.
    #[must_use]
    const fn new(negative: bool, magnitude: u128) -> Self {
        ConstInt {
            negative: negative && magnitude != 0,
            magnitude,
        }
    }

    /// The decimal integer `text` spells, or `None` when it spells none or one
    /// outside the range.
    ///
    /// Accepts what `str::parse` accepts for a Rust integer: an optional `-` or
    /// `+` followed by one or more ASCII digits, and nothing else. A negative
    /// literal reaches here with its `-` glued on, so `-128` is one value.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (negative, digits) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        if digits.is_empty() {
            return None;
        }
        let mut magnitude: u128 = 0;
        for byte in digits.bytes() {
            if !byte.is_ascii_digit() {
                return None;
            }
            magnitude = magnitude
                .checked_mul(10)?
                .checked_add(u128::from(byte - b'0'))?;
        }
        Some(Self::new(negative, magnitude))
    }

    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.negative
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.magnitude == 0
    }

    /// The absolute value.
    #[must_use]
    pub const fn magnitude(self) -> u128 {
        self.magnitude
    }

    /// The value as an `i128`, or `None` when it is outside `i128`'s range.
    #[must_use]
    pub fn to_i128(self) -> Option<i128> {
        if self.negative {
            0_i128.checked_sub_unsigned(self.magnitude)
        } else {
            i128::try_from(self.magnitude).ok()
        }
    }

    /// The value as a `u128`, or `None` when it is negative.
    #[must_use]
    pub const fn to_u128(self) -> Option<u128> {
        if self.negative {
            None
        } else {
            Some(self.magnitude)
        }
    }

    /// `self + rhs`, or `None` when the sum is outside the range.
    #[must_use]
    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        if self.negative == rhs.negative {
            let magnitude = self.magnitude.checked_add(rhs.magnitude)?;
            return Some(Self::new(self.negative, magnitude));
        }
        // Opposite signs: the result takes the sign of the larger magnitude, and
        // its magnitude is the difference, which always fits.
        Some(if self.magnitude >= rhs.magnitude {
            Self::new(self.negative, self.magnitude - rhs.magnitude)
        } else {
            Self::new(rhs.negative, rhs.magnitude - self.magnitude)
        })
    }

    /// `self - rhs`, or `None` when the difference is outside the range.
    #[must_use]
    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.checked_add(-rhs)
    }

    /// `self * rhs`, or `None` when the product is outside the range.
    #[must_use]
    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let magnitude = self.magnitude.checked_mul(rhs.magnitude)?;
        Some(Self::new(self.negative != rhs.negative, magnitude))
    }

    /// `self / rhs` rounded toward zero, as the machine's `div` rounds, or
    /// `None` for a zero divisor.
    #[must_use]
    pub fn div_trunc(self, rhs: Self) -> Option<Self> {
        let magnitude = self.magnitude.checked_div(rhs.magnitude)?;
        Some(Self::new(self.negative != rhs.negative, magnitude))
    }

    /// The remainder of [`Self::div_trunc`], which takes the dividend's sign, as
    /// the machine's `rem` does, or `None` for a zero divisor.
    #[must_use]
    pub fn rem_trunc(self, rhs: Self) -> Option<Self> {
        let magnitude = self.magnitude.checked_rem(rhs.magnitude)?;
        Some(Self::new(self.negative, magnitude))
    }

    /// The value modulo `2^128`, as two's-complement bits.
    #[must_use]
    pub const fn twos_complement(self) -> u128 {
        if self.negative {
            self.magnitude.wrapping_neg()
        } else {
            self.magnitude
        }
    }

    /// [`Self::twos_complement`] as its low and high 64-bit halves.
    #[must_use]
    pub const fn twos_complement_halves(self) -> (u64, u64) {
        let bits = self.twos_complement();
        #[allow(clippy::cast_possible_truncation)]
        (bits as u64, (bits >> 64) as u64)
    }

    /// The value of `number` whose two's-complement bits are the low
    /// `number.bits()` bits of `bits`, read at `number`'s signedness.
    #[must_use]
    pub fn from_twos_complement(bits: u128, number: NumberType) -> Self {
        let width = number.bits();
        let mask = u128::MAX >> (128 - width);
        let low = bits & mask;
        let sign_bit = 1_u128 << (width - 1);
        if number.is_signed() && low & sign_bit != 0 {
            Self::new(true, low.wrapping_neg() & mask)
        } else {
            Self::new(false, low)
        }
    }

    /// The value reduced to `number`'s range by two's-complement wrapping, as
    /// the machine leaves it: the low `number.bits()` bits, read at `number`'s
    /// signedness.
    #[must_use]
    pub fn wrap_into(self, number: NumberType) -> Self {
        Self::from_twos_complement(self.twos_complement(), number)
    }

    /// The result of `number`'s wrapping `+`.
    #[must_use]
    pub fn wrapping_add_at(self, rhs: Self, number: NumberType) -> Self {
        let bits = self.twos_complement().wrapping_add(rhs.twos_complement());
        Self::from_twos_complement(bits, number)
    }

    /// The result of `number`'s wrapping `-`.
    #[must_use]
    pub fn wrapping_sub_at(self, rhs: Self, number: NumberType) -> Self {
        let bits = self.twos_complement().wrapping_sub(rhs.twos_complement());
        Self::from_twos_complement(bits, number)
    }

    /// The result of `number`'s wrapping `*`.
    #[must_use]
    pub fn wrapping_mul_at(self, rhs: Self, number: NumberType) -> Self {
        let bits = self.twos_complement().wrapping_mul(rhs.twos_complement());
        Self::from_twos_complement(bits, number)
    }

    /// The result of `number`'s wrapping unary `-`.
    #[must_use]
    pub fn wrapping_neg_at(self, number: NumberType) -> Self {
        Self::from_twos_complement(self.twos_complement().wrapping_neg(), number)
    }

    /// The result of `number`'s `<<` by `count`, which keeps the low bits. A
    /// count of 128 or more shifts every bit out.
    #[must_use]
    pub fn wrapping_shl_at(self, count: u32, number: NumberType) -> Self {
        let bits = self.twos_complement().checked_shl(count).unwrap_or(0);
        Self::from_twos_complement(bits, number)
    }

    /// The result of `number`'s `>>` by `count`: arithmetic at a signed type,
    /// logical at an unsigned one, on the value read at `number`. A count of 128
    /// or more leaves only the sign.
    #[must_use]
    pub fn shr_at(self, count: u32, number: NumberType) -> Self {
        let value = self.wrap_into(number);
        if value.negative {
            // Rounds toward negative infinity: -m >> c is -(((m - 1) >> c) + 1).
            let shifted = (value.magnitude - 1).checked_shr(count).unwrap_or(0);
            Self::new(true, shifted + 1)
        } else {
            Self::new(false, value.magnitude.checked_shr(count).unwrap_or(0))
        }
    }
}

impl Default for ConstInt {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Neg for ConstInt {
    type Output = ConstInt;

    /// Total: the range is symmetric about zero.
    fn neg(self) -> ConstInt {
        Self::new(!self.negative, self.magnitude)
    }
}

impl Ord for ConstInt {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, false) => self.magnitude.cmp(&other.magnitude),
            (true, true) => other.magnitude.cmp(&self.magnitude),
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
        }
    }
}

impl PartialOrd for ConstInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Decimal, with a leading `-` for a negative value: for a value `i128` holds,
/// exactly what `i128`'s `Display` writes.
impl fmt::Display for ConstInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad_integral(!self.negative, "", &self.magnitude.to_string())
    }
}

/// The same as [`fmt::Display`], so a value reads as the integer it is.
impl fmt::Debug for ConstInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

macro_rules! from_unsigned {
    ($($ty:ty),*) => {$(
        impl From<$ty> for ConstInt {
            fn from(value: $ty) -> Self {
                ConstInt::new(false, u128::from(value))
            }
        }
    )*};
}

macro_rules! from_signed {
    ($($ty:ty),*) => {$(
        impl From<$ty> for ConstInt {
            fn from(value: $ty) -> Self {
                ConstInt::new(value < 0, u128::from(value.unsigned_abs()))
            }
        }
    )*};
}

from_unsigned!(u8, u16, u32, u64, u128);
from_signed!(i8, i16, i32, i64, i128);

#[cfg(test)]
mod tests {
    use super::*;

    /// `2^127`: one past `i128::MAX`, the first value `ConstInt` holds that an
    /// `i128` does not.
    const TWO_127: u128 = 1 << 127;

    fn c(value: i128) -> ConstInt {
        ConstInt::from(value)
    }

    fn negated(magnitude: u128) -> ConstInt {
        -ConstInt::from(magnitude)
    }

    /// The value of `number` whose bits are the low bits of `bits`, computed
    /// with Rust's own truncating casts: an oracle independent of
    /// [`ConstInt::from_twos_complement`].
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn cast(bits: u128, number: NumberType) -> ConstInt {
        match number {
            NumberType::I8 => ConstInt::from(bits as i8),
            NumberType::I16 => ConstInt::from(bits as i16),
            NumberType::I32 => ConstInt::from(bits as i32),
            NumberType::I64 => ConstInt::from(bits as i64),
            NumberType::I128 => ConstInt::from(bits as i128),
            NumberType::U8 => ConstInt::from(bits as u8),
            NumberType::U16 => ConstInt::from(bits as u16),
            NumberType::U32 => ConstInt::from(bits as u32),
            NumberType::U64 => ConstInt::from(bits as u64),
            NumberType::U128 => ConstInt::from(bits),
        }
    }

    /// Values on and around every boundary `ConstInt` and `i128` have.
    fn boundary_values() -> Vec<ConstInt> {
        let mut values = vec![
            ConstInt::ZERO,
            c(1),
            c(-1),
            c(2),
            c(-2),
            c(i128::MAX),
            c(i128::MIN),
            c(i128::MIN + 1),
            ConstInt::from(TWO_127),
            ConstInt::from(TWO_127 + 1),
            negated(TWO_127 + 1),
            ConstInt::from(u128::MAX - 1),
            negated(u128::MAX - 1),
            ConstInt::MAX,
            ConstInt::MIN,
        ];
        for &number in NumberType::ALL {
            let range = number.range();
            values.push(*range.start());
            values.push(*range.end());
        }
        values
    }

    #[test]
    fn parse_reads_an_optional_sign_and_digits() {
        assert_eq!(ConstInt::parse("0"), Some(ConstInt::ZERO));
        assert_eq!(ConstInt::parse("5"), Some(c(5)));
        assert_eq!(ConstInt::parse("+5"), Some(c(5)));
        assert_eq!(ConstInt::parse("-5"), Some(c(-5)));
        assert_eq!(ConstInt::parse("007"), Some(c(7)));
        assert_eq!(ConstInt::parse("-007"), Some(c(-7)));
        assert_eq!(ConstInt::parse("-128"), Some(c(-128)));
        assert_eq!(
            ConstInt::parse("-170141183460469231731687303715884105728"),
            Some(c(i128::MIN))
        );
        assert_eq!(
            ConstInt::parse("170141183460469231731687303715884105727"),
            Some(c(i128::MAX))
        );
    }

    #[test]
    fn parse_reads_minus_zero_as_zero() {
        for text in ["-0", "+0", "-000"] {
            let zero = ConstInt::parse(text).unwrap();
            assert_eq!(zero, ConstInt::ZERO, "{text}");
            assert!(!zero.is_negative(), "{text} must not be a negative zero");
            assert!(zero.is_zero(), "{text}");
            assert_eq!(zero.to_string(), "0", "{text}");
        }
    }

    #[test]
    fn parse_reads_the_whole_range_and_nothing_past_it() {
        let two_127 = ConstInt::parse("170141183460469231731687303715884105728").unwrap();
        assert_eq!(two_127.magnitude(), TWO_127);
        assert!(!two_127.is_negative());
        assert_eq!(two_127.to_i128(), None);
        assert_eq!(
            ConstInt::parse("340282366920938463463374607431768211455"),
            Some(ConstInt::MAX)
        );
        assert_eq!(
            ConstInt::parse("-340282366920938463463374607431768211455"),
            Some(ConstInt::MIN)
        );
        assert_eq!(ConstInt::parse("340282366920938463463374607431768211456"), None);
        assert_eq!(ConstInt::parse("-340282366920938463463374607431768211456"), None);
        assert_eq!(ConstInt::parse("3402823669209384634633746074317682114550"), None);
        assert_eq!(ConstInt::parse("999999999999999999999999999999999999999999"), None);
    }

    #[test]
    fn parse_rejects_anything_but_a_sign_and_digits() {
        for text in [
            "", "-", "+", "--5", "+-5", "-+5", "++5", " 5", "5 ", "- 5", "\t5", "1_000", "_1",
            "1.0", "1e3", "0x10", "5a", "a5", "٣", "５", "5-", "+",
        ] {
            assert_eq!(ConstInt::parse(text), None, "{text:?} must not parse");
        }
    }

    #[test]
    fn display_writes_what_i128_writes() {
        for value in [
            0,
            1,
            -1,
            9,
            -10,
            i128::from(i64::MIN),
            i128::from(u64::MAX),
            i128::MAX,
            i128::MIN,
            i128::MIN + 1,
        ] {
            let constant = c(value);
            assert_eq!(constant.to_string(), value.to_string());
            assert_eq!(format!("{constant:?}"), value.to_string());
            for (ours, theirs) in [
                (format!("{constant:>8}"), format!("{value:>8}")),
                (format!("{constant:<8}|"), format!("{value:<8}|")),
                (format!("{constant:^9}"), format!("{value:^9}")),
                (format!("{constant:+}"), format!("{value:+}")),
                (format!("{constant:06}"), format!("{value:06}")),
                (format!("{constant:+06}"), format!("{value:+06}")),
                (format!("{constant:*>5}"), format!("{value:*>5}")),
            ] {
                assert_eq!(ours, theirs, "{value}");
            }
        }
    }

    #[test]
    fn display_writes_values_past_i128() {
        assert_eq!(
            ConstInt::MAX.to_string(),
            "340282366920938463463374607431768211455"
        );
        assert_eq!(
            ConstInt::MIN.to_string(),
            "-340282366920938463463374607431768211455"
        );
        assert_eq!(
            ConstInt::from(TWO_127).to_string(),
            "170141183460469231731687303715884105728"
        );
        assert_eq!(
            format!("{:+}", ConstInt::MAX),
            "+340282366920938463463374607431768211455"
        );
        assert_eq!(format!("{:?}", ConstInt::MIN), ConstInt::MIN.to_string());
    }

    #[test]
    fn every_boundary_value_round_trips_through_its_text() {
        for value in boundary_values() {
            assert_eq!(ConstInt::parse(&value.to_string()), Some(value), "{value}");
        }
    }

    #[test]
    fn order_is_the_integers_order_across_signs_and_at_the_ends() {
        let ascending = [
            ConstInt::MIN,
            negated(u128::MAX - 1),
            negated(TWO_127 + 1),
            c(i128::MIN),
            c(i128::MIN + 1),
            c(-2),
            c(-1),
            ConstInt::ZERO,
            c(1),
            c(2),
            c(i128::MAX),
            ConstInt::from(TWO_127),
            ConstInt::from(u128::MAX - 1),
            ConstInt::MAX,
        ];
        for (i, a) in ascending.iter().enumerate() {
            for (j, b) in ascending.iter().enumerate() {
                assert_eq!(a.cmp(b), i.cmp(&j), "{a} vs {b}");
                assert_eq!(a.partial_cmp(b), Some(i.cmp(&j)), "{a} vs {b}");
                assert_eq!(a == b, i == j, "{a} vs {b}");
            }
        }
        assert_eq!(ascending.iter().min(), Some(&ConstInt::MIN));
        assert_eq!(ascending.iter().max(), Some(&ConstInt::MAX));
    }

    #[test]
    fn order_agrees_with_i128_inside_its_range() {
        let values = [i128::MIN, i128::MIN + 1, -300, -1, 0, 1, 300, i128::MAX - 1, i128::MAX];
        for a in values {
            for b in values {
                assert_eq!(c(a).cmp(&c(b)), a.cmp(&b), "{a} vs {b}");
            }
        }
    }

    #[test]
    fn zero_has_one_representation() {
        assert_eq!(ConstInt::default(), ConstInt::ZERO);
        assert_eq!(-ConstInt::ZERO, ConstInt::ZERO);
        assert!(!(-ConstInt::ZERO).is_negative());
        assert_eq!(c(-0), ConstInt::ZERO);
        assert_eq!(c(5).checked_sub(c(5)), Some(ConstInt::ZERO));
        assert!(!c(-5).checked_add(c(5)).unwrap().is_negative());
        assert!(!c(5).checked_add(c(-5)).unwrap().is_negative());
        assert!(!c(-1).checked_mul(ConstInt::ZERO).unwrap().is_negative());
        assert!(!ConstInt::ZERO.checked_mul(ConstInt::MIN).unwrap().is_negative());
        assert!(!c(-1).div_trunc(c(2)).unwrap().is_negative());
        assert!(!c(1).div_trunc(c(-2)).unwrap().is_negative());
        assert!(!c(-4).rem_trunc(c(2)).unwrap().is_negative());
        assert!(!ConstInt::MIN.rem_trunc(ConstInt::MIN).unwrap().is_negative());
        assert_eq!(c(-4).rem_trunc(c(2)), Some(ConstInt::ZERO));
    }

    #[test]
    fn negation_is_total_and_mirrors_the_ends() {
        assert_eq!(-ConstInt::MAX, ConstInt::MIN);
        assert_eq!(-ConstInt::MIN, ConstInt::MAX);
        assert_eq!(-c(i128::MIN), ConstInt::from(TWO_127));
        assert_eq!(-ConstInt::from(TWO_127), c(i128::MIN));
        for value in boundary_values() {
            assert_eq!(-(-value), value, "{value}");
            assert_eq!((-value).magnitude(), value.magnitude(), "{value}");
            assert_eq!(
                (-value).is_negative(),
                !value.is_zero() && !value.is_negative(),
                "{value}"
            );
        }
    }

    #[test]
    fn checked_add_and_sub_stop_exactly_at_the_ends() {
        let one = c(1);
        assert_eq!(ConstInt::MAX.checked_add(ConstInt::ZERO), Some(ConstInt::MAX));
        assert_eq!(ConstInt::MAX.checked_add(one), None);
        assert_eq!(one.checked_add(ConstInt::MAX), None);
        assert_eq!(ConstInt::MAX.checked_add(c(-1)), Some(ConstInt::from(u128::MAX - 1)));
        assert_eq!(ConstInt::from(u128::MAX - 1).checked_add(one), Some(ConstInt::MAX));
        assert_eq!(ConstInt::MIN.checked_add(c(-1)), None);
        assert_eq!(c(-1).checked_add(ConstInt::MIN), None);
        assert_eq!(negated(u128::MAX - 1).checked_add(c(-1)), Some(ConstInt::MIN));
        assert_eq!(ConstInt::MIN.checked_add(ConstInt::MAX), Some(ConstInt::ZERO));
        assert_eq!(ConstInt::MAX.checked_add(ConstInt::MIN), Some(ConstInt::ZERO));
        assert_eq!(
            ConstInt::from(TWO_127).checked_add(ConstInt::from(TWO_127 - 1)),
            Some(ConstInt::MAX)
        );
        assert_eq!(ConstInt::from(TWO_127).checked_add(ConstInt::from(TWO_127)), None);
        assert_eq!(c(i128::MAX).checked_add(one), Some(ConstInt::from(TWO_127)));
        assert_eq!(c(i128::MIN).checked_add(c(-1)), Some(negated(TWO_127 + 1)));
        assert_eq!(
            c(i128::MIN).checked_add(c(i128::MIN)),
            None,
            "-2^128 is one past the smallest value"
        );
        assert_eq!(
            c(i128::MIN).checked_add(c(i128::MIN + 1)),
            Some(ConstInt::MIN)
        );

        assert_eq!(ConstInt::MAX.checked_sub(one), Some(ConstInt::from(u128::MAX - 1)));
        assert_eq!(ConstInt::MAX.checked_sub(c(-1)), None);
        assert_eq!(ConstInt::MIN.checked_sub(one), None);
        assert_eq!(ConstInt::MIN.checked_sub(c(-1)), Some(negated(u128::MAX - 1)));
        assert_eq!(ConstInt::MAX.checked_sub(ConstInt::MIN), None);
        assert_eq!(ConstInt::MIN.checked_sub(ConstInt::MAX), None);
        assert_eq!(ConstInt::MIN.checked_sub(ConstInt::MIN), Some(ConstInt::ZERO));
        assert_eq!(ConstInt::MAX.checked_sub(ConstInt::MAX), Some(ConstInt::ZERO));
        assert_eq!(ConstInt::ZERO.checked_sub(ConstInt::MAX), Some(ConstInt::MIN));
        assert_eq!(ConstInt::ZERO.checked_sub(ConstInt::MIN), Some(ConstInt::MAX));
        assert_eq!(c(i128::MIN).checked_sub(one), Some(negated(TWO_127 + 1)));
    }

    #[test]
    fn checked_mul_stops_exactly_at_the_ends() {
        let two_64 = ConstInt::from(1_u128 << 64);
        assert_eq!(ConstInt::MAX.checked_mul(c(1)), Some(ConstInt::MAX));
        assert_eq!(ConstInt::MAX.checked_mul(c(-1)), Some(ConstInt::MIN));
        assert_eq!(ConstInt::MIN.checked_mul(c(-1)), Some(ConstInt::MAX));
        assert_eq!(ConstInt::MIN.checked_mul(c(1)), Some(ConstInt::MIN));
        assert_eq!(ConstInt::MAX.checked_mul(c(2)), None);
        assert_eq!(ConstInt::MIN.checked_mul(c(2)), None);
        assert_eq!(ConstInt::MIN.checked_mul(c(-2)), None);
        assert_eq!(ConstInt::MAX.checked_mul(ConstInt::MAX), None);
        assert_eq!(ConstInt::MIN.checked_mul(ConstInt::MAX), None);
        assert_eq!(two_64.checked_mul(two_64), None);
        assert_eq!(
            two_64.checked_mul(ConstInt::from(u64::MAX)),
            Some(ConstInt::from(u128::MAX - u128::from(u64::MAX)))
        );
        assert_eq!(
            ConstInt::from(u64::MAX).checked_mul(ConstInt::from(u64::MAX)),
            Some(ConstInt::from(u128::from(u64::MAX) * u128::from(u64::MAX)))
        );
        assert_eq!(
            c(i128::MIN).checked_mul(c(i128::MIN)),
            None,
            "2^254 is past the range"
        );
        assert_eq!(c(i128::MIN).checked_mul(c(-1)), Some(ConstInt::from(TWO_127)));
        assert_eq!(c(i128::MIN).checked_mul(c(2)), None, "-2^128 is past the range");
        assert_eq!(ConstInt::from(TWO_127).checked_mul(c(-2)), None);
    }

    #[test]
    fn checked_arithmetic_agrees_with_i128_where_i128_has_the_answer() {
        let values = [
            0,
            1,
            -1,
            7,
            -7,
            i128::from(i64::MIN),
            i128::from(u64::MAX),
            i128::MAX,
            i128::MIN,
            i128::MAX - 1,
            i128::MIN + 1,
        ];
        for a in values {
            for b in values {
                if let Some(sum) = a.checked_add(b) {
                    assert_eq!(c(a).checked_add(c(b)), Some(c(sum)), "{a} + {b}");
                }
                if let Some(difference) = a.checked_sub(b) {
                    assert_eq!(c(a).checked_sub(c(b)), Some(c(difference)), "{a} - {b}");
                }
                if let Some(product) = a.checked_mul(b) {
                    assert_eq!(c(a).checked_mul(c(b)), Some(c(product)), "{a} * {b}");
                }
                if let Some(quotient) = a.checked_div(b) {
                    assert_eq!(c(a).div_trunc(c(b)), Some(c(quotient)), "{a} / {b}");
                }
                if let Some(remainder) = a.checked_rem(b) {
                    assert_eq!(c(a).rem_trunc(c(b)), Some(c(remainder)), "{a} % {b}");
                }
            }
        }
    }

    #[test]
    fn division_truncates_toward_zero_at_every_sign() {
        for (a, b, quotient, remainder) in [
            (7, 2, 3, 1),
            (-7, 2, -3, -1),
            (7, -2, -3, 1),
            (-7, -2, 3, -1),
            (6, 3, 2, 0),
            (-6, 3, -2, 0),
            (1, 2, 0, 1),
            (-1, 2, 0, -1),
            (0, -5, 0, 0),
        ] {
            assert_eq!(c(a).div_trunc(c(b)), Some(c(quotient)), "{a} / {b}");
            assert_eq!(c(a).rem_trunc(c(b)), Some(c(remainder)), "{a} % {b}");
        }
        assert_eq!(c(i128::MIN).div_trunc(c(-1)), Some(ConstInt::from(TWO_127)));
        assert_eq!(c(i128::MIN).rem_trunc(c(-1)), Some(ConstInt::ZERO));
        assert_eq!(ConstInt::MAX.div_trunc(ConstInt::MIN), Some(c(-1)));
        assert_eq!(ConstInt::MIN.div_trunc(ConstInt::MAX), Some(c(-1)));
        assert_eq!(ConstInt::MIN.div_trunc(c(1)), Some(ConstInt::MIN));
        assert_eq!(ConstInt::MAX.div_trunc(c(-1)), Some(ConstInt::MIN));
        assert_eq!(
            ConstInt::MAX.rem_trunc(ConstInt::from(TWO_127)),
            Some(ConstInt::from(TWO_127 - 1))
        );
        assert_eq!(
            ConstInt::MIN.rem_trunc(ConstInt::from(TWO_127)),
            Some(negated(TWO_127 - 1))
        );
        assert_eq!(
            ConstInt::MIN.rem_trunc(negated(TWO_127)),
            Some(negated(TWO_127 - 1))
        );
    }

    #[test]
    fn division_by_zero_has_no_value() {
        for value in boundary_values() {
            assert_eq!(value.div_trunc(ConstInt::ZERO), None, "{value} / 0");
            assert_eq!(value.rem_trunc(ConstInt::ZERO), None, "{value} % 0");
        }
    }

    #[test]
    fn from_holds_every_primitive_at_both_ends() {
        let cases: [(ConstInt, String); 20] = [
            (u8::MIN.into(), u8::MIN.to_string()),
            (u8::MAX.into(), u8::MAX.to_string()),
            (u16::MIN.into(), u16::MIN.to_string()),
            (u16::MAX.into(), u16::MAX.to_string()),
            (u32::MIN.into(), u32::MIN.to_string()),
            (u32::MAX.into(), u32::MAX.to_string()),
            (u64::MIN.into(), u64::MIN.to_string()),
            (u64::MAX.into(), u64::MAX.to_string()),
            (u128::MIN.into(), u128::MIN.to_string()),
            (u128::MAX.into(), u128::MAX.to_string()),
            (i8::MIN.into(), i8::MIN.to_string()),
            (i8::MAX.into(), i8::MAX.to_string()),
            (i16::MIN.into(), i16::MIN.to_string()),
            (i16::MAX.into(), i16::MAX.to_string()),
            (i32::MIN.into(), i32::MIN.to_string()),
            (i32::MAX.into(), i32::MAX.to_string()),
            (i64::MIN.into(), i64::MIN.to_string()),
            (i64::MAX.into(), i64::MAX.to_string()),
            (i128::MIN.into(), i128::MIN.to_string()),
            (i128::MAX.into(), i128::MAX.to_string()),
        ];
        for (value, text) in cases {
            assert_eq!(value.to_string(), text);
            assert_eq!(value.is_negative(), text.starts_with('-'), "{text}");
        }
        assert_eq!(ConstInt::from(u128::MAX), ConstInt::MAX);
        assert_eq!(ConstInt::from(i128::MIN).magnitude(), TWO_127);
        assert_eq!(ConstInt::from(-1_i8), ConstInt::from(-1_i128));
        assert_eq!(ConstInt::from(255_u8), ConstInt::from(255_i64));
    }

    #[test]
    fn to_i128_and_to_u128_answer_only_inside_their_ranges() {
        assert_eq!(c(i128::MIN).to_i128(), Some(i128::MIN));
        assert_eq!(c(i128::MAX).to_i128(), Some(i128::MAX));
        assert_eq!(c(-1).to_i128(), Some(-1));
        assert_eq!(ConstInt::ZERO.to_i128(), Some(0));
        assert_eq!(ConstInt::from(TWO_127).to_i128(), None);
        assert_eq!(negated(TWO_127 + 1).to_i128(), None);
        assert_eq!(ConstInt::MAX.to_i128(), None);
        assert_eq!(ConstInt::MIN.to_i128(), None);

        assert_eq!(ConstInt::ZERO.to_u128(), Some(0));
        assert_eq!(c(i128::MAX).to_u128(), Some(TWO_127 - 1));
        assert_eq!(ConstInt::from(TWO_127).to_u128(), Some(TWO_127));
        assert_eq!(ConstInt::MAX.to_u128(), Some(u128::MAX));
        assert_eq!(c(-1).to_u128(), None);
        assert_eq!(c(i128::MIN).to_u128(), None);
        assert_eq!(ConstInt::MIN.to_u128(), None);

        assert_eq!(ConstInt::MIN.magnitude(), u128::MAX);
        assert!(ConstInt::MIN.is_negative());
        assert!(!ConstInt::MIN.is_zero());
        assert!(ConstInt::ZERO.is_zero());
    }

    #[test]
    #[allow(clippy::cast_sign_loss)]
    fn twos_complement_is_the_value_modulo_two_to_the_128() {
        assert_eq!(ConstInt::ZERO.twos_complement_halves(), (0, 0));
        assert_eq!(c(1).twos_complement_halves(), (1, 0));
        assert_eq!(c(-1).twos_complement_halves(), (u64::MAX, u64::MAX));
        assert_eq!(ConstInt::from(1_u128 << 64).twos_complement_halves(), (0, 1));
        assert_eq!(negated(1 << 64).twos_complement_halves(), (0, u64::MAX));
        assert_eq!(c(i128::MIN).twos_complement_halves(), (0, 1 << 63));
        assert_eq!(ConstInt::from(TWO_127).twos_complement_halves(), (0, 1 << 63));
        assert_eq!(c(i128::MAX).twos_complement_halves(), (u64::MAX, u64::MAX >> 1));
        assert_eq!(ConstInt::MAX.twos_complement_halves(), (u64::MAX, u64::MAX));
        assert_eq!(ConstInt::MIN.twos_complement_halves(), (1, 0));
        for value in [0, 1, -1, 255, -256, i128::from(i64::MIN), i128::MIN, i128::MAX] {
            assert_eq!(c(value).twos_complement(), value as u128, "{value}");
        }
    }

    #[test]
    fn from_twos_complement_reads_the_low_bits_at_the_types_signedness() {
        for &number in NumberType::ALL {
            let range = number.range();
            let width = number.bits();
            let mask = u128::MAX >> (128 - width);
            let sign_bit = 1_u128 << (width - 1);
            let name = number.as_str();
            assert_eq!(ConstInt::from_twos_complement(0, number), ConstInt::ZERO, "{name}");
            assert_eq!(ConstInt::from_twos_complement(1, number), c(1), "{name}");
            let all_ones = ConstInt::from_twos_complement(mask, number);
            let sign_only = ConstInt::from_twos_complement(sign_bit, number);
            let below_sign = ConstInt::from_twos_complement(sign_bit - 1, number);
            if number.is_signed() {
                assert_eq!(all_ones, c(-1), "{name}");
                assert_eq!(sign_only, *range.start(), "{name}");
            } else {
                assert_eq!(all_ones, *range.end(), "{name}");
                assert_eq!(sign_only, ConstInt::from(sign_bit), "{name}");
            }
            assert_eq!(below_sign, ConstInt::from(sign_bit - 1), "{name}");
            for high in [0, 1, mask, u128::MAX] {
                let garbage = high.checked_shl(width).unwrap_or(0);
                for low in [0, 1, sign_bit - 1, sign_bit, mask] {
                    assert_eq!(
                        ConstInt::from_twos_complement(garbage | low, number),
                        cast(low, number),
                        "{name}: bits above the width must be ignored"
                    );
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn from_twos_complement_agrees_with_a_cast_at_every_eight_bit_pattern() {
        for low in 0..=255_u128 {
            for high in [0, 0xAB00, u128::MAX << 8] {
                for number in [NumberType::I8, NumberType::U8] {
                    assert_eq!(
                        ConstInt::from_twos_complement(high | low, number),
                        cast(low, number),
                        "{low} at {}",
                        number.as_str()
                    );
                }
            }
        }
    }

    #[test]
    fn wrap_into_reduces_to_every_types_range() {
        for &number in NumberType::ALL {
            let range = number.range();
            let (min, max) = (*range.start(), *range.end());
            let name = number.as_str();
            assert_eq!(min.wrap_into(number), min, "{name} min");
            assert_eq!(max.wrap_into(number), max, "{name} max");
            assert_eq!(ConstInt::ZERO.wrap_into(number), ConstInt::ZERO, "{name}");
            assert_eq!(min.checked_sub(c(1)).unwrap().wrap_into(number), max, "{name} min-1");
            if number == NumberType::U128 {
                assert_eq!(max.checked_add(c(1)), None, "u128::MAX + 1 is 2^128, past the range");
            } else {
                let past = max.checked_add(c(1)).unwrap();
                assert_eq!(past.wrap_into(number), min, "{name} max+1");
            }
            if number.bits() < 128 {
                let span = ConstInt::from(1_u128 << number.bits());
                assert_eq!(span.wrap_into(number), ConstInt::ZERO, "{name} 2^bits");
                assert_eq!((-span).wrap_into(number), ConstInt::ZERO, "{name} -2^bits");
                assert_eq!(
                    max.checked_add(span).unwrap().wrap_into(number),
                    max,
                    "{name} max+2^bits"
                );
            } else {
                let below_span = ConstInt::MAX;
                let want = if number.is_signed() { c(-1) } else { max };
                assert_eq!(below_span.wrap_into(number), want, "{name} 2^bits-1");
                assert_eq!((-below_span).wrap_into(number), c(1), "{name} -(2^bits-1)");
                assert_eq!(
                    max.checked_sub(ConstInt::MAX).unwrap().wrap_into(number),
                    min,
                    "{name} max-(2^bits-1) is max+1 modulo 2^bits"
                );
            }
            for value in boundary_values() {
                let wrapped = value.wrap_into(number);
                assert!(range.contains(&wrapped), "{value} at {name} is {wrapped}");
                assert_eq!(wrapped, cast(value.twos_complement(), number), "{value} at {name}");
            }
            if number.is_signed() {
                assert_eq!(ConstInt::MAX.wrap_into(number), c(-1), "{name}");
                assert_eq!(c(-1).wrap_into(number), c(-1), "{name}");
            } else {
                assert_eq!(ConstInt::MAX.wrap_into(number), max, "{name}");
                assert_eq!(c(-1).wrap_into(number), max, "{name}");
            }
            assert_eq!(ConstInt::MIN.wrap_into(number), c(1), "{name}");
            let (two_127, minus_two_127) = match number {
                NumberType::I128 => (c(i128::MIN), c(i128::MIN)),
                NumberType::U128 => (ConstInt::from(TWO_127), ConstInt::from(TWO_127)),
                _ => (ConstInt::ZERO, ConstInt::ZERO),
            };
            assert_eq!(ConstInt::from(TWO_127).wrap_into(number), two_127, "{name}");
            assert_eq!(c(i128::MIN).wrap_into(number), minus_two_127, "{name}");
        }
    }

    /// Operands whose exact sum, difference or product is past the range: the
    /// checked operation has no answer, and the wrapping one still has the
    /// machine's, which depends only on the operands' low bits.
    #[test]
    fn wrapping_results_survive_an_exact_result_past_the_range() {
        let (max, min) = (ConstInt::MAX, ConstInt::MIN);
        assert_eq!(max.checked_add(max), None);
        assert_eq!(min.checked_add(min), None);
        assert_eq!(max.checked_sub(min), None);
        assert_eq!(min.checked_sub(max), None);
        assert_eq!(max.checked_mul(max), None);
        assert_eq!(min.checked_mul(max), None);
        for &number in NumberType::ALL {
            let name = number.as_str();
            assert_eq!(
                max.wrapping_add_at(max, number),
                cast(u128::MAX.wrapping_add(u128::MAX), number),
                "{name}"
            );
            assert_eq!(max.wrapping_add_at(max, number), c(-2).wrap_into(number), "{name}");
            assert_eq!(min.wrapping_add_at(min, number), c(2), "{name}");
            assert_eq!(max.wrapping_sub_at(min, number), c(-2).wrap_into(number), "{name}");
            assert_eq!(min.wrapping_sub_at(max, number), c(2), "{name}");
            assert_eq!(max.wrapping_mul_at(max, number), c(1), "{name}");
            assert_eq!(min.wrapping_mul_at(min, number), c(1), "{name}");
            assert_eq!(min.wrapping_mul_at(max, number), c(-1).wrap_into(number), "{name}");
            assert_eq!(
                ConstInt::from(u64::MAX).wrapping_mul_at(ConstInt::from(u64::MAX), number),
                cast(u128::from(u64::MAX) * u128::from(u64::MAX), number),
                "{name}"
            );
            assert_eq!(min.wrapping_neg_at(number), c(-1).wrap_into(number), "{name}");
            assert_eq!(max.wrapping_neg_at(number), c(1), "{name}");
        }
    }

    /// Values in the shape the differential tests draw from: a type's ends and
    /// their neighbours, zero and one.
    macro_rules! edge_values {
        ($ty:ty) => {{
            let mut values = vec![
                0 as $ty,
                1 as $ty,
                <$ty>::MIN,
                <$ty>::MAX,
                <$ty>::MIN.wrapping_add(1),
                <$ty>::MAX.wrapping_sub(1),
            ];
            if <$ty>::MIN != 0 {
                values.push((0 as $ty).wrapping_sub(1));
            }
            values
        }};
    }

    /// Asserts every wrapping operation at `$number` against Rust's own on
    /// `$ty` for the pairs in `$pairs`, with shift counts on both sides of the
    /// width and past 128.
    macro_rules! check_against_native {
        ($ty:ty, $number:expr, $pairs:expr) => {{
            let number: NumberType = $number;
            let bits = <$ty>::BITS;
            assert_eq!(bits, number.bits());
            for (a, b) in $pairs {
                let (ca, cb) = (ConstInt::from(a), ConstInt::from(b));
                assert_eq!(ca.wrapping_add_at(cb, number), a.wrapping_add(b).into(), "{a} + {b}");
                assert_eq!(ca.wrapping_sub_at(cb, number), a.wrapping_sub(b).into(), "{a} - {b}");
                assert_eq!(ca.wrapping_mul_at(cb, number), a.wrapping_mul(b).into(), "{a} * {b}");
                assert_eq!(ca.wrapping_neg_at(number), a.wrapping_neg().into(), "-{a}");
                assert_eq!(ca.wrap_into(number), ca, "{a}");
                for count in [0, 1, bits / 2, bits - 1] {
                    assert_eq!(
                        ca.wrapping_shl_at(count, number),
                        (a << count).into(),
                        "{a} << {count}"
                    );
                    assert_eq!(ca.shr_at(count, number), (a >> count).into(), "{a} >> {count}");
                }
                let sign: $ty = if a < (0 as $ty) { (0 as $ty).wrapping_sub(1) } else { 0 as $ty };
                for count in [bits, bits + 1, 127, 128, 129, u32::MAX] {
                    assert_eq!(
                        ca.wrapping_shl_at(count, number),
                        ConstInt::ZERO,
                        "{a} << {count} keeps no bit"
                    );
                    assert_eq!(
                        ca.shr_at(count, number),
                        sign.into(),
                        "{a} >> {count} keeps only the sign"
                    );
                }
            }
        }};
    }

    macro_rules! edge_pairs {
        ($ty:ty) => {{
            let values = edge_values!($ty);
            let mut pairs = Vec::new();
            for &a in &values {
                for &b in &values {
                    pairs.push((a, b));
                }
            }
            pairs
        }};
    }

    #[test]
    fn wrapping_operations_match_native_ones_at_every_edge() {
        check_against_native!(i8, NumberType::I8, edge_pairs!(i8));
        check_against_native!(i16, NumberType::I16, edge_pairs!(i16));
        check_against_native!(i32, NumberType::I32, edge_pairs!(i32));
        check_against_native!(i64, NumberType::I64, edge_pairs!(i64));
        check_against_native!(u8, NumberType::U8, edge_pairs!(u8));
        check_against_native!(u16, NumberType::U16, edge_pairs!(u16));
        check_against_native!(u32, NumberType::U32, edge_pairs!(u32));
        check_against_native!(u64, NumberType::U64, edge_pairs!(u64));
    }

    /// A deterministic xorshift64 stream, so the sample is the same on every
    /// run and needs no dependency.
    fn xorshift_stream(seed: u64, length: usize) -> Vec<u64> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            })
            .collect()
    }

    macro_rules! stream_pairs {
        ($ty:ty, $seed:expr) => {{
            let stream = xorshift_stream($seed, 512);
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            let pairs: Vec<($ty, $ty)> = stream
                .chunks(2)
                .map(|pair| (pair[0] as $ty, (pair[1] >> (pair[0] % 64)) as $ty))
                .collect();
            pairs
        }};
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn wrapping_operations_match_native_ones_on_a_pseudorandom_sample() {
        check_against_native!(i8, NumberType::I8, stream_pairs!(i8, 1));
        check_against_native!(i16, NumberType::I16, stream_pairs!(i16, 2));
        check_against_native!(i32, NumberType::I32, stream_pairs!(i32, 3));
        check_against_native!(i64, NumberType::I64, stream_pairs!(i64, 4));
        check_against_native!(u8, NumberType::U8, stream_pairs!(u8, 5));
        check_against_native!(u16, NumberType::U16, stream_pairs!(u16, 6));
        check_against_native!(u32, NumberType::U32, stream_pairs!(u32, 7));
        check_against_native!(u64, NumberType::U64, stream_pairs!(u64, 8));
    }

    /// `a` and the values `ConstInt` holds that differ from it by a multiple of
    /// `2^bits`. At 128 bits the span is past the range, and the one alias left
    /// is the value of the opposite sign, `a - 2^128` or `a + 2^128`.
    fn aliases_modulo_the_width(a: ConstInt, number: NumberType) -> Vec<ConstInt> {
        if number.bits() < 128 {
            let span = ConstInt::from(1_u128 << number.bits());
            let far = a.checked_add(span).unwrap();
            let farther = a.checked_sub(span).unwrap().checked_sub(span).unwrap();
            vec![far, farther]
        } else if a.is_negative() {
            vec![ConstInt::from(a.twos_complement())]
        } else {
            vec![negated(a.magnitude().wrapping_neg())]
        }
    }

    #[test]
    fn the_128_bit_aliases_are_the_values_of_the_opposite_sign() {
        assert_eq!(aliases_modulo_the_width(c(3), NumberType::U128), vec![negated(u128::MAX - 2)]);
        assert_eq!(
            aliases_modulo_the_width(c(-3), NumberType::I128),
            vec![ConstInt::from(u128::MAX - 2)]
        );
        assert_eq!(aliases_modulo_the_width(ConstInt::MAX, NumberType::U128), vec![c(-1)]);
        assert_eq!(
            aliases_modulo_the_width(c(i128::MAX), NumberType::I128),
            vec![negated(TWO_127 + 1)]
        );
    }

    /// A wrapping operation reads its operands at the type, so an operand
    /// outside the type's range acts as the value of the type it wraps to.
    #[test]
    fn wrapping_operations_read_operands_modulo_the_width() {
        for &number in NumberType::ALL {
            let name = number.as_str();
            for a in [c(3), c(-3), *number.range().end()] {
                for b in [c(5), c(-7)] {
                    for alias in aliases_modulo_the_width(a, number) {
                        assert_eq!(
                            alias.wrapping_add_at(b, number),
                            a.wrapping_add_at(b, number),
                            "{name}"
                        );
                        assert_eq!(
                            alias.wrapping_sub_at(b, number),
                            a.wrapping_sub_at(b, number),
                            "{name}"
                        );
                        assert_eq!(
                            alias.wrapping_mul_at(b, number),
                            a.wrapping_mul_at(b, number),
                            "{name}"
                        );
                        assert_eq!(
                            alias.wrapping_neg_at(number),
                            a.wrapping_neg_at(number),
                            "{name}"
                        );
                        assert_eq!(alias.shr_at(1, number), a.shr_at(1, number), "{name}");
                        assert_eq!(
                            alias.wrapping_shl_at(1, number),
                            a.wrapping_shl_at(1, number),
                            "{name}"
                        );
                    }
                }
            }
        }
        assert_eq!(c(255).shr_at(1, NumberType::I8), c(-1));
        assert_eq!(c(-1).shr_at(1, NumberType::U8), c(127));
        assert_eq!(c(-1).shr_at(0, NumberType::U64), ConstInt::from(u64::MAX));
        assert_eq!(c(128).wrapping_shl_at(0, NumberType::I8), c(-128));
    }
}
