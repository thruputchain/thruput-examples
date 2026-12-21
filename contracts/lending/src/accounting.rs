//! Integer accounting shared by quotes and settlement. All amounts are token atoms.
use thruput_sdk::*;

pub const YEAR: u128 = 365 * 86400;
pub const ONE: u128 = 1_000_000_000_000;
const SCALE: u128 = ONE * ONE;
const BASE_RATE_BPS: u128 = 200;
const UTILIZATION_SLOPE_BPS: u128 = 1800;
const LIQUIDATION_BONUS_PERCENT: u128 = 5;

#[contract_exception]
pub enum Error {
    InvalidConfiguration = 1,
    AlreadyInitialized = 2,
    InvalidAmount = 3,
    Overflow = 4,
    InvalidPrice = 5,
    InsufficientCollateral = 6,
    NotLiquidatable = 7,
    Slippage = 8,
    InsufficientCash = 9,
    CollateralConflict = 10,
    InvalidAsset = 11,
    OppositePosition = 12,
    NoAssets = 13,
    InsufficientReceipts = 14,
}

pub fn mul_div_floor(a: u128, b: u128, denominator: u128) -> u128 {
    checked_mul_div_u128(a, b, denominator).or_throw(Error::Overflow)
}

pub fn mul_div_ceil(a: u128, b: u128, denominator: u128) -> u128 {
    U256::checked_mul_div_rounding(
        U256::from(a),
        U256::from(b),
        U256::from(denominator),
        Rounding::Ceil,
    )
    .and_then(|n| u128::try_from(n).ok())
    .or_throw(Error::Overflow)
}

/// Debt units start at `ONE` per atom. Round up for a payoff and down
/// for the pool, so the sum of payoffs always covers the book value.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Index {
    pub value: u128,
    pub seconds: u64,
}

impl Index {
    pub fn debt(self, units: u128) -> u128 {
        mul_div_ceil(units, self.value, SCALE)
    }

    pub fn book(self, units: u128) -> u128 {
        mul_div_floor(units, self.value, SCALE)
    }

    pub fn borrow(self, amount: u128) -> u128 {
        mul_div_ceil(amount, SCALE, self.value)
    }

    /// A capped payment, with a separate full-close path to clear fractional dust.
    pub fn repay(self, units: u128, limit: u128) -> (u128, u128) {
        let due = self.debt(units);
        if limit >= due {
            (due, units)
        } else {
            (limit, mul_div_floor(limit, SCALE, self.value))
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
        let interest = mul_div_floor(self.value, rate * u128::from(elapsed), YEAR * 10_000);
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
    BASE_RATE_BPS + mul_div_floor(UTILIZATION_SLOPE_BPS, debt, assets)
}

/// Keep the exact ratio. Rounding a price before multiplying would lose precision.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharePrice {
    pub assets: u128,
    pub shares: u128,
}

impl SharePrice {
    pub fn new(assets: u128, shares: u128) -> Self {
        if shares == 0 {
            Self {
                assets: 1,
                shares: ONE,
            }
        } else {
            Self { assets, shares }
        }
    }

    pub fn mint(self, amount: u128) -> u128 {
        mul_div_floor(amount, self.shares, self.assets)
    }

    pub fn claim(self, shares: u128) -> u128 {
        mul_div_floor(shares, self.assets, self.shares)
    }

    /// Value fractional atoms before rounding down to the monetary unit.
    pub(crate) fn value(self, shares: u128, price: u128) -> u128 {
        U256::checked_mul_div(
            U256::from(shares),
            U256::from(self.assets) * U256::from(price),
            U256::from(self.shares),
        )
        .and_then(|n| u128::try_from(n).ok())
        .or_throw(Error::Overflow)
    }

    pub(crate) fn liquidation(self, collateral_price: u128, debt_price: u128) -> Exchange {
        ensure(self.assets > 0, Error::NoAssets);
        // Each price is a u64 oracle quote. Both products fit in 256 bits.
        Exchange {
            collateral: U256::from(self.assets) * U256::from(collateral_price * 100),
            payment: U256::from(self.shares)
                * U256::from(debt_price * (100 + LIQUIDATION_BONUS_PERCENT)),
        }
    }
}

/// Debt atoms per collateral share, including the liquidator's bonus.
pub(crate) struct Exchange {
    collateral: U256,
    payment: U256,
}

impl Exchange {
    pub fn cost(&self, shares: u128) -> u128 {
        U256::checked_mul_div_rounding(
            U256::from(shares),
            self.collateral,
            self.payment,
            Rounding::Ceil,
        )
        .and_then(|n| u128::try_from(n).ok())
        .or_throw(Error::Overflow)
    }

    pub fn seize(&self, paid: u128, available: u128) -> u128 {
        let shares = U256::checked_mul_div(U256::from(paid), self.payment, self.collateral)
            .or_throw(Error::Overflow);
        u128::try_from(shares.min(U256::from(available))).or_throw(Error::Overflow)
    }
}
