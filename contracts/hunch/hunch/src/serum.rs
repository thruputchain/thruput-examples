//! Bayesian Truth Serum, in integers.
//!
//! Every respondent gives an answer, and a prediction of how the panel will answer: a share for
//! each option, in basis points. Drazen Prelec's truth serum (Science, 2004) then scores each
//! respondent on two things:
//!
//! - **Information:** `log(x̄ₐ / ȳₐ)` for their answer `a`, where `x̄ₖ` is the share of the panel
//!   that answered `k`, and `ȳₖ` the geometric mean of the shares predicted for `k`. An answer
//!   more common than the panel expected scores above zero: it is *surprisingly common*.
//! - **Prediction:** `Σₖ x̄ₖ · log(yₖ / x̄ₖ)`, which is zero for a perfect prediction and below
//!   zero otherwise.
//!
//! When the panel is large and its members share a common prior, answering honestly is each
//! member's best reply to the others answering honestly. The answer whose respondents score the
//! most information is the panel's *surprisingly popular* answer. Prelec, Seung and McCoy
//! (Nature, 2017) show it is often right where the majority is wrong.
//!
//! # In integers
//!
//! The logarithms are base 2 and in fixed point ([`log2`]). Both scores average over the panel,
//! so this module works with `n` times a score: with whole-number logarithms, that is a whole
//! number. Two facts follow, and the tests check both:
//!
//! - **The scores sum to exactly zero.** Respondents' gains are other respondents' losses, so a
//!   pot of bonds can pay them all ([`Totals::scaled_score`]).
//! - **Nobody loses more than a fixed bound**, `log2(n) + log2(BASIS)` bits, because every
//!   prediction gives each option at least one basis point ([`Totals::scaled_bound`]). A bond
//!   staked against that bound is never overdrawn ([`stake`]).

use crate::log2::log2;

/// Predictions are in basis points: a share for each option, from 1 to `BASIS - 1`, summing to
/// `BASIS`. One basis point is the least anyone can give an option, which bounds how much a
/// prediction can miss by.
pub const BASIS: u32 = 10_000;

/// The most options a question can offer.
pub const MAX_OPTIONS: u32 = 8;

/// [`MAX_OPTIONS`], as an array length.
pub const OPTIONS: usize = MAX_OPTIONS as usize;

/// Whether `prediction` is a prediction for a question with `options` options, and `answer` one
/// of them.
pub fn is_valid(options: usize, answer: u32, prediction: &[u32]) -> bool {
    (answer as usize) < options
        && prediction.len() == options
        && prediction.iter().all(|&p| p >= 1)
        && prediction.iter().map(|&p| u64::from(p)).sum::<u64>() == u64::from(BASIS)
}

/// How surprised a prediction of `p` basis points would be to see that option chosen:
/// `-log2(p / BASIS)`, from zero up to `log2(BASIS)`, about 13.3 bits.
pub fn surprisal(p: u32) -> i128 {
    log2(BASIS) - log2(p)
}

/// What a panel's reveals add up to, for a question with `options` options.
///
/// Each reveal adds one to the count of its answer, and its prediction's [`surprisal`] for each
/// option to that option's sum. Both are sums, so any number of reveals can add to them at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Totals {
    pub options: usize,
    pub counts: [i128; OPTIONS],
    pub surprisal: [i128; OPTIONS],
}

impl Totals {
    /// No reveals yet.
    pub fn new(options: usize) -> Self {
        assert!(options <= OPTIONS);
        Self {
            options,
            counts: [0; OPTIONS],
            surprisal: [0; OPTIONS],
        }
    }

    /// Add one respondent's reveal, as the contract's tallies do.
    pub fn add(&mut self, answer: u32, prediction: &[u32]) {
        self.counts[answer as usize] += 1;
        for (sum, &p) in self.surprisal.iter_mut().zip(prediction) {
            *sum += surprisal(p);
        }
    }

    /// How many revealed: `n`.
    pub fn respondents(&self) -> i128 {
        self.counts[..self.options].iter().sum()
    }

    // `ℓₖ = log2(x̄ₖ) = log2(cₖ) - log2(n)`, for an option somebody chose. Zero if nobody did:
    // every term it appears in is multiplied by that option's count, zero.
    fn log_share(&self, n: i128, k: usize) -> i128 {
        match self.counts[k] {
            0 => 0,
            c => log2(c as u32) - log2(n as u32),
        }
    }

    /// `n` times the truth serum score, in units of 2^-32 bits, of a respondent who answered
    /// `answer` and predicted `prediction`. They must be among those counted.
    ///
    /// With `sₖ` the respondent's surprisal for option `k`, `Tₖ` the panel's, and `ℓₖ = log2(x̄ₖ)`:
    ///
    /// ```text
    /// n · information = n·ℓₐ + Tₐ             (since -n·log2(ȳₐ) = Tₐ)
    /// n · prediction  = -Σₖ cₖ · (sₖ + ℓₖ)
    /// ```
    ///
    /// Summed over the panel, each option's `cₖ · (n·ℓₖ + Tₖ)` appears once with each sign: the
    /// information terms of the `cₖ` who answered `k`, and everyone's prediction terms for `k`,
    /// whose surprisals add up to `Tₖ`. So the scores sum to exactly zero.
    pub fn scaled_score(&self, answer: u32, prediction: &[u32]) -> i128 {
        let n = self.respondents();
        let a = answer as usize;
        assert!(self.counts[a] > 0, "the respondent must be counted");
        let information = n * self.log_share(n, a) + self.surprisal[a];
        let miss: i128 = (0..self.options)
            .map(|k| self.counts[k] * (surprisal(prediction[k]) + self.log_share(n, k)))
            .sum();
        information - miss
    }

    /// `n · D`, where `D = log2(n) + log2(BASIS)`: no respondent's [`scaled_score`] is below
    /// `-n · D`.
    ///
    /// The information score is at least `log2(1/n)`, since the respondent's own answer has a
    /// share of at least `1/n`, and their surprisal at it is at least zero. The prediction score
    /// is at least `-log2(BASIS)`, since no option's surprisal is above that, and the panel's
    /// shares, each at most one, have logarithms at most zero. The bound uses only that
    /// [`log2`] of one is zero and that it never decreases, so it holds of the fixed-point scores
    /// exactly.
    ///
    /// [`scaled_score`]: Totals::scaled_score
    pub fn scaled_bound(&self) -> i128 {
        let n = self.respondents();
        n * (log2(n as u32) + log2(BASIS))
    }

    /// The panel's surprisingly popular answer: the one whose respondents score the most
    /// information, `log2(x̄ₖ / ȳₖ)`. `None` if nobody revealed, or if two answers tie for it.
    pub fn surprisingly_popular(&self) -> Option<u32> {
        let n = self.respondents();
        let mut best: Option<(i128, u32)> = None;
        let mut tied = false;
        for k in 0..self.options {
            if self.counts[k] == 0 {
                continue;
            }
            let information = n * self.log_share(n, k) + self.surprisal[k];
            match best {
                Some((top, _)) if information < top => {}
                Some((top, _)) if information == top => tied = true,
                _ => {
                    best = Some((information, k as u32));
                    tied = false;
                }
            }
        }
        best.filter(|_| !tied).map(|(_, k)| k)
    }
}

/// What a respondent's score is worth, for a `bond` staked on it: `bond · score / D`, rounded
/// down. From `-bond`, at the [bound](Totals::scaled_bound), to under `bond`, since no score is
/// above `log2(BASIS)` bits.
///
/// Rounding down means the stakes sum to zero or a little less, never more: a pot holding every
/// respondent's bond pays every stake. `bond` must be under 2^80, and the panel at most 2^8, so
/// that the product fits.
pub fn stake(bond: i128, totals: &Totals, answer: u32, prediction: &[u32]) -> i128 {
    let score = totals.scaled_score(answer, prediction);
    let bound = totals.scaled_bound();
    (bond * score).div_euclid(bound)
}
