// `*`, `/` and `%` on `u128` and `i128`, measured against Rust's own 128-bit
// integers (#559).
//
// The three operators call routines the module synthesizes: a product traps at
// its call site on the overflow flag its routine returns, or drops it under
// `wrapping(...)`; a quotient or a remainder traps before its call on a zero
// divisor, and an `i128` quotient on `i128::MIN / -1`, under either mode. The
// routines themselves — their bytes, their placement, their isolation — are
// `wide_runtime.rs`; this file is the operators as a program sees them:
//
// - `trap_matrix`: products at their overflow boundaries, every vector written
//   out with its answer and checked against Rust first, with the values beside
//   each boundary returning;
// - `differential`: every operator in both modes over an edge-value cross
//   product and a stream shaped so every path of every routine is taken, as
//   results through the result pointer and as `u64` projections of each word;
// - `division`: zero divisors under both modes, `i128::MIN / -1` and
//   `i128::MIN % -1`, the four sign combinations, and the divisors at the
//   word boundary;
// - `digit_corrections`: divisors that fit one word but not 32 bits, over
//   dividends whose quotient digits are estimated right, one too large and two
//   too large, and the divisors and remainders where the division changes path;
// - `nesting`: operands that are themselves products, quotients, remainders
//   and 128-bit calls, in every position a value can take;
// - `issue_arithmetic`: the voting-power step the issue was written for, run
//   as executable code over a stream;
// - `frames`: the staging region a product or a division gives its function,
//   and that a remainder never lands in a caller's frame;
// - `checked_listing`, `shapes` and `marks`: which functions are listed as
//   guarded, what the call sites emit, and the lowering's coverage marks.
//
// Every source is spelled through `checked` and `wrapping`, which read the
// language's default mode, so the assertions hold at either polarity.

/// The `{T}` of `template` replaced by `ty`.
#[cfg(test)]
fn fill(template: &str, ty: &str) -> String {
    template.replace("{T}", ty)
}

/// The module every operator test runs: for each operator of each type, a
/// function returning the 128-bit result through the result pointer, and two
/// returning its low and its high word as a `u64`.
///
/// The functions are named `{u,i}{op}{mode}`: `mul` checked and `mul_w`
/// wrapping; `div` and `rem` written bare, `_c` inside a checked annotation and
/// `_w` inside a wrapping one, each of the last two subtracting zero so the
/// annotation governs something. The projections take `_lo` and `_hi` on top.
#[cfg(test)]
fn operator_source() -> String {
    use super::wide_arith::{checked, wrapping};
    let mut text = String::new();
    for (prefix, ty) in [("u", "u128"), ("i", "i128")] {
        for (op, expr) in [
            ("mul", checked("a * b")),
            ("mul_w", wrapping("a * b")),
            ("div", "a / b".to_string()),
            ("div_c", checked("a / b - 0")),
            ("div_w", wrapping("a / b - 0")),
            ("rem", "a % b".to_string()),
            ("rem_c", checked("a % b - 0")),
            ("rem_w", wrapping("a % b - 0")),
        ] {
            let low = wrapping("r as u64");
            let high = wrapping("(r >> 64) as u64");
            text += &format!("pub fn {prefix}{op}(a: {ty}, b: {ty}) -> {ty} {{ return {expr}; }}\n");
            text += &format!(
                "pub fn {prefix}{op}_lo(a: {ty}, b: {ty}) -> u64 {{ let r: {ty} = {expr}; return {low}; }}\n"
            );
            text += &format!(
                "pub fn {prefix}{op}_hi(a: {ty}, b: {ty}) -> u64 {{ let r: {ty} = {expr}; return {high}; }}\n"
            );
        }
    }
    text
}

/// The operator module, compiled once, validated at WebAssembly 1.0 and
/// instantiated.
#[cfg(test)]
fn operator_runner() -> crate::codegen::wasm::wide_harness::wide_harness_support::Runner {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Runner, validate_upstream};
    let wasm = crate::utils::wasm_codegen(&operator_source());
    validate_upstream(&wasm, false, "the 128-bit `*`, `/` and `%` module");
    Runner::new(&wasm)
}

/// Runs the export `name` and its two projections on `args`: the result and
/// its two words must be `want`'s, or all three must trap through
/// `unreachable` — a trap of any other kind, such as WebAssembly's native
/// division by zero, fails.
#[cfg(test)]
fn check_exports(
    run: &mut crate::codegen::wasm::wide_harness::wide_harness_support::Runner,
    name: &str,
    args: &[crate::codegen::wasm::wide_harness::wide_harness_support::Arg],
    want: Option<u128>,
) {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{high_word, low};
    run.expect_wide(name, args, want);
    run.expect_value(&format!("{name}_lo"), args, want.map(low));
    run.expect_value(&format!("{name}_hi"), args, want.map(high_word));
}

/// The checked product of `prefix` must be `checked`, trapping where it is
/// `None`, and the wrapping one `wrapped`.
#[cfg(test)]
fn check_mul(
    run: &mut crate::codegen::wasm::wide_harness::wide_harness_support::Runner,
    prefix: &str,
    args: &[crate::codegen::wasm::wide_harness::wide_harness_support::Arg],
    checked: Option<u128>,
    wrapped: u128,
) {
    check_exports(run, &format!("{prefix}mul"), args, checked);
    check_exports(run, &format!("{prefix}mul_w"), args, Some(wrapped));
}

/// The quotient and the remainder of `prefix`, under no annotation, a checked
/// one and a wrapping one alike: division is governed by neither mode.
#[cfg(test)]
fn check_divmod(
    run: &mut crate::codegen::wasm::wide_harness::wide_harness_support::Runner,
    prefix: &str,
    args: &[crate::codegen::wasm::wide_harness::wide_harness_support::Arg],
    quotient: Option<u128>,
    remainder: Option<u128>,
) {
    for mode in ["", "_c", "_w"] {
        check_exports(run, &format!("{prefix}div{mode}"), args, quotient);
        check_exports(run, &format!("{prefix}rem{mode}"), args, remainder);
    }
}

/// Rust's `i128` quotient as the module must give it: `None` exactly where
/// the module traps, a zero divisor and `i128::MIN / -1`.
#[cfg(test)]
fn signed_quotient(a: i128, b: i128) -> Option<u128> {
    a.checked_div(b).map(|q| q as u128)
}

/// Rust's `i128` remainder as the module must give it: `None` for a zero
/// divisor alone, so `i128::MIN % -1` is `0` — where Rust's own
/// `checked_rem` says `None` for it.
#[cfg(test)]
fn signed_remainder(a: i128, b: i128) -> Option<u128> {
    (b != 0).then(|| a.wrapping_rem(b) as u128)
}

/// Every operator of both types in both modes on `(a, b)`, read as `u128` and
/// as `i128`, against Rust.
#[cfg(test)]
fn check_all(run: &mut crate::codegen::wasm::wide_harness::wide_harness_support::Runner, a: u128, b: u128) {
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{S, W};
    let args = [W(a), W(b)];
    check_mul(run, "u", &args, a.checked_mul(b), a.wrapping_mul(b));
    check_divmod(run, "u", &args, a.checked_div(b), a.checked_rem(b));
    let (sa, sb) = (a as i128, b as i128);
    let args = [S(sa), S(sb)];
    check_mul(
        run,
        "i",
        &args,
        sa.checked_mul(sb).map(|v| v as u128),
        sa.wrapping_mul(sb) as u128,
    );
    check_divmod(run, "i", &args, signed_quotient(sa, sb), signed_remainder(sa, sb));
}

/// Products at their overflow boundaries.
#[cfg(test)]
mod trap_matrix {
    use super::{check_mul, operator_runner};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{S, W};

    const LO: u128 = u64::MAX as u128;
    const HI: u128 = LO << 64;
    const U_MAX: u128 = u128::MAX;
    const I_MAX: i128 = i128::MAX;
    const I_MIN: i128 = i128::MIN;
    const W63: i128 = (1 << 63) - 1;

    /// `u128` products: `(a, b, a * b)`, `None` where it leaves `u128`. Each
    /// trapping row has a returning one beside it, and between them they
    /// reach every term of the overflow test: the high words' product, the
    /// high word of each cross term, and the carry out of each addition into
    /// the product's high word.
    const U_MUL: &[(u128, u128, Option<u128>)] = &[
        (LO, LO + 2, Some(U_MAX)),
        (LO + 2, LO, Some(U_MAX)),
        (1 << 64, 1 << 64, None),
        (1 << 64, LO, Some(HI)),
        (LO + 2, 1 << 64, None),
        (U_MAX, 1, Some(U_MAX)),
        (1, U_MAX, Some(U_MAX)),
        (U_MAX, 2, None),
        (2, U_MAX, None),
        (U_MAX, 0, Some(0)),
        (0, U_MAX, Some(0)),
        (U_MAX, U_MAX, None),
        (1 << 127, 1, Some(1 << 127)),
        (1 << 127, 2, None),
        ((1 << 127) - 1, 2, Some(U_MAX - 1)),
        (U_MAX / 3, 3, Some(U_MAX)),
        (U_MAX / 3 + 1, 3, None),
        (3, U_MAX / 3 + 1, None),
        (1 << 65, 1 << 63, None),
        (1 << 65, (1 << 63) - 1, Some(U_MAX - (1 << 65) + 1)),
        (1 << 63, 1 << 65, None),
        ((1 << 63) - 1, 1 << 65, Some(U_MAX - (1 << 65) + 1)),
        (1 << 64 | 1, LO, Some(U_MAX)),
        (LO, 1 << 64 | 1, Some(U_MAX)),
        (1 << 64 | 2, LO, None),
        (LO, 1 << 64 | 2, None),
        (LO, LO, Some(U_MAX - (1 << 65) + 2)),
        (1 << 96, 1 << 31, Some(1 << 127)),
        (1 << 96, 1 << 32, None),
        (1 << 32, 1 << 96, None),
        ((1 << 96) - 1, 1 << 32, Some(U_MAX - (1 << 32) + 1)),
    ];

    /// `i128` products: `(a, b, a * b)`, `None` where it leaves `i128`. The
    /// one product of magnitude 2^127 that fits is `i128::MIN`, reached from
    /// either sign; its positive twin traps.
    const I_MUL: &[(i128, i128, Option<i128>)] = &[
        (1 << 64, -(1 << 63), Some(I_MIN)),
        (-(1 << 64), 1 << 63, Some(I_MIN)),
        (-(1 << 63), 1 << 64, Some(I_MIN)),
        (1 << 63, 1 << 64, None),
        (-(1 << 63), -(1 << 64), None),
        (-(1 << 64) - 1, 1 << 63, None),
        ((1 << 63) - 1, 1 << 64, Some(I_MAX - (LO as i128))),
        (I_MIN, -1, None),
        (-1, I_MIN, None),
        (I_MIN, 1, Some(I_MIN)),
        (1, I_MIN, Some(I_MIN)),
        (I_MIN, 0, Some(0)),
        (0, I_MIN, Some(0)),
        (I_MIN, 2, None),
        (I_MIN, I_MIN, None),
        (I_MIN + 1, -1, Some(I_MAX)),
        (-1, I_MIN + 1, Some(I_MAX)),
        (I_MAX, 1, Some(I_MAX)),
        (I_MAX, -1, Some(-I_MAX)),
        (I_MAX, 2, None),
        (I_MAX, -2, None),
        (I_MAX, I_MAX, None),
        (-(1 << 126), 2, Some(I_MIN)),
        (-(1 << 126) - 1, 2, None),
        (1 << 126, 2, None),
        ((1 << 126) - 1, 2, Some(I_MAX - 1)),
        (-(1 << 126), -2, None),
        (1 << 126, -2, Some(I_MIN)),
        (1 << 126, 3, None),
        (-(1 << 126), 3, None),
        (-1, -1, Some(1)),
        (-1, 1, Some(-1)),
        (-7, 3, Some(-21)),
        (-7, -3, Some(21)),
        (LO as i128, LO as i128, None),
        (W63, W63, Some(W63 * W63)),
        (-W63, W63, Some(-(W63 * W63))),
        (-W63, -W63, Some(W63 * W63)),
    ];

    /// Each table holds vectors on both sides of its boundary.
    fn assert_two_sided<T>(table: &[T], traps: impl Fn(&T) -> bool, what: &str) {
        let trapping = table.iter().filter(|row| traps(row)).count();
        assert!(trapping >= 10, "{what}: only {trapping} trapping vectors");
        assert!(
            table.len() - trapping >= 10,
            "{what}: only {} returning vectors",
            table.len() - trapping
        );
    }

    #[test]
    fn the_tables_agree_with_rust() {
        for &(a, b, want) in U_MUL {
            assert_eq!(a.checked_mul(b), want, "{a:#x} * {b:#x}");
        }
        for &(a, b, want) in I_MUL {
            assert_eq!(a.checked_mul(b), want, "{a} * {b}");
        }
        assert_two_sided(U_MUL, |row| row.2.is_none(), "u128 *");
        assert_two_sided(I_MUL, |row| row.2.is_none(), "i128 *");
        assert!(
            U_MUL.contains(&(LO, LO + 2, Some(U_MAX))) && U_MUL.contains(&(1 << 64, 1 << 64, None)),
            "2^128 - 1 returns, 2^128 traps"
        );
    }

    #[test]
    fn u128_products_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in U_MUL {
            check_mul(&mut run, "u", &[W(a), W(b)], want, a.wrapping_mul(b));
        }
    }

    #[test]
    fn i128_products_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in I_MUL {
            check_mul(
                &mut run,
                "i",
                &[S(a), S(b)],
                want.map(|v| v as u128),
                a.wrapping_mul(b) as u128,
            );
        }
    }
}

/// Every operator of both types in both modes against Rust's own, over every
/// pair of edge values and over a stream shaped to take every path of every
/// routine.
#[cfg(test)]
mod differential {
    use super::super::wide_arith::XorShift;
    use super::{check_all, operator_runner};

    /// The edge bit patterns: 0, 1, 2, 3, 7, 10, and 2^k-1, 2^k and 2^k+1 for
    /// k at 32, 63, 64, 96, 126 and 127, each read as a `u128` and as an
    /// `i128` — so `u128::MAX` is also -1 and 2^127 is also `i128::MIN` — plus
    /// -2, -3, -2^64, -2^63 and each word all ones over the other zero.
    fn edges() -> Vec<u128> {
        let mut values = vec![0u128, 1, 2, 3, 7, 10];
        for k in [32, 63, 64, 96, 126, 127] {
            let p = 1u128 << k;
            values.extend([p - 1, p, p + 1]);
        }
        values.extend([
            u128::MAX,
            u128::MAX - 1,
            u128::MAX - 2,
            u128::from(u64::MAX) << 64,
            5 << 64 | u128::from(u64::MAX),
            (1u128 << 64).wrapping_neg(),
            (1u128 << 63).wrapping_neg(),
        ]);
        values.sort_unstable();
        values.dedup();
        values
    }

    /// A value of exactly `bits` significant bits, the others drawn.
    fn of_length(rng: &mut XorShift, bits: u32) -> u128 {
        match bits {
            0 => 0,
            128 => rng.next_u128() | 1 << 127,
            _ => (rng.next_u128() & ((1u128 << bits) - 1)) | 1u128 << (bits - 1),
        }
    }

    /// A value whose bit length is drawn uniformly from 0 to 128, negated
    /// half of the time, so that read as an `i128` it has a small magnitude as
    /// often as a large one. Uniform 128-bit draws would almost always
    /// overflow a product and leave a quotient of 0 or 1.
    fn shaped(rng: &mut XorShift) -> u128 {
        let bits = u32::try_from(rng.next_u64() % 129).expect("at most 128");
        let value = of_length(rng, bits);
        if rng.next_u64() & 1 == 1 {
            value.wrapping_neg()
        } else {
            value
        }
    }

    /// How many vectors reached each side of each test a routine or its call
    /// site makes.
    #[derive(Debug, Default)]
    struct Reached {
        products_that_fit: usize,
        products_that_overflow: usize,
        zero_divisors: usize,
        one_word_divisions: usize,
        wide_dividends_by_a_divisor_below_2_32: usize,
        wide_dividends_by_a_longer_one_word_divisor: usize,
        two_word_divisors: usize,
        two_word_divisors_with_a_quotient: usize,
    }

    impl Reached {
        fn product(&mut self, fits: bool) {
            if fits {
                self.products_that_fit += 1;
            } else {
                self.products_that_overflow += 1;
            }
        }

        /// A division of the magnitudes `n` by `d`, classified by the path
        /// the routine takes for it.
        fn division(&mut self, n: u128, d: u128) {
            if d == 0 {
                self.zero_divisors += 1;
            } else if n >> 64 == 0 && d >> 64 == 0 {
                self.one_word_divisions += 1;
            } else if d >> 32 == 0 {
                self.wide_dividends_by_a_divisor_below_2_32 += 1;
            } else if d >> 64 == 0 {
                self.wide_dividends_by_a_longer_one_word_divisor += 1;
            } else {
                self.two_word_divisors += 1;
                if n >= d {
                    self.two_word_divisors_with_a_quotient += 1;
                }
            }
        }

        fn assert_every_path(&self, what: &str, floor: usize) {
            for (path, count) in [
                ("a product that fits", self.products_that_fit),
                ("a product that overflows", self.products_that_overflow),
                ("a zero divisor", self.zero_divisors),
                ("a one-word division", self.one_word_divisions),
                (
                    "a two-word dividend by a divisor below 2^32",
                    self.wide_dividends_by_a_divisor_below_2_32,
                ),
                (
                    "a two-word dividend by a longer one-word divisor",
                    self.wide_dividends_by_a_longer_one_word_divisor,
                ),
                ("a two-word divisor", self.two_word_divisors),
                ("a two-word divisor with a non-zero quotient", self.two_word_divisors_with_a_quotient),
            ] {
                assert!(count >= floor, "{what}: only {count} vectors reach {path}: {self:?}");
            }
        }
    }

    #[test]
    fn every_operator_matches_rust_over_the_edge_cross_product() {
        let mut run = operator_runner();
        let edges = edges();
        assert!(edges.len() >= 30, "only {} edges", edges.len());
        let (mut unsigned, mut signed) = (Reached::default(), Reached::default());
        for &a in &edges {
            for &b in &edges {
                check_all(&mut run, a, b);
                unsigned.product(a.checked_mul(b).is_some());
                unsigned.division(a, b);
                let (sa, sb) = (a as i128, b as i128);
                signed.product(sa.checked_mul(sb).is_some());
                signed.division(sa.unsigned_abs(), sb.unsigned_abs());
            }
        }
        unsigned.assert_every_path("u128 edges", 10);
        signed.assert_every_path("i128 edges", 10);
    }

    #[test]
    fn every_operator_matches_rust_over_a_stream_that_takes_every_path() {
        let mut run = operator_runner();
        let mut rng = XorShift(0x5DEE_CE66_D1CE_4E5B);
        let (mut unsigned, mut signed) = (Reached::default(), Reached::default());
        for _ in 0..1500 {
            let a = shaped(&mut rng);
            let b = shaped(&mut rng);
            check_all(&mut run, a, b);
            unsigned.product(a.checked_mul(b).is_some());
            unsigned.division(a, b);
            let (sa, sb) = (a as i128, b as i128);
            signed.product(sa.checked_mul(sb).is_some());
            signed.division(sa.unsigned_abs(), sb.unsigned_abs());
        }
        unsigned.assert_every_path("the u128 stream", 5);
        signed.assert_every_path("the i128 stream", 5);
        assert!(
            unsigned.products_that_fit >= 150 && signed.products_that_fit >= 500,
            "the stream must not be all overflow: {unsigned:?} {signed:?}"
        );
    }
}

/// Division at its edges: zero divisors, the one signed quotient that leaves
/// its type, the sign rules of truncation, and divisors at the word boundary.
#[cfg(test)]
mod division {
    use super::{check_divmod, operator_runner, signed_quotient, signed_remainder};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{S, W};

    const MIN: i128 = i128::MIN;
    const MAX: i128 = i128::MAX;

    /// A zero divisor traps through `unreachable` — not WebAssembly's native
    /// division trap — for `/` and `%` at both types, bare and under either
    /// annotation, whatever the dividend.
    #[test]
    fn a_zero_divisor_traps_through_unreachable_in_every_mode() {
        let mut run = operator_runner();
        for n in [0u128, 1, 7, u128::from(u64::MAX), 1 << 64, 1 << 127, u128::MAX] {
            check_divmod(&mut run, "u", &[W(n), W(0)], None, None);
            check_divmod(&mut run, "i", &[W(n), W(0)], None, None);
        }
        for d in [1u128, 1 << 64, u128::MAX] {
            check_divmod(&mut run, "u", &[W(0), W(d)], Some(0), Some(0));
        }
    }

    /// `i128::MIN / -1` traps in every mode and `i128::MIN % -1` is `0`; the
    /// pairs beside it return, and the same bits read as `u128` are an
    /// ordinary division.
    #[test]
    fn i128_min_over_minus_one_traps_and_its_remainder_is_zero() {
        let mut run = operator_runner();
        check_divmod(&mut run, "i", &[S(MIN), S(-1)], None, Some(0));
        for (n, d) in [
            (MIN, 1),
            (MIN, -2),
            (MIN, 2),
            (MIN + 1, -1),
            (MAX, -1),
            (MIN, MIN),
            (-1, MIN),
            (MIN, MAX),
            (MIN, -(1 << 64)),
            (MIN, 3),
        ] {
            let quotient = signed_quotient(n, d);
            assert!(quotient.is_some(), "{n} / {d} is defined");
            check_divmod(&mut run, "i", &[S(n), S(d)], quotient, signed_remainder(n, d));
        }
        check_divmod(&mut run, "u", &[W(1 << 127), W(u128::MAX)], Some(0), Some(1 << 127));
        check_divmod(&mut run, "i", &[S(MIN), S(-2)], Some(1 << 126), Some(0));
    }

    /// The quotient rounds toward zero and the remainder takes the
    /// dividend's sign, in all four sign combinations, at one-word and at
    /// two-word magnitudes.
    #[test]
    fn truncated_division_follows_the_sign_rules() {
        const ROWS: &[(i128, i128, i128, i128)] = &[
            (7, 2, 3, 1),
            (-7, 2, -3, -1),
            (7, -2, -3, 1),
            (-7, -2, 3, -1),
            (6, 3, 2, 0),
            (-6, 3, -2, 0),
            (1, -2, 0, 1),
            (-1, 2, 0, -1),
            ((5 << 64) + 3, 1 << 64, 5, 3),
            (-(5 << 64) - 3, 1 << 64, -5, -3),
            ((5 << 64) + 3, -(1 << 64), -5, 3),
            (-(5 << 64) - 3, -(1 << 64), 5, -3),
            (-(1 << 100) - 7, 3, -((1 << 100) + 7) / 3, -((1 << 100) + 7) % 3),
            (MAX, -(1 << 64), -((1 << 63) - 1), (1 << 64) - 1),
            (MIN + 1, 1 << 64, -((1 << 63) - 1), -((1 << 64) - 1)),
        ];
        let mut run = operator_runner();
        for &(n, d, q, r) in ROWS {
            assert_eq!((n / d, n % d), (q, r), "{n} / {d} in Rust");
            check_divmod(&mut run, "i", &[S(n), S(d)], Some(q as u128), Some(r as u128));
        }
    }

    /// The divisors whose answers are easiest to get wrong: below, equal to
    /// and one past the dividend, one, the maximum, and the powers of two
    /// either side of the word boundary.
    #[test]
    fn the_divisor_edges_give_rusts_answers() {
        let mut run = operator_runner();
        let dividends = [
            0u128,
            1,
            (1 << 63) + 5,
            u128::from(u64::MAX),
            (1 << 64) + 1,
            (3 << 100) | 0xABCD,
            (1 << 127) - 1,
            1 << 127,
            u128::MAX,
        ];
        for n in dividends {
            let mut divisors = vec![1u128, 2, 1 << 63, 1 << 64, 1 << 65, 1 << 127, u128::MAX];
            divisors.extend([n.saturating_sub(1), n, n.saturating_add(1)]);
            for d in divisors.into_iter().filter(|&d| d != 0) {
                check_divmod(&mut run, "u", &[W(n), W(d)], n.checked_div(d), n.checked_rem(d));
                let (sn, sd) = (n as i128, d as i128);
                check_divmod(
                    &mut run,
                    "i",
                    &[S(sn), S(sd)],
                    signed_quotient(sn, sd),
                    signed_remainder(sn, sd),
                );
            }
            if n > 1 {
                check_divmod(&mut run, "u", &[W(n - 1), W(n)], Some(0), Some(n - 1));
            }
            if n > 0 {
                check_divmod(&mut run, "u", &[W(n), W(n)], Some(1), Some(0));
                check_divmod(&mut run, "u", &[W(n), W(1)], Some(n), Some(0));
            }
            check_divmod(&mut run, "u", &[W(n), W(u128::MAX)], Some(u128::from(n == u128::MAX)), Some(if n == u128::MAX { 0 } else { n }));
        }
    }
}

/// A two-word dividend by a one-word divisor of 2^32 or more: the routines
/// shift the divisor until its top bit is set and find the quotient's low word
/// in two 32-bit digits, each estimated from the divisor's high half alone and
/// then corrected down by as much as two. The dividends here are built from the
/// quotient and the remainder they must give, so that every number of
/// corrections is reached at either digit, and [`corrections`] recomputes those
/// numbers without the routines' own arithmetic.
#[cfg(test)]
mod digit_corrections {
    use super::super::wide_arith::XorShift;
    use super::{check_exports, operator_runner, signed_quotient, signed_remainder};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{S, W};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Runner;
    use rustc_hash::FxHashSet;

    const DIGIT: u64 = 0xFFFF_FFFF;

    /// How far above each digit of the quotient's low word, high digit first,
    /// its estimate is: the estimate divides by the high half of the shifted
    /// divisor, the digit by all of it.
    fn corrections(n: u128, d: u64) -> [u128; 2] {
        let shift = d.leading_zeros();
        let v = u128::from(d) << shift;
        let partial = (n >> 64) % u128::from(d);
        let mut rest = (partial << 64 | u128::from(n as u64)) << shift;
        [32, 0].map(|position| {
            let window = rest >> position;
            let digit = window / v;
            rest -= (digit * v) << position;
            (window >> 32) / (v >> 32) - digit
        })
    }

    /// `/` and `%` on `(n, d)` as `u128`, and as `i128` under all four signs.
    /// Written bare alone: every annotation calls the same routine.
    fn check(run: &mut Runner, n: u128, d: u128) {
        let args = [W(n), W(d)];
        check_exports(run, "udiv", &args, n.checked_div(d));
        check_exports(run, "urem", &args, n.checked_rem(d));
        let (n, d) = (n as i128, d as i128);
        for (n, d) in [(n, d), (n.wrapping_neg(), d), (n, -d), (n.wrapping_neg(), -d)] {
            let args = [S(n), S(d)];
            check_exports(run, "idiv", &args, signed_quotient(n, d));
            check_exports(run, "irem", &args, signed_remainder(n, d));
        }
    }

    /// Every pair of correction counts, at a divisor whose top bit is set and
    /// so is not shifted, and at shifted ones.
    #[test]
    fn every_number_of_corrections_at_either_digit_gives_rusts_answers() {
        // The low half all ones over the smallest high half makes the
        // estimate worst; a low half of zero makes it exact.
        const UNSHIFTED: [u64; 5] = [
            1 << 63,
            1 << 63 | 1,
            1 << 63 | DIGIT,
            1 << 63 | 1 << 32 | DIGIT,
            u64::MAX,
        ];
        const SHIFTED: [u64; 6] = [
            1 << 32,
            1 << 32 | 1,
            1 << 33 | (DIGIT - 1),
            1 << 47 | DIGIT >> 16,
            1 << 62 | DIGIT >> 1,
            (1 << 63) - 1,
        ];
        const DIGITS: [u64; 6] = [0, 1, 1 << 31, DIGIT - 16, DIGIT - 1, DIGIT];
        let mut run = operator_runner();
        for (divisors, what) in [(&UNSHIFTED[..], "unshifted"), (&SHIFTED[..], "shifted")] {
            let mut reached = FxHashSet::default();
            for &d in divisors {
                assert_eq!(d.leading_zeros() == 0, what == "unshifted", "{d:#x}");
                let wide = u128::from(d);
                for quotient in DIGITS.iter().flat_map(|&high| DIGITS.map(|low| high << 32 | low)) {
                    for remainder in [0, 1, wide / 2, wide - 1] {
                        for quotient_high in [0u128, 1, 1 << 30] {
                            let quotient = quotient_high << 64 | u128::from(quotient);
                            let Some(n) =
                                quotient.checked_mul(wide).and_then(|product| product.checked_add(remainder))
                            else {
                                continue;
                            };
                            assert_eq!((n / wide, n % wide), (quotient, remainder), "{n:#x} / {d:#x}");
                            check(&mut run, n, wide);
                            if n >> 64 != 0 && (n >> 64) % wide != 0 {
                                reached.insert(corrections(n, d));
                            }
                        }
                    }
                }
            }
            for high in 0..=2 {
                for low in 0..=2 {
                    assert!(
                        reached.contains(&[high, low]),
                        "no {what} divisor needs {high} corrections, then {low}: {reached:?}"
                    );
                }
            }
            assert_eq!(reached.len(), 9, "an estimate is never more than two too large: {reached:?}");
        }
    }

    /// Divisors either side of 2^32, where the digits stop dividing a single
    /// word, of 2^63, where the shift reaches zero, and of 2^64, where the
    /// division becomes a loop; dividends whose high word the divisor divides,
    /// just fails to divide, and exceeds.
    #[test]
    fn the_divisors_where_the_division_changes_path_give_rusts_answers() {
        let mut run = operator_runner();
        for boundary in [1u128 << 32, 1 << 63, 1 << 64] {
            for d in boundary - 3..=boundary + 3 {
                for high in [0, 1, d - 1, d, d + 1, 2 * d - 1, 2 * d, u128::from(u64::MAX)] {
                    for low in [0u64, 1, DIGIT, 1 << 32, 1 << 63, u64::MAX] {
                        let high = high.min(u128::from(u64::MAX));
                        check(&mut run, high << 64 | u128::from(low), d);
                    }
                }
            }
        }
    }

    /// A stream of one-word divisors of 33 to 64 bits, each with a uniform
    /// dividend and with one at a multiple of it, where a digit misjudged by
    /// one shows.
    #[test]
    fn a_stream_of_long_one_word_divisors_matches_rust() {
        let mut run = operator_runner();
        let mut rng = XorShift(0x0D16_17C0_44EC_7105);
        let mut corrected = [0usize; 3];
        for round in 0..600u32 {
            let d = (rng.next_u64() | 1 << 63) >> (round % 32);
            let wide = u128::from(d);
            let uniform = rng.next_u128();
            let multiple = uniform - uniform % wide;
            for n in [uniform, multiple, multiple.saturating_sub(1)] {
                check(&mut run, n, wide);
                if (n >> 64) % wide != 0 {
                    for count in corrections(n, d) {
                        corrected[usize::try_from(count).expect("at most two")] += 1;
                    }
                }
            }
        }
        assert!(corrected.iter().all(|&count| count >= 20), "{corrected:?}");
    }
}

/// Products, quotients and remainders whose operands are themselves products,
/// quotients, remainders and calls returning 128-bit values — on the left, on
/// the right and on both sides — and the three operators in every position a
/// value can take: a loop body and condition, an `if` condition, a call
/// argument, a struct field and an array element initializer, a `return`, a
/// discarded statement, a method body, and with a module constant as operand.
///
/// Every such operand finishes with the staging region before the operator
/// that consumes it writes the region again, which is what a wrong ordering
/// would break: each export is measured against Rust on both types.
#[cfg(test)]
mod nesting {
    use super::fill;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use crate::utils::wasm_codegen;
    use rustc_hash::FxHashMap;

    const SOURCE: &str = "\
const K: {T} = 1000000007;
struct P { tag: u8; w: {T};
    fn scaled(self, k: {T}) -> {T} { return self.w * k; }
    fn split(n: {T}, d: {T}) -> {T} { return n % d; }
}
fn sq(x: {T}) -> {T} { return x * x; }
fn id(x: {T}) -> {T} { return x; }
pub fn quot_of_products(a: {T}, b: {T}, c: {T}, d: {T}) -> {T} { return (a * b) / (c * d); }
pub fn rem_of_quotients(a: {T}, b: {T}, c: {T}, d: {T}) -> {T} { return (a / b) % (c / d); }
pub fn product_of_remainders(a: {T}, b: {T}, c: {T}, d: {T}) -> {T} { return (a % b) * (c % d); }
pub fn issue_shape(a: {T}, b: {T}, c: {T}, d: {T}) -> {T} { return (a * b) / (c * d) + sq(a) % (b * c); }
pub fn left_call(a: {T}, b: {T}) -> {T} { return sq(a) / b; }
pub fn right_call(a: {T}, b: {T}) -> {T} { return a % sq(b); }
pub fn both_calls(a: {T}, b: {T}) -> {T} { return sq(a) * sq(b); }
pub fn chain(a: {T}, b: {T}, c: {T}) -> {T} { return a * b * c / a % b; }
pub fn call_arguments(a: {T}, b: {T}, c: {T}) -> {T} { return id(a * b) / id(c % b); }
pub fn in_if(a: {T}, b: {T}, c: {T}) -> i32 { if a * b > c { return 1; } if a / b == c { return 2; } return 0; }
pub fn in_struct(a: {T}, b: {T}) -> {T} { let p: P = P { tag: 3, w: a * b }; if p.tag == 3 { return p.w % b; } return 0; }
pub fn in_array(a: {T}, b: {T}, i: u32) -> {T} { let v: [{T}; 3] = [a * b, a / b, a % b]; if i < 3 { return v[i]; } return 0; }
pub fn in_method(a: {T}, b: {T}, k: {T}) -> {T} { let p: P = P { tag: 1, w: a }; return p.scaled(k) / b; }
pub fn assoc(a: {T}, b: {T}) -> {T} { return P::split(a * b, b); }
pub fn with_constant(a: {T}) -> {T} { return (a * K) % K + a / K; }
pub fn discard(a: {T}, b: {T}) -> i32 { a * b; a / b; a % b; return 7; }
pub fn power(x: {T}, n: i32) -> {T} { let mut r: {T} = 1; let mut k: i32 = 0; loop k < n { r = r * x; k = k + 1; } return r; }
pub fn digits(x: {T}, d: {T}) -> i32 { let mut v: {T} = x; let mut k: i32 = 0; loop v != 0 { v = v / d; k = k + 1; if k == 130 { v = 0; } } return k; }
";

    /// The Rust side of one 128-bit type: its checked arithmetic, with the
    /// module's own reading of a remainder, which traps on a zero divisor
    /// alone.
    trait Int: Copy + PartialEq + PartialOrd + std::fmt::Debug {
        const ZERO: Self;
        const ONE: Self;
        const K: Self;
        fn arg(self) -> Arg;
        fn bits(self) -> u128;
        fn mul(self, other: Self) -> Option<Self>;
        fn div(self, other: Self) -> Option<Self>;
        fn rem(self, other: Self) -> Option<Self>;
        fn add(self, other: Self) -> Option<Self>;
    }

    impl Int for u128 {
        const ZERO: Self = 0;
        const ONE: Self = 1;
        const K: Self = 1_000_000_007;
        fn arg(self) -> Arg {
            Arg::W(self)
        }
        fn bits(self) -> u128 {
            self
        }
        fn mul(self, other: Self) -> Option<Self> {
            self.checked_mul(other)
        }
        fn div(self, other: Self) -> Option<Self> {
            self.checked_div(other)
        }
        fn rem(self, other: Self) -> Option<Self> {
            self.checked_rem(other)
        }
        fn add(self, other: Self) -> Option<Self> {
            self.checked_add(other)
        }
    }

    impl Int for i128 {
        const ZERO: Self = 0;
        const ONE: Self = 1;
        const K: Self = 1_000_000_007;
        fn arg(self) -> Arg {
            Arg::S(self)
        }
        fn bits(self) -> u128 {
            self as u128
        }
        fn mul(self, other: Self) -> Option<Self> {
            self.checked_mul(other)
        }
        fn div(self, other: Self) -> Option<Self> {
            self.checked_div(other)
        }
        fn rem(self, other: Self) -> Option<Self> {
            (other != 0).then(|| self.wrapping_rem(other))
        }
        fn add(self, other: Self) -> Option<Self> {
            self.checked_add(other)
        }
    }

    /// How often each export trapped and returned.
    #[derive(Default)]
    struct Tally(FxHashMap<&'static str, (usize, usize)>);

    impl Tally {
        fn wide<T: Int>(&mut self, run: &mut Runner, name: &'static str, args: &[T], want: Option<T>) {
            let args: Vec<Arg> = args.iter().map(|v| v.arg()).collect();
            run.expect_wide(name, &args, want.map(Int::bits));
            self.count(name, want.is_some());
        }

        fn word(&mut self, run: &mut Runner, name: &'static str, args: &[Arg], want: Option<i32>) {
            run.expect_value(name, args, want.map(i128::from));
            self.count(name, want.is_some());
        }

        fn count(&mut self, name: &'static str, returned: bool) {
            let entry = self.0.entry(name).or_default();
            if returned {
                entry.1 += 1;
            } else {
                entry.0 += 1;
            }
        }

        /// Every export both trapped and returned, so neither side of any of
        /// its operators went unobserved.
        fn assert_two_sided(&self, ty: &str) {
            assert_eq!(self.0.len(), 18, "{ty}: every export ran: {:?}", self.0.keys());
            for (name, (traps, returns)) in &self.0 {
                assert!(*returns > 0, "{ty}: `{name}` never returned");
                assert!(*traps > 0, "{ty}: `{name}` never trapped");
            }
        }
    }

    fn sq<T: Int>(x: T) -> Option<T> {
        x.mul(x)
    }

    fn run_all<T: Int>(ty: &str, values: &[T], few: &[T]) {
        let source = fill(SOURCE, ty);
        let mut run = Runner::new(&wasm_codegen(&source));
        let mut tally = Tally::default();
        for &a in few {
            for &b in few {
                for &c in few {
                    for &d in few {
                        let args = [a, b, c, d];
                        let want = a.mul(b).zip(c.mul(d)).and_then(|(x, y)| x.div(y));
                        tally.wide(&mut run, "quot_of_products", &args, want);
                        let want = a.div(b).zip(c.div(d)).and_then(|(x, y)| x.rem(y));
                        tally.wide(&mut run, "rem_of_quotients", &args, want);
                        let want = a.rem(b).zip(c.rem(d)).and_then(|(x, y)| x.mul(y));
                        tally.wide(&mut run, "product_of_remainders", &args, want);
                        let left = a.mul(b).zip(c.mul(d)).and_then(|(x, y)| x.div(y));
                        let right = sq(a).zip(b.mul(c)).and_then(|(x, y)| x.rem(y));
                        let want = left.zip(right).and_then(|(x, y)| x.add(y));
                        tally.wide(&mut run, "issue_shape", &args, want);
                    }
                }
            }
        }
        for &a in values {
            for &b in values {
                tally.wide(&mut run, "left_call", &[a, b], sq(a).and_then(|x| x.div(b)));
                tally.wide(&mut run, "right_call", &[a, b], sq(b).and_then(|y| a.rem(y)));
                tally.wide(&mut run, "both_calls", &[a, b], sq(a).zip(sq(b)).and_then(|(x, y)| x.mul(y)));
                let in_struct = a.mul(b).and_then(|w| w.rem(b));
                tally.wide(&mut run, "in_struct", &[a, b], in_struct);
                tally.wide(&mut run, "assoc", &[a, b], a.mul(b).and_then(|x| x.rem(b)));
                let quotient = a.div(b);
                tally.word(
                    &mut run,
                    "discard",
                    &[a.arg(), b.arg()],
                    a.mul(b).and(quotient).and(a.rem(b)).map(|_| 7),
                );
                let digits = (|| {
                    let mut v = a;
                    let mut k = 0;
                    while v != T::ZERO && k < 130 {
                        v = v.div(b)?;
                        k += 1;
                    }
                    Some(k)
                })();
                tally.word(&mut run, "digits", &[a.arg(), b.arg()], digits);
                let elements = [a.mul(b), a.div(b), a.rem(b)];
                for i in 0..4u32 {
                    let want = match elements {
                        [Some(x), Some(y), Some(z)] => Some([x, y, z].get(i as usize).copied().unwrap_or(T::ZERO)),
                        _ => None,
                    };
                    let args = [a.arg(), b.arg(), Arg::I32(i as i32)];
                    run.expect_wide("in_array", &args, want.map(Int::bits));
                    tally.count("in_array", want.is_some());
                }
                for &c in few {
                    let args = [a, b, c];
                    let want = a.mul(b).zip(c.rem(b)).and_then(|(x, y)| x.div(y));
                    tally.wide(&mut run, "call_arguments", &args, want);
                    let want = a.mul(b).and_then(|x| x.mul(c)).and_then(|x| x.div(a)).and_then(|x| x.rem(b));
                    tally.wide(&mut run, "chain", &args, want);
                    let want = a.mul(c).and_then(|x| x.div(b));
                    tally.wide(&mut run, "in_method", &[a, b, c], want);
                    let in_if = a.mul(b).and_then(|p| {
                        if p > c {
                            Some(1)
                        } else {
                            a.div(b).map(|q| if q == c { 2 } else { 0 })
                        }
                    });
                    tally.word(&mut run, "in_if", &[a.arg(), b.arg(), c.arg()], in_if);
                }
            }
            let with_constant = a
                .mul(T::K)
                .and_then(|x| x.rem(T::K))
                .zip(a.div(T::K))
                .and_then(|(x, y)| x.add(y));
            tally.wide(&mut run, "with_constant", &[a], with_constant);
            for n in [0i32, 1, 2, 3, 5] {
                let want = (0..n).try_fold(T::ONE, |r, _| r.mul(a));
                run.expect_wide("power", &[a.arg(), Arg::I32(n)], want.map(Int::bits));
                tally.count("power", want.is_some());
            }
        }
        tally.assert_two_sided(ty);
    }

    #[test]
    fn nested_and_positioned_operators_match_rust_at_u128() {
        let values: &[u128] = &[
            0,
            1,
            2,
            3,
            10,
            1 << 32 | 7,
            (1 << 64) - 1,
            1 << 64,
            1 << 70 | 3,
            1 << 100,
            1 << 127,
            u128::MAX,
        ];
        let few: &[u128] = &[0, 1, 3, (1 << 64) - 1, 1 << 64, 1 << 100 | 5, u128::MAX];
        run_all("u128", values, few);
    }

    #[test]
    fn nested_and_positioned_operators_match_rust_at_i128() {
        let values: &[i128] = &[
            0,
            1,
            -1,
            2,
            -3,
            10,
            -(1 << 40) - 7,
            (1 << 64) - 1,
            -(1 << 64),
            1 << 70 | 3,
            -(1 << 100),
            i128::MIN,
            i128::MAX,
        ];
        let few: &[i128] = &[0, -1, 3, -(1 << 64), (1 << 64) - 1, i128::MIN, i128::MAX];
        run_all("i128", values, few);
    }
}

/// The arithmetic issue #559 was written for, run as executable code: the
/// portfolio step `n1 = n0 - 9 * a0 * (target - start)` over a 128-bit `n0`,
/// the stored head's whole part and remainder `n1 / HORIZON` and
/// `n1 % HORIZON` narrowed to `u64` and `u32`, and the round trip
/// `HORIZON * (n / HORIZON) + n % HORIZON == n` with `n % HORIZON < HORIZON`.
///
/// The stream keeps the subtraction and the narrowing in range on most rows
/// and leaves it on a few, so each checked step is seen to trap as well as to
/// pass.
#[cfg(test)]
mod issue_arithmetic {
    use super::super::wide_arith::XorShift;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use crate::utils::wasm_codegen;

    /// One week, in seconds.
    const HORIZON: u128 = 604_800;

    const SOURCE: &str = "\
const HORIZON: u128 = 604800;
fn step(n0: u128, a0: u64, start: u64, target: u64) -> u128 { return n0 - 9 * (a0 as u128) * ((target - start) as u128); }
pub fn next(n0: u128, a0: u64, start: u64, target: u64) -> u128 { return step(n0, a0, start, target); }
pub fn whole(n0: u128, a0: u64, start: u64, target: u64) -> u64 { let n1: u128 = n0 - 9 * (a0 as u128) * ((target - start) as u128); return (n1 / HORIZON) as u64; }
pub fn rem(n0: u128, a0: u64, start: u64, target: u64) -> u32 { let n1: u128 = n0 - 9 * (a0 as u128) * ((target - start) as u128); return (n1 % HORIZON) as u32; }
pub fn round_trip(n: u128) -> bool { return HORIZON * (n / HORIZON) + n % HORIZON == n; }
pub fn below(n: u128) -> bool { return n % HORIZON < HORIZON; }
";

    /// `n1`, or `None` where a checked step of it traps.
    fn step(n0: u128, a0: u64, start: u64, target: u64) -> Option<u128> {
        let elapsed = target.checked_sub(start)?;
        let decay = 9u128.checked_mul(u128::from(a0))?.checked_mul(u128::from(elapsed))?;
        n0.checked_sub(decay)
    }

    /// The four arguments of one step.
    fn args(n0: u128, a0: u64, start: u64, target: u64) -> [Arg; 4] {
        [
            Arg::W(n0),
            Arg::I64(a0 as i64),
            Arg::I64(start as i64),
            Arg::I64(target as i64),
        ]
    }

    #[test]
    fn the_step_and_the_head_match_rust_over_a_stream() {
        let mut run = Runner::new(&wasm_codegen(SOURCE));
        let mut rng = XorShift(0x0BAD_5EED_1234_5678);
        let (mut heads, mut narrowing_traps, mut step_traps) = (0, 0, 0);
        for i in 0..600 {
            let a0 = rng.next_u64() % 1_000_000_000_000_000_000;
            let elapsed = rng.next_u64() % 940_000_000;
            let start = rng.next_u64() % (1 << 40) + 1;
            let mut target = start + elapsed;
            let decay = 9 * u128::from(a0) * u128::from(elapsed);
            let mut n0 = decay + (u128::from(rng.next_u64()) << 18 | u128::from(rng.next_u64() >> 46));
            match i % 10 {
                7 if elapsed > 0 => target = start - 1,
                8 if decay > 0 => n0 = decay - 1,
                9 => n0 = decay + (1 << 100) + u128::from(rng.next_u64()),
                _ => {}
            }
            let n1 = step(n0, a0, start, target);
            let args = args(n0, a0, start, target);
            run.expect_wide("next", &args, n1);
            let whole = n1.and_then(|n| u64::try_from(n / HORIZON).ok());
            run.expect_value("whole", &args, whole.map(|w| i128::from(w as i64)));
            let rem = n1.map(|n| u32::try_from(n % HORIZON).expect("below a week"));
            run.expect_value("rem", &args, rem.map(|r| i128::from(r as i32)));
            match (n1, whole) {
                (Some(_), Some(_)) => heads += 1,
                (Some(_), None) => narrowing_traps += 1,
                (None, _) => step_traps += 1,
            }
        }
        assert!(heads >= 400, "the stream must mostly stay in range: {heads}");
        assert!(narrowing_traps >= 30, "the whole part must leave `u64`: {narrowing_traps}");
        assert!(step_traps >= 60, "the step must leave `u128` and `u64`: {step_traps}");
    }

    #[test]
    fn the_steps_at_their_edges_are_exact() {
        let mut run = Runner::new(&wasm_codegen(SOURCE));
        let a0 = 1_000_000_000_000_000_000u64;
        let elapsed = 940_000_000u64;
        let decay = 9 * u128::from(a0) * u128::from(elapsed);
        assert!(decay > u128::from(u64::MAX), "the decay needs more than 64 bits");
        for (n0, start, target, want) in [
            (decay, 5, 5 + elapsed, Some(0)),
            (decay - 1, 5, 5 + elapsed, None),
            (decay + HORIZON * 3 + 11, 5, 5 + elapsed, Some(HORIZON * 3 + 11)),
            (u128::MAX, 0, 0, Some(u128::MAX)),
            (0, 7, 7, Some(0)),
            (0, 8, 7, None),
            (u128::MAX, 0, u64::MAX, Some(u128::MAX - 9 * u128::from(a0) * u128::from(u64::MAX))),
        ] {
            assert_eq!(step(n0, a0, start, target), want, "{n0} {start} {target}");
            run.expect_wide("next", &args(n0, a0, start, target), want);
        }
        let largest_whole = HORIZON * u128::from(u64::MAX) + HORIZON - 1;
        for (n1, whole) in [
            (largest_whole, Some(u64::MAX)),
            (largest_whole + 1, None),
            (HORIZON - 1, Some(0)),
            (HORIZON, Some(1)),
        ] {
            let args = args(n1, 0, 0, 0);
            run.expect_value("whole", &args, whole.map(|w| i128::from(w as i64)));
            let rem = u32::try_from(n1 % HORIZON).expect("below a week");
            run.expect_value("rem", &args, Some(i128::from(rem as i32)));
        }
    }

    #[test]
    fn the_head_round_trips_for_every_value() {
        let mut run = Runner::new(&wasm_codegen(SOURCE));
        let mut rng = XorShift(0x7F4A_7C15_9E37_79B9);
        let mut values = vec![0, 1, HORIZON - 1, HORIZON, HORIZON + 1, u128::MAX, u128::MAX - HORIZON];
        values.extend((0..200).map(|i| rng.next_u128() >> (i % 120)));
        for n in values {
            assert!(run.truth("round_trip", &[Arg::W(n)]), "the round trip of {n}");
            assert!(run.truth("below", &[Arg::W(n)]), "{n} % HORIZON < HORIZON");
        }
    }
}

/// The 128-bit staging region a product or a division gives its function:
/// 16 bytes for a product, 32 for a quotient or a remainder, whose routine
/// stores both, one region per function sized to its largest user.
#[cfg(test)]
mod frames {
    use super::body_lines;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner};
    use crate::utils::codegen_output;

    /// The frame `frame_sizes()` records for the function named `name`.
    fn frame(output: &inference_wasm_codegen::CodegenOutput, name: &str) -> u32 {
        output
            .frame_sizes()
            .iter()
            .find(|(key, _)| key.to_string() == name)
            .map(|(_, &bytes)| bytes)
            .unwrap_or_else(|| panic!("no frame entry for `{name}`"))
    }

    #[test]
    fn each_function_gets_the_region_its_operators_need() {
        let source = "\
fn g(x: u128) -> u128 { return ~x; }
pub fn plain(a: u128, b: u128) -> u128 { return (a + b) ^ (a << b); }
pub fn mul(a: u128, b: u128) -> bool { return a * b == a; }
pub fn muls(a: i128, b: i128) -> bool { return a * b == b * a; }
pub fn div(a: u128, b: u128) -> bool { return a / b == a; }
pub fn rem(a: i128, b: i128) -> bool { return a % b == a; }
pub fn both(a: u128, b: u128) -> bool { return a * b == a / b; }
pub fn divs(a: i128, b: i128) -> bool { return (a / b) % (b / a) == a % b; }
pub fn call_mul(a: u128, b: u128) -> bool { return g(a) == a * b; }
pub fn call_div(a: u128, b: u128) -> bool { return g(a) == a % b; }
pub fn array_mul(p: i32, a: u128, b: u128) -> bool { let t: [i32; 3] = [p, p, p]; return a * b == a; }
pub fn array_div(p: i32, a: u128, b: u128) -> bool { let t: [i32; 3] = [p, p, p]; return a / b == a; }
";
        let output = codegen_output(source);
        for (name, bytes) in [
            ("g", 0),
            ("plain", 0),
            ("mul", 16),
            ("muls", 16),
            ("div", 32),
            ("rem", 32),
            ("both", 32),
            ("divs", 32),
            ("call_mul", 16),
            ("call_div", 32),
            ("array_mul", 32),
            ("array_div", 48),
        ] {
            assert_eq!(frame(&output, name), bytes, "`{name}`");
        }
        assert_eq!(output.frame_sizes().len(), 12, "one entry per function of the source");
        assert!(
            output.frame_sizes().keys().all(|key| !key.to_string().starts_with("__inf_")),
            "a routine has no frame and no entry"
        );
        for name in ["g", "plain"] {
            let lines = body_lines(output.wasm(), name);
            assert!(
                !lines.iter().any(|l| l.starts_with("global.")),
                "`{name}` touches no stack pointer: {lines:#?}"
            );
        }
    }

    /// A division's call addresses the region by its offset after the frame's
    /// other slots, and loads the quotient from the region's first 16 bytes
    /// and the remainder from its second; a product loads from the first.
    #[test]
    fn a_call_site_addresses_its_region_and_loads_the_pair_its_operator_asks_for() {
        let source = "\
pub fn quot(a: u128, b: u128) -> u128 { return a / b; }
pub fn rem(a: u128, b: u128) -> u128 { return a % b; }
pub fn prod(a: u128, b: u128) -> u128 { return wrapping(a * b); }
pub fn quot_after(p: i32, a: u128, b: u128) -> bool { let t: [i32; 3] = [p, p, p]; return a / b == a; }
pub fn rem_after(p: i32, a: u128, b: u128) -> bool { let t: [i32; 3] = [p, p, p]; return a % b == a; }
";
        let output = codegen_output(source);
        for (name, callee, address, loads) in [
            ("quot", "__inf_divmod128_u", &[][..], ["i64.load", "i64.load offset=8"]),
            ("rem", "__inf_divmod128_u", &[][..], ["i64.load offset=16", "i64.load offset=24"]),
            ("prod", "__inf_mul128_u", &[][..], ["i64.load", "i64.load offset=8"]),
            (
                "quot_after",
                "__inf_divmod128_u",
                &["i32.const 16", "i32.add"][..],
                ["i64.load offset=16", "i64.load offset=24"],
            ),
            (
                "rem_after",
                "__inf_divmod128_u",
                &["i32.const 16", "i32.add"][..],
                ["i64.load offset=32", "i64.load offset=40"],
            ),
        ] {
            let lines = body_lines(output.wasm(), name);
            let call = lines
                .iter()
                .position(|l| *l == format!("call ${callee}"))
                .unwrap_or_else(|| panic!("`{name}` calls `{callee}`: {lines:#?}"));
            let pushed = &lines[call - address.len() - 1..call];
            assert_eq!(pushed[0], "local.get $__frame_ptr", "`{name}`: {lines:#?}");
            assert_eq!(&pushed[1..], address, "`{name}`: {lines:#?}");
            let after = if callee == "__inf_mul128_u" { call + 2 } else { call + 1 };
            assert_eq!(
                lines[after..after + 4],
                ["local.get $__frame_ptr", loads[0], "local.get $__frame_ptr", loads[1]],
                "`{name}`: {lines:#?}"
            );
        }
        assert_eq!(frame(&output, "quot_after"), 48, "12 bytes, 4 of padding, 32 of region");
        assert_eq!(frame(&output, "rem_after"), 48);
    }

    /// A dividing function's frame holds its remainder: the routine's second
    /// 16 bytes land in the callee's own region, never in the caller's
    /// frame just above it, whose slots keep the values written to them.
    #[test]
    fn a_remainder_never_lands_in_the_callers_frame() {
        let source = "\
fn rem_low(a: u128, b: u128) -> u64 { return wrapping((a % b) as u64); }
fn quot_low(a: u128, b: u128) -> u64 { return wrapping((a / b) as u64); }
fn rem_of(a: u128, b: u128) -> u128 { return a % b; }
pub fn keeps_low(a: u128, b: u128, c: u128) -> u128 { let keep: [u128; 2] = [c, ~c]; let r: u64 = rem_low(a, b); let q: u64 = quot_low(a, b); return (keep[0] ^ (r as u128)) ^ (keep[1] ^ ((q as u128) << 64)); }
pub fn keeps(a: u128, b: u128, c: u128) -> u128 { let keep: [u128; 2] = [c, ~c]; let r: u128 = rem_of(a, b); return keep[0] ^ keep[1] ^ r; }
";
        let mut run = Runner::new(codegen_output(source).wasm());
        let values = [1u128, 3, 1 << 64 | 9, 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210, u128::MAX];
        for a in values {
            for b in values {
                for c in [0u128, 0x5555_AAAA_5555_AAAA_5555_AAAA_5555_AAAA, u128::MAX] {
                    let (r, q) = (a % b, a / b);
                    let want = (c ^ u128::from(r as u64)) ^ (!c ^ (u128::from(q as u64) << 64));
                    assert_eq!(run.wide("keeps_low", &[Arg::W(a), Arg::W(b), Arg::W(c)]), want);
                    assert_eq!(run.wide("keeps", &[Arg::W(a), Arg::W(b), Arg::W(c)]), !r);
                }
            }
        }
    }
}

/// The instruction lines of the function `$name` in `wasm`'s WAT, trimmed.
#[cfg(test)]
fn body_lines(wasm: &[u8], name: &str) -> Vec<String> {
    let wat = wasmprinter::print_bytes(wasm).expect("printable module");
    let head = format!("(func ${name} ");
    let start = wat.find(&head).unwrap_or_else(|| panic!("no `{name}` in:\n{wat}"));
    let rest = &wat[start..];
    let end = rest[head.len()..].find("(func $").map_or(rest.len(), |e| e + head.len());
    rest[..end].lines().map(|l| l.trim().to_string()).collect()
}

/// The function indices the module's `name` section gives each name.
#[cfg(test)]
fn function_names(wasm: &[u8]) -> Vec<(u32, String)> {
    use inf_wasmparser::{KnownCustom, Name, Parser, Payload};
    let mut names = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        let Payload::CustomSection(reader) = payload.expect("the module parses") else {
            continue;
        };
        let KnownCustom::Name(subsections) = reader.as_known() else {
            continue;
        };
        for subsection in subsections {
            if let Name::Function(map) = subsection.expect("the name section parses") {
                for naming in map {
                    let naming = naming.expect("a name entry parses");
                    names.push((naming.index, naming.name.to_string()));
                }
            }
        }
    }
    names
}

/// `inference.checked` lists a function exactly when it carries a checked
/// 128-bit product: not a wrapping one, not a quotient or a remainder, whose
/// checks are governed by no mode, and never a routine.
#[cfg(test)]
mod checked_listing {
    use super::super::wide_arith::{checked, wrapping};
    use super::function_names;
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    #[test]
    fn a_function_is_listed_exactly_when_it_guards_a_128_bit_product() {
        let rows: [(&str, &str, String, bool); 12] = [
            ("u_mul", "u128", checked("a * b"), true),
            ("i_mul", "i128", checked("a * b"), true),
            ("u_mul_w", "u128", wrapping("a * b"), false),
            ("i_mul_w", "i128", wrapping("a * b"), false),
            ("u_div", "u128", "a / b".to_string(), false),
            ("i_div", "i128", "a / b".to_string(), false),
            ("u_rem", "u128", "a % b".to_string(), false),
            ("i_rem", "i128", "a % b".to_string(), false),
            ("u_mixed_w", "u128", format!("{} / b", wrapping("a * b")), false),
            ("i_inner", "i128", wrapping("a + checked(a * b)"), true),
            ("u_both", "u128", format!("{} % b", checked("a * b")), true),
            ("i_quot_rem", "i128", "(a / b) % (b / a)".to_string(), false),
        ];
        let mut source = String::new();
        for (name, ty, expr, _) in &rows {
            source += &format!("pub fn {name}(a: {ty}, b: {ty}) -> {ty} {{ return {expr}; }}\n");
        }
        let wasm = wasm_codegen(&source);
        let listed: FxHashSet<u32> = checked_indices(&wasm)
            .expect("a module with a checked 128-bit product carries `inference.checked`")
            .into_iter()
            .collect();
        for (name, _, expr, guarded) in &rows {
            assert_eq!(
                listed.contains(&export_index(&wasm, name)),
                *guarded,
                "`{name}` returning `{expr}` is {}listed",
                if *guarded { "not " } else { "" }
            );
        }
        assert_eq!(listed.len(), rows.iter().filter(|row| row.3).count(), "{listed:?}");
        let routines: Vec<(u32, String)> = function_names(&wasm)
            .into_iter()
            .filter(|(_, name)| name.starts_with("__inf_"))
            .collect();
        assert_eq!(routines.len(), 4, "{routines:?}");
        for (index, name) in routines {
            assert!(!listed.contains(&index), "the routine `{name}` is listed");
        }
    }

    #[test]
    fn a_module_with_only_wrapping_products_and_divisions_carries_no_section() {
        let source = format!(
            "pub fn f(a: u128, b: u128) -> u128 {{ return {}; }}\n\
             pub fn g(a: i128, b: i128) -> i128 {{ return (a / b) % b; }}\n",
            wrapping("(a * b) * a"),
        );
        let wasm = wasm_codegen(&source);
        assert_eq!(checked_indices(&wasm), None, "nothing is guarded");
        assert_eq!(
            function_names(&wasm).iter().filter(|(_, name)| name.starts_with("__inf_")).count(),
            2,
            "the module still carries its two routines"
        );
    }
}

/// What a call site emits: the operands, the checks a division makes before
/// its call, the call, the trap or drop of a product's flag after it, and the
/// two loads — and nothing that divides on its own, which only the routine
/// does, behind its own test.
#[cfg(test)]
mod shapes {
    use super::super::wide_arith::{checked, wrapping};
    use super::function_names;
    use crate::utils::{export_index, wasm_codegen};
    use inf_wasmparser::{Operator, Parser, Payload};

    /// The operators of `f`'s body in the module `source` builds to, with
    /// their offsets, and the index of the first routine.
    fn operators_of_f(source: &str) -> (Vec<(Operator<'static>, usize)>, u32) {
        let wasm: &'static [u8] = Box::leak(wasm_codegen(source).into_boxed_slice());
        let index = export_index(wasm, "f");
        let first_routine = function_names(wasm)
            .into_iter()
            .filter(|(_, name)| name.starts_with("__inf_"))
            .map(|(index, _)| index)
            .min()
            .expect("the module carries a routine");
        let mut imports = 0;
        let mut position = 0;
        for payload in Parser::new(0).parse_all(wasm) {
            match payload.expect("the module parses") {
                Payload::ImportSection(reader) => imports = reader.count(),
                Payload::CodeSectionEntry(body) => {
                    if imports + position == index {
                        let ops = body
                            .get_operators_reader()
                            .expect("operators")
                            .into_iter_with_offsets()
                            .map(|op| op.expect("an operator"))
                            .collect();
                        return (ops, first_routine);
                    }
                    position += 1;
                }
                _ => {}
            }
        }
        panic!("no body for `f`")
    }

    /// The call site of `f(a, b) -> T { return a op b; }` as the book
    /// measures it: from the instruction after the last operand word, `b.hi`
    /// (local 4, after the result pointer and `a`'s two words), to the end of
    /// the second load of the result.
    fn call_site(source: &str) -> (usize, Vec<Operator<'static>>, Vec<Operator<'static>>) {
        let (ops, first_routine) = operators_of_f(source);
        let call = ops
            .iter()
            .position(|(op, _)| matches!(op, Operator::Call { function_index } if *function_index >= first_routine))
            .expect("`f` calls a routine");
        let operands_end = ops[..call]
            .iter()
            .rposition(|(op, _)| matches!(op, Operator::LocalGet { local_index: 4 }))
            .expect("`b.hi` is lowered before the call");
        let second_load = ops[call..]
            .iter()
            .enumerate()
            .filter(|(_, (op, _))| matches!(op, Operator::I64Load { .. }))
            .nth(1)
            .map(|(i, _)| call + i)
            .expect("two loads follow the call");
        let bytes = ops[second_load + 1].1 - ops[operands_end + 1].1;
        let before = ops[operands_end + 1..call].iter().map(|(op, _)| op.clone()).collect();
        let after = ops[call + 1..=second_load].iter().map(|(op, _)| op.clone()).collect();
        (bytes, before, after)
    }

    fn count(ops: &[Operator<'_>], wanted: impl Fn(&Operator<'_>) -> bool) -> usize {
        ops.iter().filter(|op| wanted(op)).count()
    }

    /// The call sites cost the bytes the book and the changelog quote, with
    /// the staging region at frame offset 0: 18 for a checked product, 15 for
    /// a wrapping one, 30 for a quotient or a remainder with its zero test,
    /// and 75 for an `i128` quotient, which also tests for `i128::MIN / -1`.
    #[test]
    fn each_call_site_costs_the_documented_bytes() {
        for (ty, expr, bytes, checks_before, guard_after) in [
            ("u128", checked("a * b"), 18, 0, true),
            ("i128", checked("a * b"), 18, 0, true),
            ("u128", wrapping("a * b"), 15, 0, false),
            ("i128", wrapping("a * b"), 15, 0, false),
            ("u128", "a / b".to_string(), 30, 1, false),
            ("u128", "a % b".to_string(), 30, 1, false),
            ("i128", "a % b".to_string(), 30, 1, false),
            ("i128", "a / b".to_string(), 75, 2, false),
        ] {
            let source = format!("pub fn f(a: {ty}, b: {ty}) -> {ty} {{ return {expr}; }}");
            let (measured, before, after) = call_site(&source);
            assert_eq!(measured, bytes, "{source}");
            let is_if = |op: &Operator<'_>| matches!(op, Operator::If { .. });
            let is_unreachable = |op: &Operator<'_>| matches!(op, Operator::Unreachable);
            assert_eq!(count(&before, is_if), checks_before, "{source}: {before:?}");
            assert_eq!(count(&before, is_unreachable), checks_before, "{source}: {before:?}");
            assert_eq!(count(&after, is_if), usize::from(guard_after), "{source}: {after:?}");
            assert_eq!(
                count(&after, is_unreachable),
                usize::from(guard_after),
                "{source}: {after:?}"
            );
            let is_mul = expr.contains('*');
            assert_eq!(
                count(&after, |op| matches!(op, Operator::Drop)),
                usize::from(is_mul && !guard_after),
                "a wrapping product drops its flag: {source}: {after:?}"
            );
        }
    }

    /// `f` itself holds no division instruction and calls nothing but its
    /// routine, once per operator.
    #[test]
    fn a_call_site_divides_nothing_itself() {
        for ty in ["u128", "i128"] {
            let source = format!(
                "pub fn f(a: {ty}, b: {ty}) -> {ty} {{ return (a * b) / (a % b) + {}; }}",
                wrapping("b * a")
            );
            let (ops, first_routine) = operators_of_f(&source);
            let ops: Vec<Operator<'_>> = ops.into_iter().map(|(op, _)| op).collect();
            let divisions = count(&ops, |op| {
                matches!(
                    op,
                    Operator::I64DivS
                        | Operator::I64DivU
                        | Operator::I64RemS
                        | Operator::I64RemU
                        | Operator::I32DivS
                        | Operator::I32DivU
                        | Operator::I32RemS
                        | Operator::I32RemU
                )
            });
            assert_eq!(divisions, 0, "{source}");
            let calls: Vec<u32> = ops
                .iter()
                .filter_map(|op| match op {
                    Operator::Call { function_index } => Some(*function_index),
                    _ => None,
                })
                .collect();
            assert_eq!(calls.len(), 4, "{source}: {calls:?}");
            assert!(calls.iter().all(|&i| i >= first_routine), "{source}: {calls:?}");
        }
    }
}

/// The lowering's coverage marks, counted where they must fire and where they
/// must not.
#[cfg(test)]
mod marks {
    use super::super::wide_arith::{checked, wrapping};
    use crate::utils::wasm_codegen;

    #[test]
    fn each_operator_hits_its_marks_and_a_guard_only_when_a_checked_product() {
        let source = format!(
            "pub fn f(a: u128, b: u128) -> u128 {{ return {} + (a / b) + (a % b); }}\n\
             pub fn g(a: i128, b: i128) -> i128 {{ return {} + (a / b) + (a % b); }}\n",
            checked("a * b"),
            wrapping("a * b"),
        );
        cov_mark::check_count!(wasm_codegen_wide_mul_call, 2);
        cov_mark::check_count!(wasm_codegen_wide_divmod_call, 4);
        cov_mark::check_count!(wasm_codegen_wide_zero_divisor_check, 4);
        cov_mark::check_count!(wasm_codegen_wide_min_over_minus_one_check, 1);
        cov_mark::check_count!(wasm_codegen_overflow_guard_mul, 1);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 4);
        cov_mark::check_count!(wasm_codegen_reserved_function_name_rejected, 0);
        wasm_codegen(&source);
    }

    #[test]
    fn a_routine_is_appended_once_however_many_sites_call_it() {
        let source = "pub fn f(a: u128, b: u128) -> u128 { return wrapping(a * b * a * b * a); }\n\
                      pub fn g(a: u128, b: u128) -> u128 { return wrapping(b * a); }\n";
        cov_mark::check_count!(wasm_codegen_wide_mul_call, 5);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 1);
        cov_mark::check_count!(wasm_codegen_wide_divmod_call, 0);
        wasm_codegen(source);
    }

    #[test]
    fn narrower_products_and_divisions_call_no_routine() {
        let source = format!(
            "pub fn f(a: u64, b: u64) -> u64 {{ return {} / b; }}\n\
             pub fn g(a: i32, b: i32) -> i32 {{ return (a * b) % b; }}\n",
            wrapping("a * b"),
        );
        cov_mark::check_count!(wasm_codegen_wide_mul_call, 0);
        cov_mark::check_count!(wasm_codegen_wide_divmod_call, 0);
        cov_mark::check_count!(wasm_codegen_wide_zero_divisor_check, 0);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
        wasm_codegen(&source);
    }
}
