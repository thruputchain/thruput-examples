//! How the givers split a pot together: the Independent Markets mechanism of Freeman, Pennock,
//! Peters and Wortman Vaughan (*Truthful aggregation of budget proposals*, 2021), exactly, with
//! each unit of weight a voter.
//!
//! Each giver names a [`Split`] of the pot in whole percents. A recipient's **demand** at a level
//! `x` is the weight of the givers who ask for more than `x` percent for it. At a **rate** `r`, in
//! percent per unit of weight, a recipient's share is the least `x` with `x ≥ r · demand(x)`: it
//! rises while enough givers want it higher. [`solve`] raises the rate from zero until the shares
//! add up to [`PERCENT`].
//!
//! So a share either rests at a whole level, where the demand above it is too small to raise it at
//! that rate, or lies between two levels at `r` times its demand. The shares between levels split
//! what the whole levels leave, in proportion to their demand: see [`Shares`].
//!
//! [`solve`] multiplies and compares but never divides, so it gives the same answer on the chain
//! and off it, outside any call frame.

use thruput_sdk::U256;

/// What a split adds up to: a split is in whole percents.
pub const PERCENT: u32 = 100;

/// The fewest recipients a pot may have.
pub const MIN_RECIPIENTS: usize = 2;

/// The most recipients a pot may have.
pub const MAX_RECIPIENTS: usize = 8;

/// How a giver would split the pot: one whole percent for each recipient, adding up to
/// [`PERCENT`].
pub type Split = heapless::Vec<u32, MAX_RECIPIENTS>;

/// Whether `split` gives each of `recipients` a share, and adds up to [`PERCENT`].
pub fn is_valid(split: &Split, recipients: usize) -> bool {
    split.len() == recipients
        && split
            .iter()
            .try_fold(0u32, |sum, &percent| sum.checked_add(percent))
            == Some(PERCENT)
}

/// One recipient's share of the pot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slice {
    /// Exactly this many percent.
    Level(u32),
    /// A part of [`Shares::spare`] in proportion to this demand: the weight of the givers who ask
    /// for more for the recipient than it gets.
    Rising(u128),
}

/// The split the givers make together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shares {
    /// Each recipient's share, in the order [`solve`] was given them.
    pub slices: heapless::Vec<Slice, MAX_RECIPIENTS>,
    /// The percents the whole levels leave, which the rising slices split in proportion to their
    /// demand.
    pub spare: u32,
    /// The demand of the rising slices, added up: a rising slice with demand `d` gets
    /// `spare · d / rising_demand` percent. Zero only when nobody gave anything.
    pub rising_demand: U256,
}

/// Split the pot among up to [`MAX_RECIPIENTS`]. `backing[j]` is recipient `j`'s demand at zero:
/// the weight of the givers who give it anything. `count(j, x)` is the weight of the givers who
/// give recipient `j` exactly `x` percent.
///
/// `solve` asks for each recipient's counts in increasing `x`, and only up to the level the
/// recipient reaches, so it asks for at most [`PERCENT`] counts in all, however many gave.
pub fn solve(backing: &[u128], mut count: impl FnMut(u32, u32) -> u128) -> Shares {
    let mut tracks: heapless::Vec<Track, MAX_RECIPIENTS> = (0..)
        .zip(backing)
        .map(|(recipient, &demand)| Track {
            recipient,
            level: 0,
            rising: false,
            demand,
        })
        .collect();
    loop {
        let (whole, rising_demand) = sums(&tracks);
        // The track that changes first as the rate rises, and the rate it changes at.
        let first = tracks
            .iter_mut()
            .filter_map(|track| Some((track.next_change()?, track)))
            .reduce(|first, other| {
                if other.0.is_below(first.0) {
                    other
                } else {
                    first
                }
            });
        let Some((rate, track)) = first else {
            // Every share rests for good: nobody gave anything.
            break;
        };
        // Between changes the shares add up to `whole + rate · rising_demand`, so if that reaches
        // the whole pot by this change, the rate that fills it exactly is on this stretch.
        if rate.fills(whole, rising_demand) {
            break;
        }
        track.advance(&mut count);
    }

    let (whole, rising_demand) = sums(&tracks);
    Shares {
        slices: tracks
            .iter()
            .map(|track| {
                if track.rising {
                    Slice::Rising(track.demand)
                } else {
                    Slice::Level(track.level)
                }
            })
            .collect(),
        spare: PERCENT - whole,
        rising_demand,
    }
}

// A rate of `num / den` percent per unit of weight.
#[derive(Clone, Copy)]
struct Rate {
    num: u32,
    den: u128,
}

impl Rate {
    fn is_below(self, other: Rate) -> bool {
        U256::widening_mul_u128(u128::from(self.num), other.den)
            < U256::widening_mul_u128(u128::from(other.num), self.den)
    }

    // Whether `whole` percent at rest, and `rising` demand at this rate, make up the whole pot:
    // `whole + num / den · rising ≥ PERCENT`, multiplied through by `den`.
    fn fills(self, whole: u32, rising: U256) -> bool {
        U256::widening_mul_u128(u128::from(whole), self.den) + rising * U256::from_u32(self.num)
            >= U256::widening_mul_u128(u128::from(PERCENT), self.den)
    }
}

// One recipient's share as the rate rises: resting at `level`, or rising from it toward the next.
#[derive(Clone, Copy)]
struct Track {
    recipient: u32,
    level: u32,
    rising: bool,
    // The recipient's demand at `level`.
    demand: u128,
}

impl Track {
    // The rate at which the share next changes: where a resting share starts to rise, at
    // `level / demand`, or a rising one reaches the next level, at `(level + 1) / demand`. None
    // once nobody asks for more: the share rests there for good.
    fn next_change(&self) -> Option<Rate> {
        if self.demand == 0 {
            return None;
        }
        let num = if self.rising {
            self.level + 1
        } else {
            self.level
        };
        Some(Rate {
            num,
            den: self.demand,
        })
    }

    // Make the change: a resting share starts to rise, and a rising one comes to rest at the next
    // level, where the givers who asked for exactly that level stop asking for more.
    fn advance(&mut self, count: &mut impl FnMut(u32, u32) -> u128) {
        if self.rising {
            self.level += 1;
            self.demand -= count(self.recipient, self.level);
        }
        self.rising = !self.rising;
    }
}

// The percents the resting shares hold, and the demand of the rising ones.
fn sums(tracks: &[Track]) -> (u32, U256) {
    tracks
        .iter()
        .fold((0, U256::ZERO), |(whole, rising), track| {
            if track.rising {
                (whole, rising + U256::from(track.demand))
            } else {
                (whole + track.level, rising)
            }
        })
}
