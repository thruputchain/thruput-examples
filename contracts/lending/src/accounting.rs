//! Integer accounting shared by quotes and settlement. All amounts are token atoms.
use thruput_sdk::*;

pub const YEAR: u128 = 365 * 86400;
pub const ONE: u128 = 1_000_000_000_000;
const SCALE: u128 = ONE * ONE;
const BASE_RATE_BPS: u128 = 200;
const UTILIZATION_SLOPE_BPS: u128 = 1800;

#[contract_exception]
pub enum Error {
    InvalidConfiguration = 1,
    AlreadyInitialized = 2,
    InvalidAmount = 3,
    Overflow = 4,
    InvalidPrice = 5,
    InsufficientCollateral = 6,
    Healthy = 7,
    Slippage = 8,
    InsufficientCash = 9,
    Repricing = 10,
    InvalidCollateral = 11,
}

pub fn down(a: u128, b: u128, d: u128) -> u128 {
    checked_mul_div_u128(a, b, d).or_throw(Error::Overflow)
}

pub fn up(a: u128, b: u128, d: u128) -> u128 {
    U256::checked_mul_div_rounding(U256::from(a), U256::from(b), U256::from(d), Rounding::Ceil)
        .and_then(|n| u128::try_from(n).ok())
        .or_throw(Error::Overflow)
}

/// Debt shares start at ONE per atom. Price them up for a payoff and down
/// for the pool, so the sum of payoffs always covers the book value.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Index {
    pub value: u128,
    pub seconds: u64,
}

impl Index {
    pub fn debt(self, units: u128) -> u128 {
        up(units, self.value, SCALE)
    }
    pub fn book(self, units: u128) -> u128 {
        down(units, self.value, SCALE)
    }
    pub fn borrow(self, amount: u128) -> u128 {
        up(amount, SCALE, self.value)
    }

    /// A capped payment, with a separate full-close path to clear fractional dust.
    pub fn repay(self, units: u128, limit: u128) -> (u128, u128) {
        let due = self.debt(units);
        if limit >= due {
            (due, units)
        } else {
            (limit, down(limit, SCALE, self.value))
        }
    }

    /// The balances at the previous checkpoint's end were held for the entire
    /// idle interval. No transaction in the current block changes that interval.
    pub fn accrue(self, now: u64, cash: u128, units: u128) -> Self {
        let elapsed = now.checked_sub(self.seconds).or_throw(Error::Overflow);
        if units == 0 {
            return Self {
                value: self.value,
                seconds: now,
            };
        }
        if elapsed == 0 {
            return self;
        }
        let debt = self.book(units);
        let rate = rate_bps(cash, debt);
        let interest = down(self.value, rate * u128::from(elapsed), YEAR * 10_000);
        Self {
            value: self.value.checked_add(interest).or_throw(Error::Overflow),
            seconds: now,
        }
    }
}

/// 2% base plus 18% times utilization. Suppliers own all interest.
pub fn rate_bps(cash: u128, debt: u128) -> u128 {
    if debt == 0 {
        return BASE_RATE_BPS;
    }
    let assets = cash.checked_add(debt).or_throw(Error::Overflow);
    BASE_RATE_BPS + down(UTILIZATION_SLOPE_BPS, debt, assets)
}
