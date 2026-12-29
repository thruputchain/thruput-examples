//! The closed form, against the flow it solves, simulated step by step.
//!
//! `curve` divides and takes square roots through the runtime's 256-bit host operations, which the
//! native executor answers only inside a transaction, so each test runs its checks in one.

mod common;

use common::{Rng, addr, call_as};
use drip::curve::{self, Boundaries, EARN_BITS, RATE_BITS, State, Trade, exp_neg, trade};
use thruput_sdk::*;

const ONE: f64 = 18_446_744_073_709_551_616.0; // 2^64

// Run `f` inside a transaction, where the 256-bit host operations answer.
fn in_tx<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    call_as(&env, &addr("viewer"), f)
}

#[expect(clippy::cast_precision_loss, reason = "for comparison only")]
fn float(n: u128) -> f64 {
    n as f64
}

// The flow `dx/dt = a - b·x/y`, `dy/dt = b - a·y/x`, by fourth-order Runge–Kutta in `steps`
// steps: the reserves after `t` seconds, with `a` and `b` in units a second. It knows nothing of the
// closed form.
fn simulate(x: f64, y: f64, a: f64, b: f64, t: f64, steps: u32) -> (f64, f64) {
    let k = x * y;
    let slope = |x: f64| a - b * x * x / k;
    let h = t / f64::from(steps);
    let mut x = x;
    for _ in 0..steps {
        let k1 = slope(x);
        let k2 = slope(x + h * k1 / 2.0);
        let k3 = slope(x + h * k2 / 2.0);
        let k4 = slope(x + h * k3);
        x += h * (k1 + 2.0 * k2 + 2.0 * k3 + k4) / 6.0;
    }
    (x, k / x)
}

// Whether `got` is within `relative` of `want`, or within two units: a reserve is whole units.
fn close(got: u128, want: f64, relative: f64) -> bool {
    (float(got) - want).abs() <= want.abs() * relative + 2.0
}

// A rate of `per_second` units a second.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test rates are positive and far below 2^128"
)]
fn rate(per_second: f64) -> u128 {
    (per_second * f64::from(1u32 << 16) * f64::from(1u32 << 16)) as u128
}

// `e^-s` agrees with the floating-point exponential as far as a double can tell, and with
// itself: `e^-a · e^-b` is `e^-(a+b)` to a few units in the last place of 64.64.
#[test]
fn exp_neg_matches_the_exponential() {
    in_tx(|| {
        for k in 0..=6_400u32 {
            let s = f64::from(k) / 100.0;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "`s` is from 0 to 64, so `s · 2^64` is positive and below 2^71"
            )]
            let fixed = (s * ONE) as u128;
            let got = float(exp_neg(fixed)) / ONE;
            let want = (-(float(fixed) / ONE)).exp();
            assert!(
                (got - want).abs() <= 4e-16_f64.max(want * 4e-16),
                "e^-{s}: {got} {want}"
            );
        }
        let mut rng = Rng(0xe);
        for _ in 0..2_000 {
            let a = rng.spread(1, 32 << 64);
            let b = rng.spread(1, 32 << 64);
            let product = (U256::from(exp_neg(a)) * U256::from(exp_neg(b))) >> 64u32;
            let direct = U256::from(exp_neg(a + b));
            let gap = if product > direct {
                product - direct
            } else {
                direct - product
            };
            assert!(
                gap <= U256::from(64),
                "e^-{a} e^-{b}: {product:?} {direct:?}"
            );
        }
        assert_eq!(exp_neg(0), 1 << 64);
        assert_eq!(exp_neg(64 << 64), 0);
        assert_eq!(exp_neg(u128::MAX), 0);
    });
}

// The closed form follows the flow: on pools from a thousand units to 10^30, rates from a
// millionth of the pool a second to as much as the pool, and stretches from one second to a
// million, the reserves agree with a step-by-step simulation to a part in 10^9.
#[test]
fn the_closed_form_follows_the_flow() {
    in_tx(|| {
        let mut rng = Rng(0x5eed);
        for _ in 0..400 {
            let x = rng.spread(1_000, 10u128.pow(30));
            let y = rng.spread(1_000, 10u128.pow(30));
            let (fx, fy) = (float(x), float(y));
            // Rates as fractions of each reserve a second, from 10^-6 to 1.
            let fraction = |rng: &mut Rng| {
                10f64.powf(-6.0 + 6.0 * float(rng.between(0, 1_000).into()) / 1_000.0)
            };
            let (a, b) = (fx * fraction(&mut rng), fy * fraction(&mut rng));
            let seconds = rng.between(1, 1_000_000);
            let rates = [rate(a), rate(b)];
            let Trade { reserves, paid } = trade([x, y], rates, seconds);

            // What actually came in, for the rates as kept.
            let a = float(rates[0]) / f64::from(1u32 << 16) / f64::from(1u32 << 16);
            let b = float(rates[1]) / f64::from(1u32 << 16) / f64::from(1u32 << 16);
            #[expect(clippy::cast_precision_loss, reason = "for comparison only")]
            let t = seconds as f64;
            // Enough steps that each moves the pool a small fraction of the way to where it settles.
            let s = 2.0 * t * (a * b / (fx * fy)).sqrt();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a step count; `as` saturates, and the clamp bounds it"
            )]
            let steps = ((s * 400.0) as u32).clamp(20_000, 2_000_000);
            let (sx, sy) = simulate(fx, fy, a, b, t, steps);
            assert!(
                // A reserve of whole units moves the other by up to a unit in its own size.
                close(reserves[0], sx, 1e-9 + 4.0 / sy) && close(reserves[1], sy, 1e-9 + 4.0 / sx),
                "x {x} y {y} a {a} b {b} t {seconds}: got {reserves:?}, simulated ({sx}, {sy}); paid {paid:?}"
            );
        }
    });
}

// Nothing is made up: what each reserve ends with, and what it paid out, add up exactly to what
// it had and what came in. And the pool never loses: `x·y` only grows.
#[test]
fn what_comes_in_is_kept_or_paid() {
    in_tx(|| {
        let mut rng = Rng(0xc0ffee);
        for _ in 0..2_000 {
            let reserves = [rng.spread(1, 1u128 << 100), rng.spread(1, 1u128 << 100)];
            let rates = [
                if rng.between(0, 4) == 0 {
                    0
                } else {
                    rng.spread(1, 1u128 << 120)
                },
                if rng.between(0, 4) == 0 {
                    0
                } else {
                    rng.spread(1, 1u128 << 120)
                },
            ];
            let seconds = rng.between(1, 1 << 40);
            let Trade {
                reserves: after,
                paid,
            } = trade(reserves, rates, seconds);
            for side in 0..2 {
                let came_in = u128::try_from(
                    (U256::from(rates[side]) * U256::from_u64(seconds)) >> RATE_BITS,
                )
                .unwrap_or(u128::MAX);
                assert_eq!(
                    after[side] + paid[side],
                    reserves[side].saturating_add(came_in),
                    "{reserves:?} {rates:?} {seconds}"
                );
                // A side is paid only if there are orders on the other side to pay.
                if rates[1 - side] == 0 {
                    assert_eq!(paid[side], 0);
                }
                assert!(after[side] > 0);
            }
            let before = U256::widening_mul_u128(reserves[0], reserves[1]);
            let product = U256::widening_mul_u128(after[0], after[1]);
            assert!(
                product >= before,
                "{reserves:?} {rates:?} {seconds}: {after:?}"
            );
        }
    });
}

// One stretch or two: filling a stretch in two parts comes out within a part in 10^12 of filling
// it at once, for rates up to the pool's size a second. So how often the pool is touched hardly
// matters.
#[test]
fn a_stretch_split_in_two_comes_out_the_same() {
    in_tx(|| {
        let mut rng = Rng(0xfeed);
        for _ in 0..400 {
            let reserves = [rng.spread(1 << 30, 1 << 100), rng.spread(1 << 30, 1 << 100)];
            // Up to a whole reserve a second, as a rate.
            let rates = reserves.map(|reserve| rng.spread(1, reserve) << RATE_BITS);
            let seconds = rng.between(2, 100_000);
            let first = rng.between(1, seconds - 1);
            let once = trade(reserves, rates, seconds);
            let half = trade(reserves, rates, first);
            let twice = trade(half.reserves, rates, seconds - first);
            for side in 0..2 {
                // As above, a unit of one reserve moves the other by a unit in its size.
                let rounding = 4.0 / float(once.reserves[1 - side]);
                assert!(
                    close(
                        twice.reserves[side],
                        float(once.reserves[side]),
                        1e-12 + rounding
                    ),
                    "{reserves:?} {rates:?} {seconds} at {first}: {once:?} {twice:?}"
                );
            }
        }
    });
}

// Selling one way only is selling into a constant-product pool without a fee, slowly: the pool
// keeps all that came in, and pays out what `k` allows.
#[test]
fn one_way_is_a_constant_product_swap() {
    in_tx(|| {
        let reserves = [1_000_000, 4_000_000];
        // 1,000 units a second, for 1,000 seconds.
        let rates = [1_000 << RATE_BITS, 0];
        let Trade {
            reserves: after,
            paid,
        } = trade(reserves, rates, 1_000);
        assert_eq!(after, [2_000_000, 2_000_000]);
        assert_eq!(paid, [0, 2_000_000]);

        let Trade {
            reserves: after,
            paid,
        } = trade(reserves, [0, 4_000 << RATE_BITS], 1_000);
        assert_eq!(after, [500_000, 8_000_000]);
        assert_eq!(paid, [500_000, 0]);
    });
}

// Flows that balance at the pool's price leave it where it is: each side gets the other's.
#[test]
fn balanced_flows_meet_at_the_price() {
    in_tx(|| {
        // A price of 4 token 1 per token 0, and 4 times as much token 1 coming in.
        let reserves = [1_000_000_000, 4_000_000_000];
        let rates = [1_000 << RATE_BITS, 4_000 << RATE_BITS];
        let Trade {
            reserves: after,
            paid,
        } = trade(reserves, rates, 500);
        assert!(after[0].abs_diff(reserves[0]) <= 1, "{after:?}");
        assert!(after[1].abs_diff(reserves[1]) <= 4, "{after:?}");
        assert!(
            paid[0].abs_diff(500_000) <= 1 && paid[1].abs_diff(2_000_000) <= 4,
            "{paid:?}"
        );
    });
}

// Left long enough, opposing flows settle at the price where they are worth the same: `√(k·a/b)`.
#[test]
fn opposing_flows_settle_where_they_are_worth_the_same() {
    in_tx(|| {
        let reserves = [1_000_000_000u128, 1_000_000_000];
        // Nine times as much token 0 as token 1 comes in: the pool's price settles where a unit
        // of token 0 buys a ninth of a unit of token 1, so x = 3·10^9, y = 10^9/3.
        let rates = [9_000_000 << RATE_BITS, 1_000_000 << RATE_BITS];
        let Trade {
            reserves: after, ..
        } = trade(reserves, rates, 10_000);
        assert!(close(after[0], 3e9, 1e-12), "{after:?}");
        assert!(close(after[1], 1e9 / 3.0, 1e-12), "{after:?}");
    });
}

// The walk: orders end at boundaries, and rates drop there.
struct Recorded {
    ending: Vec<(u64, [u128; 2])>,
    marks: Vec<(u64, [U256; 2])>,
    asked: std::cell::Cell<u32>,
}

impl Boundaries for Recorded {
    fn ending(&self, boundary: u64) -> [u128; 2] {
        self.asked.set(self.asked.get() + 1);
        self.ending
            .iter()
            .find(|(at, _)| *at == boundary)
            .map_or([0, 0], |(_, rates)| *rates)
    }

    fn mark(&mut self, boundary: u64, earned: [U256; 2]) {
        self.marks.push((boundary, earned));
    }
}

fn state(rates: [u128; 2]) -> State {
    State {
        time: 3,
        reserves: [1_000_000_000, 1_000_000_000],
        rates,
        earned: [U256::ZERO; 2],
        shares: 1_000_000_000,
        fees_per_share: [U256::ZERO; 2],
    }
}

// A walk across the boundaries where orders end comes out as the trades between them, marks each,
// and stops asking once no order is left, however far `now` is.
#[test]
fn the_walk_stops_where_the_orders_do() {
    in_tx(|| {
        let a = 1_000 << RATE_BITS;
        let b = 3_000 << RATE_BITS;
        let mut boundaries = Recorded {
            ending: vec![(20, [a, 0]), (50, [0, b])],
            marks: Vec::new(),
            asked: std::cell::Cell::new(0),
        };
        let mut walked = state([a, b]);
        curve::advance(&mut walked, 1_000_000, 10, 0, &mut boundaries);

        // By hand: both sides to 20, then side 1 alone to 50.
        let both = trade(state([a, b]).reserves, [a, b], 17);
        let alone = trade(both.reserves, [0, b], 30);
        assert_eq!(walked.reserves, alone.reserves);
        assert_eq!(walked.rates, [0, 0]);
        assert_eq!(walked.time, 1_000_000);
        assert_eq!(
            boundaries
                .marks
                .iter()
                .map(|(at, _)| *at)
                .collect::<Vec<_>>(),
            [20, 50]
        );
        // Boundaries 10 to 50, and none after.
        assert_eq!(boundaries.asked.get(), 5);

        // What a unit of rate earned is what each side was paid, over its rate.
        let earned = |paid: u128, rate: u128| (U256::from(paid) << EARN_BITS) / U256::from(rate);
        let [mark_20, mark_50] = [boundaries.marks[0].1, boundaries.marks[1].1];
        assert_eq!(mark_20[0], earned(both.paid[1], a));
        assert_eq!(mark_20[1], earned(both.paid[0], b));
        assert_eq!(
            mark_50[1],
            mark_20[1].wrapping_add(earned(alone.paid[0], b))
        );
        assert_eq!(curve::earnings(a, U256::ZERO, mark_20[0]), both.paid[1]);
    });
}

// A pool with no orders does not change, and the walk asks about no boundary.
#[test]
fn an_idle_pool_walks_nowhere() {
    in_tx(|| {
        let mut boundaries = Recorded {
            ending: Vec::new(),
            marks: Vec::new(),
            asked: std::cell::Cell::new(0),
        };
        let mut walked = state([0, 0]);
        curve::advance(&mut walked, u64::MAX, 1, 30, &mut boundaries);
        assert_eq!(walked.reserves, state([0, 0]).reserves);
        assert_eq!(walked.time, u64::MAX);
        assert_eq!(boundaries.asked.get(), 0);
    });
}

// With a fee, a walk in one step and a walk a second at a time come out alike: the fee is paid to
// the shares and never joins the reserves, so it cannot change the price the rest of the stretch
// gets. They differ only by rounding, which favours the pool by at most a unit a step.
#[test]
fn a_fee_does_not_make_the_walk_depend_on_its_steps() {
    in_tx(|| {
        let none = || Recorded {
            ending: Vec::new(),
            marks: Vec::new(),
            asked: std::cell::Cell::new(0),
        };
        // A tenth of the pool a second one way and 3% the other, at 1%, for 100 seconds.
        let rates = [100_000_000 << RATE_BITS, 30_000_000 << RATE_BITS];
        let steps = 100;
        let mut once = state(rates);
        curve::advance(&mut once, 3 + steps, 1_000, 100, &mut none());
        let mut often = state(rates);
        for now in 4..=3 + steps {
            curve::advance(&mut often, now, 1_000, 100, &mut none());
        }
        let per_step = 2 * u128::from(steps);
        for (side, &rate) in rates.iter().enumerate() {
            assert!(
                once.reserves[side].abs_diff(often.reserves[side]) <= per_step,
                "{once:?} {often:?}"
            );
            let per_rate = |s: &State| curve::earnings(rate, U256::ZERO, s.earned[side]);
            assert!(
                per_rate(&once).abs_diff(per_rate(&often)) <= per_step,
                "{once:?} {often:?}"
            );
            let per_share =
                |s: &State| curve::earnings(s.shares, U256::ZERO, s.fees_per_share[side]);
            assert!(
                per_share(&once).abs_diff(per_share(&often)) <= per_step,
                "{once:?} {often:?}"
            );
            assert!(per_share(&once) > 0);
        }
    });
}

// However large an order's rate, what it is paid reaches it: a rate of 2^120 units a second, that
// sells 2^88 of token 0 in a second into a pool holding a million of token 1, earns the half
// million it buys, but for a unit.
#[test]
fn a_large_rate_is_paid_what_it_earned() {
    in_tx(|| {
        let rate = 1u128 << 120;
        let mut boundaries = Recorded {
            ending: vec![(1, [rate, 0])],
            marks: Vec::new(),
            asked: std::cell::Cell::new(0),
        };
        let mut walked = State {
            time: 0,
            reserves: [1 << 88, 1_000_000],
            rates: [rate, 0],
            earned: [U256::ZERO; 2],
            shares: 1 << 60,
            fees_per_share: [U256::ZERO; 2],
        };
        curve::advance(&mut walked, 1, 1, 0, &mut boundaries);
        let paid = 1_000_000 - walked.reserves[1];
        assert_eq!(paid, 500_000);
        let earned = curve::earnings(rate, U256::ZERO, boundaries.marks[0].1[0]);
        assert!(paid - earned <= 1, "{paid} {earned}");
    });
}
