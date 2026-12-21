//! Uniform price discovery and the cash flows for one order.
use thruput_sdk::{Rounding, checked_mul_div_rounding_i128, contract_type};

pub const PAR: u32 = 100;
/// Quantities indexed by limit. The end cells stay zero for the suffix scan.
pub type Book = [i128; PAR as usize + 1];

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Yes = 1,
    No = 2,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub side: Side,
    pub available: i128,
    pub requested: i128,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clearing {
    pub pairs: i128,
    pub yes_price: Option<u32>,
    pub boundary: Option<Boundary>,
}

/// Convert the funded books to cumulative demand in place.
pub fn clear(yes: &mut Book, no: &mut Book) -> Clearing {
    let ticks = 1..PAR as usize;
    for i in ticks.clone().rev() {
        // Every unit has at least one atom in escrow.
        yes[i] = yes[i].checked_add(yes[i + 1]).unwrap();
        no[i] = no[i].checked_add(no[i + 1]).unwrap();
    }
    let mut result = Clearing {
        pairs: 0,
        yes_price: None,
        boundary: None,
    };
    for p in ticks.clone() {
        result.pairs = result.pairs.max(yes[p].min(no[PAR as usize - p]));
    }
    let q = result.pairs;
    if q == 0 {
        return result;
    }

    // All better bids must fit. The feasible prices form a single interval.
    let mut feasible = ticks.filter(|&p| {
        let n = PAR as usize - p;
        yes[p + 1] <= q && q <= yes[p] && no[n + 1] <= q && q <= no[n]
    });
    let low = feasible.next().unwrap();
    let high = feasible.next_back().unwrap_or(low);
    let p = (low + high).div_ceil(2);
    result.yes_price = Some(p as u32);

    // The smaller side sets volume, so at most one side needs rationing.
    for (side, book, tick) in [(Side::Yes, yes, p), (Side::No, no, PAR as usize - p)] {
        let better = book[tick + 1];
        assert!(better <= q && q <= book[tick]);
        if book[tick] > q {
            result.boundary = Some(Boundary {
                side,
                available: q - better,
                requested: book[tick] - better,
            });
        }
    }
    result
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// Multiply the order quantity by this ratio to get the exact fill.
    pub numerator: i128,
    pub denominator: i128,
    pub refund: i128,
    pub win: i128,
    pub void: i128,
}

impl Clearing {
    /// The order must be from the funded book that produced this clearing.
    pub fn settle(&self, side: Side, limit: u32, quantity: i128) -> Settlement {
        let escrow = quantity.checked_mul(limit.into()).unwrap();
        let unfilled = Settlement {
            numerator: 0,
            denominator: 1,
            refund: escrow,
            win: 0,
            void: 0,
        };
        let Some(yes) = self.yes_price else {
            return unfilled;
        };
        let price = match side {
            Side::Yes => yes,
            Side::No => PAR - yes,
        };
        if limit < price {
            return unfilled;
        }
        let Some(level) = self.boundary.filter(|b| b.side == side && limit == price) else {
            return Settlement {
                numerator: 1,
                denominator: 1,
                refund: quantity * i128::from(limit - price),
                win: quantity * i128::from(PAR),
                void: quantity * i128::from(PAR / 2),
            };
        };
        if level.available == 0 {
            return unfilled;
        }
        // Floor the final return, not the fill. Even a fraction of a raw unit counts.
        let net = |rate: u32| {
            let delta = i128::from(rate) - i128::from(price);
            // PAR * available fits in escrow. The SDK widens the next product.
            checked_mul_div_rounding_i128(
                quantity,
                delta * level.available,
                level.requested,
                Rounding::Floor,
            )
            .unwrap()
        };
        let loss = net(0);
        Settlement {
            numerator: level.available,
            denominator: level.requested,
            refund: escrow + loss,
            win: net(PAR) - loss,
            void: net(PAR / 2) - loss,
        }
    }
}
