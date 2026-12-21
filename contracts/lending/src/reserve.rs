//! Cash, loans and the opening share price of one asset.
use crate::accounting::{Error, Index, ONE, SharePrice, rate_bps};
use crate::oracle;
use thruput_sdk::storage::*;
use thruput_sdk::*;

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReserveView {
    pub cash: u128,
    pub debt: u128,
    pub units: u128,
    pub shares: u128,
    pub locked_shares: u128,
    pub price: SharePrice,
    pub index: Index,
    pub rate_bps: u128,
    pub losses: u128,
}

#[contract_type]
struct Opening {
    pub block: u64,
    pub index: Index,
    pub price: SharePrice,
    pub locked_shares: u128,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pricing {
    Use = 0,
    WriteOff = 1,
}

#[derive(Storage)]
pub(crate) struct Reserve {
    cash: CapacityConstraint,
    shares: Balance,
    units: Balance,
    losses: Balance,
    opening: Value<Opening>,
    pricing: Value<(u64, Pricing)>,
}

pub(crate) fn positive_delta(amount: u128) -> i128 {
    ensure(amount > 0, Error::InvalidAmount);
    i128::try_from(amount).or_throw(Error::Overflow)
}

fn height() -> u64 {
    get_block_height().as_blocks() as u64
}

impl Reserve {
    fn terms(&self, cash: u128, units: u128, supplied: u128) -> Opening {
        let previous = self.opening.try_get().none_if_missing();
        let now = oracle::now();
        let (index, mut locked_shares) = match previous {
            Some(opening) if opening.block == height() => return opening,
            Some(opening) => (
                opening.index.accrue(now, cash, units),
                opening.locked_shares,
            ),
            None => (
                Index {
                    value: ONE,
                    seconds: now,
                },
                0,
            ),
        };
        let assets = cash
            .checked_add(index.book(units))
            .or_throw(Error::Overflow);
        // Final redemptions may round down independently. Keep their remainder
        // out of the next supplier's claim.
        if supplied == 0 {
            locked_shares = assets.checked_mul(ONE).or_throw(Error::Overflow);
        }
        let shares = supplied
            .checked_add(locked_shares)
            .or_throw(Error::Overflow);
        Opening {
            block: height(),
            index,
            price: SharePrice::new(assets, shares),
            locked_shares,
        }
    }

    pub fn view(&self) -> ReserveView {
        let cash = self.cash.get_remaining_capacity() as u128;
        let units = self.units.get() as u128;
        let supplied = self.shares.get() as u128;
        let opening = self.terms(cash, units, supplied);
        let debt = opening.index.book(units);
        ReserveView {
            cash,
            debt,
            units,
            shares: supplied
                .checked_add(opening.locked_shares)
                .or_throw(Error::Overflow),
            locked_shares: opening.locked_shares,
            price: opening.price,
            index: opening.index,
            rate_bps: rate_bps(cash, debt),
            losses: self.losses.get() as u128,
        }
    }

    // Equal writes merge. Later calls in this transaction reuse the opening
    // ratio even if an earlier call burned every share.
    fn checkpoint(&mut self) -> Opening {
        let opening = self.terms(
            self.cash.get_remaining_capacity() as u128,
            self.units.get() as u128,
            self.shares.get() as u128,
        );
        self.opening.set(&opening);
        opening
    }

    // Across transactions, unlike modes conflict at commit. Within a
    // transaction, check our own pending write here.
    pub fn mark(&mut self, mode: Pricing) {
        let block = height();
        if let Some((at, previous)) = self.pricing.try_get().none_if_missing() {
            ensure(at != block || previous == mode, Error::Repricing);
        }
        self.pricing.set(&(block, mode));
    }

    pub fn supply(&mut self, amount: u128, min_shares: u128) -> u128 {
        self.mark(Pricing::Use);
        let price = self.checkpoint().price;
        ensure(price.assets > 0, Error::NoAssets);
        let shares = price.mint(amount);
        ensure(shares >= min_shares, Error::Slippage);
        self.shares.increase(positive_delta(shares));
        self.cash.consume_capacity(-positive_delta(amount));
        shares
    }

    fn spend(&mut self, amount: u128) {
        let delta = positive_delta(amount);
        ensure(
            delta <= self.cash.get_remaining_capacity(),
            Error::InsufficientCash,
        );
        self.cash.consume_capacity(delta);
    }

    pub fn redeem(&mut self, shares: u128, min_amount: u128) -> u128 {
        self.mark(Pricing::Use);
        let amount = self.checkpoint().price.claim(shares);
        ensure(amount >= min_amount, Error::Slippage);
        self.shares.decrease(positive_delta(shares));
        self.spend(amount);
        amount
    }

    pub fn borrow(&mut self, amount: u128) -> u128 {
        let units = self.checkpoint().index.borrow(amount);
        self.spend(amount);
        self.units.increase(positive_delta(units));
        units
    }

    pub fn repay(&mut self, units: &mut u128, maximum: u128) -> u128 {
        let (paid, burned) = self.checkpoint().index.repay(*units, maximum);
        self.units.decrease(positive_delta(burned));
        *units -= burned;
        self.cash.consume_capacity(-positive_delta(paid));
        paid
    }

    pub fn discard_worthless(&mut self, shares: u128) {
        let state = self.view();
        // A fractional claim that rounds down to zero still has value.
        ensure(
            state.price.assets == 0 && state.units == 0,
            Error::NotLiquidatable,
        );
        self.mark(Pricing::Use);
        self.checkpoint();
        self.shares.decrease(positive_delta(shares));
    }

    pub fn write_off(&mut self, units: u128) -> u128 {
        self.mark(Pricing::WriteOff);
        let loss = self.checkpoint().index.book(units);
        self.units.decrease(positive_delta(units));
        self.losses
            .increase(i128::try_from(loss).or_throw(Error::Overflow));
        loss
    }
}
