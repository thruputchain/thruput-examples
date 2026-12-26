//! The scoring rule and the payouts, off the chain: what makes the pool worth entering honestly,
//! and why forecasts are sealed.

mod common;

use brier::score::*;
use common::{Rng, in_frame};

// A forecast's wager and chances.
type Forecast = (u128, Vec<u32>);

fn sums_of(entries: &[Forecast], forfeited: u128) -> Sums {
    let mut sums = Sums {
        forfeited,
        ..Sums::default()
    };
    for (wager, chances) in entries {
        sums.add(*wager, chances);
    }
    sums
}

// What a forecaster who believes `belief` expects entry `mine` to be paid among `others`, times
// `PRECISION`, so that it stays whole.
fn expected_payout(belief: &[u32], mine: &Forecast, others: &[Forecast]) -> u128 {
    let mut sums = sums_of(others, 0);
    sums.add(mine.0, &mine.1);
    (0..belief.len())
        .map(|outcome| u128::from(belief[outcome]) * payout(mine.0, &mine.1, outcome, &sums))
        .sum()
}

// Between one and five forecasts, each wagering from `least` to twice that.
fn random_forecasts(rng: &mut Rng, outcomes: u32, least: u64) -> Vec<Forecast> {
    let count = 1 + rng.below(5);
    (0..count)
        .map(|_| {
            let wager = u128::from(least + rng.below(least));
            (wager, rng.chances(outcomes))
        })
        .collect()
}

#[test]
fn every_score_is_between_nothing_and_the_best() {
    assert_eq!(score(&[10_000, 0], 0), BEST_SCORE);
    assert_eq!(score(&[10_000, 0], 1), 0);
    // An even forecast scores three quarters of the best either way.
    assert_eq!(score(&[5_000, 5_000], 0), BEST_SCORE * 3 / 4);

    let mut rng = Rng(0x5eed_0001);
    for _ in 0..1_000 {
        let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
        let chances = rng.chances(outcomes);
        assert!(is_valid(&chances, outcomes));
        for outcome in 0..outcomes as usize {
            assert!(score(&chances, outcome) <= BEST_SCORE);
        }
    }
}

#[test]
fn the_sums_give_every_score() {
    let mut rng = Rng(0x5eed_0002);
    for _ in 0..300 {
        let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
        let entries = random_forecasts(&mut rng, outcomes, 1);
        let sums = sums_of(&entries, 0);
        for outcome in 0..outcomes as usize {
            let one_by_one: u128 = entries
                .iter()
                .map(|(wager, chances)| wager * score(chances, outcome))
                .sum();
            assert_eq!(sums.total_score(outcome), one_by_one);
        }
    }
}

// The pool's reason to exist: whatever the others forecast, a forecaster expects to be paid the
// most by forecasting what they believe.
#[test]
fn the_truth_is_the_best_bet() {
    in_frame(|| {
        let mut rng = Rng(0x5eed_0003);
        for _ in 0..200 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let belief = rng.chances(outcomes);
            // Wagers large enough that rounding is far below what a lie costs.
            let others = random_forecasts(&mut rng, outcomes, 1 << 50);
            let wager = (1 << 50) + u128::from(rng.below(1 << 50));
            let honest = expected_payout(&belief, &(wager, belief.clone()), &others);

            // Random forecasts, and the truth with a little chance moved between two outcomes.
            let mut lies: Vec<Vec<u32>> = (0..20).map(|_| rng.chances(outcomes)).collect();
            for _ in 0..20 {
                let mut lie = belief.clone();
                let from = rng.below(u64::from(outcomes)) as usize;
                let to = rng.below(u64::from(outcomes)) as usize;
                let moved = (1 + rng.below(100) as u32).min(lie[from]);
                lie[from] -= moved;
                lie[to] += moved;
                lies.push(lie);
            }
            for lie in lies.into_iter().filter(|lie| *lie != belief) {
                let lying = expected_payout(&belief, &(wager, lie.clone()), &others);
                assert!(
                    lying < honest,
                    "believing {belief:?}, forecasting {lie:?} expects {lying}, the truth {honest}"
                );
            }
        }
    });
}

// Payouts round down, so with tiny wagers a forecast can aim at the rounding: believing 50-50,
// the truth expects half a unit, and copying the other's certainty a whole one. No lie wins more.
#[test]
fn rounding_is_all_a_lie_can_win() {
    in_frame(|| {
        let belief = [5_000, 5_000];
        let other = [(1, vec![0, 10_000])];
        let honest = expected_payout(&belief, &(1, belief.to_vec()), &other);
        let copying = expected_payout(&belief, &(1, vec![0, 10_000]), &other);
        assert_eq!(
            (honest, copying),
            (u128::from(PRECISION) / 2, u128::from(PRECISION))
        );

        // A lie can win back what rounding cost the truth, under a unit, and nothing beyond it.
        let mut rng = Rng(0x5eed_0008);
        for _ in 0..300 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let belief = rng.chances(outcomes);
            let least = 1 + rng.below(20);
            let others = random_forecasts(&mut rng, outcomes, least);
            let wager = 1 + u128::from(rng.below(20));
            let honest = expected_payout(&belief, &(wager, belief.clone()), &others);
            for _ in 0..20 {
                let lie = rng.chances(outcomes);
                let lying = expected_payout(&belief, &(wager, lie), &others);
                assert!(lying < honest + u128::from(PRECISION));
            }
        }
    });
}

// One forecaster under two names gets what one name gets: splitting a wager neither gains nor
// loses, but for rounding.
#[test]
fn splitting_a_wager_changes_nothing() {
    in_frame(|| {
        let mut rng = Rng(0x5eed_0004);
        for _ in 0..300 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let others = random_forecasts(&mut rng, outcomes, 1);
            let chances = rng.chances(outcomes);
            let first = 1 + u128::from(rng.below(1 << 50));
            let second = 1 + u128::from(rng.below(1 << 50));

            let mut whole = others.clone();
            whole.push((first + second, chances.clone()));
            let whole_sums = sums_of(&whole, 0);
            let mut split = others.clone();
            split.push((first, chances.clone()));
            split.push((second, chances.clone()));
            let split_sums = sums_of(&split, 0);

            for outcome in 0..outcomes as usize {
                let as_one = payout(first + second, &chances, outcome, &whole_sums);
                let as_two = payout(first, &chances, outcome, &split_sums)
                    + payout(second, &chances, outcome, &split_sums);
                assert!(
                    as_one.abs_diff(as_two) <= 1,
                    "{as_one} as one, {as_two} as two"
                );
            }
        }
    });
}

// Whatever happens, the payouts add up to what the pool took in, wagers revealed and forfeited,
// less under a unit an entry for rounding.
#[test]
fn the_pool_pays_out_what_it_took_in() {
    in_frame(|| {
        let mut rng = Rng(0x5eed_0005);
        for _ in 0..300 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let entries = random_forecasts(&mut rng, outcomes, 1);
            let forfeited = u128::from(rng.below(1 << 60));
            let sums = sums_of(&entries, forfeited);
            for outcome in 0..outcomes as usize {
                let paid: u128 = entries
                    .iter()
                    .map(|(wager, chances)| payout(*wager, chances, outcome, &sums))
                    .sum();
                let taken = sums.wagers + forfeited;
                assert!(paid <= taken && taken - paid < entries.len() as u128);
            }
        }
    });
}

// When everyone forecasts alike, nobody beat anybody: each gets back their wager, and their share
// of what was forfeited.
#[test]
fn agreement_returns_every_wager() {
    in_frame(|| {
        let chances = vec![2_500, 6_000, 1_500];
        let entries: Vec<Forecast> = [3, 5, 12].map(|wager| (wager, chances.clone())).to_vec();
        let sums = sums_of(&entries, 0);
        let with_forfeits = sums_of(&entries, 40);
        for outcome in 0..3 {
            for (wager, chances) in &entries {
                assert_eq!(payout(*wager, chances, outcome, &sums), *wager);
                assert_eq!(
                    payout(*wager, chances, outcome, &with_forfeits),
                    wager + wager * 40 / 20
                );
            }
        }
    });
}

// A forecast that put everything on the wrong outcome, among forecasts that put everything on the
// right one, still gets something back, and the best a forecast can do is double its wager.
#[test]
fn payouts_stay_between_nothing_and_double() {
    in_frame(|| {
        let wrong = (1, vec![0, 10_000]);
        let right = (1_000_000, vec![10_000, 0]);
        let sums = sums_of(&[wrong.clone(), right.clone()], 0);
        assert_eq!(payout(wrong.0, &wrong.1, 0, &sums), 0);
        // A lone right forecast among wrong ones nearly doubles its wager.
        let sums = sums_of(&[(1, vec![10_000, 0]), (1_000_000, vec![0, 10_000])], 0);
        assert_eq!(payout(1, &[10_000, 0], 0, &sums), 1);
        let big = (1 << 40, vec![10_000, 0]);
        let sums = sums_of(&[big.clone(), (1 << 60, vec![0, 10_000])], 0);
        let doubled = payout(big.0, &big.1, 0, &sums);
        assert!(doubled <= 2 * big.0 && doubled > 2 * big.0 - (1 << 21));
    });
}

// Why forecasts are sealed: the score is concave, so forecasting a disagreeing crowd's average would
// beat it whatever happens. Two forecasters lean opposite ways from a middle that a copier forecasts.
#[test]
fn copying_the_crowd_would_win_whatever_happens() {
    in_frame(|| {
        let mut rng = Rng(0x5eed_0006);
        for _ in 0..300 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let middle = rng.chances(outcomes);
            let from = rng.below(u64::from(outcomes)) as usize;
            let to = (from + 1 + rng.below(u64::from(outcomes) - 1) as usize) % outcomes as usize;
            let most = middle[from].min(middle[to]);
            if most == 0 {
                continue;
            }
            let lean = 1 + rng.below(u64::from(most)) as u32;
            let (mut one, mut other) = (middle.clone(), middle.clone());
            (one[from], one[to]) = (middle[from] - lean, middle[to] + lean);
            (other[from], other[to]) = (middle[from] + lean, middle[to] - lean);

            let wager = 1 << 50;
            let sums = sums_of(&[(wager, one), (wager, other), (wager, middle.clone())], 0);
            for outcome in 0..outcomes as usize {
                assert!(payout(wager, &middle, outcome, &sums) > wager);
            }
        }
    });
}

// Why a forecast not revealed is forfeited: sealing every answer, then revealing the one that
// suits, never gets back what was wagered, whatever happens.
#[test]
fn sealing_every_answer_and_revealing_one_never_pays() {
    in_frame(|| {
        let mut rng = Rng(0x5eed_0007);
        for _ in 0..300 {
            let outcomes = 2 + rng.below(u64::from(MAX_OUTCOMES) - 1) as u32;
            let others = random_forecasts(&mut rng, outcomes, 1);
            let wager = 1 + u128::from(rng.below(1 << 60));
            let staked = wager * u128::from(outcomes);
            for revealed in 0..outcomes as usize {
                let mut answer = vec![0; outcomes as usize];
                answer[revealed] = PRECISION;
                let mut everyone = others.clone();
                everyone.push((wager, answer.clone()));
                let sums = sums_of(&everyone, staked - wager);
                for outcome in 0..outcomes as usize {
                    assert!(payout(wager, &answer, outcome, &sums) <= staked);
                }
            }
        }
    });
}
