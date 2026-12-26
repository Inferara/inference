// Example programs over `u128` and `i128`, written the way a user of the
// language writes them (#559).
//
// The other `wide_*` files measure the operators one at a time. This one runs
// whole programs: each test holds one program as inline source, compiles it
// through the full pipeline, runs its exports under wasmtime on boundary
// values and on a deterministic pseudo-random stream, and compares every
// result with a reference written in Rust over Rust's own 128-bit integers.
// The reference decides, through `checked_*`, whether a call returns or traps,
// and most tests also require that the inputs reached both outcomes.
//
// - `contracts`: the arithmetic of a token contract — voting power, tallies,
//   swaps, shares, vesting, rewards — where 64-bit inputs meet products that
//   need 128 bits;
// - `fixed_point`: Q64.64 numbers and compound growth;
// - `number_theory`: factorials, Fibonacci numbers, divisors, modular
//   arithmetic, roots and decimal digits;
// - `bits`: population counts, reversals, packing and rotation;
// - `hashing`: mixing functions that wrap by design;
// - `signed`: interest, differences, rounding and ordering on `i128`;
// - `aggregates`: 128-bit values in structs and arrays, across calls;
// - `specifications`: `forall` functions over such values, in proof mode;
// - `refused_specifications`: what a user would write next and is told to
//   write differently.

/// The inputs the examples share, and a runner that counts how their calls end.
#[cfg(test)]
mod support {
    use super::super::wide_arith::XorShift;
    use crate::codegen::wasm::wide_harness::wide_harness_support::{Arg, Runner, validate_upstream};
    use crate::utils::wasm_codegen;

    /// A compiled example, and how many of its calls returned and trapped.
    pub(super) struct Program {
        run: Runner,
        returned: usize,
        trapped: usize,
    }

    impl Program {
        /// Compiles `source` with analysis run, checks the module against an
        /// unmodified WebAssembly 1.0 validator, and instantiates it.
        pub(super) fn new(source: &str) -> Self {
            let wasm = wasm_codegen(source);
            validate_upstream(&wasm, false, "the example");
            Self { run: Runner::new(&wasm), returned: 0, trapped: 0 }
        }

        fn count(&mut self, returns: bool) {
            if returns {
                self.returned += 1;
            } else {
                self.trapped += 1;
            }
        }

        /// Expects the `u128` in `want`, or a trap when there is none.
        pub(super) fn wide(&mut self, name: &str, args: &[Arg], want: Option<u128>) {
            self.run.expect_wide(name, args, want);
            self.count(want.is_some());
        }

        /// Expects the `i128` in `want`, or a trap when there is none.
        pub(super) fn signed(&mut self, name: &str, args: &[Arg], want: Option<i128>) {
            self.wide(name, args, want.map(|v| v as u128));
        }

        /// Expects the `u64` in `want`, or a trap when there is none.
        pub(super) fn word(&mut self, name: &str, args: &[Arg], want: Option<u64>) {
            self.run.expect_value(name, args, want.map(|v| i128::from(v as i64)));
            self.count(want.is_some());
        }

        /// Expects the `i32` in `want`, or a trap when there is none.
        pub(super) fn int(&mut self, name: &str, args: &[Arg], want: Option<i32>) {
            self.run.expect_value(name, args, want.map(i128::from));
            self.count(want.is_some());
        }

        /// Expects the canonical `bool` for `want`.
        pub(super) fn truth(&mut self, name: &str, args: &[Arg], want: bool) {
            assert_eq!(self.run.truth(name, args), want, "`{name}{args:?}`");
            self.count(true);
        }

        /// Asserts that at least `returned` calls returned and at least
        /// `trapped` trapped, so neither outcome was left to chance.
        pub(super) fn assert_reached(&self, returned: usize, trapped: usize) {
            assert!(self.returned >= returned, "only {} calls returned", self.returned);
            assert!(self.trapped >= trapped, "only {} calls trapped", self.trapped);
        }
    }

    /// A `u64` argument.
    pub(super) fn u(v: u64) -> Arg {
        Arg::I64(v as i64)
    }

    /// The `u64` values an example is most likely to get wrong.
    pub(super) const WORDS: [u64; 9] = [
        0,
        1,
        2,
        10_000,
        (1 << 32) - 1,
        1 << 32,
        i64::MAX as u64,
        1 << 63,
        u64::MAX,
    ];

    /// The `u128` values an example is most likely to get wrong.
    pub(super) const WIDES: [u128; 12] = [
        0,
        1,
        2,
        3,
        1_000_000_007,
        (1 << 64) - 1,
        1 << 64,
        (1 << 64) + 1,
        (1 << 127) - 1,
        1 << 127,
        u128::MAX - 1,
        u128::MAX,
    ];

    /// The `i128` values an example is most likely to get wrong.
    pub(super) const SIGNEDS: [i128; 13] = [
        i128::MIN,
        i128::MIN + 1,
        -(1 << 64) - 1,
        -(1 << 64),
        -10_001,
        -1,
        0,
        1,
        2,
        10_001,
        1 << 64,
        i128::MAX - 1,
        i128::MAX,
    ];

    /// A deterministic stream of values of every length, so small numbers and
    /// numbers that fill their type are both common.
    pub(super) struct Stream(XorShift);

    impl Stream {
        pub(super) fn new(seed: u64) -> Self {
            Self(XorShift(seed))
        }

        /// A number below `bound`.
        pub(super) fn below(&mut self, bound: u64) -> u64 {
            self.0.next_u64() % bound
        }

        /// A `u64` of 1 to 64 significant bits.
        pub(super) fn word(&mut self) -> u64 {
            let shift = self.below(64);
            self.0.next_u64() >> shift
        }

        /// A `u128` of 1 to 128 significant bits.
        pub(super) fn wide(&mut self) -> u128 {
            let shift = self.below(128);
            self.0.next_u128() >> shift
        }

        /// An `i128` of either sign and any length.
        pub(super) fn signed(&mut self) -> i128 {
            let shift = self.below(128);
            self.0.next_u128() as i128 >> shift
        }
    }
}

/// Token-contract arithmetic: amounts are `u64` at the interface, or `u128`
/// where the token has many decimals, and every product is taken in 128 bits
/// before it is divided back.
#[cfg(test)]
mod contracts {
    use super::support::{Program, Stream, WIDES, WORDS, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// Voting power decays linearly over the time a balance stays locked:
    /// `balance * remaining / max_lock`, zero once the lock has expired. A
    /// lock longer than the maximum can push the power out of `u64`, which the
    /// narrowing back refuses.
    #[test]
    fn voting_power_of_a_locked_balance() {
        const MAX_LOCK: u64 = 126_144_000;
        let mut program = Program::new(
            "const MAX_LOCK: u128 = 126144000;
            pub fn voting_power(balance: u64, unlock_at: u64, now: u64) -> u64 {
                if now >= unlock_at { return 0; }
                let remaining: u64 = unlock_at - now;
                return (balance as u128 * remaining as u128 / MAX_LOCK) as u64;
            }",
        );
        let mut check = |balance: u64, unlock_at: u64, now: u64| {
            let remaining = unlock_at.saturating_sub(now);
            let power = u128::from(balance) * u128::from(remaining) / u128::from(MAX_LOCK);
            program.word("voting_power", &[u(balance), u(unlock_at), u(now)], u64::try_from(power).ok());
        };
        for balance in WORDS {
            for unlock_at in [0, 1, MAX_LOCK - 1, MAX_LOCK, MAX_LOCK + 1, u64::MAX] {
                for now in [0, 1, MAX_LOCK, u64::MAX] {
                    check(balance, unlock_at, now);
                }
            }
        }
        let mut stream = Stream::new(0x5EED_0001);
        for _ in 0..300 {
            let now = stream.below(1 << 40);
            check(stream.word(), now + stream.below(2 * MAX_LOCK), now);
        }
        program.assert_reached(400, 15);
    }

    /// `a * b / c` over `u64` with the product held in full, rounded down and
    /// rounded up. A zero divisor traps, and so does a quotient past `u64`.
    #[test]
    fn mul_div_with_a_full_width_product() {
        let mut program = Program::new(
            "pub fn mul_div(a: u64, b: u64, c: u64) -> u64 {
                return (a as u128 * b as u128 / c as u128) as u64;
            }
            pub fn mul_div_up(a: u64, b: u64, c: u64) -> u64 {
                let product: u128 = a as u128 * b as u128;
                let divisor: u128 = c as u128;
                let mut quotient: u128 = product / divisor;
                if product % divisor != 0 { quotient = quotient + 1; }
                return quotient as u64;
            }",
        );
        let mut check = |a: u64, b: u64, c: u64| {
            let product = u128::from(a) * u128::from(b);
            let down = product.checked_div(u128::from(c));
            let up = (c != 0).then(|| product.div_ceil(u128::from(c)));
            let args = [u(a), u(b), u(c)];
            program.word("mul_div", &args, down.and_then(|q| u64::try_from(q).ok()));
            program.word("mul_div_up", &args, up.and_then(|q| u64::try_from(q).ok()));
        };
        for a in WORDS {
            for b in WORDS {
                for c in WORDS {
                    check(a, b, c);
                }
            }
        }
        let mut stream = Stream::new(0x5EED_0002);
        for _ in 0..300 {
            check(stream.word(), stream.word(), stream.word());
        }
        program.assert_reached(500, 300);
    }

    /// The outcome of a proposal: no quorum, rejected, or passed. The shares
    /// are compared by cross-multiplication, so nothing is lost to rounding,
    /// and weights too large to scale by the basis points trap.
    #[test]
    fn proposal_outcome_by_quorum_and_threshold() {
        let mut program = Program::new(
            "const BPS: u128 = 10000;
            struct Tally {
                yes: u128;
                no: u128;
                abstain: u128;

                fn cast(self) -> u128 { return self.yes + self.no + self.abstain; }
                fn passes(self, threshold_bps: u128) -> bool {
                    return self.yes * BPS >= threshold_bps * (self.yes + self.no);
                }
            }
            pub fn outcome(yes: u128, no: u128, abstain: u128, supply: u128, quorum_bps: u32, threshold_bps: u32) -> i32 {
                let tally: Tally = Tally { yes: yes, no: no, abstain: abstain };
                if tally.cast() * BPS < supply * quorum_bps as u128 { return 0; }
                if tally.passes(threshold_bps as u128) { return 2; }
                return 1;
            }",
        );
        let outcome = |yes: u128, no: u128, abstain: u128, supply: u128, quorum: u32, threshold: u32| {
            let cast = yes.checked_add(no)?.checked_add(abstain)?;
            if cast.checked_mul(10_000)? < supply.checked_mul(u128::from(quorum))? {
                return Some(0);
            }
            let bar = u128::from(threshold).checked_mul(yes.checked_add(no)?)?;
            Some(if yes.checked_mul(10_000)? >= bar { 2 } else { 1 })
        };
        let mut seen = [0; 3];
        let mut check = |yes: u128, no: u128, abstain: u128, supply: u128, quorum: u32, threshold: u32| {
            let want = outcome(yes, no, abstain, supply, quorum, threshold);
            let args = [
                Arg::W(yes),
                Arg::W(no),
                Arg::W(abstain),
                Arg::W(supply),
                Arg::I32(quorum as i32),
                Arg::I32(threshold as i32),
            ];
            program.int("outcome", &args, want);
            if let Some(result) = want {
                seen[result as usize] += 1;
            }
        };
        let token = 1_000_000_000_000_000_000u128;
        check(50 * token, 50 * token, 0, 1000 * token, 1000, 5000);
        check(50 * token - 1, 50 * token, 1, 1000 * token, 1000, 5000);
        check(50 * token - 1, 50 * token, 0, 1000 * token, 1000, 5000);
        check(0, 0, 0, 0, 0, 0);
        check(u128::MAX, 1, 0, 1, 1, 1);
        check(u128::MAX / 10_000, 0, 0, u128::MAX / 10_000, 10_000, 10_000);
        check(u128::MAX / 10_000 + 1, 0, 0, 1, 1, 1);
        let mut stream = Stream::new(0x5EED_0003);
        for _ in 0..400 {
            let (yes, no) = (stream.wide() >> 8, stream.wide() >> 8);
            let supply = (yes + no).saturating_mul(u128::from(stream.below(12) + 1));
            check(yes, no, stream.wide() >> 40, supply, stream.below(3000) as u32, stream.below(10_001) as u32);
        }
        program.assert_reached(300, 20);
        assert!(seen.iter().all(|&n| n >= 30), "every outcome is reached: {seen:?}");
    }

    /// Quadratic voting: `n` votes on one proposal cost `n * n` credits, and
    /// overspending the credits traps on the subtraction.
    #[test]
    fn quadratic_voting_credits() {
        let mut program = Program::new(
            "fn cost(votes: u64) -> u128 {
                let n: u128 = votes as u128;
                return n * n;
            }
            pub fn credits_left(credits: u128, a: u64, b: u64, c: u64) -> u128 {
                return credits - (cost(a) + cost(b) + cost(c));
            }",
        );
        let cost = |votes: u64| u128::from(votes) * u128::from(votes);
        let mut check = |credits: u128, votes: [u64; 3]| {
            let spent = votes.iter().try_fold(0u128, |sum, &v| sum.checked_add(cost(v)));
            let args = [Arg::W(credits), u(votes[0]), u(votes[1]), u(votes[2])];
            program.wide("credits_left", &args, spent.and_then(|s| credits.checked_sub(s)));
        };
        check(100, [6, 8, 0]);
        check(99, [6, 8, 0]);
        check(u128::MAX, [u64::MAX, 0, 0]);
        check(u128::MAX, [u64::MAX, u64::MAX, u64::MAX]);
        let mut stream = Stream::new(0x5EED_0004);
        for i in 0..300 {
            let votes = [stream.word(), stream.word(), stream.word() >> 1];
            let exact = votes.iter().fold(0u128, |sum, &v| sum.wrapping_add(cost(v)));
            check(exact.wrapping_sub(u128::from(i % 3 == 0)), votes);
            check(stream.wide(), votes);
        }
        program.assert_reached(250, 150);
    }

    /// Delegated balances sum into a `u128` total that no `u64` could hold,
    /// and the delegate's share of the supply comes out in basis points.
    #[test]
    fn delegated_balances_sum_past_u64() {
        let mut program = Program::new(
            "fn total(balances: [u64; 6]) -> u128 {
                let mut sum: u128 = 0;
                let mut i: i32 = 0;
                loop i < 6 {
                    sum = sum + balances[i] as u128;
                    i = i + 1;
                }
                return sum;
            }
            pub fn delegated(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u128 {
                let balances: [u64; 6] = [a, b, c, d, e, f];
                return total(balances);
            }
            pub fn first_share_bps(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u32 {
                let balances: [u64; 6] = [a, b, c, d, e, f];
                return (a as u128 * 10000 / total(balances)) as u32;
            }",
        );
        let mut check = |balances: [u64; 6]| {
            let args = balances.map(u);
            let total: u128 = balances.iter().map(|&b| u128::from(b)).sum();
            program.wide("delegated", &args, Some(total));
            let share = (u128::from(balances[0]) * 10_000).checked_div(total);
            program.int("first_share_bps", &args, share.map(|s| i32::try_from(s).expect("at most 10000")));
        };
        check([u64::MAX; 6]);
        check([0; 6]);
        check([0, 0, 0, 0, 0, u64::MAX]);
        check([u64::MAX, 1, 0, 0, 0, 0]);
        let mut stream = Stream::new(0x5EED_0005);
        for _ in 0..200 {
            check(std::array::from_fn(|_| stream.word()));
        }
        program.assert_reached(400, 1);
    }

    /// The output of a constant-product swap with a fee in basis points, and
    /// the pool's product, which a swap never lowers. Reserves too large for
    /// the 128-bit numerator trap instead of mispricing the trade.
    #[test]
    fn constant_product_swap_with_a_fee() {
        let mut program = Program::new(
            "const BPS: u128 = 10000;
            fn quote(amount_in: u128, reserve_in: u128, reserve_out: u128, fee_bps: u128) -> u128 {
                let taxed: u128 = amount_in * (BPS - fee_bps);
                return taxed * reserve_out / (reserve_in * BPS + taxed);
            }
            pub fn swap_out(amount_in: u128, reserve_in: u128, reserve_out: u128, fee_bps: u32) -> u128 {
                return quote(amount_in, reserve_in, reserve_out, fee_bps as u128);
            }
            pub fn keeps_product(amount_in: u128, reserve_in: u128, reserve_out: u128, fee_bps: u32) -> bool {
                let out: u128 = quote(amount_in, reserve_in, reserve_out, fee_bps as u128);
                return (reserve_in + amount_in) * (reserve_out - out) >= reserve_in * reserve_out;
            }",
        );
        let quote = |amount: u128, reserve_in: u128, reserve_out: u128, fee: u32| {
            let taxed = amount.checked_mul(10_000u128.checked_sub(u128::from(fee))?)?;
            let numerator = taxed.checked_mul(reserve_out)?;
            numerator.checked_div(reserve_in.checked_mul(10_000)?.checked_add(taxed)?)
        };
        let mut check = |amount: u128, reserve_in: u128, reserve_out: u128, fee: u32| {
            let args = [Arg::W(amount), Arg::W(reserve_in), Arg::W(reserve_out), Arg::I32(fee as i32)];
            let want = quote(amount, reserve_in, reserve_out, fee);
            program.wide("swap_out", &args, want);
            if want.is_some() && reserve_in < 1 << 60 && amount < 1 << 60 && reserve_out < 1 << 60 {
                program.truth("keeps_product", &args, true);
            }
        };
        check(1_000, 1_000_000, 1_000_000, 30);
        check(0, 5, 5, 30);
        check(0, 0, 5, 30);
        check(7, 0, 5, 0);
        check(7, 5, 5, 10_000);
        check(7, 5, 5, 10_001);
        check(u128::MAX / 10_000, 1, 1, 0);
        check(u128::MAX / 10_000, 1, 2, 0);
        let mut stream = Stream::new(0x5EED_0006);
        for _ in 0..200 {
            let (a, b, c) = (stream.word(), stream.word(), stream.word());
            check(a.into(), b.into(), c.into(), stream.below(1000) as u32);
            check(stream.wide(), stream.wide(), stream.wide(), stream.below(1000) as u32);
        }
        program.assert_reached(300, 50);
    }

    /// Shares minted for a deposit into a pool: the geometric mean of the two
    /// amounts for the first deposit, the smaller of the two proportions after.
    #[test]
    fn liquidity_shares_for_a_deposit() {
        let mut program = Program::new(
            "struct Pool { reserve_a: u128; reserve_b: u128; shares: u128; }
            fn min(a: u128, b: u128) -> u128 { if a < b { return a; } return b; }
            fn sqrt(n: u128) -> u128 {
                if n < 4 { return min(n, 1); }
                let mut x: u128 = n;
                let mut y: u128 = n / 2 + 1;
                loop y < x {
                    x = y;
                    y = (x + n / x) / 2;
                }
                return x;
            }
            fn minted(pool: Pool, a: u128, b: u128) -> u128 {
                if pool.shares == 0 { return sqrt(a * b); }
                return min(a * pool.shares / pool.reserve_a, b * pool.shares / pool.reserve_b);
            }
            pub fn deposit(reserve_a: u128, reserve_b: u128, shares: u128, a: u128, b: u128) -> u128 {
                let pool: Pool = Pool { reserve_a: reserve_a, reserve_b: reserve_b, shares: shares };
                return minted(pool, a, b);
            }",
        );
        let minted = |ra: u128, rb: u128, shares: u128, a: u128, b: u128| {
            if shares == 0 {
                return Some(a.checked_mul(b)?.isqrt());
            }
            let by_a = a.checked_mul(shares)?.checked_div(ra)?;
            let by_b = b.checked_mul(shares)?.checked_div(rb)?;
            Some(by_a.min(by_b))
        };
        let mut check = |ra: u128, rb: u128, shares: u128, a: u128, b: u128| {
            let args = [ra, rb, shares, a, b].map(Arg::W);
            program.wide("deposit", &args, minted(ra, rb, shares, a, b));
        };
        for (a, b) in [(0, 9), (1, 1), (1, 2), (1, 3), (2, 2), (u64::MAX.into(), u64::MAX.into()), (1 << 64, 1 << 64)] {
            check(0, 0, 0, a, b);
        }
        check(0, 5, 1, 1, 1);
        check(5, 0, 1, 1, 1);
        let mut stream = Stream::new(0x5EED_0007);
        for i in 0..250 {
            let shares = if i % 3 == 0 { 0 } else { stream.word().into() };
            check(stream.word().into(), stream.word().into(), shares, stream.word().into(), stream.word().into());
            check(stream.wide(), stream.wide(), shares, stream.wide(), stream.wide());
        }
        program.assert_reached(250, 50);
    }

    /// Splitting a reward pool in proportion to four stakes: each payout is
    /// rounded down, the rounding of every payout is asserted to be the
    /// remainder of its own division, and what is left over is the dust, which
    /// is less than one unit per staker.
    #[test]
    fn pro_rata_rewards_and_their_dust() {
        let mut program = Program::new(
            "fn payout(pool: u128, stake: u128, total: u128) -> u128 {
                let scaled: u128 = pool * stake;
                let share: u128 = scaled / total;
                assert(share * total + scaled % total == scaled);
                return share;
            }
            pub fn payout_of(pool: u64, a: u64, b: u64, c: u64, d: u64, i: u32) -> u64 {
                let stakes: [u128; 4] = [a as u128, b as u128, c as u128, d as u128];
                let total: u128 = stakes[0] + stakes[1] + stakes[2] + stakes[3];
                if i < 4 { return payout(pool as u128, stakes[i], total) as u64; }
                return 0;
            }
            pub fn dust(pool: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
                let stakes: [u128; 4] = [a as u128, b as u128, c as u128, d as u128];
                let total: u128 = stakes[0] + stakes[1] + stakes[2] + stakes[3];
                let mut left: u128 = pool as u128;
                let mut i: i32 = 0;
                loop i < 4 {
                    left = left - payout(pool as u128, stakes[i], total);
                    i = i + 1;
                }
                assert(left < 4);
                return left as u64;
            }",
        );
        let mut dusty = 0;
        let mut check = |pool: u64, stakes: [u64; 4]| {
            let total: u128 = stakes.iter().map(|&s| u128::from(s)).sum();
            let shares = stakes.map(|s| (u128::from(pool) * u128::from(s)).checked_div(total));
            let args = [u(pool), u(stakes[0]), u(stakes[1]), u(stakes[2]), u(stakes[3])];
            for (i, share) in shares.iter().enumerate() {
                let mut with_index = args.to_vec();
                with_index.push(Arg::I32(i as i32));
                program.word("payout_of", &with_index, share.map(|s| u64::try_from(s).expect("at most the pool")));
            }
            let paid = shares.iter().try_fold(0, |sum, share| share.map(|s| sum + s));
            let dust = paid.map(|p| u64::try_from(u128::from(pool) - p).expect("at most the pool"));
            program.word("dust", &args, dust);
            dusty += usize::from(dust.is_some_and(|d| d > 0));
        };
        check(100, [1, 1, 1, 0]);
        check(u64::MAX, [u64::MAX; 4]);
        check(u64::MAX, [u64::MAX, 1, 1, 1]);
        check(5, [0; 4]);
        let mut stream = Stream::new(0x5EED_0008);
        for _ in 0..200 {
            check(stream.word(), std::array::from_fn(|_| stream.word()));
        }
        program.assert_reached(900, 5);
        assert!(dusty >= 50, "the stream must leave dust behind: {dusty}");
    }

    /// A ledger that takes two deposits and one withdrawal: a deposit past
    /// `u128::MAX` and a withdrawal past the balance both trap.
    #[test]
    fn checked_deposits_and_a_withdrawal() {
        let mut program = Program::new(
            "struct Ledger {
                entries: u32;
                balance: u128;

                fn deposited(self, amount: u128) -> Ledger {
                    return Ledger { entries: self.entries + 1, balance: self.balance + amount };
                }
                fn withdrawn(self, amount: u128) -> Ledger {
                    return Ledger { entries: self.entries + 1, balance: self.balance - amount };
                }
            }
            pub fn settle(opening: u128, first: u128, second: u128, out: u128) -> u128 {
                let opened: Ledger = Ledger { entries: 0, balance: opening };
                let one: Ledger = opened.deposited(first);
                let two: Ledger = one.deposited(second);
                let closed: Ledger = two.withdrawn(out);
                assert(opened.entries == 0 && closed.entries == 3);
                return closed.balance;
            }",
        );
        let mut check = |opening: u128, first: u128, second: u128, out: u128| {
            let want = opening
                .checked_add(first)
                .and_then(|b| b.checked_add(second))
                .and_then(|b| b.checked_sub(out));
            program.wide("settle", &[opening, first, second, out].map(Arg::W), want);
        };
        check(u128::MAX - 1, 1, 0, u128::MAX);
        check(u128::MAX - 1, 1, 1, u128::MAX);
        check(u128::MAX, 1, 0, 1);
        check(0, 0, 0, 1);
        for opening in WIDES {
            for first in WIDES {
                for out in WIDES {
                    check(opening, first, 1, out);
                }
            }
        }
        program.assert_reached(400, 400);
    }

    /// A vesting schedule with a cliff: nothing before it, everything at the
    /// end, and a linear share in between.
    #[test]
    fn linear_vesting_with_a_cliff() {
        let mut program = Program::new(
            "struct Grant { total: u128; start: u64; cliff: u64; end: u64; }
            fn vested_at(grant: Grant, now: u64) -> u128 {
                if now < grant.cliff { return 0; }
                if now >= grant.end { return grant.total; }
                return grant.total * (now - grant.start) as u128 / (grant.end - grant.start) as u128;
            }
            pub fn claimable(total: u128, claimed: u128, start: u64, cliff: u64, end: u64, now: u64) -> u128 {
                let grant: Grant = Grant { total: total, start: start, cliff: cliff, end: end };
                return vested_at(grant, now) - claimed;
            }",
        );
        let vested = |total: u128, start: u64, cliff: u64, end: u64, now: u64| {
            if now < cliff {
                return Some(0);
            }
            if now >= end {
                return Some(total);
            }
            let elapsed = u128::from(now.checked_sub(start)?);
            total.checked_mul(elapsed)?.checked_div(u128::from(end.checked_sub(start)?))
        };
        let mut check = |total: u128, claimed: u128, start: u64, cliff: u64, end: u64, now: u64| {
            let want = vested(total, start, cliff, end, now).and_then(|v| v.checked_sub(claimed));
            let args = [Arg::W(total), Arg::W(claimed), u(start), u(cliff), u(end), u(now)];
            program.wide("claimable", &args, want);
        };
        let total = 1_000_000_000_000_000_000_000_000u128;
        for now in [0, 100, 199, 200, 201, 550, 999, 1000, 1001, u64::MAX] {
            check(total, 0, 100, 200, 1000, now);
            check(u128::MAX, 0, 100, 200, 1000, now);
            check(total, total / 2, 100, 200, 1000, now);
        }
        let mut stream = Stream::new(0x5EED_0009);
        for _ in 0..300 {
            let start = stream.below(1 << 40);
            let end = start + 1 + stream.below(1 << 30);
            let cliff = start + stream.below(1 << 28);
            let now = start + stream.below(1 << 30);
            check(stream.wide(), stream.wide() >> 32, start, cliff, end, now);
        }
        program.assert_reached(150, 50);
    }

    /// An amount moved between tokens with different decimals: scaled up by a
    /// power of ten, which can overflow, or down, which rounds toward zero.
    #[test]
    fn rescaling_between_token_decimals() {
        let mut program = Program::new(
            "fn pow10(n: u32) -> u128 {
                let mut power: u128 = 1;
                let mut i: u32 = 0;
                loop i < n {
                    power = power * 10;
                    i = i + 1;
                }
                return power;
            }
            pub fn rescale(amount: u128, decimals_from: u32, decimals_to: u32) -> u128 {
                if decimals_to >= decimals_from {
                    return amount * pow10(decimals_to - decimals_from);
                }
                return amount / pow10(decimals_from - decimals_to);
            }",
        );
        let mut stream = Stream::new(0x5EED_000A);
        let mut amounts = WIDES.to_vec();
        amounts.extend((0..10).map(|_| stream.wide()));
        for amount in amounts {
            for (from, to) in [(0u32, 0u32), (6, 7), (7, 6), (6, 18), (18, 6), (0, 38), (38, 0), (0, 39), (40, 1), (24, 18)] {
                let power = 10u128.checked_pow(to.abs_diff(from));
                let want = power.and_then(|p| if to >= from { amount.checked_mul(p) } else { Some(amount / p) });
                program.wide("rescale", &[Arg::W(amount), Arg::I32(from as i32), Arg::I32(to as i32)], want);
            }
        }
        program.assert_reached(100, 50);
    }

    /// The average price between two readings of a cumulative price counter.
    /// Both the counter and the clock wrap by design, so their differences are
    /// wrapping while the rest stays checked: two equal readings trap on the
    /// division.
    #[test]
    fn time_weighted_price_from_wrapping_counters() {
        let mut program = Program::new(
            "pub fn average_price(price_from: u128, price_to: u128, time_from: u32, time_to: u32) -> u128 {
                let elapsed: u32 = wrapping(time_to - time_from);
                return wrapping(price_to - price_from) / elapsed as u128;
            }",
        );
        let mut check = |price_from: u128, price_to: u128, time_from: u32, time_to: u32| {
            let elapsed = u128::from(time_to.wrapping_sub(time_from));
            let args = [
                Arg::W(price_from),
                Arg::W(price_to),
                Arg::I32(time_from as i32),
                Arg::I32(time_to as i32),
            ];
            program.wide("average_price", &args, price_to.wrapping_sub(price_from).checked_div(elapsed));
        };
        check(u128::MAX - 9, 90, u32::MAX, 9);
        for from in WIDES {
            for to in WIDES {
                check(from, to, u32::MAX - 5, 3);
                check(from, to, 7, 7);
            }
        }
        program.assert_reached(140, 140);
    }

    /// The latest recorded voting power at or before a point in time, over an
    /// array of checkpoints that each hold a time and a 128-bit power.
    #[test]
    fn voting_power_checkpoints() {
        let mut program = Program::new(
            "struct Checkpoint { at: u64; power: u128; }
            fn power_at(points: [Checkpoint; 4], when: u64) -> u128 {
                let mut power: u128 = 0;
                let mut i: i32 = 0;
                loop i < 4 && points[i].at <= when {
                    power = points[i].power;
                    i = i + 1;
                }
                return power;
            }
            pub fn past_power(t0: u64, p0: u128, t1: u64, p1: u128, t2: u64, p2: u128, t3: u64, p3: u128, when: u64) -> u128 {
                let points: [Checkpoint; 4] = [
                    Checkpoint { at: t0, power: p0 },
                    Checkpoint { at: t1, power: p1 },
                    Checkpoint { at: t2, power: p2 },
                    Checkpoint { at: t3, power: p3 }
                ];
                return power_at(points, when);
            }",
        );
        let mut stream = Stream::new(0x5EED_000B);
        for _ in 0..60 {
            let mut times: [u64; 4] = std::array::from_fn(|_| stream.word());
            times.sort_unstable();
            let powers: [u128; 4] = std::array::from_fn(|_| stream.wide());
            for when in [0, times[0], times[1].wrapping_sub(1), times[2], times[3], u64::MAX] {
                let latest = times.iter().rposition(|&t| t <= when);
                let mut args: Vec<Arg> = Vec::new();
                for (&at, &power) in times.iter().zip(&powers) {
                    args.extend([u(at), Arg::W(power)]);
                }
                args.push(u(when));
                program.wide("past_power", &args, Some(latest.map_or(0, |i| powers[i])));
            }
        }
        program.assert_reached(360, 0);
    }
}

/// Q64.64 fixed-point numbers and compound growth.
#[cfg(test)]
mod fixed_point {
    use super::support::{Program, Stream, WIDES, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// The 256-bit product of `a` and `b`, as (high, low), by 32-bit limbs.
    fn full_product(a: u128, b: u128) -> (u128, u128) {
        let limbs = |v: u128| [0, 32, 64, 96].map(|s| (v >> s) as u64 & 0xFFFF_FFFF);
        let (x, y) = (limbs(a), limbs(b));
        let mut out = [0u64; 8];
        for i in 0..4 {
            let mut carry = 0;
            for j in 0..4 {
                let t = x[i] * y[j] + out[i + j] + carry;
                out[i + j] = t & 0xFFFF_FFFF;
                carry = t >> 32;
            }
            out[i + 4] = carry;
        }
        let join = |part: &[u64]| part.iter().rev().fold(0, |v, &limb| v << 32 | u128::from(limb));
        (join(&out[4..]), join(&out[..4]))
    }

    /// The product of two Q64.64 numbers. Shifting the plain product traps as
    /// soon as the product leaves 128 bits; adding the four partial products
    /// gives the exact rounded-down result for as long as it is representable.
    #[test]
    fn q64_64_multiplication() {
        let mut program = Program::new(
            "const ONE: u128 = 18446744073709551616;
            const FRACTION: u128 = 18446744073709551615;
            pub fn from_int(n: u64) -> u128 { return n as u128 * ONE; }
            pub fn floor(q: u128) -> u64 { return (q >> 64) as u64; }
            pub fn mul_narrow(a: u128, b: u128) -> u128 { return (a * b) >> 64; }
            pub fn mul_exact(a: u128, b: u128) -> u128 {
                let a_int: u128 = a >> 64;
                let a_frac: u128 = a & FRACTION;
                let b_int: u128 = b >> 64;
                let b_frac: u128 = b & FRACTION;
                return a_int * b_int * ONE + a_int * b_frac + a_frac * b_int + ((a_frac * b_frac) >> 64);
            }",
        );
        let mut only_exact = 0;
        let mut check = |a: u128, b: u128| {
            let (high, low) = full_product(a, b);
            let narrow = a.checked_mul(b).map(|p| p >> 64);
            let exact = (high >> 64 == 0).then_some(high << 64 | low >> 64);
            program.wide("mul_narrow", &[Arg::W(a), Arg::W(b)], narrow);
            program.wide("mul_exact", &[Arg::W(a), Arg::W(b)], exact);
            program.word("floor", &[Arg::W(a)], Some((a >> 64) as u64));
            program.wide("from_int", &[u(b as u64)], Some(u128::from(b as u64) << 64));
            only_exact += usize::from(narrow.is_none() && exact.is_some());
        };
        for a in WIDES {
            for b in WIDES {
                check(a, b);
            }
        }
        let mut stream = Stream::new(0x5EED_0101);
        for _ in 0..300 {
            check(stream.wide(), stream.wide());
        }
        program.assert_reached(1000, 100);
        assert!(only_exact >= 50, "the exact form must earn its keep: {only_exact}");
    }

    /// Interest compounded once per period at a rate in basis points, in the
    /// smallest unit of the token, rounded down at every step.
    #[test]
    fn compound_interest_over_periods() {
        let mut program = Program::new(
            "pub fn compound(principal: u128, rate_bps: u32, periods: u32) -> u128 {
                let mut value: u128 = principal;
                let mut period: u32 = 0;
                loop period < periods {
                    value = value + value * rate_bps as u128 / 10000;
                    period = period + 1;
                }
                return value;
            }",
        );
        let compound = |principal: u128, rate: u32, periods: u32| {
            (0..periods).try_fold(principal, |v, _| v.checked_add(v.checked_mul(rate.into())? / 10_000))
        };
        for principal in [0, 1, 9_999, 10_000, 1_000_000_000_000_000_000, 1 << 100, u128::MAX / 500, u128::MAX] {
            for rate in [0, 1, 500, 10_000, u32::MAX] {
                for periods in [0, 1, 12, 365] {
                    let args = [Arg::W(principal), Arg::I32(rate as i32), Arg::I32(periods as i32)];
                    program.wide("compound", &args, compound(principal, rate, periods));
                }
            }
        }
        program.assert_reached(80, 30);
    }
}

/// Integer sequences, divisors, modular arithmetic, roots and digits.
#[cfg(test)]
mod number_theory {
    use super::support::{Program, Stream, WIDES, WORDS, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// 34! is the largest factorial a `u128` holds; 35! traps.
    #[test]
    fn factorial_up_to_34() {
        let mut program = Program::new(
            "pub fn factorial(n: u32) -> u128 {
                let mut result: u128 = 1;
                let mut i: u32 = 2;
                loop i <= n {
                    result = result * i as u128;
                    i = i + 1;
                }
                return result;
            }",
        );
        for n in 0..=40u32 {
            let want = (1..=u128::from(n)).try_fold(1u128, u128::checked_mul);
            assert_eq!(want.is_some(), n <= 34, "{n}!");
            program.wide("factorial", &[Arg::I32(n as i32)], want);
        }
        program.assert_reached(35, 6);
    }

    /// F(186) is the largest Fibonacci number a `u128` holds; F(187) traps.
    #[test]
    fn fibonacci_up_to_186() {
        let mut program = Program::new(
            "pub fn fibonacci(n: u32) -> u128 {
                if n == 0 { return 0; }
                let mut previous: u128 = 0;
                let mut current: u128 = 1;
                let mut i: u32 = 1;
                loop i < n {
                    let next: u128 = previous + current;
                    previous = current;
                    current = next;
                    i = i + 1;
                }
                return current;
            }",
        );
        let mut numbers = vec![Some(0u128), Some(1)];
        for i in 2..=190 {
            numbers.push(numbers[i - 1].zip(numbers[i - 2]).and_then(|(a, b): (u128, u128)| a.checked_add(b)));
        }
        for (n, want) in numbers.into_iter().enumerate() {
            assert_eq!(want.is_some(), n <= 186, "F({n})");
            program.wide("fibonacci", &[Arg::I32(n as i32)], want);
        }
        program.assert_reached(187, 4);
    }

    /// Binomial coefficients by the multiplicative formula, whose every
    /// intermediate division is exact.
    #[test]
    fn binomial_coefficients() {
        let mut program = Program::new(
            "pub fn choose(n: u32, k: u32) -> u128 {
                if k > n { return 0; }
                let mut result: u128 = 1;
                let mut i: u32 = 1;
                loop i <= k {
                    let scaled: u128 = result * (n - k + i) as u128;
                    assert(scaled % i as u128 == 0);
                    result = scaled / i as u128;
                    i = i + 1;
                }
                return result;
            }",
        );
        let mut row = vec![Some(1u128)];
        for n in 0..=140u32 {
            for k in 0..=n + 1 {
                let pascal = row.get(k as usize).copied().unwrap_or(Some(0));
                let steps = (1..=u128::from(k)).try_fold(1u128, |r, i| {
                    Some(r.checked_mul(u128::from(n) + i - u128::from(k))? / i)
                });
                let want = if k > n { Some(0) } else { steps };
                if want.is_some() {
                    assert_eq!(want, pascal, "C({n}, {k})");
                }
                program.wide("choose", &[Arg::I32(n as i32), Arg::I32(k as i32)], want);
            }
            let sum = |i: usize| row[i - 1].zip(row[i]).and_then(|(a, b)| a.checked_add(b));
            let mut next = vec![Some(1)];
            next.extend((1..row.len()).map(sum));
            next.push(Some(1));
            row = next;
        }
        program.assert_reached(8000, 50);
    }

    /// The length of a Collatz orbit, whose peaks leave `u64` long before
    /// `u128`; a step past `u128` traps.
    #[test]
    fn collatz_orbit_length() {
        let mut program = Program::new(
            "pub fn collatz(start: u128) -> u32 {
                let mut n: u128 = start;
                let mut steps: u32 = 0;
                loop n > 1 {
                    if n % 2 == 0 { n = n / 2; } else { n = 3 * n + 1; }
                    steps = steps + 1;
                }
                return steps;
            }",
        );
        let collatz = |start: u128| {
            let (mut n, mut steps) = (start, 0);
            while n > 1 {
                n = if n % 2 == 0 { n / 2 } else { n.checked_mul(3)?.checked_add(1)? };
                steps += 1;
            }
            Some(steps)
        };
        assert_eq!(collatz(27), Some(111));
        for start in (0..60).chain(WIDES).chain([8_528_817_511, 18_144_594_937_356_598_024]) {
            program.int("collatz", &[Arg::W(start)], collatz(start));
        }
        program.assert_reached(60, 2);
    }

    /// The greatest common divisor by Euclid's algorithm, and the least common
    /// multiple, which divides first and traps only if the result does not fit.
    /// The reference is Stein's binary algorithm, which shares no step with it.
    #[test]
    fn gcd_and_lcm() {
        let mut program = Program::new(
            "pub fn gcd(a: u128, b: u128) -> u128 {
                let mut x: u128 = a;
                let mut y: u128 = b;
                loop y != 0 {
                    let r: u128 = x % y;
                    x = y;
                    y = r;
                }
                return x;
            }
            pub fn lcm(a: u128, b: u128) -> u128 {
                if a == 0 || b == 0 { return 0; }
                return a / gcd(a, b) * b;
            }",
        );
        let gcd = |mut a: u128, mut b: u128| {
            if a == 0 || b == 0 {
                return a | b;
            }
            let shift = (a | b).trailing_zeros();
            a >>= a.trailing_zeros();
            while b != 0 {
                b >>= b.trailing_zeros();
                if a > b {
                    std::mem::swap(&mut a, &mut b);
                }
                b -= a;
            }
            a << shift
        };
        let mut check = |a: u128, b: u128| {
            let g = gcd(a, b);
            program.wide("gcd", &[Arg::W(a), Arg::W(b)], Some(g));
            let lcm = a.checked_div(g).map_or(Some(0), |quotient| quotient.checked_mul(b));
            program.wide("lcm", &[Arg::W(a), Arg::W(b)], lcm);
        };
        for a in WIDES {
            for b in WIDES {
                check(a, b);
            }
        }
        let mut stream = Stream::new(0x5EED_0201);
        for _ in 0..200 {
            let common = u128::from(stream.word()) + 1;
            check(common * u128::from(stream.word() >> 1), common * u128::from(stream.word() >> 1));
        }
        program.assert_reached(400, 30);
    }

    /// Modular exponentiation over a 64-bit modulus: each square is taken in
    /// 128 bits, so no modulus is too large, and a zero modulus traps. The
    /// reference reads the exponent from its top bit down, the program from its
    /// bottom bit up.
    #[test]
    fn modular_exponentiation() {
        let mut program = Program::new(
            "pub fn mod_pow(base: u64, exponent: u64, modulus: u64) -> u64 {
                let m: u128 = modulus as u128;
                let mut result: u128 = 1 % m;
                let mut square: u128 = base as u128 % m;
                let mut e: u64 = exponent;
                loop e > 0 {
                    if (e & 1) == 1 { result = result * square % m; }
                    square = square * square % m;
                    e = e >> 1;
                }
                return result as u64;
            }",
        );
        let mod_pow = |base: u64, exponent: u64, modulus: u64| {
            let m = u128::from(modulus);
            let mut result = 1u128.checked_rem(m)?;
            for bit in (0..64).rev() {
                result = result * result % m;
                if exponent >> bit & 1 == 1 {
                    result = result * u128::from(base) % m;
                }
            }
            u64::try_from(result).ok()
        };
        let prime = 18_446_744_073_709_551_557u64;
        assert_eq!(mod_pow(3, prime - 1, prime), Some(1), "Fermat's little theorem");
        program.word("mod_pow", &[u(3), u(prime - 1), u(prime)], Some(1));
        let mut check = |base: u64, exponent: u64, modulus: u64| {
            program.word("mod_pow", &[u(base), u(exponent), u(modulus)], mod_pow(base, exponent, modulus));
        };
        for base in WORDS {
            for exponent in WORDS {
                for modulus in WORDS {
                    check(base, exponent, modulus);
                }
            }
        }
        let mut stream = Stream::new(0x5EED_0202);
        for _ in 0..100 {
            check(stream.word(), stream.word(), stream.word());
        }
        program.assert_reached(600, 81);
    }

    /// A deterministic Miller-Rabin primality test for every `u64`, which
    /// squares 64-bit residues in 128 bits.
    #[test]
    fn primality_of_a_u64() {
        let mut program = Program::new(
            "const BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
            fn mul_mod(a: u64, b: u64, m: u64) -> u64 { return (a as u128 * b as u128 % m as u128) as u64; }
            fn pow_mod(base: u64, exponent: u64, m: u64) -> u64 {
                let mut result: u64 = 1;
                let mut square: u64 = base % m;
                let mut e: u64 = exponent;
                loop e > 0 {
                    if (e & 1) == 1 { result = mul_mod(result, square, m); }
                    square = mul_mod(square, square, m);
                    e = e >> 1;
                }
                return result;
            }
            fn passes(n: u64, base: u64) -> bool {
                let mut d: u64 = n - 1;
                let mut twos: i32 = 0;
                loop (d & 1) == 0 { d = d >> 1; twos = twos + 1; }
                let mut x: u64 = pow_mod(base, d, n);
                let mut probable: bool = x == 1 || x == n - 1;
                loop twos > 1 && !probable {
                    x = mul_mod(x, x, n);
                    probable = x == n - 1;
                    twos = twos - 1;
                }
                return probable;
            }
            pub fn is_prime(n: u64) -> bool {
                if n < 2 { return false; }
                let mut prime: bool = true;
                let mut i: i32 = 0;
                loop i < 12 && prime {
                    if n == BASES[i] { break; }
                    prime = n % BASES[i] != 0 && passes(n, BASES[i]);
                    i = i + 1;
                }
                return prime;
            }",
        );
        for n in 0..2000u64 {
            let want = n > 1 && (2..n).take_while(|d| d * d <= n).all(|d| n % d != 0);
            program.truth("is_prime", &[u(n)], want);
        }
        for (n, want) in [
            ((1 << 61) - 1, true),
            (18_446_744_073_709_551_557, true),
            (18_446_744_073_709_551_533, true),
            (u64::MAX, false),
            (4_294_967_291 * 4_294_967_279, false),
            (4_294_967_291 * 4_294_967_291, false),
            (3_825_123_056_546_413_051, false),
            (3_215_031_751, false),
        ] {
            program.truth("is_prime", &[u(n)], want);
        }
    }

    /// The inverse of `a` modulo `m` by the extended Euclidean algorithm,
    /// whose coefficients go negative; zero when there is no inverse. Small
    /// moduli are checked against an exhaustive search, a large prime one
    /// against Fermat's little theorem.
    #[test]
    fn modular_inverse_by_extended_euclid() {
        let mut program = Program::new(
            "pub fn inverse(a: u64, modulus: u64) -> u64 {
                let m: i128 = modulus as i128;
                let mut r0: i128 = m;
                let mut r1: i128 = a as i128 % m;
                let mut t0: i128 = 0;
                let mut t1: i128 = 1;
                loop r1 != 0 {
                    let q: i128 = r0 / r1;
                    let r2: i128 = r0 - q * r1;
                    let t2: i128 = t0 - q * t1;
                    r0 = r1;
                    r1 = r2;
                    t0 = t1;
                    t1 = t2;
                }
                if r0 != 1 { return 0; }
                if t0 < 0 { t0 = t0 + m; }
                return t0 as u64;
            }",
        );
        for m in 0..40u64 {
            for a in 0..45u64 {
                let search = (0..m).find(|x| a * x % m == 1 % m).unwrap_or(0);
                program.word("inverse", &[u(a), u(m)], (m != 0).then_some(search));
            }
        }
        program.assert_reached(1700, 45);
        let prime = 18_446_744_073_709_551_557u64;
        let mut stream = Stream::new(0x5EED_0203);
        for _ in 0..50 {
            let a = stream.word() % prime;
            let (mut inverse, mut square, mut e) = (1u128, u128::from(a), prime - 2);
            while e > 0 {
                if e & 1 == 1 {
                    inverse = inverse * square % u128::from(prime);
                }
                square = square * square % u128::from(prime);
                e >>= 1;
            }
            program.word("inverse", &[u(a), u(prime)], Some(inverse as u64));
        }
    }

    /// The integer square root of a `u128`, by Newton's method and bit by bit.
    #[test]
    fn integer_square_root() {
        let mut program = Program::new(
            "pub fn sqrt_newton(n: u128) -> u128 {
                if n < 4 { if n == 0 { return 0; } return 1; }
                let mut x: u128 = n;
                let mut y: u128 = n / 2 + 1;
                loop y < x {
                    x = y;
                    y = (x + n / x) / 2;
                }
                return x;
            }
            pub fn sqrt_bitwise(n: u128) -> u128 {
                let mut rest: u128 = n;
                let mut root: u128 = 0;
                let mut bit: u128 = 1 << 126;
                loop bit > n { bit = bit >> 2; }
                loop bit != 0 {
                    let trial: u128 = root + bit;
                    root = root >> 1;
                    if rest >= trial {
                        rest = rest - trial;
                        root = root + bit;
                    }
                    bit = bit >> 2;
                }
                return root;
            }",
        );
        let mut values = WIDES.to_vec();
        values.extend(0..50);
        let mut stream = Stream::new(0x5EED_0204);
        for _ in 0..100 {
            let root = u128::from(stream.word());
            values.extend([root * root, (root * root).wrapping_sub(1), stream.wide()]);
        }
        for n in values {
            let root = n.isqrt();
            program.wide("sqrt_newton", &[Arg::W(n)], Some(root));
            program.wide("sqrt_bitwise", &[Arg::W(n)], Some(root));
        }
    }

    /// The number of decimal digits, their sum, and the number read backwards,
    /// which traps where the reversal does not fit.
    #[test]
    fn decimal_digits() {
        let mut program = Program::new(
            "pub fn digit_count(n: u128) -> i32 {
                let mut rest: u128 = n / 10;
                let mut count: i32 = 1;
                loop rest != 0 { rest = rest / 10; count = count + 1; }
                return count;
            }
            pub fn digit_sum(n: u128) -> i32 {
                let mut rest: u128 = n;
                let mut sum: i32 = 0;
                loop rest != 0 { sum = sum + (rest % 10) as i32; rest = rest / 10; }
                return sum;
            }
            pub fn reversed(n: u128) -> u128 {
                let mut rest: u128 = n;
                let mut out: u128 = 0;
                loop rest != 0 { out = out * 10 + rest % 10; rest = rest / 10; }
                return out;
            }",
        );
        let mut values = WIDES.to_vec();
        values.extend((0..=38).flat_map(|k| [10u128.pow(k), 10u128.pow(k) - 1]));
        let mut stream = Stream::new(0x5EED_0205);
        values.extend((0..150).map(|_| stream.wide()));
        for n in values {
            let text = n.to_string();
            program.int("digit_count", &[Arg::W(n)], Some(text.len() as i32));
            let sum: i32 = text.bytes().map(|b| i32::from(b - b'0')).sum();
            program.int("digit_sum", &[Arg::W(n)], Some(sum));
            let backwards: String = text.chars().rev().collect();
            program.wide("reversed", &[Arg::W(n)], backwards.parse().ok());
        }
        program.assert_reached(500, 1);
    }
}

/// Bit manipulation written with masks and shifts.
#[cfg(test)]
mod bits {
    use super::support::{Program, Stream, WIDES, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// Every power of two, its complement and its predecessor, the shared
    /// boundary values and a stream.
    fn patterns(seed: u64) -> Vec<u128> {
        let mut values = WIDES.to_vec();
        values.extend((0..128).flat_map(|k| [1u128 << k, !(1u128 << k), (1u128 << k) - 1]));
        let mut stream = Stream::new(seed);
        values.extend((0..100).map(|_| stream.wide()));
        values
    }

    /// The number of set bits, by clearing the lowest one until none is left,
    /// and the zeros above the highest one, by halving the window.
    #[test]
    fn population_count_and_leading_zeros() {
        let mut program = Program::new(
            "pub fn popcount(x: u128) -> i32 {
                let mut rest: u128 = x;
                let mut count: i32 = 0;
                loop rest != 0 {
                    rest = rest & (rest - 1);
                    count = count + 1;
                }
                return count;
            }
            pub fn leading_zeros(x: u128) -> i32 {
                if x == 0 { return 128; }
                let mut rest: u128 = x;
                let mut zeros: i32 = 127;
                let mut window: u128 = 64;
                loop window != 0 {
                    if (rest >> window) != 0 {
                        rest = rest >> window;
                        zeros = zeros - window as i32;
                    }
                    window = window / 2;
                }
                return zeros;
            }",
        );
        for x in patterns(0x5EED_0301) {
            program.int("popcount", &[Arg::W(x)], Some(x.count_ones() as i32));
            program.int("leading_zeros", &[Arg::W(x)], Some(x.leading_zeros() as i32));
        }
    }

    /// The bytes of a `u128` in the opposite order, one at a time, and its
    /// bits in the opposite order, by swapping ever larger groups.
    #[test]
    fn byte_swap_and_bit_reversal() {
        let mut program = Program::new(
            "const ONES: u128 = 340282366920938463463374607431768211455;
            fn swap_groups(x: u128, mask: u128, width: u128) -> u128 {
                return ((x >> width) & mask) | ((x & mask) << width);
            }
            pub fn swap_bytes(x: u128) -> u128 {
                let mut rest: u128 = x;
                let mut out: u128 = 0;
                let mut i: i32 = 0;
                loop i < 16 {
                    out = (out << 8) | (rest & 255);
                    rest = rest >> 8;
                    i = i + 1;
                }
                return out;
            }
            pub fn reverse_bits(x: u128) -> u128 {
                let mut out: u128 = x;
                let mut width: u128 = 1;
                loop width < 128 {
                    out = swap_groups(out, ONES / ((1 << width) + 1), width);
                    width = width * 2;
                }
                return out;
            }",
        );
        for x in patterns(0x5EED_0302) {
            program.wide("swap_bytes", &[Arg::W(x)], Some(x.swap_bytes()));
            program.wide("reverse_bits", &[Arg::W(x)], Some(x.reverse_bits()));
        }
    }

    /// Two `u64` words packed into one `u128` storage slot and read back, and
    /// a slot of four fields of different widths updated in place.
    #[test]
    fn packing_fields_into_one_slot() {
        let mut program = Program::new(
            "pub fn pack(high: u64, low: u64) -> u128 { return (high as u128 << 64) | low as u128; }
            pub fn high(slot: u128) -> u64 { return (slot >> 64) as u64; }
            pub fn low(slot: u128) -> u64 { return wrapping(slot as u64); }
            pub fn order(flags: u8, id: u32, expires: u64, size: u16) -> u128 {
                return (size as u128 << 104) | (expires as u128 << 40) | (id as u128 << 8) | flags as u128;
            }
            pub fn id_of(slot: u128) -> u32 { return ((slot >> 8) & 4294967295) as u32; }
            pub fn with_expiry(slot: u128, expires: u64) -> u128 {
                let mask: u128 = 18446744073709551615 << 40;
                return (slot & ~mask) | (expires as u128 << 40);
            }",
        );
        let mut stream = Stream::new(0x5EED_0303);
        for _ in 0..200 {
            let (a, b) = (stream.word(), stream.word());
            let slot = u128::from(a) << 64 | u128::from(b);
            program.wide("pack", &[u(a), u(b)], Some(slot));
            program.word("high", &[Arg::W(slot)], Some(a));
            program.word("low", &[Arg::W(slot)], Some(b));
            let (flags, id, size) = (stream.word() as u8, stream.word() as u32, stream.word() as u16);
            let order = |expires: u64| {
                let mut bytes = [0u8; 16];
                bytes[0] = flags;
                bytes[1..5].copy_from_slice(&id.to_le_bytes());
                bytes[5..13].copy_from_slice(&expires.to_le_bytes());
                bytes[13..15].copy_from_slice(&size.to_le_bytes());
                u128::from_le_bytes(bytes)
            };
            let args = [Arg::I32(flags.into()), Arg::I32(id as i32), u(a), Arg::I32(size.into())];
            program.wide("order", &args, Some(order(a)));
            program.int("id_of", &[Arg::W(order(a))], Some(id as i32));
            program.wide("with_expiry", &[Arg::W(order(a)), u(b)], Some(order(b)));
        }
    }

    /// Rotation by a variable count, which the shifts take modulo 128, so the
    /// complementary count needs no special case at zero.
    #[test]
    fn rotation_by_a_variable_count() {
        let mut program = Program::new(
            "pub fn rotate_left(x: u128, count: u32) -> u128 {
                let n: u128 = count as u128 & 127;
                return (x << n) | (x >> (128 - n));
            }",
        );
        for x in patterns(0x5EED_0304).into_iter().step_by(7) {
            for count in [0, 1, 63, 64, 65, 127, 128, 129, u32::MAX] {
                let args = [Arg::W(x), Arg::I32(count as i32)];
                program.wide("rotate_left", &args, Some(x.rotate_left(count % 128)));
            }
        }
    }
}

/// Mixing functions, whose products are meant to wrap.
#[cfg(test)]
mod hashing {
    use super::support::{Program, Stream, WIDES, WORDS, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// The 128-bit FNV-1a hash of the eight bytes of a `u64`.
    #[test]
    fn fnv_1a_over_a_word() {
        const BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
        const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013B;
        let source = "const BASIS: u128 = 144066263297769815596495629667062367629;
            const PRIME: u128 = 309485009821345068724781371;
            pub fn fnv1a(message: u64) -> u128 {
                let mut hash: u128 = BASIS;
                let mut rest: u64 = message;
                let mut i: i32 = 0;
                loop i < 8 {
                    hash = wrapping((hash ^ (rest & 255) as u128) * PRIME);
                    rest = rest >> 8;
                    i = i + 1;
                }
                return hash;
            }";
        assert!(source.contains(&BASIS.to_string()) && source.contains(&PRIME.to_string()));
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0401);
        for message in WORDS.into_iter().chain((0..100).map(|_| stream.word())) {
            let want = message
                .to_le_bytes()
                .iter()
                .fold(BASIS, |hash, &byte| (hash ^ u128::from(byte)).wrapping_mul(PRIME));
            program.wide("fnv1a", &[u(message)], Some(want));
        }
    }

    /// A multiply-xorshift finalizer, and the inverse that undoes it: the odd
    /// multiplier's inverse comes from Newton's iteration, all of it wrapping.
    #[test]
    fn multiply_xorshift_and_its_inverse() {
        const ODD: u128 = 170_141_183_460_469_229_545_748_130_981_302_223_887;
        let mut program = Program::new(
            "const ODD: u128 = 170141183460469229545748130981302223887;
            pub fn mix(x: u128) -> u128 {
                let mut h: u128 = x ^ (x >> 67);
                h = wrapping(h * ODD);
                return h ^ (h >> 71);
            }
            fn inverse_of(odd: u128) -> u128 {
                let mut inverse: u128 = odd;
                let mut i: i32 = 0;
                loop i < 6 {
                    inverse = wrapping(inverse * (2 - odd * inverse));
                    i = i + 1;
                }
                return inverse;
            }
            pub fn unmix(h: u128) -> u128 {
                let x: u128 = wrapping((h ^ (h >> 71)) * inverse_of(ODD));
                return x ^ (x >> 67);
            }",
        );
        let mut stream = Stream::new(0x5EED_0402);
        for x in WIDES.into_iter().chain((0..200).map(|_| stream.wide())) {
            let folded = (x ^ x >> 67).wrapping_mul(ODD);
            let mixed = folded ^ folded >> 71;
            program.wide("mix", &[Arg::W(x)], Some(mixed));
            program.wide("unmix", &[Arg::W(mixed)], Some(x));
        }
    }

    /// A PCG generator: a 128-bit linear congruential state, and an output
    /// that folds the state and rotates it by its own top bits.
    #[test]
    fn pcg_random_numbers() {
        const MULTIPLIER: u128 = 0x2360_ED05_1FC6_5DA4_4385_DF64_9FCC_F645;
        const INCREMENT: u128 = 0x5851_F42D_4C95_7F2D_1405_7B7E_F767_814F;
        let source = "const MULTIPLIER: u128 = 47026247687942121848144207491837523525;
            const INCREMENT: u128 = 117397592171526113268558934119004209487;
            fn next(state: u128) -> u128 { return wrapping(state * MULTIPLIER + INCREMENT); }
            fn output(state: u128) -> u64 {
                let folded: u64 = wrapping((state >> 64) as u64) ^ wrapping(state as u64);
                let turn: u64 = (state >> 122) as u64;
                return (folded >> turn) | (folded << ((64 - turn) & 63));
            }
            pub fn draw(seed: u128, count: u32) -> u64 {
                let mut state: u128 = seed;
                let mut i: u32 = 0;
                loop i < count {
                    state = next(state);
                    i = i + 1;
                }
                return output(state);
            }";
        assert!(source.contains(&MULTIPLIER.to_string()) && source.contains(&INCREMENT.to_string()));
        let mut program = Program::new(source);
        for seed in WIDES {
            let mut state = seed;
            for count in 0..20 {
                let folded = (state >> 64) as u64 ^ state as u64;
                let want = folded.rotate_right((state >> 122) as u32);
                program.word("draw", &[Arg::W(seed), Arg::I32(count)], Some(want));
                state = state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
            }
        }
    }
}

/// Signed money, signed differences, rounding and ordering.
#[cfg(test)]
mod signed {
    use super::support::{Program, SIGNEDS, Stream, WIDES, WORDS, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// Simple interest on a position that may be a debt: the accrual rounds
    /// toward zero on either side, so a debtor never pays a rounded-up unit.
    #[test]
    fn interest_accrual_rounds_toward_zero() {
        let mut program = Program::new(
            "const YEAR: i128 = 31536000;
            pub fn accrued(principal: i128, rate_bps: i32, seconds: u32) -> i128 {
                return principal * rate_bps as i128 * seconds as i128 / (10000 * YEAR);
            }",
        );
        let mut mirrored = 0;
        let mut check = |principal: i128, rate: i32, seconds: u32| {
            let accrued = |principal: i128| {
                principal
                    .checked_mul(rate.into())
                    .and_then(|v| v.checked_mul(seconds.into()))
                    .map(|v| v / (10_000 * 31_536_000))
            };
            let args = [Arg::S(principal), Arg::I32(rate), Arg::I32(seconds as i32)];
            program.signed("accrued", &args, accrued(principal));
            if let (Some(credit), Some(debt)) = (accrued(principal), principal.checked_neg().and_then(accrued)) {
                assert_eq!(credit, -debt, "the reference rounds both signs alike");
                mirrored += 1;
            }
        };
        for principal in SIGNEDS {
            for rate in [i32::MIN, -500, 0, 1, 500, i32::MAX] {
                for seconds in [0, 1, 86_400, 31_536_000, u32::MAX] {
                    check(principal, rate, seconds);
                }
            }
        }
        let mut stream = Stream::new(0x5EED_0501);
        for _ in 0..200 {
            check(stream.signed() >> 40, stream.below(4000) as i32 - 2000, stream.below(1 << 32) as u32);
        }
        program.assert_reached(350, 60);
        assert!(mirrored >= 300, "{mirrored}");
    }

    /// Absolute value, sign and clamping. The most negative value has no
    /// absolute value, and asking for it traps.
    #[test]
    fn absolute_value_sign_and_clamp() {
        let mut program = Program::new(
            "pub fn abs(x: i128) -> i128 { if x < 0 { return -x; } return x; }
            pub fn signum(x: i128) -> i32 {
                if x > 0 { return 1; }
                if x < 0 { return -1; }
                return 0;
            }
            pub fn clamp(x: i128, low: i128, high: i128) -> i128 {
                assert(low <= high);
                if x < low { return low; }
                if x > high { return high; }
                return x;
            }",
        );
        for x in SIGNEDS {
            program.signed("abs", &[Arg::S(x)], x.checked_abs());
            program.int("signum", &[Arg::S(x)], Some(x.signum() as i32));
            for low in SIGNEDS {
                for high in SIGNEDS {
                    let want = (low <= high).then(|| x.clamp(low, high));
                    program.signed("clamp", &[Arg::S(x), Arg::S(low), Arg::S(high)], want);
                }
            }
        }
        program.assert_reached(1000, 1000);
    }

    /// The signed difference of two `u64` prices, which no 64-bit type holds
    /// for every pair, and the deviation between them in basis points.
    #[test]
    fn difference_of_two_unsigned_prices() {
        let mut program = Program::new(
            "pub fn difference(a: u64, b: u64) -> i128 { return a as i128 - b as i128; }
            pub fn as_word(a: u64, b: u64) -> i64 { return (a as i128 - b as i128) as i64; }
            pub fn deviation_bps(price: u64, reference: u64) -> i128 {
                return (price as i128 - reference as i128) * 10000 / reference as i128;
            }",
        );
        let mut stream = Stream::new(0x5EED_0502);
        let mut pairs: Vec<(u64, u64)> = WORDS.iter().flat_map(|&a| WORDS.map(|b| (a, b))).collect();
        pairs.extend((0..100).map(|_| (stream.word(), stream.word())));
        for (a, b) in pairs {
            let difference = i128::from(a) - i128::from(b);
            program.signed("difference", &[u(a), u(b)], Some(difference));
            let word = i64::try_from(difference).ok();
            program.word("as_word", &[u(a), u(b)], word.map(|w| w as u64));
            program.signed("deviation_bps", &[u(a), u(b)], (difference * 10_000).checked_div(b.into()));
        }
        program.assert_reached(400, 15);
    }

    /// Division that rounds toward negative infinity and the remainder that is
    /// never negative, both built on the truncating operators.
    #[test]
    fn floor_division_and_euclidean_remainder() {
        let mut program = Program::new(
            "pub fn floor_div(a: i128, b: i128) -> i128 {
                let quotient: i128 = a / b;
                let rest: i128 = a % b;
                if (rest < 0 && b > 0) || (rest > 0 && b < 0) { return quotient - 1; }
                return quotient;
            }
            pub fn rem_euclid(a: i128, b: i128) -> i128 {
                let rest: i128 = a % b;
                if rest >= 0 { return rest; }
                if b > 0 { return rest + b; }
                return rest - b;
            }",
        );
        let mut stream = Stream::new(0x5EED_0503);
        let mut pairs: Vec<(i128, i128)> = SIGNEDS.iter().flat_map(|&a| SIGNEDS.map(|b| (a, b))).collect();
        pairs.extend((0..200).map(|_| (stream.signed(), stream.signed())));
        for (a, b) in pairs {
            let args = [Arg::S(a), Arg::S(b)];
            let rest = (b != 0).then(|| a.wrapping_rem_euclid(b));
            let floor = a.checked_div_euclid(b).zip(rest).map(|(q, r)| if b < 0 && r > 0 { q - 1 } else { q });
            program.signed("floor_div", &args, floor);
            program.signed("rem_euclid", &args, rest);
        }
        program.assert_reached(650, 27);
    }

    /// The smallest, middle and largest of three values.
    #[test]
    fn sorting_three_values() {
        let mut program = Program::new(
            "struct Three { low: i128; mid: i128; high: i128; }
            fn min(a: i128, b: i128) -> i128 { if a < b { return a; } return b; }
            fn max(a: i128, b: i128) -> i128 { if a > b { return a; } return b; }
            fn sort(a: i128, b: i128, c: i128) -> Three {
                let low: i128 = min(a, min(b, c));
                let high: i128 = max(a, max(b, c));
                return Three { low: low, mid: max(min(a, b), min(max(a, b), c)), high: high };
            }
            pub fn nth(a: i128, b: i128, c: i128, n: i32) -> i128 {
                let sorted: Three = sort(a, b, c);
                if n == 0 { return sorted.low; }
                if n == 1 { return sorted.mid; }
                return sorted.high;
            }",
        );
        for a in SIGNEDS {
            for b in SIGNEDS {
                for c in SIGNEDS.into_iter().step_by(2) {
                    let mut sorted = [a, b, c];
                    sorted.sort_unstable();
                    for (n, want) in sorted.into_iter().enumerate() {
                        program.signed("nth", &[Arg::S(a), Arg::S(b), Arg::S(c), Arg::I32(n as i32)], Some(want));
                    }
                }
            }
        }
    }

    /// The midpoint of two values without a wider type to add them in; the
    /// obvious `(a + b) / 2` traps for large inputs instead of lying.
    #[test]
    fn midpoint_without_overflow() {
        let mut program = Program::new(
            "pub fn average(a: u128, b: u128) -> u128 { return (a & b) + ((a ^ b) >> 1); }
            pub fn naive(a: u128, b: u128) -> u128 { return (a + b) / 2; }
            pub fn signed_floor(a: i128, b: i128) -> i128 { return (a & b) + ((a ^ b) >> 1); }",
        );
        for a in WIDES {
            for b in WIDES {
                let args = [Arg::W(a), Arg::W(b)];
                let average = a.min(b) + a.abs_diff(b) / 2;
                program.wide("average", &args, Some(average));
                program.wide("naive", &args, a.checked_add(b).map(|sum| sum / 2));
            }
        }
        for a in SIGNEDS {
            for b in SIGNEDS {
                let floor = a.min(b).wrapping_add_unsigned(a.abs_diff(b) / 2);
                program.signed("signed_floor", &[Arg::S(a), Arg::S(b)], Some(floor));
            }
        }
        program.assert_reached(350, 20);
    }

    /// Profit and loss of a leveraged position: size and result are signed,
    /// prices are not, and a short earns when the price falls.
    #[test]
    fn profit_and_loss_of_a_position() {
        let mut program = Program::new(
            "struct Position {
                size: i128;
                entry: u64;
                margin: u128;

                fn profit(self, price: u64) -> i128 {
                    return self.size * (price as i128 - self.entry as i128);
                }
                fn equity(self, price: u64) -> i128 {
                    return self.margin as i128 + self.profit(price);
                }
            }
            pub fn equity(size: i128, entry: u64, margin: u128, price: u64) -> i128 {
                let position: Position = Position { size: size, entry: entry, margin: margin };
                return position.equity(price);
            }
            pub fn liquidated(size: i128, entry: u64, margin: u128, price: u64) -> i32 {
                let position: Position = Position { size: size, entry: entry, margin: margin };
                if position.equity(price) < 0 { return 1; }
                return 0;
            }",
        );
        let mut stream = Stream::new(0x5EED_0504);
        let mut liquidations = 0;
        for i in 0..400 {
            let size = stream.signed() >> if i % 2 == 0 { 60 } else { 0 };
            let (entry, price, margin) = (stream.word(), stream.word(), stream.wide());
            let profit = size.checked_mul(i128::from(price) - i128::from(entry));
            let equity = i128::try_from(margin).ok().zip(profit).and_then(|(m, p)| m.checked_add(p));
            let args = [Arg::S(size), u(entry), Arg::W(margin), u(price)];
            program.signed("equity", &args, equity);
            program.int("liquidated", &args, equity.map(|e| i32::from(e < 0)));
            liquidations += usize::from(equity.is_some_and(|e| e < 0));
        }
        program.assert_reached(400, 50);
        assert!(liquidations >= 50, "{liquidations}");
    }
}

/// 128-bit values held in structs and arrays and passed between functions.
#[cfg(test)]
mod aggregates {
    use super::support::{Program, SIGNEDS, Stream, WIDES};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;

    /// Five values sorted in place in an array, read back by rank, and their
    /// total, which traps when the values add up past the type.
    #[test]
    fn sorting_an_array() {
        let mut program = Program::new(
            "fn sorted(values: [i128; 5]) -> [i128; 5] {
                let mut v: [i128; 5] = values;
                let mut pass: i32 = 0;
                loop pass < 4 {
                    let mut j: i32 = 0;
                    loop j < 4 {
                        if v[j] > v[j + 1] {
                            let held: i128 = v[j];
                            v[j] = v[j + 1];
                            v[j + 1] = held;
                        }
                        j = j + 1;
                    }
                    pass = pass + 1;
                }
                return v;
            }
            pub fn by_rank(a: i128, b: i128, c: i128, d: i128, e: i128, rank: u32) -> i128 {
                let values: [i128; 5] = [a, b, c, d, e];
                let ordered: [i128; 5] = sorted(values);
                assert(values[0] == a && values[4] == e);
                if rank < 5 { return ordered[rank]; }
                return 0;
            }
            pub fn total(a: i128, b: i128, c: i128, d: i128, e: i128) -> i128 {
                let values: [i128; 5] = [a, b, c, d, e];
                let ordered: [i128; 5] = sorted(values);
                let mut sum: i128 = 0;
                let mut i: i32 = 0;
                loop i < 5 { sum = sum + ordered[i]; i = i + 1; }
                return sum;
            }",
        );
        let mut stream = Stream::new(0x5EED_0601);
        let mut rows: Vec<[i128; 5]> = (0..80).map(|_| std::array::from_fn(|_| stream.signed())).collect();
        rows.extend(SIGNEDS.windows(5).flat_map(|w| {
            let up: [i128; 5] = w.try_into().expect("five values");
            let mut down = up;
            down.reverse();
            [up, down]
        }));
        rows.push([i128::MAX; 5]);
        rows.push([i128::MIN, 1, i128::MAX, i128::MIN, i128::MAX]);
        for row in rows {
            let mut ordered = row;
            ordered.sort_unstable();
            let args = row.map(Arg::S);
            for (rank, want) in ordered.into_iter().enumerate() {
                let mut with_rank = args.to_vec();
                with_rank.push(Arg::I32(rank as i32));
                program.signed("by_rank", &with_rank, Some(want));
            }
            let total = ordered.into_iter().try_fold(0i128, i128::checked_add);
            program.signed("total", &args, total);
        }
        program.assert_reached(500, 5);
    }

    /// A transfer between two accounts of an array of structs: the balances
    /// move, the other fields stay, and the sum of all three is preserved.
    #[test]
    fn transfers_between_accounts() {
        let mut program = Program::new(
            "struct Account { id: u32; balance: u128; frozen: bool; }
            pub fn transfer(a: u128, b: u128, c: u128, source: u32, target: u32, amount: u128, read: u32) -> u128 {
                let mut accounts: [Account; 3] = [
                    Account { id: 70, balance: a, frozen: false },
                    Account { id: 71, balance: b, frozen: false },
                    Account { id: 72, balance: c, frozen: true }
                ];
                if source < 3 && target < 3 && read < 3 {
                    if !accounts[source].frozen {
                        accounts[source].balance = accounts[source].balance - amount;
                        accounts[target].balance = accounts[target].balance + amount;
                    }
                    assert(accounts[read].id == 70 + read);
                    return accounts[read].balance;
                }
                return 0;
            }",
        );
        for [a, b, c] in [[100, 0, 5], [u128::MAX, 1, 7], [1 << 64, (1 << 64) - 1, 0]] {
            for amount in [0, 1, 100, 101, 1 << 64, u128::MAX] {
                for source in 0..3usize {
                    for target in 0..3usize {
                        let mut balances = Some([a, b, c]);
                        if source != 2 {
                            balances = balances.and_then(|mut all: [u128; 3]| {
                                all[source] = all[source].checked_sub(amount)?;
                                all[target] = all[target].checked_add(amount)?;
                                Some(all)
                            });
                        }
                        for read in 0..3usize {
                            let args = [
                                Arg::W(a),
                                Arg::W(b),
                                Arg::W(c),
                                Arg::I32(source as i32),
                                Arg::I32(target as i32),
                                Arg::W(amount),
                                Arg::I32(read as i32),
                            ];
                            program.wide("transfer", &args, balances.map(|all| all[read]));
                        }
                    }
                }
            }
        }
        program.assert_reached(200, 100);
    }

    /// Fibonacci numbers modulo 2^128 by repeated squaring of a 2x2 matrix,
    /// held in a struct of four `u128` that every multiplication returns.
    #[test]
    fn fibonacci_by_matrix_powers() {
        let mut program = Program::new(
            "struct Matrix { a: u128; b: u128; c: u128; d: u128; }
            fn times(x: Matrix, y: Matrix) -> Matrix {
                return Matrix {
                    a: wrapping(x.a * y.a + x.b * y.c),
                    b: wrapping(x.a * y.b + x.b * y.d),
                    c: wrapping(x.c * y.a + x.d * y.c),
                    d: wrapping(x.c * y.b + x.d * y.d)
                };
            }
            pub fn fibonacci(n: u32) -> u128 {
                let mut result: Matrix = Matrix { a: 1, b: 0, c: 0, d: 1 };
                let mut square: Matrix = Matrix { a: 1, b: 1, c: 1, d: 0 };
                let mut rest: u32 = n;
                loop rest > 0 {
                    if (rest & 1) == 1 {
                        let product: Matrix = times(result, square);
                        result = product;
                    }
                    let squared: Matrix = times(square, square);
                    square = squared;
                    rest = rest >> 1;
                }
                return result.b;
            }",
        );
        let (mut current, mut next) = (0u128, 1u128);
        for n in 0..=600 {
            program.wide("fibonacci", &[Arg::I32(n)], Some(current));
            (current, next) = (next, current.wrapping_add(next));
        }
    }

    /// A cubic with signed 128-bit coefficients evaluated by Horner's rule
    /// over the coefficient array.
    #[test]
    fn polynomial_by_horner() {
        let mut program = Program::new(
            "const LENGTH: i32 = 4;
            fn horner(coefficients: [i128; 4], x: i128) -> i128 {
                let mut value: i128 = 0;
                let mut i: i32 = 0;
                loop i < 4 {
                    value = value * x + coefficients[i];
                    i = i + 1;
                }
                assert(i == LENGTH);
                return value;
            }
            pub fn cubic(a: i128, b: i128, c: i128, d: i128, x: i128) -> i128 {
                let coefficients: [i128; 4] = [a, b, c, d];
                return horner(coefficients, x);
            }",
        );
        let mut stream = Stream::new(0x5EED_0602);
        for i in 0..300 {
            let row: [i128; 4] = std::array::from_fn(|_| stream.signed() >> 40);
            let x = stream.signed() >> if i % 2 == 0 { 110 } else { 80 };
            let want = row.iter().try_fold(0i128, |v, &c| v.checked_mul(x)?.checked_add(c));
            let args = [row[0], row[1], row[2], row[3], x].map(Arg::S);
            program.signed("cubic", &args, want);
        }
        program.assert_reached(250, 20);
    }

    /// A stack of `u128` values in a struct: pushes and pops go through
    /// functions that take the stack and return the changed one.
    #[test]
    fn a_stack_passed_by_value() {
        let mut program = Program::new(
            "struct Stack { depth: u32; slots: [u128; 4]; }
            fn push(stack: Stack, value: u128) -> Stack {
                let mut next: Stack = stack;
                let top: u32 = stack.depth;
                assert(top < 4);
                if top < 4 { next.slots[top] = value; }
                next.depth = top + 1;
                return next;
            }
            fn peek(stack: Stack, below: u32) -> u128 {
                let at: u32 = stack.depth - 1 - below;
                if at < 4 { return stack.slots[at]; }
                return 0;
            }
            pub fn difference_of_products(a: u128, b: u128, c: u128, d: u128) -> u128 {
                let empty: Stack = Stack { depth: 0, slots: [0; 4] };
                let one: Stack = push(empty, a * b);
                let two: Stack = push(one, c * d);
                assert(empty.depth == 0 && one.depth == 1 && one.slots[1] == 0);
                return peek(two, 1) - peek(two, 0);
            }
            pub fn underflow(a: u128) -> u128 {
                let empty: Stack = Stack { depth: 0, slots: [a; 4] };
                return peek(empty, 0);
            }",
        );
        for a in WIDES {
            for b in WIDES {
                let (c, d) = (a / 2, b / 2);
                let want = a
                    .checked_mul(b)
                    .zip(c.checked_mul(d))
                    .and_then(|(x, y)| x.checked_sub(y));
                program.wide("difference_of_products", &[a, b, c, d].map(Arg::W), want);
            }
            program.wide("underflow", &[Arg::W(a)], None);
        }
        program.assert_reached(75, 60);
    }
}

/// `forall` specifications over 128-bit values, compiled in proof mode.
///
/// Each source states its claims twice: in the specification, and in an
/// executable function that returns whether they hold. The first must
/// translate into an obligation holding exactly the 128-bit operators and
/// comparisons its source writes, in evaluation order; the second is run on
/// inputs that satisfy the assumptions, where it must return true without a
/// trap, so the assumptions are enough for the claims and nothing overflows.
#[cfg(test)]
mod specifications {
    use super::support::{Program, Stream, u};
    use crate::codegen::wasm::wide_harness::wide_harness_support::Arg;
    use crate::rocq_test_support::translate;
    use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt_with_mode};
    use inference_wasm_codegen::CompilationMode;

    /// The names of 128-bit operators and comparisons in `obligation`, in the
    /// order they are printed.
    fn wide_names(obligation: &str) -> Vec<&str> {
        obligation
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|name| ["WB_", "W_div_", "W_rem_", "WR_"].iter().any(|p| name.starts_with(p)))
            .collect()
    }

    /// Compiles `source` in proof mode, analysis run, translates it, and
    /// checks that the obligations of the specification `spec` hold the
    /// 128-bit names in `expected`, one row per `forall` function.
    fn assert_obligations(source: &str, spec: &str, expected: &[&str]) {
        let output = match codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Proof) {
            CodegenAttempt::Ok(output) => output,
            CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => panic!("`{spec}`: {m}"),
        };
        assert_eq!(output.hspecs()[spec].len(), expected.len(), "one obligation per function");
        let v = translate(spec, "output", output.wasm());
        for (i, names) in expected.iter().enumerate() {
            let head = format!("Definition output__{spec}_hspec{} : hassert :=", i + 1);
            let (_, rest) = v.split_once(&head).unwrap_or_else(|| panic!("no `{head}` in:\n{v}"));
            let (obligation, _) = rest.split_once("Definition ").expect("the list of obligations follows");
            assert_eq!(wide_names(obligation), names.split_whitespace().collect::<Vec<_>>(), "{head}");
        }
    }

    /// `mul_div` returns whenever its quotient must fit, never exceeds the
    /// scaled factor, and quotient and remainder rebuild the full product. The
    /// first obligation is about a call over `u64`, so it holds no 128-bit name.
    #[test]
    fn mul_div_is_total_and_exact() {
        let source = "\
pub fn mul_div(a: u64, b: u64, c: u64) -> u64 { return (a as u128 * b as u128 / c as u128) as u64; }
pub fn holds(a: u64, b: u64, c: u64) -> bool {
    let product: u128 = a as u128 * b as u128;
    return mul_div(a, b, c) <= b
        && product / c as u128 * c as u128 + product % c as u128 == product
        && product % c as u128 < c as u128;
}
spec MulDiv {
    fn returns_at_most_the_factor(a: u64, b: u64, c: u64) forall {
        assume { assert(c != 0 && a <= c); }
        mul_div(a, b, c);
        assert(mul_div(a, b, c) <= b);
    }
    fn rebuilds_the_product(a: u64, b: u64, c: u64) forall {
        assume { assert(c != 0); }
        let product: u128 = a as u128 * b as u128;
        assert(product / c as u128 * c as u128 + product % c as u128 == product);
        assert(product % c as u128 < c as u128);
    }
}
";
        assert_obligations(
            source,
            "MulDiv",
            &["", "WB_mul W_div_u WB_mul W_rem_u WB_add WR_eq W_rem_u WR_ltu"],
        );
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0701);
        program.truth("holds", &[u(u64::MAX), u(u64::MAX), u(u64::MAX)], true);
        for _ in 0..200 {
            let c = stream.word().max(1);
            program.truth("holds", &[u(stream.word() % c), u(stream.word()), u(c)], true);
        }
    }

    /// A constant-product swap never lowers the pool's product and never pays
    /// out more than the reserve, for reserves and amounts below 2^60.
    #[test]
    fn a_swap_never_lowers_the_product() {
        let source = "\
const CAP: u128 = 1152921504606846976;
struct Pool { reserve_in: u128; reserve_out: u128; }
pub fn holds(reserve_in: u128, reserve_out: u128, amount: u128) -> bool {
    let out: u128 = amount * reserve_out / (reserve_in + amount);
    return out <= reserve_out && (reserve_in + amount) * (reserve_out - out) >= reserve_in * reserve_out;
}
spec Swap {
    fn product_never_falls(pool: Pool, amount: u128) forall {
        assume {
            assert(0 < pool.reserve_in && pool.reserve_in < CAP);
            assert(pool.reserve_out < CAP);
            assert(amount < CAP);
        }
        let out: u128 = amount * pool.reserve_out / (pool.reserve_in + amount);
        assert(out <= pool.reserve_out);
        assert((pool.reserve_in + amount) * (pool.reserve_out - out) >= pool.reserve_in * pool.reserve_out);
    }
}
";
        assert_obligations(
            source,
            "Swap",
            &["WR_ltu WR_ltu WR_ltu WR_ltu WB_mul WB_add W_div_u WR_leu WB_add WB_sub WB_mul WB_mul WR_geu"],
        );
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0702);
        let most = (1u128 << 60) - 1;
        program.truth("holds", &[most, most, most].map(Arg::W), true);
        for _ in 0..200 {
            let mut below = || u128::from(stream.word() >> 4);
            program.truth("holds", &[below().max(1), below(), below()].map(Arg::W), true);
        }
    }

    /// A transfer between two ledgers preserves their sum, and a reward split
    /// three ways never pays more than the pool nor leaves three units over.
    #[test]
    fn transfers_and_rewards_preserve_their_totals() {
        let source = "\
struct Ledger { id: u32; funds: u128; }
pub fn transfer_holds(payer: u128, payee: u128, amount: u128) -> bool {
    let left: u128 = payer - amount;
    let right: u128 = payee + amount;
    return left <= payer && right >= payee && wrapping(left + right) == wrapping(payer + payee);
}
pub fn dust_holds(pool: u64, a: u128, b: u128, c: u128) -> bool {
    let total: u128 = a + b + c;
    let paid: u128 = pool as u128 * a / total + pool as u128 * b / total + pool as u128 * c / total;
    return paid <= pool as u128 && pool as u128 - paid < 3;
}
spec Totals {
    fn transfer(payer: Ledger, payee: Ledger, amount: u128) forall {
        assume {
            assert(amount <= payer.funds);
            assert(payee.funds + amount >= payee.funds);
        }
        let left: u128 = payer.funds - amount;
        let right: u128 = payee.funds + amount;
        assert(left <= payer.funds && right >= payee.funds);
        assert(left + right == payer.funds + payee.funds);
    }
    fn dust(pool: u64) forall {
        let stakes: [u128; 3] = @;
        assume {
            assert(stakes[0] < 4294967296 && stakes[1] < 4294967296 && stakes[2] < 4294967296);
            assert(stakes[0] + stakes[1] + stakes[2] != 0);
        }
        let total: u128 = stakes[0] + stakes[1] + stakes[2];
        let paid: u128 = pool as u128 * stakes[0] / total + pool as u128 * stakes[1] / total + pool as u128 * stakes[2] / total;
        assert(paid <= pool as u128);
        assert(pool as u128 - paid < 3);
    }
}
";
        assert_obligations(
            source,
            "Totals",
            &[
                "WR_leu WB_add WR_geu WB_sub WB_add WR_leu WR_geu WB_add WB_add WR_eq",
                "WR_ltu WR_ltu WR_ltu WB_add WB_add WR_ne WB_add WB_add \
                 WB_mul W_div_u WB_mul W_div_u WB_add WB_mul W_div_u WB_add WR_leu WB_sub WR_ltu",
            ],
        );
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0703);
        program.truth("transfer_holds", &[u128::MAX, 0, u128::MAX].map(Arg::W), true);
        for _ in 0..200 {
            let (payer, payee) = (stream.wide(), stream.wide());
            let amount = stream.wide().min(payer).min(u128::MAX - payee);
            program.truth("transfer_holds", &[payer, payee, amount].map(Arg::W), true);
            let mut stake = || Arg::W(u128::from(stream.word() >> 32));
            let stakes = [stake(), stake(), Arg::W(1)];
            program.truth("dust_holds", &[u(stream.word()), stakes[0], stakes[1], stakes[2]], true);
        }
    }

    /// Interest on a debt mirrors interest on a credit, because the signed
    /// division rounds toward zero.
    #[test]
    fn interest_on_a_debt_mirrors_a_credit() {
        let source = "\
const YEAR_BPS: i128 = 315360000000;
pub fn holds(principal: i128, rate: u32, seconds: u32) -> bool {
    let credit: i128 = principal * rate as i128 * seconds as i128 / YEAR_BPS;
    let debt: i128 = -principal * rate as i128 * seconds as i128 / YEAR_BPS;
    return credit == -debt && (credit > 0) == (debt < 0);
}
spec Interest {
    fn mirrors(principal: i128, rate: u32, seconds: u32) forall {
        assume { assert(0 <= principal && principal < 1152921504606846976); }
        let credit: i128 = principal * rate as i128 * seconds as i128 / YEAR_BPS;
        let debt: i128 = -principal * rate as i128 * seconds as i128 / YEAR_BPS;
        assert(credit == -debt);
        if credit > 0 { assert(debt < 0); } else { assert(debt == 0); }
    }
}
";
        assert_obligations(
            source,
            "Interest",
            &["WR_les WR_lts WB_mul WB_mul W_div_s WB_sub WB_mul WB_mul W_div_s \
               WB_sub WR_eq WR_gts WR_lts WR_gts WR_eq"],
        );
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0704);
        let edge = [Arg::S((1 << 60) - 1), Arg::I32(-1), Arg::I32(-1)];
        program.truth("holds", &edge, true);
        for _ in 0..200 {
            let (rate, seconds) = (stream.word() as i32, stream.word() as i32);
            let principal = i128::from(stream.word() >> 4);
            program.truth("holds", &[Arg::S(principal), Arg::I32(rate), Arg::I32(seconds)], true);
        }
    }

    /// A midpoint lies between its ends for every pair in order, with no bound
    /// on them; the sum of two `u64` is exact; and every `u128` has an integer
    /// square root, an existence claim whose witness the executable form takes
    /// as an argument.
    #[test]
    fn midpoints_sums_and_roots() {
        let source = "\
pub fn midpoint_holds(a: u128, b: u128) -> bool {
    let mid: u128 = a + (b - a) / 2;
    return a <= mid && mid <= b && mid - a <= b - mid;
}
pub fn sum_holds(a: u64, b: u64) -> bool {
    let sum: u128 = a as u128 + b as u128;
    return sum >= a as u128 && sum - b as u128 == a as u128 && sum <= 36893488147419103230;
}
pub fn root_holds(n: u128, root: u128) -> bool {
    return root * root <= n && n - root * root <= 2 * root;
}
spec Numbers {
    fn midpoint(a: u128, b: u128) forall {
        assume { assert(a <= b); }
        let mid: u128 = a + (b - a) / 2;
        assert(a <= mid && mid <= b);
        assert(mid - a <= b - mid);
    }
    fn sum(a: u64, b: u64) forall {
        let sum: u128 = a as u128 + b as u128;
        assert(sum >= a as u128 && sum - b as u128 == a as u128);
        assert(sum <= 36893488147419103230);
    }
    fn root(n: u128) forall {
        exists {
            let root: u128 = @;
            assert(root * root <= n && n - root * root <= 2 * root);
        }
    }
}
";
        assert_obligations(
            source,
            "Numbers",
            &[
                "WR_leu WB_sub W_div_u WB_add WR_leu WR_leu WB_sub WB_sub WR_leu",
                "WB_add WR_geu WB_sub WR_eq WR_leu",
                "WB_mul WR_leu WB_mul WB_sub WB_mul WR_leu",
            ],
        );
        let mut program = Program::new(source);
        let mut stream = Stream::new(0x5EED_0705);
        program.truth("midpoint_holds", &[0, u128::MAX].map(Arg::W), true);
        program.truth("sum_holds", &[u(u64::MAX), u(u64::MAX)], true);
        program.truth("root_holds", &[u128::MAX, u128::MAX.isqrt()].map(Arg::W), true);
        for _ in 0..200 {
            let (a, b) = (stream.wide(), stream.wide());
            program.truth("midpoint_holds", &[a.min(b), a.max(b)].map(Arg::W), true);
            program.truth("sum_holds", &[u(a as u64), u(b as u64)], true);
            program.truth("root_holds", &[a, a.isqrt()].map(Arg::W), true);
        }
    }
}

/// Specifications a user would plausibly write and a proof build refuses
/// today. Each refusal is one positioned diagnostic that carries its code and
/// names the issue tracking the limitation, and, for the limits that have a
/// rewrite, the rewritten specification is accepted.
#[cfg(test)]
mod refused_specifications {
    use crate::utils::{AnalysisMode, CodegenAttempt, codegen_attempt_with_mode};
    use inference_wasm_codegen::CompilationMode;

    fn attempt(source: &str) -> CodegenAttempt {
        codegen_attempt_with_mode(source, AnalysisMode::Run, CompilationMode::Proof)
    }

    /// `prelude` on its own first line, then a specification of one function.
    fn program(prelude: &str, function: &str) -> String {
        format!("{prelude}\nspec Claims {{ {function} }}")
    }

    /// Asserts that `function` is refused at the first `offender` in it, with
    /// `code` and the tracking `issue`, and with nothing else.
    fn assert_refused(prelude: &str, function: &str, offender: &str, code: &str, issue: &str) {
        let source = program(prelude, function);
        let line = source.lines().nth(1).expect("the specification");
        let column = line.find(offender).expect("the offender") + 1;
        let message = match attempt(&source) {
            CodegenAttempt::Rejected(message) => message,
            CodegenAttempt::Ok(_) => panic!("must be refused: {source}"),
            CodegenAttempt::Panicked(m) => panic!("{source}\npanicked: {m}"),
        };
        assert!(message.starts_with(&format!("2:{column}: error[{code}]: ")), "{source}\n{message}");
        assert!(message.contains(&format!("tracked under issue {issue}")), "{source}\n{message}");
        assert_eq!(message.matches("error[").count(), 1, "one diagnostic: {source}\n{message}");
    }

    /// Asserts that a proof build accepts `function` and states one obligation.
    fn assert_accepted(prelude: &str, function: &str) {
        let source = program(prelude, function);
        match attempt(&source) {
            CodegenAttempt::Ok(output) => assert_eq!(output.hspecs()["Claims"].len(), 1, "{source}"),
            CodegenAttempt::Rejected(m) | CodegenAttempt::Panicked(m) => panic!("{source}\n{m}"),
        }
    }

    /// Splitting a Q64.64 number, bounding a storage slot by its high word and
    /// packing two words for a call all reach for a shift; dividing,
    /// comparing and multiplying by a power of two say the same.
    #[test]
    fn shifts_that_split_and_pack_words() {
        let used = "fn used(slot: u128) -> bool { return slot != 0; }";
        for (refused, offender, rewritten) in [
            (
                "fn split(q: u128) forall { let whole: u128 = q >> 64; assert(whole * 18446744073709551616 <= q); }",
                "q >> 64",
                "fn split(q: u128) forall { let whole: u128 = q / 18446744073709551616; assert(whole * 18446744073709551616 <= q); }",
            ),
            (
                "fn fits(slot: u128) forall { assume { assert(slot >> 64 == 0); } assert(slot as u64 as u128 == slot); }",
                "slot >> 64",
                "fn fits(slot: u128) forall { assume { assert(slot < 18446744073709551616); } assert(slot as u64 as u128 == slot); }",
            ),
            (
                "fn packs(high: u64, low: u64) forall { assume { assert(low != 0); } assert(used(high as u128 << 64 | low as u128)); }",
                "high as u128 <<",
                "fn packs(high: u64, low: u64) forall { assume { assert(low != 0); } assert(used(high as u128 * 18446744073709551616 | low as u128)); }",
            ),
        ] {
            assert_refused(used, refused, offender, "P002", "#568");
            assert_accepted(used, rewritten);
        }
    }

    /// A free function and an associated function that return a `u128` are called
    /// by name. A method is not, whatever it returns; writing its expression inline
    /// is accepted.
    #[test]
    fn calls_that_return_a_u128() {
        let vault = "struct Vault { assets: u128; shares: u128; \
                     fn worth(self, amount: u128) -> u128 { return amount * self.assets / self.shares; } \
                     fn scaled(amount: u128) -> u128 { return amount * 10000; } } \
                     fn total(a: u64, b: u64) -> u128 { return a as u128 + b as u128; }";
        for accepted in [
            "fn f(n: u128) forall { assume { assert(n < 4294967296); } assert(Vault::scaled(n) >= n); }",
            "fn f(a: u64, b: u64) forall { let sum: u128 = total(a, b); assert(sum >= a as u128); }",
            "fn f(a: u64, b: u64) forall { total(a, b); assert(total(a, b) - b as u128 == a as u128); }",
            "fn f(v: Vault, n: u128) forall { assume { assert(v.shares != 0 && n < 4294967296 && v.assets < 4294967296); } assert(n * v.assets / v.shares <= n * v.assets); }",
        ] {
            assert_accepted(vault, accepted);
        }
        let source = program(
            vault,
            "fn f(v: Vault, n: u128) forall { assert(v.worth(n) <= n * v.assets); }",
        );
        let CodegenAttempt::Rejected(message) = attempt(&source) else {
            panic!("must be refused: {source}");
        };
        assert!(message.contains("error[P005]: call to `worth`"), "{message}");
        assert!(message.contains("instance methods operate on memory"), "{message}");
        assert_eq!(message.matches("error[").count(), 1, "one diagnostic: {message}");
    }

    /// A quorum in basis points assumed directly. The divisor is a nonzero
    /// constant, so the division cannot trap, and it is refused all the same;
    /// binding the quorum before assuming over it is accepted.
    #[test]
    fn a_quorum_divided_inside_an_assumption() {
        let bps = "const BPS: u128 = 10000;";
        assert_refused(
            bps,
            "fn quorum(cast: u128, supply: u128) forall { assume { assert(cast >= supply * 400 / BPS); } assert(cast != 0 || supply < 25); }",
            "supply * 400 / BPS",
            "P002",
            "#568",
        );
        assert_accepted(
            bps,
            "fn quorum(cast: u128, supply: u128) forall { let least: u128 = supply * 400 / BPS; assume { assert(cast >= least && least > 0); } assert(cast != 0); }",
        );
    }

    /// `exists` and `unique` claims that quantify over nothing wider than 64
    /// bits and still meet a 128-bit value: as a call's result, a call's
    /// argument, a module constant, an array of structs in the signature, or a
    /// field compared inside a `unique` block.
    #[test]
    fn existence_and_uniqueness_that_touch_a_u128() {
        let prelude = "const SUPPLY: u128 = 1000; \
                       struct Ledger { id: u32; funds: u128; } \
                       fn widened(x: u64) -> u128 { return x as u128; } \
                       fn covers(funds: u128, price: u64) -> bool { return price != 0 && funds != 0; }";
        for (refused, offender) in [
            (
                "fn f(balance: u64) exists { let price: u64 = @; assert(widened(price) == widened(balance)); }",
                "widened(price)",
            ),
            (
                "fn f(funds: u64) exists { let price: u64 = @; assert(covers(funds as u128, price)); }",
                "funds as u128",
            ),
            (
                "fn f(p: u64) unique { let price: u64 = @; if price == p { assert(covers(SUPPLY, price)); } }",
                "SUPPLY",
            ),
            (
                "fn f(ledgers: [Ledger; 2]) unique { let i: i32 = @; assert(i == 0); }",
                "ledgers",
            ),
            (
                "fn f(ledger: Ledger) forall { unique { let id: u32 = @; assert(ledger.funds != 0 && id == 7); } }",
                "ledger.funds",
            ),
        ] {
            assert_refused(prelude, refused, offender, "P004", "#567");
        }
    }

    /// Reading a `u32` field in a `unique` block is refused too when the struct
    /// it is read from holds a `u128` elsewhere; reading the field before the
    /// block is accepted.
    #[test]
    fn a_narrow_field_beside_a_u128_in_a_unique_block() {
        let ledger = "struct Ledger { id: u32; funds: u128; }";
        assert_refused(
            ledger,
            "fn f(ledger: Ledger) forall { unique { let id: u32 = @; assert(id == ledger.id); } }",
            "ledger.id",
            "P004",
            "#567",
        );
        assert_accepted(
            ledger,
            "fn f(ledger: Ledger) forall { let wanted: u32 = ledger.id; unique { let id: u32 = @; assert(id == wanted); } }",
        );
    }
}
