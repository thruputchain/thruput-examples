//! What a pool's long orders do to it over a stretch of time in which nothing else changes: the
//! time-weighted AMM's closed form.
//!
//! Orders on each side sell their token into the pool at a steady rate: `a` of token 0 a second,
//! and `b` of token 1. Fill them a sliver at a time, each sliver at the pool's price as it then
//! is, and in the limit of infinitely many slivers the pool's reserves `x` and `y` follow
//!
//! ```text
//! dx/dt = a - b·x/y,      dy/dt = b - a·y/x,      x·y = k throughout.
//! ```
//!
//! Each side's sliver buys from the pool at its price, so the two flows meet each other there,
//! and only their difference moves the price. That has a closed form (Paradigm's TWAMM paper
//! gives it; [`trade`] uses a rearrangement of it): with `u = √(x₀·b)`, `v = √(y₀·a)`,
//! `s = 2t·√(a·b/k)` and `E = e^-s`,
//!
//! ```text
//! x(t) = x₀ · v·(u·(1 + E) + v·(1 - E)) / (u·(u·(1 - E) + v·(1 + E))),      y(t) = k / x(t).
//! ```
//!
//! At `t = 0` it is `x₀`; as `t` grows it tends to `x₀·v/u = √(k·a/b)`, the price at which the two
//! flows are worth the same. Whatever came in and is not in the pool was paid out: token 1 to the
//! orders selling token 0, and token 0 to those selling token 1.
//!
//! So a stretch costs the same to compute whether it is a second or a month: three square roots
//! and an exponential. [`advance`] walks a pool forward across the boundaries where orders end, one
//! closed-form stretch per change of rates. The pool's fee comes out of each sliver as it is sold:
//! the rest of the sliver trades, and the fee is paid to the pool's shares as it accrues. It does
//! not join the reserves, where it would make the price an order gets depend on how often someone
//! touches the pool; there is no closed form for a flow that reinvests its fee.
//!
//! # Numbers
//!
//! Reserves are whole units. Rates are units a second, times 2^[`RATE_BITS`], so that a small order
//! spread over a long time keeps its rate. What a unit of rate has earned is kept times
//! 2^[`EARN_BITS`]; it only grows, and is compared by wrapping difference, like a fee-growth counter.
//! `s` and `1 - e^-s` are kept to 64 significant bits however small, and the square roots to 94,
//! so a stretch comes out within a part in 10^12 of the exact flow (the tests check it against a
//! step-by-step simulation, and against the same stretch filled in two parts), as long as neither
//! side's flow is worth more than about 2^60 times the other's. Every rounding favours the pool:
//! reserves are rounded up, payments down, and `x·y` never shrinks. Nothing here can fail: a value
//! that would not fit is clamped, because a pool whose clock could not move would be stuck.

use thruput_sdk::{Rounding, U256};

/// Rates are units a second, times 2^`RATE_BITS`.
pub const RATE_BITS: u32 = 32;

/// What a unit of rate, or a share, has earned is kept times 2^`EARN_BITS`. Rates and shares are
/// below 2^127, so a unit's part of a single unit paid out is never rounded away, and what an order
/// or a provider loses to rounding is under a unit a stretch.
pub const EARN_BITS: u32 = 128;

/// The basis points in a whole: fees are counted in them.
pub const BPS: u32 = 10_000;

// One, in the 64.64 fixed point that `s` and `e^-s` are kept in.
const ONE: u128 = 1 << 64;

// ln 2 in 64.64, rounded down.
const LN2: u128 = 0xB172_17F7_D1CF_79AB;

// Past `s = 64`, `e^-s` is below 2^-92: zero in 64.64.
const SATURATED: u128 = 64 << 64;

// The square roots `u` and `v` are scaled to at most this many bits before they are multiplied
// together, so that every product below fits 256 bits.
const ROOT_BITS: u32 = 94;

// `D = 1 - e^-s`, from 0 to 1, is kept times 2^`D_BITS`.
const D_BITS: u32 = 160;

/// What a stretch of time did to a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trade {
    /// The reserves after it.
    pub reserves: [u128; 2],
    /// What it paid out of each token. `paid[1]` is token 1, paid to the orders selling token 0,
    /// and `paid[0]` token 0, paid to those selling token 1. Only a side with a rate is paid.
    pub paid: [u128; 2],
}

/// What `seconds` seconds of orders selling at `rates` do to a pool with `reserves`.
///
/// `reserves` must both be positive. What came in is the rate times the time, rounded down: the
/// fraction of a unit that is not is never credited to the pool, so it stays in the contract.
pub fn trade(reserves: [u128; 2], rates: [u128; 2], seconds: u64) -> Trade {
    let [x, y] = reserves;
    if x == 0 || y == 0 {
        return Trade {
            reserves,
            paid: [0, 0],
        };
    }
    let came_in = rates
        .map(|rate| saturating_u128((U256::from(rate) * U256::from_u64(seconds)) >> RATE_BITS));
    // The most each reserve can end with: all it had and all that came in.
    let most = [x.saturating_add(came_in[0]), y.saturating_add(came_in[1])];
    let k = U256::widening_mul_u128(x, y);

    let x_after = match rates {
        [0, 0] => {
            return Trade {
                reserves,
                paid: [0, 0],
            };
        }
        // Only token 0 comes in: it all stays, and buys token 1.
        [_, 0] => most[0],
        // Only token 1: the pool keeps the reserve of token 0 that `k` allows it.
        [0, _] => ceil_div(k, most[1]),
        _ => match flows_in_balance(reserves, rates) {
            Flows::Both(u, v) => closed_form([x, y], rates, seconds, u, v),
            // One side's flow is worth less than 2^-188 of the other's. It is not worth pricing,
            // and is kept by the pool, so that rounding the other cannot make it a windfall.
            Flows::OnlyToken1 => {
                let x_after = ceil_div(k, most[1]).saturating_add(came_in[0]).min(most[0]);
                return Trade {
                    reserves: [x_after, most[1]],
                    paid: [most[0] - x_after, 0],
                };
            }
            Flows::OnlyToken0 => {
                let y_after = ceil_div(k, most[0]).saturating_add(came_in[1]).min(most[1]);
                return Trade {
                    reserves: [most[0], y_after],
                    paid: [0, most[1] - y_after],
                };
            }
        },
    };

    // The closed form prices the exact flow, while the pool credits what came in rounded down;
    // and it rounds. So bound the result: the pool cannot keep more of token 0 than it had and
    // took in, nor less than `k` needs beside all the token 1 it took in. Since
    // `most[0]·most[1] >= k`, both bounds hold at once, and `x·y` never shrinks.
    let x_after = x_after.min(most[0]).max(ceil_div(k, most[1]));
    let y_after = ceil_div(k, x_after);
    let mut paid = [most[0] - x_after, most[1] - y_after];
    // A side without orders is paid nothing: what rounding left it stays in the pool.
    for side in 0..2 {
        if rates[1 - side] == 0 {
            paid[side] = 0;
        }
    }
    Trade {
        reserves: [most[0] - paid[0], most[1] - paid[1]],
        paid,
    }
}

/// `e^-s`, for `s` in 64.64 fixed point, in 64.64. Within a few units in the last place.
pub fn exp_neg(s: u128) -> u128 {
    if s >= SATURATED {
        return 0;
    }
    // `s = n·ln 2 + r`, with `r` in `[0, ln 2)`, so `e^-s = 2^-n · e^-r`.
    let n = s / LN2;
    let r = s - n * LN2;

    // `e^-r` by its Taylor series, which alternates. The terms shrink by `r/k`, so twenty or so
    // reach zero.
    let (mut positive, mut negative) = (ONE, 0u128);
    let mut term = ONE;
    let mut k = 1u128;
    while term > 0 {
        term = ((term * r) >> 64) / k;
        if k.is_multiple_of(2) {
            positive += term;
        } else {
            negative += term;
        }
        k += 1;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`n` is below 93, as `s` is below 64"
    )]
    let n = n as u32;
    positive.saturating_sub(negative) >> n
}

/// The pool's state, for walking it forward: the second it is as of, its reserves, the rates of
/// the orders selling each token, what a unit of each side's rate has earned so far, its shares,
/// and what a share has been paid in fees so far, of each token, times 2^[`EARN_BITS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub time: u64,
    pub reserves: [u128; 2],
    pub rates: [u128; 2],
    pub earned: [U256; 2],
    pub shares: u128,
    pub fees_per_share: [U256; 2],
}

impl State {
    // Trade `seconds` seconds at the current rates, less a fee of `fee_bps`, credit each side what
    // it was paid, and pay the fee to the shares.
    fn trade(&mut self, seconds: u64, fee_bps: u32) {
        let priced = self.rates.map(|rate| {
            saturating_u128(U256::mul_div(
                U256::from(rate),
                U256::from_u32(BPS - fee_bps),
                U256::from_u32(BPS),
            ))
        });
        let filled = trade(self.reserves, priced, seconds);
        let sold =
            |rate: u128| saturating_u128((U256::from(rate) * U256::from_u64(seconds)) >> RATE_BITS);
        self.reserves = filled.reserves;
        if self.shares > 0 {
            let rates = self.rates.iter().zip(priced);
            for (paid, (&rate, priced)) in self.fees_per_share.iter_mut().zip(rates) {
                let fee = sold(rate).saturating_sub(sold(priced));
                let per_share = (U256::from(fee) << EARN_BITS) / U256::from(self.shares);
                *paid = paid.wrapping_add(per_share);
            }
        }
        // The orders selling token 0 earn token 1, and those selling token 1 earn token 0.
        for side in 0..2 {
            let rate = self.rates[side];
            if rate > 0 {
                let per_rate = (U256::from(filled.paid[1 - side]) << EARN_BITS) / U256::from(rate);
                self.earned[side] = self.earned[side].wrapping_add(per_rate);
            }
        }
    }
}

/// The boundaries a walk crosses: where orders end, and where their last earnings are recorded.
pub trait Boundaries {
    /// The rates of the orders that end at `boundary`, on each side.
    fn ending(&self, boundary: u64) -> [u128; 2];

    /// Record what a unit of each side's rate had earned at `boundary`, where some orders end.
    fn mark(&mut self, boundary: u64, earned: [U256; 2]);
}

/// Bring `state` forward to second `now`, taking a fee of `fee_bps` from every sliver sold.
///
/// Orders end only at boundaries, the multiples of `interval`. At each boundary where some do,
/// `boundaries` marks what a unit of rate had earned by then, which is what those orders' last
/// withdrawal reads, and the walk takes their rates away. Between boundaries where rates change,
/// one closed-form [`trade`] covers the stretch.
///
/// It visits every boundary up to the last one an order ends at, and none after: once no order is
/// left, the pool does not change, however long until `now`. So a walk is at most as long as the
/// longest order the pool allows, whatever the gap.
pub fn advance(
    state: &mut State,
    now: u64,
    interval: u64,
    fee_bps: u32,
    boundaries: &mut dyn Boundaries,
) {
    let mut from = state.time;
    let mut cursor = from;
    while from < now && state.rates != [0, 0] {
        let boundary = (cursor / interval)
            .saturating_add(1)
            .saturating_mul(interval);
        if boundary > now {
            state.trade(now - from, fee_bps);
            break;
        }
        let ends = boundaries.ending(boundary);
        if ends != [0, 0] {
            state.trade(boundary - from, fee_bps);
            from = boundary;
            boundaries.mark(boundary, state.earned);
            for (rate, ended) in state.rates.iter_mut().zip(ends) {
                *rate = rate.saturating_sub(ended);
            }
        }
        cursor = boundary;
    }
    state.time = state.time.max(now);
}

/// What `units` (of an order's rate, or of shares) earned between `from` and `to`, two readings of
/// a counter of what one unit has earned, times 2^[`EARN_BITS`].
pub fn earnings(units: u128, from: U256, to: U256) -> u128 {
    saturating_u128(
        U256::checked_mul_shr(U256::from(units), to.wrapping_sub(from), EARN_BITS)
            .unwrap_or(U256::MAX),
    )
}

// Whether both sides' flows are worth pricing, and if so `u` and `v`, scaled alike.
enum Flows {
    Both(U256, U256),
    OnlyToken0,
    OnlyToken1,
}

// `u = √(x·b)` and `v = √(y·a)`, both scaled by one power of two so the larger has `ROOT_BITS`
// bits: only their ratio matters.
fn flows_in_balance(reserves: [u128; 2], rates: [u128; 2]) -> Flows {
    let u_squared = U256::widening_mul_u128(reserves[0], rates[1]);
    let v_squared = U256::widening_mul_u128(reserves[1], rates[0]);
    // Scale both squares up by the same even power of two, to keep the roots' low bits.
    let room = u_squared.max(v_squared).leading_zeros() & !1;
    let u = (u_squared << room).integer_sqrt();
    let v = (v_squared << room).integer_sqrt();
    let excess = u.max(v).bit_len().saturating_sub(ROOT_BITS);
    let (u, v) = (u >> excess, v >> excess);
    match (u.is_zero(), v.is_zero()) {
        (false, false) => Flows::Both(u, v),
        (true, _) => Flows::OnlyToken0,
        (_, true) => Flows::OnlyToken1,
    }
}

// The reserve of token 0 after `seconds` seconds, by the closed form, rounded up:
//
//     x(t) = x₀ · v·(2u + D·(v - u)) / (u·(2v + D·(u - v))),      D = 1 - e^-s,
//
// the form in the module docs with `1 + E` written `2 - D`. When little trades, `D` is tiny and the
// change in `x` is nearly proportional to it, so `D` is kept to 64 significant bits however small
// it is, rather than to 64 bits after the point.
fn closed_form(reserves: [u128; 2], rates: [u128; 2], seconds: u64, u: U256, v: U256) -> u128 {
    let x = reserves[0];
    let d = one_minus_exp_neg(exponent(reserves, rates, seconds));
    // `2u + D·(v - u)` and `2v + D·(u - v)`, both times 2^`D_BITS`: `u` and `v` have at most
    // `ROOT_BITS` bits, so `2u·2^D_BITS` has at most 255, and `D·|v - u|·2^D_BITS` at most 254.
    // Neither goes negative, as `D` is at most 1.
    let spread = |from: U256, to: U256| -> U256 {
        let base = from << (D_BITS + 1);
        if to >= from {
            base + d * (to - from)
        } else {
            base - d * (from - to)
        }
    };
    let (numerator, denominator) = (spread(u, v), spread(v, u));
    // Down to 128 bits, so that the products with `v` and `u` fit; the smaller of the two keeps
    // at least 65, as their ratio is at most 2^63.
    let excess = numerator.max(denominator).bit_len().saturating_sub(128);
    let (numerator, denominator) = (numerator >> excess, denominator >> excess);
    saturating_u128(
        U256::checked_mul_div_rounding(
            U256::from(x),
            v * numerator,
            u * denominator,
            Rounding::Ceil,
        )
        .unwrap_or(U256::MAX),
    )
}

// A positive number `mantissa / 2^shift`.
#[derive(Clone, Copy)]
struct Float {
    mantissa: U256,
    shift: i64,
}

impl Float {
    // In 64.64, or `None` if 64 or more.
    fn to_fixed(self) -> Option<u128> {
        let shift = self.shift - 64;
        let fixed = if shift >= 0 {
            u32::try_from(shift)
                .ok()
                .and_then(|shift| self.mantissa.checked_shr(shift))
                .unwrap_or(U256::ZERO)
        } else {
            let shift = u32::try_from(-shift).ok()?;
            if self.mantissa.leading_zeros() <= shift {
                return None;
            }
            self.mantissa << shift
        };
        u128::try_from(fixed)
            .ok()
            .filter(|&fixed| fixed < SATURATED)
    }
}

// `s = 2t·√(a·b/(x·y))`, where `a` and `b` are the rates in units a second.
fn exponent(reserves: [u128; 2], rates: [u128; 2], seconds: u64) -> Float {
    let (rates_root, rates_scale) = scaled_root(U256::widening_mul_u128(rates[0], rates[1]));
    let (pool_root, pool_scale) = scaled_root(U256::widening_mul_u128(reserves[0], reserves[1]));
    // `s = t · rates_root · 2^(1 - RATE_BITS + pool_scale - rates_scale) / pool_root`. Shift the
    // product to the top before dividing, so the quotient keeps at least 126 bits.
    let product = U256::from_u64(seconds) * rates_root;
    let lift = product.leading_zeros().saturating_sub(1);
    Float {
        mantissa: (product << lift) / pool_root,
        shift: i64::from(lift) + i64::from(RATE_BITS) - 1 + i64::from(rates_scale)
            - i64::from(pool_scale),
    }
}

// `D = 1 - e^-s`, times 2^`D_BITS`. Below `s = 1/4` it is `s · (1 - e^-s)/s`, the second factor by its
// own series, so that `D` keeps its significant bits however small `s` is.
fn one_minus_exp_neg(s: Float) -> U256 {
    const QUARTER: u128 = ONE >> 2;
    let Some(fixed) = s.to_fixed() else {
        return U256::ONE << D_BITS;
    };
    if fixed >= QUARTER {
        return U256::from(ONE - exp_neg(fixed)) << (D_BITS - 64);
    }
    // `(1 - e^-s)/s = 1 - s/2 + s²/6 - s³/24 + ...`, in 64.64: the terms shrink by `s/(k + 1)`.
    let (mut positive, mut negative) = (ONE, 0u128);
    let mut term = ONE;
    let mut k = 2u128;
    while term > 0 {
        term = ((term * fixed) >> 64) / k;
        if k.is_multiple_of(2) {
            negative += term;
        } else {
            positive += term;
        }
        k += 1;
    }
    let ratio = U256::from(positive.saturating_sub(negative));
    // `D · 2^D_BITS = s · (ratio / 2^64) · 2^D_BITS = top · ratio · 2^(dropped - shift + D_BITS - 64)`,
    // with `top` the mantissa's leading 128 bits, so that its product with `ratio` fits.
    let dropped = s.mantissa.bit_len().saturating_sub(128);
    let product = (s.mantissa >> dropped) * ratio;
    let lift = i64::from(dropped) - s.shift + i64::from(D_BITS - 64);
    let shifted = if lift >= 0 {
        u32::try_from(lift)
            .ok()
            .and_then(|lift| product.checked_shl(lift))
    } else {
        u32::try_from(-lift)
            .ok()
            .and_then(|shift| product.checked_shr(shift))
    };
    // Past 256 bits either way: a shift right that far leaves nothing, and one left cannot happen
    // below `s = 1/4`.
    shifted.unwrap_or(if lift >= 0 {
        U256::ONE << D_BITS
    } else {
        U256::ZERO
    })
}

// `√n · 2^scale`, and `scale`: `n` is shifted up by twice `scale` first, so the root keeps all the
// bits it can.
fn scaled_root(n: U256) -> (U256, u32) {
    if n.is_zero() {
        return (n, 0);
    }
    let scale = n.leading_zeros() / 2;
    ((n << (2 * scale)).integer_sqrt(), scale)
}

// `n / d`, rounded up and saturated to a `u128`. `d` is positive.
fn ceil_div(n: U256, d: u128) -> u128 {
    saturating_u128(n.ceil_div(U256::from(d)))
}

// `n` as a `u128`, or `u128::MAX` if it does not fit.
fn saturating_u128(n: U256) -> u128 {
    u128::try_from(n).unwrap_or(u128::MAX)
}
