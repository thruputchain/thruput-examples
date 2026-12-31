//! Which houses a line reaches, and what each pays: a Moulin mechanism over a tree.
//!
//! A plan is a tree of segments. Each runs from the source, or from the end of an earlier
//! segment, and has a cost. A house may sit at the end of a segment and bid: the most it will pay
//! to be connected.
//!
//! **Prices.** Given which houses are connected, each segment's cost is split equally among the
//! connected houses beyond it (the one at its own end included), each part rounded up. A house's
//! price is the sum of its parts of every segment between it and the source. Unrounded, this is
//! the Shapley value of the tree's cost.
//!
//! Connecting one more house never raises a price: every segment it shares is split one more way,
//! and `ceil(c / (n + 1)) <= ceil(c / n)`. That property, cross-monotonicity, is what the rest
//! rests on.
//!
//! **The mechanism.** Start with every house that bid. Price them, and drop every house whose bid
//! is below its price. Price the rest again, and so on, until nobody is dropped. Prices only rise
//! as houses leave, so a house dropped in one order would be dropped in any: the result is the
//! largest set of houses that can all pay their prices together.
//!
//! By Moulin's theorem (1999), with cross-monotonic prices:
//!
//! - **No house pays more than it bid**, and a house left off pays nothing.
//! - **Bidding what a connection is worth is best**, whatever anyone else bids. No group of houses
//!   can bid otherwise together so that each of them does at least as well and one better.
//! - **The builder is paid at least what it builds costs.** Rounding each part up adds less than
//!   one unit per connected house per segment.
//!
//! It does not build everything worth building. No mechanism can be truthful, pay its builder
//! exactly, and always build the most valuable network (Moulin and Shenker, 2001). This one gives
//! up the last: three houses worth 70, 20 and 20 cannot pay for a 100 segment at 34 each, so it
//! is not built, though together they value it at 110.

use crate::Segment;
use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most segments a plan can have.
///
/// It bounds what settling costs: at most one round per house, and each round prices every
/// segment. It also keeps an [`Outcome`] within the chain's 1 KiB limit on a returned value: a full
/// one encodes in at most 656 bytes.
pub const MAX_SEGMENTS: u32 = 64;

/// Which houses a line reaches, and what each pays.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// What the house at the end of each segment pays, one entry a segment: `None` for a house
    /// left off, and for a segment without a house or whose house did not bid.
    pub prices: VecM<Option<u64>, MAX_SEGMENTS>,
    /// What the segments built cost: each segment some connected house is beyond.
    pub cost: u128,
    /// What the connected houses pay in all: at least `cost`, and less than one unit more per
    /// connected house per segment.
    pub revenue: u128,
}

/// Run the mechanism on `plan`, where `bids[i]` is the bid of the house at the end of segment `i`.
///
/// `plan` must be valid, as [`Trunk::extend`](crate::Trunk::extend) keeps it: each segment
/// continues an earlier one, and the costs add up to at most `u64::MAX`.
pub fn connect(plan: &[Segment], bids: &[Option<u64>]) -> Outcome {
    let mut connected: Vec<bool> = bids.iter().map(Option::is_some).collect();
    // A guest's allocator frees nothing until the call ends, and a full plan can take a round per
    // house, so every round prices into this one buffer.
    let mut round_prices = vec![0; plan.len()];
    loop {
        fill_prices(plan, &connected, &mut round_prices);
        let mut dropped = false;
        for ((on, bid), &price) in connected.iter_mut().zip(bids).zip(&round_prices) {
            if *on && bid.is_some_and(|bid| bid < price) {
                *on = false;
                dropped = true;
            }
        }
        if !dropped {
            return build_outcome(plan, &connected, &round_prices);
        }
    }
}

/// What a house at the end of each segment pays if exactly the houses marked in `connected` are
/// connected. An entry means something only where `connected` is set.
///
/// `plan` must be valid, as for [`connect`].
pub fn prices(plan: &[Segment], connected: &[bool]) -> Vec<u64> {
    let mut filled = vec![0; plan.len()];
    fill_prices(plan, connected, &mut filled);
    filled
}

// `prices`, written into a buffer of one entry a segment.
fn fill_prices(plan: &[Segment], connected: &[bool], prices: &mut [u64]) {
    // How many connected houses are beyond each segment. Walk from the end of the plan, so that
    // each segment's count is complete before it is added to the segment it continues. On the
    // stack, so that a round allocates nothing.
    let mut beyond = [0_u32; MAX_SEGMENTS as usize];
    for (houses, &on) in beyond.iter_mut().zip(connected) {
        *houses = u32::from(on);
    }
    for (i, segment) in plan.iter().enumerate().rev() {
        if let Some(from) = segment.from {
            beyond[index(from)] += beyond[i];
        }
    }

    // Then walk from the source: a segment's price is the price where it starts, plus its part.
    // A segment nobody is beyond is priced as if one house were.
    for (i, (segment, &houses)) in plan.iter().zip(&beyond).enumerate() {
        let start = segment.from.map_or(0, |from| prices[index(from)]);
        let part = segment.cost.div_ceil(u64::from(houses.max(1)));
        // At most the sum of the costs from the source to here, which fits: the plan's do.
        prices[i] = start + part;
    }
}

// The outcome once nobody is dropped: the connected houses' prices, the cost of every segment one
// of them is beyond, and what they pay in all.
fn build_outcome(plan: &[Segment], connected: &[bool], prices: &[u64]) -> Outcome {
    // A segment is built if a connected house is at its end, or it leads to one that is built.
    let mut built = connected.to_vec();
    for (i, segment) in plan.iter().enumerate().rev() {
        if let (true, Some(from)) = (built[i], segment.from) {
            built[index(from)] = true;
        }
    }
    let cost = plan
        .iter()
        .zip(&built)
        .filter_map(|(segment, &on)| on.then_some(u128::from(segment.cost)))
        .sum();
    let connected_prices: Vec<Option<u64>> = connected
        .iter()
        .zip(prices)
        .map(|(&on, &price)| on.then_some(price))
        .collect();
    let revenue = connected_prices
        .iter()
        .flatten()
        .map(|&price| u128::from(price))
        .sum();
    Outcome {
        prices: VecM(connected_prices),
        cost,
        revenue,
    }
}

// A segment's position in the plan, as a slice index.
pub(crate) fn index(segment: u32) -> usize {
    // A `u32` fits a `usize` on every target the contract builds for, RV32 included.
    segment as usize
}
