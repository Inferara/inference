// `+`, `-`, unary `-`, `<<` and `>>` on `u128` and `i128`, measured against
// Rust's own 128-bit integers (#559).
//
// The golden families `u128_arith` and `i128_arith` pin the bytes and run the
// operators where a program reaches them. This file holds what is measured
// operator by operator:
//
// - `trap_matrix`: every guarded row traps through `unreachable` exactly at
//   its overflow boundary and returns at the values beside it, with the low
//   and high words varied on their own, and the same inputs under
//   `wrapping(...)` return Rust's `wrapping_*`;
// - `differential`: every operator in both modes over an edge-value cross
//   product and a pseudo-random stream, observed through the result pointer
//   and through `u64` projections of each word, and every shift over counts
//   that cross the word boundary, reach 128 and carry a high word;
// - `checked_listing`: `inference.checked` names a function exactly when it
//   carries a 128-bit guard;
// - `shapes`: what the guarded and the bare sequences contain — one guard
//   branch per checked operator, and no other branch, call, division or
//   remainder;
// - `marks`: the coverage marks of the lowering, in both directions.
//
// Every source is spelled through `checked` and `wrapping` below, which read
// the language's default mode, so the assertions hold at either polarity.

/// `expr` spelled so that it is checked whatever the language's default mode.
#[cfg(test)]
pub(super) fn checked(expr: &str) -> String {
    use inference_ast::nodes::ArithMode;
    if matches!(ArithMode::DEFAULT, ArithMode::Checked) {
        expr.to_string()
    } else {
        format!("checked({expr})")
    }
}

/// `expr` spelled so that it wraps whatever the language's default mode.
#[cfg(test)]
pub(super) fn wrapping(expr: &str) -> String {
    use inference_ast::nodes::ArithMode;
    if matches!(ArithMode::DEFAULT, ArithMode::Wrapping) {
        expr.to_string()
    } else {
        format!("wrapping({expr})")
    }
}

/// The module every test below runs: for each operator of each type, a
/// function returning the 128-bit result through the result pointer, and two
/// returning its low and its high word as a `u64`.
///
/// The functions are named `{u,i}{op}`, the wrapping ones `{u,i}{op}_w`, and
/// the projections take `_lo` and `_hi` on top. The high projection reads the
/// word through `>> 64`, so the direct result is the observer that does not
/// rest on a shift.
#[cfg(test)]
fn operator_source() -> String {
    let mut text = String::new();
    for (prefix, ty) in [("u", "u128"), ("i", "i128")] {
        let mut rows = vec![
            ("add", checked("a + b"), true),
            ("add_w", wrapping("a + b"), true),
            ("sub", checked("a - b"), true),
            ("sub_w", wrapping("a - b"), true),
            ("shl", "a << b".to_string(), true),
            ("shr", "a >> b".to_string(), true),
        ];
        if ty == "i128" {
            rows.push(("neg", checked("-a"), false));
            rows.push(("neg_w", wrapping("-a"), false));
        }
        for (op, expr, binary) in rows {
            let params = if binary {
                format!("a: {ty}, b: {ty}")
            } else {
                format!("a: {ty}")
            };
            let low = wrapping("r as u64");
            let high = wrapping("(r >> 64) as u64");
            text += &format!("pub fn {prefix}{op}({params}) -> {ty} {{ return {expr}; }}\n");
            text += &format!(
                "pub fn {prefix}{op}_lo({params}) -> u64 {{ let r: {ty} = {expr}; return {low}; }}\n"
            );
            text += &format!(
                "pub fn {prefix}{op}_hi({params}) -> u64 {{ let r: {ty} = {expr}; return {high}; }}\n"
            );
        }
    }
    text
}

/// The operator module, compiled once and instantiated.
#[cfg(test)]
fn operator_runner() -> crate::codegen::wasm::wide_harness::wide_harness_support::Runner {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Runner, validate_upstream};
    let wasm = crate::utils::wasm_codegen(&operator_source());
    validate_upstream(&wasm, false, "the 128-bit operator module");
    Runner::new(&wasm)
}

/// A deterministic xorshift64 stream.
#[cfg(test)]
pub(super) struct XorShift(pub(super) u64);

#[cfg(test)]
impl XorShift {
    pub(super) fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// 128 bits from two draws, low word first.
    pub(super) fn next_u128(&mut self) -> u128 {
        let lo = u128::from(self.next_u64());
        let hi = u128::from(self.next_u64());
        hi << 64 | lo
    }
}

/// Runs the checked export `name` and its three companions on `args`: the
/// checked result and its two projected words must be `want`'s, or all three
/// must trap through `unreachable`; the wrapping result and its words must be
/// `wrapped`'s.
#[cfg(test)]
fn check_row(
    run: &mut crate::codegen::wasm::wide_harness::wide_harness_support::Runner,
    name: &str,
    args: &[crate::codegen::wasm::wide_harness::wide_harness_support::Arg],
    want: Option<u128>,
    wrapped: u128,
) {
    use crate::codegen::wasm::wide_harness::wide_harness_support::{high_word, low};
    run.expect_wide(name, args, want);
    run.expect_value(&format!("{name}_lo"), args, want.map(low));
    run.expect_value(&format!("{name}_hi"), args, want.map(high_word));
    let name = format!("{name}_w");
    run.expect_wide(&name, args, Some(wrapped));
    run.expect_value(&format!("{name}_lo"), args, Some(low(wrapped)));
    run.expect_value(&format!("{name}_hi"), args, Some(high_word(wrapped)));
}

/// The guarded rows at their boundaries, each vector written out with the
/// answer it must give, and that answer checked against Rust before it is
/// asked of the module.
#[cfg(test)]
mod trap_matrix {
    use super::{check_row, operator_runner};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg::{S, W};

    const LO: u128 = u64::MAX as u128;
    const HI: u128 = LO << 64;
    const U_MAX: u128 = u128::MAX;
    const I_MAX: i128 = i128::MAX;
    const I_MIN: i128 = i128::MIN;

    /// `u128` sums: `(a, b, a + b)`, `None` where it leaves `u128`.
    const U_ADD: &[(u128, u128, Option<u128>)] = &[
        (U_MAX, 0, Some(U_MAX)),
        (0, U_MAX, Some(U_MAX)),
        (U_MAX, 1, None),
        (1, U_MAX, None),
        (U_MAX - 1, 1, Some(U_MAX)),
        (U_MAX, U_MAX, None),
        (LO, 1, Some(1 << 64)),
        (LO, LO, Some((1 << 65) - 2)),
        (5 << 64 | LO, 1, Some(6 << 64)),
        (HI, LO, Some(U_MAX)),
        (HI | 1, LO, None),
        (HI, 1 << 64, None),
        ((U_MAX - 1) << 64 | LO, 1, Some(U_MAX << 64)),
        (HI | 1, HI | 1, None),
        (1 << 127, 1 << 127, None),
        (1 << 127, (1 << 127) - 1, Some(U_MAX)),
        (LO, HI | 1, None),
        (LO - 1, HI | 1, Some(U_MAX)),
        (5 << 64 | LO, HI | 1, None),
        (5, HI | 1, Some(HI | 6)),
        (1 << 63, 1 << 63, Some(1 << 64)),
    ];

    /// `u128` differences: `(a, b, a - b)`, `None` where it leaves `u128`.
    const U_SUB: &[(u128, u128, Option<u128>)] = &[
        (0, 0, Some(0)),
        (0, 1, None),
        (1, 1, Some(0)),
        (U_MAX, U_MAX, Some(0)),
        (U_MAX - 1, U_MAX, None),
        (U_MAX, 0, Some(U_MAX)),
        (0, U_MAX, None),
        (1 << 64, 1, Some(LO)),
        (1 << 64, LO, Some(1)),
        (1 << 64, 1 << 64 | 1, None),
        (5 << 64 | 1, 5 << 64 | 2, None),
        (5 << 64 | 2, 5 << 64 | 1, Some(1)),
        (5 << 64 | 7, 5 << 64 | 7, Some(0)),
        (6 << 64 | 1, 5 << 64 | 2, Some(LO)),
        (5 << 64 | LO, 6 << 64, None),
        (4 << 64 | LO, 5 << 64, None),
        (HI, HI | 1, None),
        (HI, LO, Some((U_MAX - 1) << 64 | 1)),
        (1 << 127, 1, Some((1 << 127) - 1)),
    ];

    /// `i128` sums: `(a, b, a + b)`, `None` where it leaves `i128`.
    const I_ADD: &[(i128, i128, Option<i128>)] = &[
        (I_MAX, 0, Some(I_MAX)),
        (I_MAX, 1, None),
        (I_MAX - 1, 1, Some(I_MAX)),
        (1, I_MAX, None),
        (I_MIN, -1, None),
        (I_MIN + 1, -1, Some(I_MIN)),
        (-1, I_MIN, None),
        (I_MIN, 0, Some(I_MIN)),
        (I_MIN, I_MAX, Some(-1)),
        (I_MAX, I_MIN, Some(-1)),
        (I_MIN, I_MIN, None),
        (I_MAX, I_MAX, None),
        (-1, 1, Some(0)),
        (-1, -1, Some(-2)),
        (I_MAX - LO as i128, LO as i128, Some(I_MAX)),
        (I_MAX - LO as i128 + 1, LO as i128, None),
        (I_MIN + LO as i128, -(LO as i128), Some(I_MIN)),
        (I_MIN + LO as i128, -(LO as i128) - 1, None),
        (I_MIN | 1, -2, None),
        (I_MIN | 2, -2, Some(I_MIN)),
        (LO as i128, LO as i128, Some((1 << 65) - 2)),
        (-(1 << 64), -(1 << 64), Some(-(1 << 65))),
    ];

    /// `i128` differences: `(a, b, a - b)`, `None` where it leaves `i128`.
    const I_SUB: &[(i128, i128, Option<i128>)] = &[
        (I_MIN, 1, None),
        (I_MIN + 1, 1, Some(I_MIN)),
        (I_MAX, -1, None),
        (I_MAX - 1, -1, Some(I_MAX)),
        (0, I_MIN, None),
        (-1, I_MIN, Some(I_MAX)),
        (0, I_MAX, Some(-I_MAX)),
        (-1, I_MAX, Some(I_MIN)),
        (-2, I_MAX, None),
        (I_MIN, I_MIN, Some(0)),
        (I_MAX, I_MAX, Some(0)),
        (I_MIN, I_MAX, None),
        (I_MAX, I_MIN, None),
        (1 << 64, 1, Some(LO as i128)),
        (I_MIN, 0, Some(I_MIN)),
        (I_MIN | 1, 1, Some(I_MIN)),
        (I_MIN | 1, 2, None),
        (I_MIN + (1 << 64), 1 << 64, Some(I_MIN)),
        (I_MIN + (1 << 64), (1 << 64) + 1, None),
        (I_MAX - (1 << 64), -(1 << 64), Some(I_MAX)),
        (I_MAX - (1 << 64), -(1 << 64) - 1, None),
        (0, 1, Some(-1)),
    ];

    /// `i128` negations: `(a, -a)`, `None` at `i128::MIN` alone.
    const I_NEG: &[(i128, Option<i128>)] = &[
        (I_MIN, None),
        (I_MIN + 1, Some(I_MAX)),
        (I_MAX, Some(I_MIN + 1)),
        (0, Some(0)),
        (1, Some(-1)),
        (-1, Some(1)),
        (1 << 64, Some(-(1 << 64))),
        (LO as i128, Some(-(LO as i128))),
        (I_MIN | LO as i128, Some(-(I_MIN | LO as i128))),
        (I_MIN + (1 << 64), Some(I_MAX - LO as i128)),
        (-(1 << 64), Some(1 << 64)),
        (1 << 63, Some(-(1 << 63))),
    ];

    /// Each table holds vectors on both sides of its boundary.
    fn assert_two_sided<T>(table: &[T], traps: impl Fn(&T) -> bool, what: &str) {
        let trapping = table.iter().filter(|row| traps(row)).count();
        assert!(trapping >= 5, "{what}: only {trapping} trapping vectors");
        assert!(
            table.len() - trapping >= 5,
            "{what}: only {} returning vectors",
            table.len() - trapping
        );
    }

    #[test]
    fn the_tables_agree_with_rust() {
        for &(a, b, want) in U_ADD {
            assert_eq!(a.checked_add(b), want, "{a:#x} + {b:#x}");
        }
        for &(a, b, want) in U_SUB {
            assert_eq!(a.checked_sub(b), want, "{a:#x} - {b:#x}");
        }
        for &(a, b, want) in I_ADD {
            assert_eq!(a.checked_add(b), want, "{a} + {b}");
        }
        for &(a, b, want) in I_SUB {
            assert_eq!(a.checked_sub(b), want, "{a} - {b}");
        }
        for &(a, want) in I_NEG {
            assert_eq!(a.checked_neg(), want, "-{a}");
        }
        assert_two_sided(U_ADD, |row| row.2.is_none(), "u128 +");
        assert_two_sided(U_SUB, |row| row.2.is_none(), "u128 -");
        assert_two_sided(I_ADD, |row| row.2.is_none(), "i128 +");
        assert_two_sided(I_SUB, |row| row.2.is_none(), "i128 -");
        assert_eq!(
            I_NEG.iter().filter(|row| row.1.is_none()).count(),
            1,
            "-MIN is the one trap"
        );
    }

    #[test]
    fn u128_sums_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in U_ADD {
            check_row(&mut run, "uadd", &[W(a), W(b)], want, a.wrapping_add(b));
        }
    }

    #[test]
    fn u128_differences_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in U_SUB {
            check_row(&mut run, "usub", &[W(a), W(b)], want, a.wrapping_sub(b));
        }
    }

    #[test]
    fn i128_sums_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in I_ADD {
            let wrapped = a.wrapping_add(b) as u128;
            check_row(
                &mut run,
                "iadd",
                &[S(a), S(b)],
                want.map(|v| v as u128),
                wrapped,
            );
        }
    }

    #[test]
    fn i128_differences_trap_exactly_where_they_leave_the_type() {
        let mut run = operator_runner();
        for &(a, b, want) in I_SUB {
            let wrapped = a.wrapping_sub(b) as u128;
            check_row(
                &mut run,
                "isub",
                &[S(a), S(b)],
                want.map(|v| v as u128),
                wrapped,
            );
        }
    }

    #[test]
    fn only_the_negation_of_i128_min_traps() {
        let mut run = operator_runner();
        for &(a, want) in I_NEG {
            check_row(
                &mut run,
                "ineg",
                &[S(a)],
                want.map(|v| v as u128),
                a.wrapping_neg() as u128,
            );
        }
    }
}

/// Every operator of both types in both modes against Rust's own, over every
/// pair of edge values and a pseudo-random stream.
#[cfg(test)]
mod differential {
    use super::{XorShift, check_row, operator_runner};
    use crate::codegen::wasm::wide_harness::wide_harness_support::{
        Arg::{S, W},
        Runner, high_word, low, shift_distance,
    };

    /// The edge bit patterns: 0, 1, 2^32±1, 2^63±1, 2^64±1, 2^127±1 and
    /// their neighbours, each read as a `u128` and as an `i128` — so
    /// `u128::MAX` is also -1 and 2^127 is also `i128::MIN` — plus each word
    /// all ones over the other zero.
    fn edges() -> Vec<u128> {
        let mut values = vec![0u128, 1, 2, u128::MAX, u128::MAX - 1];
        for k in [32, 63, 64, 127] {
            let p = 1u128 << k;
            values.extend([p - 1, p, p + 1]);
        }
        values.extend([u128::from(u64::MAX) << 64, 5 << 64 | u128::from(u64::MAX)]);
        values.sort_unstable();
        values.dedup();
        values
    }

    /// The edge cross product, then a pseudo-random stream, a third of whose
    /// pairs share a high word so the low words decide.
    fn pairs() -> Vec<(u128, u128)> {
        let edges = edges();
        let mut pairs: Vec<(u128, u128)> = edges
            .iter()
            .flat_map(|&a| edges.iter().map(move |&b| (a, b)))
            .collect();
        let mut rng = XorShift(0xD1B5_4A32_D192_ED03);
        for i in 0..300 {
            let a = rng.next_u128();
            let mut b = rng.next_u128();
            if i % 3 == 0 {
                b = (a & !0u128 << 64) | (b & u128::from(u64::MAX));
            }
            pairs.push((a, b));
        }
        pairs
    }

    /// The counts the shifts are measured at: within a word, either side of
    /// its boundary, at and past 128, and with a high word that is not zero —
    /// which the shift ignores, and which an `i128` count reads as negative.
    fn counts() -> Vec<u128> {
        let mut counts = vec![
            0u128, 1, 2, 31, 32, 62, 63, 64, 65, 66, 100, 126, 127, 128, 129, 191, 192, 255, 256,
        ];
        counts.extend([
            1 << 64,
            1 << 64 | 1,
            1 << 64 | 64,
            5 << 70 | 127,
            1 << 127 | 63,
            u128::MAX,
            u128::MAX - 64,
            u128::from(u64::MAX),
        ]);
        counts
    }

    #[test]
    fn sums_and_differences_match_rust_at_both_types() {
        let mut run = operator_runner();
        let pairs = pairs();
        assert!(pairs.len() > 500, "only {} pairs", pairs.len());
        let mut traps = 0;
        for (a, b) in pairs {
            let (wa, wb) = (W(a), W(b));
            check_row(
                &mut run,
                "uadd",
                &[wa, wb],
                a.checked_add(b),
                a.wrapping_add(b),
            );
            check_row(
                &mut run,
                "usub",
                &[wa, wb],
                a.checked_sub(b),
                a.wrapping_sub(b),
            );
            let (sa, sb) = (a as i128, b as i128);
            let (ia, ib) = (S(sa), S(sb));
            let sum = sa.checked_add(sb).map(|v| v as u128);
            let difference = sa.checked_sub(sb).map(|v| v as u128);
            check_row(
                &mut run,
                "iadd",
                &[ia, ib],
                sum,
                sa.wrapping_add(sb) as u128,
            );
            check_row(
                &mut run,
                "isub",
                &[ia, ib],
                difference,
                sa.wrapping_sub(sb) as u128,
            );
            traps += [
                a.checked_add(b).is_none(),
                a.checked_sub(b).is_none(),
                sum.is_none(),
                difference.is_none(),
            ]
            .into_iter()
            .filter(|&t| t)
            .count();
        }
        assert!(
            traps > 300,
            "the stream must reach the guards, not only their quiet side: {traps}"
        );
    }

    #[test]
    fn negation_matches_rust() {
        let mut run = operator_runner();
        let mut values = edges();
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        values.extend((0..300).map(|_| rng.next_u128()));
        for v in values {
            let s = v as i128;
            check_row(
                &mut run,
                "ineg",
                &[S(s)],
                s.checked_neg().map(|v| v as u128),
                s.wrapping_neg() as u128,
            );
        }
    }

    /// Asserts the shift export `name` and its projections on `(v, n)`.
    fn check_shift(
        run: &mut Runner,
        name: &str,
        args: [crate::codegen::wasm::wide_harness::wide_harness_support::Arg; 2],
        want: u128,
    ) {
        run.expect_wide(name, &args, Some(want));
        run.expect_value(&format!("{name}_lo"), &args, Some(low(want)));
        run.expect_value(&format!("{name}_hi"), &args, Some(high_word(want)));
    }

    #[test]
    fn shifts_match_rust_at_every_count() {
        let mut run = operator_runner();
        let mut values = edges();
        let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
        values.extend((0..40).map(|_| rng.next_u128()));
        let mut counts = counts();
        counts.extend((0..10).map(|_| rng.next_u128()));
        for &v in &values {
            for &n in &counts {
                let k = shift_distance(n);
                assert_eq!(k, (n as u64 & 127) as u32);
                check_shift(&mut run, "ushl", [W(v), W(n)], v.wrapping_shl(k));
                check_shift(&mut run, "ushr", [W(v), W(n)], v.wrapping_shr(k));
                let s = v as i128;
                check_shift(&mut run, "ishl", [S(s), W(n)], s.wrapping_shl(k) as u128);
                check_shift(&mut run, "ishr", [S(s), W(n)], s.wrapping_shr(k) as u128);
            }
        }
    }

    /// The shifts whose answer is easiest to get wrong, written out: across
    /// the word boundary from both sides, a count of 128, and a count whose
    /// high word is set.
    #[test]
    fn the_word_boundary_counts_are_exact() {
        let mut run = operator_runner();
        let v = 0x8000_0000_0000_0001_8000_0000_0000_0001u128;
        let cases: [(&str, u128, u128); 12] = [
            ("ushl", 0, v),
            ("ushl", 64, 0x8000_0000_0000_0001_0000_0000_0000_0000),
            ("ushl", 63, 0xC000_0000_0000_0000_8000_0000_0000_0000),
            ("ushl", 65, 0x0000_0000_0000_0002_0000_0000_0000_0000),
            ("ushr", 64, 0x8000_0000_0000_0001),
            ("ushr", 63, 0x0000_0000_0000_0001_0000_0000_0000_0003),
            ("ushr", 127, 1),
            ("ushr", 128, v),
            ("ishr", 64, 0xFFFF_FFFF_FFFF_FFFF_8000_0000_0000_0001),
            ("ishr", 127, u128::MAX),
            (
                "ishr",
                1 << 64 | 65,
                0xFFFF_FFFF_FFFF_FFFF_C000_0000_0000_0000,
            ),
            ("ishl", 255, 1 << 127),
        ];
        for (name, n, want) in cases {
            run.expect_wide(name, &[W(v), W(n)], Some(want));
        }
    }
}

/// `inference.checked` lists a function exactly when it carries a 128-bit
/// guard.
#[cfg(test)]
mod checked_listing {
    use super::{checked, wrapping};
    use crate::utils::{checked_indices, export_index, wasm_codegen};
    use rustc_hash::FxHashSet;

    #[test]
    fn a_function_is_listed_exactly_when_it_guards_128_bit_arithmetic() {
        let rows: [(&str, &str, String, bool); 14] = [
            ("u_add", "u128", checked("a + b"), true),
            ("u_sub", "u128", checked("a - b"), true),
            ("i_add", "i128", checked("a + b"), true),
            ("i_sub", "i128", checked("a - b"), true),
            ("i_neg", "i128", checked("-a"), true),
            ("u_mixed", "u128", checked("wrapping(a + b) - b"), true),
            ("i_inner", "i128", wrapping("a + checked(-b)"), true),
            ("u_add_w", "u128", wrapping("a + b"), false),
            ("i_neg_w", "i128", wrapping("-a"), false),
            ("u_shl", "u128", "a << b".to_string(), false),
            ("i_shr", "i128", "a >> b".to_string(), false),
            ("u_shr", "u128", "(a >> b) << b".to_string(), false),
            ("u_bits", "u128", "(a & b) | ~a".to_string(), false),
            ("i_both_w", "i128", wrapping("-(a - b) + (a << b)"), false),
        ];
        let mut source = String::new();
        for (name, ty, expr, _) in &rows {
            source += &format!("pub fn {name}(a: {ty}, b: {ty}) -> {ty} {{ return {expr}; }}\n");
        }
        let wasm = wasm_codegen(&source);
        let listed: FxHashSet<u32> = checked_indices(&wasm)
            .expect("a module with a 128-bit guard carries `inference.checked`")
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
        assert_eq!(
            listed.len(),
            rows.iter().filter(|row| row.3).count(),
            "{listed:?}"
        );
    }

    #[test]
    fn a_module_with_only_wrapping_and_shifts_carries_no_section() {
        let source = format!(
            "pub fn f(a: u128, b: u128) -> u128 {{ return {}; }}\n\
             pub fn g(a: i128, b: i128) -> i128 {{ return {}; }}\n",
            wrapping("(a + b) - (a << b)"),
            wrapping("-(a >> b)"),
        );
        let wasm = wasm_codegen(&source);
        assert_eq!(checked_indices(&wasm), None, "nothing is guarded");
    }
}

/// What each sequence contains: a checked operator one guard branch ending in
/// `unreachable`, a wrapping one or a shift no branch at all, and none of them
/// a division or a remainder — the instructions that trap on their own — or a
/// call: these operators are inline, unlike the 128-bit `*`, `/` and `%`.
#[cfg(test)]
mod shapes {
    use super::{checked, wrapping};
    use crate::utils::wasm_codegen;
    use inf_wasmparser::{Operator, Parser, Payload};

    /// What one function body holds, counted.
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Counts {
        ifs: usize,
        other_branches: usize,
        unreachables: usize,
        divisions: usize,
        selects: usize,
        calls: usize,
    }

    /// The counts of the body of `f` in the module `source` compiles to.
    ///
    /// Found by name: a module whose bodies multiply, divide or take a
    /// remainder at 128 bits carries the routines those operators call after
    /// every function of the source, so the last body is not `f`'s.
    fn body_of_f(source: &str) -> Counts {
        let wasm = wasm_codegen(source);
        let index = crate::utils::export_index(&wasm, "f");
        let mut imports = 0;
        let mut position = 0;
        let mut found = None;
        for payload in Parser::new(0).parse_all(&wasm) {
            match payload {
                Ok(Payload::ImportSection(reader)) => imports = reader.count(),
                Ok(Payload::CodeSectionEntry(body)) => {
                    if imports + position == index {
                        let mut counts = Counts::default();
                        for op in body.get_operators_reader().expect("operators") {
                            match op.expect("an operator") {
                                Operator::If { .. } => counts.ifs += 1,
                                Operator::Br { .. }
                                | Operator::BrIf { .. }
                                | Operator::BrTable { .. }
                                | Operator::Loop { .. }
                                | Operator::Block { .. } => counts.other_branches += 1,
                                Operator::Unreachable => counts.unreachables += 1,
                                Operator::I64DivS
                                | Operator::I64DivU
                                | Operator::I64RemS
                                | Operator::I64RemU
                                | Operator::I32DivS
                                | Operator::I32DivU
                                | Operator::I32RemS
                                | Operator::I32RemU => counts.divisions += 1,
                                Operator::Select | Operator::TypedSelect { .. } => {
                                    counts.selects += 1;
                                }
                                Operator::Call { .. } => counts.calls += 1,
                                _ => {}
                            }
                        }
                        found = Some(counts);
                    }
                    position += 1;
                }
                _ => {}
            }
        }
        found.expect("a body for `f`")
    }

    /// Every body ends `return; unreachable`, so a body with `n` guards holds
    /// `n + 1` of them.
    fn guarded(guards: usize, selects: usize) -> Counts {
        Counts {
            ifs: guards,
            other_branches: 0,
            unreachables: guards + 1,
            divisions: 0,
            selects,
            calls: 0,
        }
    }

    #[test]
    fn each_checked_operator_is_one_guard_and_no_other_branch() {
        for (ty, expr, guards, selects) in [
            ("u128", checked("a + b"), 1, 0),
            ("u128", checked("a - b"), 1, 0),
            ("i128", checked("a + b"), 1, 0),
            ("i128", checked("a - b"), 1, 0),
            ("i128", checked("-a"), 1, 0),
            ("u128", checked("(a + b) - (b + a)"), 3, 0),
            ("i128", checked("-(a - b) + -a"), 4, 0),
            ("u128", wrapping("a + b"), 0, 0),
            ("u128", wrapping("a - b"), 0, 0),
            ("i128", wrapping("-a"), 0, 0),
            ("i128", wrapping("(a + b) - -b"), 0, 0),
            ("u128", "a << b".to_string(), 0, 2),
            ("u128", "a >> b".to_string(), 0, 2),
            ("i128", "a >> b".to_string(), 0, 2),
            ("i128", "(a << b) >> b".to_string(), 0, 4),
            ("u128", format!("{} << b", checked("a + b")), 1, 2),
        ] {
            let source = format!("pub fn f(a: {ty}, b: {ty}) -> {ty} {{ return {expr}; }}");
            assert_eq!(body_of_f(&source), guarded(guards, selects), "{source}");
        }
    }
}

/// The lowering's coverage marks, counted where they must fire and where they
/// must not.
#[cfg(test)]
mod marks {
    use super::{checked, wrapping};
    use crate::utils::wasm_codegen;

    #[test]
    fn a_sum_or_a_difference_hits_its_mark_in_both_modes_and_a_guard_only_when_checked() {
        let source = format!(
            "pub fn f(a: u128, b: u128) -> u128 {{ return {}; }}\n\
             pub fn g(a: i128, b: i128) -> i128 {{ return {}; }}\n",
            checked(&format!("{} + (a - b)", wrapping("a - b"))),
            checked("a + b"),
        );
        cov_mark::check_count!(wasm_codegen_wide_add_sub, 4);
        cov_mark::check_count!(wasm_codegen_overflow_guard_two_words, 3);
        cov_mark::check_count!(wasm_codegen_overflow_guard_add, 2);
        cov_mark::check_count!(wasm_codegen_overflow_guard_sub, 1);
        cov_mark::check_count!(wasm_codegen_wide_mul_call, 0);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
        wasm_codegen(&source);
    }

    #[test]
    fn a_negation_hits_its_mark_in_both_modes_and_a_guard_only_when_checked() {
        let source = format!(
            "pub fn f(a: i128) -> i128 {{ return {}; }}\n\
             pub fn g(a: i128) -> i128 {{ return {}; }}\n",
            checked("-a"),
            wrapping("-a"),
        );
        cov_mark::check_count!(wasm_codegen_wide_negation, 2);
        cov_mark::check_count!(wasm_codegen_overflow_guard_two_words, 1);
        cov_mark::check_count!(wasm_codegen_overflow_guard_neg, 1);
        cov_mark::check_count!(wasm_codegen_wide_mul_call, 0);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
        wasm_codegen(&source);
    }

    #[test]
    fn a_shift_hits_its_mark_and_no_guard() {
        let source = "pub fn f(a: u128, b: u128) -> u128 { return (a << b) >> b; }\n\
                      pub fn g(a: i128, b: i128) -> i128 { return a >> b; }\n";
        cov_mark::check_count!(wasm_codegen_wide_shift, 3);
        cov_mark::check_count!(wasm_codegen_overflow_guard_two_words, 0);
        cov_mark::check_count!(wasm_codegen_wide_add_sub, 0);
        cov_mark::check_count!(wasm_codegen_wide_divmod_call, 0);
        cov_mark::check_count!(wasm_codegen_wide_routine_appended, 0);
        wasm_codegen(source);
    }

    #[test]
    fn wrapping_arithmetic_reaches_no_guard() {
        let source = format!(
            "pub fn f(a: u128, b: u128) -> u128 {{ return {}; }}\n\
             pub fn g(a: i128, b: i128) -> i128 {{ return {}; }}\n",
            wrapping("(a + b) - a"),
            wrapping("-(a + b)"),
        );
        cov_mark::check_count!(wasm_codegen_wide_add_sub, 3);
        cov_mark::check_count!(wasm_codegen_wide_negation, 1);
        cov_mark::check_count!(wasm_codegen_overflow_guard_two_words, 0);
        wasm_codegen(&source);
    }
}
