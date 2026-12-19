//! The truth serum's arithmetic, off the chain: the fixed-point logarithm, the scores against a
//! floating-point transcription of Prelec's formula, and the two facts the payouts rest on.

use hunch::log2::{ONE, log2};
use hunch::serum::{BASIS, MAX_OPTIONS, Totals, is_valid, stake, surprisal};

// A small deterministic generator, so the random panels are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    // A valid prediction over `options` options: at least one basis point each, summing to BASIS.
    // Sometimes lopsided, so that some shares are tiny.
    fn prediction(&mut self, options: usize) -> Vec<u32> {
        let mut weights: Vec<u64> = (0..options)
            .map(|_| match self.below(4) {
                0 => self.below(3),
                _ => self.below(1_000),
            })
            .collect();
        let spare = u64::from(BASIS) - options as u64;
        let total: u64 = weights.iter().sum::<u64>().max(1);
        for w in &mut weights {
            *w = *w * spare / total;
        }
        let mut prediction: Vec<u32> = weights.iter().map(|&w| 1 + w as u32).collect();
        let short = BASIS - prediction.iter().sum::<u32>();
        prediction[self.below(options as u64) as usize] += short;
        prediction
    }
}

type Panel = Vec<(u32, Vec<u32>)>;

fn totals_of(options: usize, panel: &Panel) -> Totals {
    let mut totals = Totals::new(options);
    for (answer, prediction) in panel {
        assert!(is_valid(options, *answer, prediction));
        totals.add(*answer, prediction);
    }
    totals
}

fn random_panel(rng: &mut Rng, options: usize, n: usize) -> Panel {
    // Answers drawn from a skewed distribution, so some options are popular and some unused.
    let weights: Vec<u64> = (0..options).map(|_| rng.below(5)).collect();
    let total = weights.iter().sum::<u64>().max(1);
    (0..n)
        .map(|_| {
            let mut pick = rng.below(total);
            let mut answer = 0;
            for (k, &w) in weights.iter().enumerate() {
                if pick < w {
                    answer = k;
                    break;
                }
                pick -= w;
            }
            (answer as u32, rng.prediction(options))
        })
        .collect()
}

/////////////////////// The logarithm ////////////////////////////////////////////////////////////

#[test]
fn log2_is_exact_at_powers_of_two() {
    for k in 0..32 {
        assert_eq!(log2(1 << k), i128::from(k) * ONE);
    }
}

// The payout bound needs only these two properties, so they are checked for every input the
// contract gives the logarithm: counts up to the largest panel, and shares up to BASIS.
#[test]
fn log2_never_decreases() {
    let mut last = log2(1);
    assert_eq!(last, 0);
    for x in 2..=1 << 16 {
        let next = log2(x);
        assert!(next >= last, "log2({x}) < log2({})", x - 1);
        last = next;
    }
}

#[test]
fn log2_is_within_two_units() {
    let check = |x: u32| {
        let exact = f64::from(x).log2() * ONE as f64;
        let error = (log2(x) as f64 - exact).abs();
        assert!(error <= 2.0, "log2({x}) is off by {error} units");
    };
    (1..=1 << 16).for_each(check);
    let mut rng = Rng(1);
    for _ in 0..10_000 {
        check(1 + rng.below(u64::from(u32::MAX)) as u32);
    }
    check(u32::MAX);
}

/////////////////////// The scores ///////////////////////////////////////////////////////////////

// Prelec's score with α = 1, in floating point and bits, straight from the definition:
// information log(x̄ₐ/ȳₐ), plus prediction Σₖ x̄ₖ log(yₖ/x̄ₖ), where ȳₖ is the geometric mean of
// the predictions for k.
fn reference_score(options: usize, panel: &Panel, respondent: usize) -> f64 {
    let n = panel.len() as f64;
    let share = |k: usize| panel.iter().filter(|(a, _)| *a as usize == k).count() as f64 / n;
    let log_mean_prediction = |k: usize| {
        panel
            .iter()
            .map(|(_, p)| (f64::from(p[k]) / f64::from(BASIS)).log2())
            .sum::<f64>()
            / n
    };
    let (answer, prediction) = &panel[respondent];
    let a = *answer as usize;
    let information = share(a).log2() - log_mean_prediction(a);
    let prediction_score: f64 = (0..options)
        .filter(|&k| share(k) > 0.0)
        .map(|k| {
            share(k) * ((f64::from(prediction[k]) / f64::from(BASIS)).log2() - share(k).log2())
        })
        .sum();
    information + prediction_score
}

#[test]
fn scores_match_prelecs_formula() {
    let mut rng = Rng(2);
    for _ in 0..200 {
        let options = 2 + rng.below(u64::from(MAX_OPTIONS) - 1) as usize;
        let n = 1 + rng.below(40) as usize;
        let panel = random_panel(&mut rng, options, n);
        let totals = totals_of(options, &panel);
        for (r, (answer, prediction)) in panel.iter().enumerate() {
            let score = totals.scaled_score(*answer, prediction) as f64 / n as f64 / ONE as f64;
            let expected = reference_score(options, &panel, r);
            assert!(
                (score - expected).abs() < 1e-6,
                "score {score}, expected {expected}"
            );
        }
    }
}

// Whatever the panel, its scores sum to zero exactly, and none is below the bound.
#[test]
fn scores_sum_to_zero_and_stay_above_the_bound() {
    let mut rng = Rng(3);
    for _ in 0..500 {
        let options = 2 + rng.below(u64::from(MAX_OPTIONS) - 1) as usize;
        let n = 1 + rng.below(256) as usize;
        let panel = random_panel(&mut rng, options, n);
        let totals = totals_of(options, &panel);
        let bound = totals.scaled_bound();
        let scores: Vec<i128> = panel
            .iter()
            .map(|(a, p)| totals.scaled_score(*a, p))
            .collect();
        assert_eq!(scores.iter().sum::<i128>(), 0);
        assert!(scores.iter().all(|&s| s >= -bound));
    }
}

// The stakes on a bond sum to at most zero, and short of it by less than one unit each: a pot of
// the panel's bonds pays them all. No stake takes more than the bond, or gives as much again.
#[test]
fn stakes_never_overdraw_the_bonds() {
    let mut rng = Rng(4);
    for bond in [1, 7, 1_000, 123_456_789, 1 << 79, (1 << 80) - 1] {
        for _ in 0..100 {
            let options = 2 + rng.below(u64::from(MAX_OPTIONS) - 1) as usize;
            let n = 1 + rng.below(256) as usize;
            let panel = random_panel(&mut rng, options, n);
            let totals = totals_of(options, &panel);
            let stakes: Vec<i128> = panel
                .iter()
                .map(|(a, p)| stake(bond, &totals, *a, p))
                .collect();
            let sum: i128 = stakes.iter().sum();
            assert!(sum <= 0 && sum > -(n as i128), "stakes sum to {sum}");
            assert!(stakes.iter().all(|&s| -bond <= s && s < bond));
        }
    }
}

// The worst case: a full panel of 256, of whom one gives an answer nobody else gives, and
// predicts nobody will give it. They lose most of their bond, and never more.
#[test]
fn the_worst_loss_is_less_than_the_bond() {
    let lone = vec![1, BASIS - 1];
    let mut panel: Panel = vec![(0, vec![1, BASIS - 1]); 255];
    panel.push((1, lone.clone()));
    let totals = totals_of(2, &panel);
    let bond = 1_000_000;
    let lost = stake(bond, &totals, 1, &lone);
    assert!(-bond <= lost && lost < -bond / 2, "lost {lost}");
}

/////////////////////// The verdict //////////////////////////////////////////////////////////////

// Is Philadelphia the capital of Pennsylvania? Most say yes, and expect most to agree. The few who
// know it is Harrisburg say no, and also expect most to say yes. "No" is more popular than anyone
// predicted, so it is the surprisingly popular answer, and those who gave it are paid by the
// majority.
#[test]
fn the_surprisingly_popular_answer_beats_the_majority() {
    let yes = (0, vec![7_500, 2_500]);
    let no = (1, vec![7_000, 3_000]);
    let mut panel: Panel = vec![yes.clone(); 13];
    panel.extend(vec![no.clone(); 7]);
    let totals = totals_of(2, &panel);

    assert_eq!(totals.counts[..2], [13, 7]);
    assert_eq!(totals.surprisingly_popular(), Some(1));
    assert!(totals.scaled_score(no.0, &no.1) > 0);
    assert!(totals.scaled_score(yes.0, &yes.1) < 0);
}

// Two answers equally popular, and equally expected, tie: there is no verdict. One "yes" who
// expected "yes" to do worse than it did tips it.
#[test]
fn a_tie_has_no_verdict() {
    let mut panel: Panel = vec![(0, vec![5_000, 5_000]); 5];
    panel.extend(vec![(1, vec![5_000, 5_000]); 5]);
    assert_eq!(totals_of(2, &panel).surprisingly_popular(), None);

    panel[0].1 = vec![4_000, 6_000];
    assert_eq!(totals_of(2, &panel).surprisingly_popular(), Some(0));
}

#[test]
fn nobody_revealing_has_no_verdict() {
    assert_eq!(Totals::new(3).surprisingly_popular(), None);
}

#[test]
fn predictions_are_checked() {
    assert!(is_valid(3, 2, &[1, 1, BASIS - 2]));
    assert!(!is_valid(3, 3, &[1, 1, BASIS - 2]), "no such answer");
    assert!(!is_valid(3, 0, &[0, 1, BASIS - 1]), "a share of zero");
    assert!(!is_valid(3, 0, &[1, 1, BASIS - 1]), "over BASIS");
    assert!(!is_valid(3, 0, &[1, BASIS - 1]), "too few shares");
    assert!(!is_valid(2, 0, &[1, 1, BASIS - 2]), "too many shares");
    assert!(!is_valid(2, 0, &[u32::MAX, BASIS + 1]), "overflowing");
    assert_eq!(surprisal(BASIS), 0);
    assert_eq!(surprisal(BASIS / 2), ONE);
}
