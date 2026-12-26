//! Who wins a package auction, by an exact solve over every set of lots, and what each winner
//! pays, by VCG. The README's "How it works" explains both.

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most lots an auction sells. A solve's table holds `2^lots` entries of 16 bytes.
pub const MAX_LOTS: u32 = 10;

/// The largest value a bid or reserve may have, so that sums of ten cannot overflow an `i128`.
pub const MAX_VALUE: i128 = 1 << 96;

/// A bid on a bundle of lots: bit `j` of `bundle` is lot `j`.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bid {
    pub bundle: u32,
    pub value: i128,
}

/// A winning bid, and its price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Award {
    /// The bid's index in the bids solved for.
    pub bid_index: usize,
    pub price: i128,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Solution {
    /// The winning bids, in the order of the lowest lot each bundle holds.
    pub awards: Vec<Award>,
    /// The sum of the winning bids, plus the reserves of the lots left unsold.
    pub welfare: i128,
}

/// The largest welfare any packing of `bids` reaches, leaving out bid `skip` if there is one.
/// Afterwards `table[set]` is the best welfare for the lots in `set`.
pub fn best_welfare(
    bids: &[Bid],
    reserves: &[i128],
    skip: Option<usize>,
    table: &mut [i128],
) -> i128 {
    let sets = 1usize << reserves.len();
    table[0] = 0;
    for set in 1..sets {
        // A bid in `set` that holds the set's lowest lot has it as its own lowest lot.
        let low = set.isolate_lowest_one();
        let mut top = reserves[low.trailing_zeros() as usize] + table[set ^ low];
        for (k, bid) in bids.iter().enumerate() {
            let bundle = bid.bundle as usize;
            if bundle & low != 0 && bundle & !set == 0 && Some(k) != skip {
                top = top.max(bid.value + table[set ^ bundle]);
            }
        }
        table[set] = top;
    }
    table[sets - 1]
}

/// The bids a best packing sells to, read back from a `table` that [`best_welfare`] filled with
/// no bid left out. On a tie it sells rather than keeps, and takes the lowest index.
fn winners(bids: &[Bid], table: &[i128]) -> Vec<usize> {
    let mut set = table.len() - 1;
    let mut won = Vec::new();
    while set != 0 {
        let low = set.isolate_lowest_one();
        let sold_to = bids.iter().position(|bid| {
            let bundle = bid.bundle as usize;
            bundle & low != 0 && bundle & !set == 0 && bid.value + table[set ^ bundle] == table[set]
        });
        match sold_to {
            Some(k) => {
                won.push(k);
                set ^= bids[k].bundle as usize;
            }
            None => set ^= low,
        }
    }
    won
}

/// Who wins, and the VCG price each pays: one solve, and one more for each winner, without it.
///
/// Each bid names 1 to `reserves.len()` lots and is worth 1 to [`MAX_VALUE`], and each reserve is
/// 0 to [`MAX_VALUE`]: the contract checks both before it solves.
pub fn solve(bids: &[Bid], reserves: &[i128]) -> Solution {
    let mut table = vec![0; 1 << reserves.len()];
    let welfare = best_welfare(bids, reserves, None, &mut table);
    let awards = winners(bids, &table)
        .into_iter()
        .map(|k| {
            let others_now = welfare - bids[k].value;
            let others_without = best_welfare(bids, reserves, Some(k), &mut table);
            Award {
                bid_index: k,
                price: others_without - others_now,
            }
        })
        .collect();
    Solution { awards, welfare }
}
