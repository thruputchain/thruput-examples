//! How a forecast scores, and what it is paid: Lambert et al.'s weighted-score wagering mechanism
//! with the quadratic score. A client computes the same off the chain with `software-arithmetic`.

use alloc::vec::Vec;
use thruput_sdk::mul_div_u128;

/// What a forecast's chances add up to: they are in basis points.
pub const PRECISION: u32 = 10_000;

/// The most outcomes a question can have.
pub const MAX_OUTCOMES: u32 = 8;

// [`PRECISION`] as a `u128`, as the formulas below write it.
const P: u128 = PRECISION as u128;

/// The best score: a forecast that gave the outcome that happened all of its chance.
pub const BEST_SCORE: u128 = 2 * P * P;

/// Whether `chances` is a forecast over `outcomes` outcomes: a chance for each, summing to
/// [`PRECISION`].
pub fn is_valid(chances: &[u32], outcomes: u32) -> bool {
    let total: u64 = chances.iter().map(|&chance| u64::from(chance)).sum();
    chances.len() == outcomes as usize && total == u64::from(PRECISION)
}

/// The sum of the squares of a forecast's chances.
pub fn sum_of_squares(chances: &[u32]) -> u128 {
    chances
        .iter()
        .map(|&chance| u128::from(chance) * u128::from(chance))
        .sum()
}

/// What a forecast scores if `outcome` happens: `2·P·p[outcome] + P² − Σ p[k]²`, the Brier score
/// turned so that more is better, from 0 to [`BEST_SCORE`]. A forecaster expects the most from
/// forecasting what they believe.
pub fn score(chances: &[u32], outcome: usize) -> u128 {
    2 * P * u128::from(chances[outcome]) + P * P - sum_of_squares(chances)
}

/// What the payouts need to know about the forecasts revealed: sums that a reveal only adds to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sums {
    /// What the revealed forecasts wagered: `Σ m`.
    pub wagers: u128,
    /// For each outcome, the revealed chances of it, weighted by wager: `Σ m·p[outcome]`.
    pub chances: [u128; MAX_OUTCOMES as usize],
    /// The revealed forecasts' sums of squares, weighted by wager: `Σ m·Σ p[k]²`.
    pub squares: u128,
    /// What the forecasts never revealed wagered. The revealed ones share it.
    pub forfeited: u128,
}

impl Sums {
    /// Add a revealed forecast of `chances`, wagering `wager`, as a client does off the chain. The
    /// contract keeps the same sums in storage.
    pub fn add(&mut self, wager: u128, chances: &[u32]) {
        self.wagers += wager;
        for (sum, &chance) in self.chances.iter_mut().zip(chances) {
            *sum += wager * u128::from(chance);
        }
        self.squares += wager * sum_of_squares(chances);
    }

    /// The revealed forecasts' scores if `outcome` happens, weighted by wager: `Σ m·score`.
    /// [`score`] is linear in a forecast's chance of `outcome` and its sum of squares, so the sums
    /// give it without reading any forecast.
    pub fn total_score(&self, outcome: usize) -> u128 {
        2 * P * self.chances[outcome] + P * P * self.wagers - self.squares
    }

    /// The crowd's forecast over `outcomes` outcomes: the revealed chances, averaged by wager and
    /// rounded down. `None` until a forecast is revealed.
    pub fn crowd(&self, outcomes: u32) -> Option<Vec<u32>> {
        if self.wagers == 0 {
            return None;
        }
        let chances = self.chances[..outcomes as usize]
            .iter()
            .map(|&sum| (sum / self.wagers) as u32)
            .collect();
        Some(chances)
    }
}

/// What a revealed forecast of `chances` is paid if `outcome` happens, with `sums` including it:
/// `wager·(1 + F/M) + wager·(score − crowd)/BEST_SCORE` rounded down, `crowd` being the scores
/// averaged by wager, `M` the wagers revealed and `F` those forfeited. The payouts add up to `M + F`,
/// less under a unit each.
pub fn payout(wager: u128, chances: &[u32], outcome: usize, sums: &Sums) -> u128 {
    let numerator = BEST_SCORE * (sums.wagers + sums.forfeited)
        + sums.wagers * score(chances, outcome)
        - sums.total_score(outcome);
    mul_div_u128(wager, numerator, BEST_SCORE * sums.wagers)
}
