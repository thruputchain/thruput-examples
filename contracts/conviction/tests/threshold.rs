//! The threshold against the formula it stands for.

mod common;

use common::{Rng, in_frame};
use conviction::threshold::{BPS, threshold};

// `m · S · (β / (β − r/R))²`, in floating point.
fn ideal(amount: i128, funds: i128, supply: i128, max_share_bps: u32, min_support_bps: u32) -> f64 {
    let beta = f64::from(max_share_bps) / f64::from(BPS);
    let share = amount as f64 / funds as f64;
    f64::from(min_support_bps) / f64::from(BPS) * supply as f64 * (beta / (beta - share)).powi(2)
}

// A small request needs `m · S`, half of the most one may ask four times that, and the most or
// more can never pass.
#[test]
fn the_threshold_rises_with_the_share_asked() {
    in_frame(|| {
        let at = |amount| threshold(amount, 1_000_000, 10_000, 2_000, 1_000);
        assert_eq!(at(1), Some(1_001));
        assert_eq!(at(100_000), Some(4_000));
        assert_eq!(at(150_000), Some(16_000));
        assert_eq!(at(199_999), Some(40_000_000_000_000));
        assert_eq!(at(200_000), None);
        assert_eq!(at(1_000_000), None);
        // An empty treasury pays nothing.
        assert_eq!(threshold(1, 0, 10_000, 2_000, 1_000), None);
    });
}

// Rounded up, and within a part in 10^9 of the formula, on random treasuries; more asked, or less
// in the treasury, never needs less.
#[test]
fn the_threshold_follows_the_formula() {
    in_frame(|| {
        let mut rng = Rng(0x1234_5678);
        for _ in 0..2_000 {
            let funds = 1 + i128::from(rng.next_u64()) * i128::from(rng.below(1 << 30));
            let supply = 1 + i128::from(rng.next_u64()) * i128::from(rng.below(1 << 14));
            let max_share_bps = 1 + u32::try_from(rng.below(u64::from(BPS))).unwrap();
            let min_support_bps = 1 + u32::try_from(rng.below(u64::from(BPS))).unwrap();
            let amount = 1 + funds * i128::from(rng.below(1 << 20)) / (1 << 20);
            let ours = threshold(amount, funds, supply, max_share_bps, min_support_bps);
            let formula = ideal(amount, funds, supply, max_share_bps, min_support_bps);
            let Some(ours) = ours else {
                assert!(
                    amount * i128::from(BPS) >= funds * i128::from(max_share_bps) || formula > 1e37,
                    "{amount} of {funds}: {formula}"
                );
                continue;
            };
            assert!(ours as f64 >= formula * (1.0 - 1e-12), "{ours} < {formula}");
            assert!(
                ours as f64 <= formula * (1.0 + 1e-9) + 3.0,
                "{ours} > {formula}"
            );

            let more = threshold(amount + 1, funds, supply, max_share_bps, min_support_bps);
            assert!(more.is_none_or(|more| more >= ours));
            let poorer = threshold(amount, funds - 1, supply, max_share_bps, min_support_bps);
            assert!(poorer.is_none_or(|poorer| poorer >= ours));
        }
    });
}
