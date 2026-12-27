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

// The least whole conviction at or above the formula, exactly, on small random treasuries.
#[test]
fn the_threshold_rounds_up_once() {
    in_frame(|| {
        // The formula is 1.99997 here: rounding up twice would need 3, which a stake of 3 never
        // reaches.
        assert_eq!(threshold(80_649, 81_649, 3, BPS, 1), Some(2));

        let mut rng = Rng(0x0bad_cafe);
        for _ in 0..5_000 {
            let funds = 1 + i128::from(rng.below(1 << 20));
            let amount = 1 + i128::from(rng.below(u64::try_from(funds).unwrap()));
            let supply = 1 + i128::from(rng.below(1 << 16));
            let max_share_bps = 1 + u32::try_from(rng.below(u64::from(BPS))).unwrap();
            let min_support_bps = 1 + u32::try_from(rng.below(u64::from(BPS))).unwrap();
            let Some(ours) = threshold(amount, funds, supply, max_share_bps, min_support_bps)
            else {
                continue;
            };
            // `m · S · reach² ≤ needed · BPS · gap²`, and not for one less. All below 2^100.
            let reach = u128::try_from(funds).unwrap() * u128::from(max_share_bps);
            let gap = reach - u128::try_from(amount).unwrap() * u128::from(BPS);
            let wanted =
                u128::try_from(supply).unwrap() * u128::from(min_support_bps) * reach * reach;
            let given =
                |needed: i128| u128::try_from(needed).unwrap() * u128::from(BPS) * gap * gap;
            assert!(
                given(ours) >= wanted && given(ours - 1) < wanted,
                "{amount} of {funds}"
            );
        }
    });
}

// Within a part in 10^12 of the formula, on random treasuries of every size; more asked, or less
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
                ours as f64 <= formula * (1.0 + 1e-12) + 1.0,
                "{ours} > {formula}"
            );

            let more = threshold(amount + 1, funds, supply, max_share_bps, min_support_bps);
            assert!(more.is_none_or(|more| more >= ours));
            let poorer = threshold(amount, funds - 1, supply, max_share_bps, min_support_bps);
            assert!(poorer.is_none_or(|poorer| poorer >= ours));
        }
    });
}
