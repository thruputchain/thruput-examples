//! A market that splits goods fairly, cleared by proportional response. Pure, and usable off
//! chain.
//!
//! Each buyer has a budget, in a money that is good for nothing else, and a value for each good:
//! for all of it. Values are linear: half a good is worth half its value. At the market's
//! equilibrium every good has a price, every buyer spends their whole budget on the goods that
//! give them the most value for their price, and every good with a buyer is sold exactly. This
//! is a Fisher market. Its equilibrium is the textbook fair split (Varian, 1974):
//!
//! - **Envy-free.** No buyer would rather have another's goods, scaled to their own budget: with
//!   equal budgets, no buyer would rather have another's. Anyone could have afforded anyone
//!   else's goods, and chose their own.
//! - **Proportional.** A buyer with a tenth of the budget gets at least a tenth of the value of
//!   everything, by their own values. A pro-rata split gives exactly that, so nobody does worse.
//! - **Efficient.** No other split gives somebody more without giving somebody less.
//!
//! [`Market::clear`] finds it by *proportional response* (Wu and Zhang, 2007; Zhang, 2011): each
//! round, each buyer splits their budget across the goods in proportion to the value each gave
//! them the round before. A good's price is what is bid on it, and each bidder gets the part of
//! it their bid is of its price. The rounds converge to the equilibrium. It is approximate after
//! any finite number of rounds, so the market measures its own result: see
//! [`Market::worst_envy_ppm`] and [`Market::worst_share_ppm`].
//!
//! All the arithmetic is in integers. A fraction of a good is in parts of [`ONE`]. Every
//! division rounds down, and a buyer's bids always sum to their budget exactly.

use thruput_sdk::{checked_mul_div_u128, mul_div_u128};

/// A whole good, as a fraction: 10¹⁸.
pub const ONE: u64 = 1_000_000_000_000_000_000;

/// Parts per million: the unit of the fairness measures.
pub const PPM: u64 = 1_000_000;

/// The most buyers a market holds.
pub const MAX_BUYERS: usize = 32;

/// The most goods a market holds.
pub const MAX_GOODS: usize = 8;

/// The most rounds [`Market::clear`] runs. It stops sooner if a round changes no bid.
pub const ROUNDS: u32 = 1_000;

// Bids on one share of budget: a buyer with `s` shares bids `s * SHARE` in all, so a bid is
// exact to a part in 10¹⁹ of a share.
const SHARE: u128 = 1 << 64;

/// A buyer's value for each good: the whole of it. Only the ratios matter.
pub type Values = [u32; MAX_GOODS];

/// A market with up to [`MAX_BUYERS`] buyers and [`MAX_GOODS`] goods.
pub struct Market {
    goods: usize,
    buyers: usize,
    shares: [u32; MAX_BUYERS],
    values: [Values; MAX_BUYERS],
    // What each buyer bids on each good. A row sums to the buyer's budget.
    bids: [[u128; MAX_GOODS]; MAX_BUYERS],
}

impl Market {
    /// A market for `goods` goods, from 1 to [`MAX_GOODS`], with no buyers yet.
    pub fn new(goods: usize) -> Self {
        assert!((1..=MAX_GOODS).contains(&goods), "1 to {MAX_GOODS} goods");
        Self {
            goods,
            buyers: 0,
            shares: [0; MAX_BUYERS],
            values: [[0; MAX_GOODS]; MAX_BUYERS],
            bids: [[0; MAX_GOODS]; MAX_BUYERS],
        }
    }

    /// Add a buyer with a budget of `shares`, at least one, and `values` for the goods, of which
    /// at least one is not zero. Values past the market's goods are ignored. Returns the buyer's
    /// index.
    ///
    /// The buyer's first bids are in proportion to their values.
    pub fn add(&mut self, shares: u32, values: &Values) -> usize {
        assert!(self.buyers < MAX_BUYERS, "at most {MAX_BUYERS} buyers");
        assert!(shares > 0, "a budget");
        let mut weights = [0u128; MAX_GOODS];
        for (weight, value) in weights.iter_mut().zip(&values[..self.goods]) {
            *weight = u128::from(*value);
        }
        assert!(weights.iter().any(|w| *w > 0), "a value");

        let buyer = self.buyers;
        self.buyers += 1;
        self.shares[buyer] = shares;
        self.values[buyer] = *values;
        split(self.budget(buyer), &weights, &mut self.bids[buyer]);
        buyer
    }

    /// How many buyers the market has.
    pub fn buyers(&self) -> usize {
        self.buyers
    }

    /// Run rounds of proportional response, up to [`ROUNDS`], until one changes no bid. Returns
    /// how many ran.
    pub fn clear(&mut self) -> u32 {
        for round in 1..=ROUNDS {
            if !self.respond() {
                return round;
            }
        }
        ROUNDS
    }

    /// Good `good`'s price: what is bid on it, in shares of budget times 2⁶⁴. Zero if no buyer
    /// values it.
    pub fn price(&self, good: usize) -> u128 {
        self.bids[..self.buyers].iter().map(|row| row[good]).sum()
    }

    /// The fraction of good `good` that buyer `buyer` gets, in parts of [`ONE`]: their bid's part
    /// of its price. The fractions of a good sum to at most [`ONE`], and to nothing if no buyer
    /// values it.
    pub fn fraction(&self, buyer: usize, good: usize) -> u64 {
        portion(self.bids[buyer][good], self.price(good))
    }

    /// The worst envy in the market, in parts per million: how much more one buyer values
    /// another's goods, scaled to their own budget, than their own goods. Zero at the
    /// equilibrium, where nobody envies anybody. Saturates at `u64::MAX`.
    pub fn worst_envy_ppm(&self) -> u64 {
        let fractions = self.fractions();
        let mut worst = 0;
        for buyer in 0..self.buyers {
            let own = self.value_of(buyer, &fractions[buyer]);
            for (other, theirs) in fractions[..self.buyers].iter().enumerate() {
                if other == buyer {
                    continue;
                }
                // The other buyer's goods, as worth to this one, scaled from the other's budget to
                // this one's.
                let theirs = mul_div_u128(
                    self.value_of(buyer, theirs),
                    u128::from(self.shares[buyer]),
                    u128::from(self.shares[other]),
                );
                if theirs > own {
                    let envy = checked_mul_div_u128(theirs - own, u128::from(PPM), own)
                        .map_or(u64::MAX, |envy| u64::try_from(envy).unwrap_or(u64::MAX));
                    worst = worst.max(envy);
                }
            }
        }
        worst
    }

    /// The smallest share any buyer gets of what is due to them, in parts per million: their
    /// value for their goods, over their part of their value for every good. A pro-rata split
    /// gives everybody exactly [`PPM`]; at the equilibrium, nobody gets less.
    pub fn worst_share_ppm(&self) -> u64 {
        let fractions = self.fractions();
        let total_shares: u128 = self.shares[..self.buyers]
            .iter()
            .map(|s| u128::from(*s))
            .sum();
        let mut worst = u64::MAX;
        for (buyer, own) in fractions[..self.buyers].iter().enumerate() {
            // The buyer's value for every good, in parts of ONE.
            let everything: u128 = self.values[buyer][..self.goods]
                .iter()
                .map(|v| u128::from(*v) * u128::from(ONE))
                .sum();
            let due = everything * u128::from(self.shares[buyer]);
            let share = mul_div_u128(
                self.value_of(buyer, own),
                u128::from(PPM) * total_shares,
                due,
            );
            worst = worst.min(u64::try_from(share).unwrap_or(u64::MAX));
        }
        worst
    }

    fn budget(&self, buyer: usize) -> u128 {
        u128::from(self.shares[buyer]) * SHARE
    }

    // Every good's price, as `price` gives it.
    fn prices(&self) -> [u128; MAX_GOODS] {
        let mut prices = [0u128; MAX_GOODS];
        for (good, price) in prices[..self.goods].iter_mut().enumerate() {
            *price = self.price(good);
        }
        prices
    }

    // One round. Every buyer reads the same prices, those of the bids the round starts with.
    // Returns whether any bid changed.
    fn respond(&mut self) -> bool {
        let prices = self.prices();
        let mut moved = false;
        for buyer in 0..self.buyers {
            // The value each good gave the buyer this round, in parts of ONE.
            let mut weights = [0u128; MAX_GOODS];
            for good in 0..self.goods {
                let portion = portion(self.bids[buyer][good], prices[good]);
                weights[good] = u128::from(self.values[buyer][good]) * u128::from(portion);
            }
            let mut bids = [0u128; MAX_GOODS];
            split(self.budget(buyer), &weights, &mut bids);
            moved |= bids != self.bids[buyer];
            self.bids[buyer] = bids;
        }
        moved
    }

    fn fractions(&self) -> [[u64; MAX_GOODS]; MAX_BUYERS] {
        let prices = self.prices();
        let mut fractions = [[0u64; MAX_GOODS]; MAX_BUYERS];
        for (bids, row) in self.bids[..self.buyers].iter().zip(&mut fractions) {
            for ((bid, price), fraction) in bids.iter().zip(&prices).zip(row.iter_mut()) {
                *fraction = portion(*bid, *price);
            }
        }
        fractions
    }

    // What `fractions` of the goods are worth to `buyer`, in parts of ONE.
    fn value_of(&self, buyer: usize, fractions: &[u64; MAX_GOODS]) -> u128 {
        (0..self.goods)
            .map(|good| u128::from(self.values[buyer][good]) * u128::from(fractions[good]))
            .sum()
    }
}

// The part of a good that `bid` buys at `price`, in parts of ONE.
fn portion(bid: u128, price: u128) -> u64 {
    if bid == 0 {
        return 0;
    }
    // At most ONE, since a bid is at most its good's price.
    mul_div_u128(bid, u128::from(ONE), price) as u64
}

// Split `budget` in proportion to `weights`, of which at least one is not zero. Each part rounds
// down, and what that leaves goes to the first largest weight, so the parts sum to `budget`.
//
// A budget is under 2⁹⁶ and a weight under 2⁹², so neither the sum nor the products overflow.
fn split(budget: u128, weights: &[u128; MAX_GOODS], parts: &mut [u128; MAX_GOODS]) {
    let total: u128 = weights.iter().sum();
    let mut largest = 0;
    let mut given = 0;
    for (good, (weight, part)) in weights.iter().zip(parts.iter_mut()).enumerate() {
        *part = if *weight == 0 {
            0
        } else {
            mul_div_u128(budget, *weight, total)
        };
        given += *part;
        if *weight > weights[largest] {
            largest = good;
        }
    }
    parts[largest] += budget - given;
}
