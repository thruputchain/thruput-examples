//! Dividing one listener's fee among the artists they played.
//!
//! An artist's exact share of a fee is `fee * plays / total`, which is rarely a whole number.
//! Rounding each share down on its own leaves up to one unit per artist unpaid, and rounding each
//! up pays out more than the fee. [`share`] rounds the *running total* instead: the artists are
//! taken in order, and each is paid the rounded-down share of everything up to and including it,
//! less the rounded-down share of everything before it.
//!
//! ```text
//! fee 10, three artists played once each:
//!   first:  floor(10·1/3) − floor(10·0/3) = 3 − 0 = 3
//!   second: floor(10·2/3) − floor(10·1/3) = 6 − 3 = 3
//!   third:  floor(10·3/3) − floor(10·2/3) = 10 − 6 = 4
//! ```
//!
//! The parts telescope: whatever the counts, they add up to `floor(fee · total / total)`, the whole
//! fee, and each is within one unit of its exact share.

/// The part of `fee` paid to an artist whose plays run from `before` to `after` in a ledger of
/// `total` plays, where `before ≤ after ≤ total` and `total > 0`.
///
/// The parts for consecutive ranges `0..a₁, a₁..a₂, …, aₙ₋₁..total` add up to exactly `fee`.
pub fn share(fee: u64, before: u32, after: u32, total: u32) -> u64 {
    debug_assert!(before <= after && after <= total && total > 0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "at most `fee`, since `plays ≤ total`"
    )]
    let paid_through =
        |plays: u32| (u128::from(fee) * u128::from(plays) / u128::from(total)) as u64;
    paid_through(after) - paid_through(before)
}
