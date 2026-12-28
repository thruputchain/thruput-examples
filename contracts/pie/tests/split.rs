//! The split on its own, against its definition, and the properties that make it worth using.

mod common;

use common::{Rng, split};
use pie::split::{self, MAX_RECIPIENTS, PERCENT, Shares, Slice, Split};
use std::cmp::Ordering;
use thruput_sdk::U256;

// A giver's weight and the split they back.
type Gift = (u128, Split);

fn index(k: u32) -> usize {
    usize::try_from(k).unwrap()
}

// Each recipient's demand at every level: the weight of the givers who ask for more than that.
fn demand(recipients: usize, gifts: &[Gift]) -> Vec<Vec<u128>> {
    let mut demand = vec![vec![0; index(PERCENT) + 1]; recipients];
    for (weight, split) in gifts {
        for (row, &percent) in demand.iter_mut().zip(split) {
            for level in &mut row[..index(percent)] {
                *level += weight;
            }
        }
    }
    demand
}

// `split::solve` on `gifts`, also returning how many counts it asked for.
fn solve_counting(recipients: usize, gifts: &[Gift]) -> (Shares, u32) {
    let mut counts = vec![vec![0u128; index(PERCENT) + 1]; recipients];
    for (weight, split) in gifts {
        for (row, &percent) in counts.iter_mut().zip(split) {
            if percent > 0 {
                row[index(percent)] += weight;
            }
        }
    }
    let backing: Vec<u128> = counts.iter().map(|row| row.iter().sum()).collect();
    let mut asked = 0;
    let shares = split::solve(&backing, |recipient, percent| {
        asked += 1;
        counts[index(recipient)][index(percent)]
    });
    (shares, asked)
}

fn solve(recipients: usize, gifts: &[Gift]) -> Shares {
    solve_counting(recipients, gifts).0
}

// Each recipient's share in percent, as numerators over one denominator.
fn fractions(shares: &Shares) -> (Vec<u128>, u128) {
    let den = match shares.rising {
        U256::ZERO => 1,
        rising => u128::try_from(rising).unwrap(),
    };
    let nums = shares
        .slices
        .iter()
        .map(|slice| match *slice {
            Slice::Level(level) => u128::from(level) * den,
            Slice::Rising(demand) => u128::from(shares.spare) * demand,
        })
        .collect();
    (nums, den)
}

// How far `shares` are from `ideal`: the percents that would have to move, as a fraction.
fn distance(shares: &Shares, ideal: &Split) -> (u128, u128) {
    let (nums, den) = fractions(shares);
    let moved = nums
        .iter()
        .zip(ideal)
        .map(|(&num, &want)| num.abs_diff(u128::from(want) * den))
        .sum();
    (moved, den)
}

fn compare((a, b): (u128, u128), (c, d): (u128, u128)) -> Ordering {
    (a * d).cmp(&(c * b))
}

// The shares by their definition, by a route that shares nothing with `solve`. At a rate `r`, a
// recipient gets the least, over levels `g`, of `max(g, r · demand(g))`. The shares add up to 100
// at a rate between two rates where some share changes course, and between those every share is
// either a level or `r` times a demand.
fn by_definition(recipients: usize, gifts: &[Gift]) -> Vec<(u128, u128)> {
    let demand = demand(recipients, gifts);
    // Every rate `num / den` where some share changes course.
    let mut rates: Vec<(u128, u128)> = vec![(0, 1)];
    for row in &demand {
        for (level, &d) in (0..).zip(row) {
            if d > 0 {
                rates.push((level, d));
                rates.push((level + 1, d));
            }
        }
    }
    rates.sort_by(|&a, &b| compare(a, b));
    // What the shares add up to at `num / den`, times `den`.
    let total = |(num, den): (u128, u128)| -> u128 {
        demand
            .iter()
            .map(|row| {
                (0..)
                    .zip(row)
                    .map(|(level, &d)| (level * den).max(num * d))
                    .min()
                    .unwrap()
            })
            .sum()
    };
    let at = rates
        .iter()
        .position(|&(num, den)| total((num, den)) >= u128::from(PERCENT) * den)
        .unwrap();
    let (high, low) = (rates[at], rates[at.saturating_sub(1)]);
    // Halfway between, where each share is on the course it keeps all the way between them.
    let mid = (low.0 * high.1 + high.0 * low.1, 2 * low.1 * high.1);
    let courses: Vec<(u128, Option<u128>)> = demand
        .iter()
        .map(|row| {
            let (level, d) = (0..)
                .zip(row)
                .min_by_key(|&(level, &d)| (level * mid.1).max(mid.0 * d))
                .unwrap();
            if level * mid.1 >= mid.0 * d {
                (level, None)
            } else {
                (level, Some(*d))
            }
        })
        .collect();
    let whole: u128 = courses.iter().filter(|c| c.1.is_none()).map(|c| c.0).sum();
    let rising: u128 = courses.iter().filter_map(|c| c.1).sum();
    courses
        .iter()
        .map(|&(level, d)| match d {
            None => (level, 1),
            Some(d) => ((u128::from(PERCENT) - whole) * d, rising),
        })
        .collect()
}

fn random_gifts(rng: &mut Rng, recipients: usize, givers: u64, most: u64) -> Vec<Gift> {
    (0..givers)
        .map(|_| (u128::from(rng.between(1, most)), rng.split(recipients)))
        .collect()
}

fn random_pool(rng: &mut Rng) -> (usize, Vec<Gift>) {
    let recipients = usize::try_from(rng.between(2, 8)).unwrap();
    let givers = rng.between(1, 10);
    let most = [1, 3, 100, 1_000_000][usize::try_from(rng.below(4)).unwrap()];
    (recipients, random_gifts(rng, recipients, givers, most))
}

// What a giver might say instead of `ideal`: everything on one recipient, a little or a lot
// moved from one to another, and some splits at random.
fn lies(rng: &mut Rng, ideal: &Split) -> Vec<Split> {
    let recipients = ideal.len();
    let mut lies = Vec::new();
    for to in 0..recipients {
        let mut all = Split::from_slice(&vec![0; recipients]).unwrap();
        all[to] = PERCENT;
        lies.push(all);
        for from in (0..recipients).filter(|&from| from != to) {
            for step in [1, 10, ideal[from]] {
                if step > 0 && ideal[from] >= step {
                    let mut moved = ideal.clone();
                    moved[from] -= step;
                    moved[to] += step;
                    lies.push(moved);
                }
            }
        }
    }
    lies.extend((0..16).map(|_| rng.split(recipients)));
    lies
}

// The giver at `who` says `lie`, and the pot is no nearer their ideal for it.
fn assert_no_better(recipients: usize, gifts: &[Gift], who: usize, lie: &Split) {
    let ideal = &gifts[who].1;
    let honest = distance(&solve(recipients, gifts), ideal);
    let mut lied = gifts.to_vec();
    lied[who].1 = lie.clone();
    let after = distance(&solve(recipients, &lied), ideal);
    assert_ne!(
        compare(after, honest),
        Ordering::Less,
        "{gifts:?}: giver {who} saying {lie:?} gets nearer their ideal"
    );
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// The split is what its definition says
/////////////////////////////////////////////////////////////////////////////////////////////////

// The giving circle in the README. At a rate of 1/24 percent per token, the food bank and the
// library each get 25%, since 600 tokens' worth of givers want more for each, and the park reaches
// 50%, which all 1,200 want, just as the shares fill the pot.
#[test]
fn the_circle_in_the_readme() {
    let gifts = [
        (400, split(&[30, 20, 50])),
        (200, split(&[50, 0, 50])),
        (600, split(&[0, 30, 70])),
    ];
    let shares = solve(3, &gifts);
    assert_eq!(
        shares.slices.as_slice(),
        [Slice::Rising(600), Slice::Rising(600), Slice::Rising(1_200)]
    );
    assert_eq!((shares.spare, shares.rising), (100, U256::from(2_400)));
    let (nums, den) = fractions(&shares);
    assert_eq!(nums, [25 * den, 25 * den, 50 * den]);
}

// On 2,000 random pools of every size, `solve` gives the shares the definition does, and they
// add up to exactly 100 percent.
#[test]
fn solve_matches_the_definition() {
    let mut rng = Rng(0x5eed_0001);
    for _ in 0..2_000 {
        let (recipients, gifts) = random_pool(&mut rng);
        let (nums, den) = fractions(&solve(recipients, &gifts));
        assert_eq!(nums.iter().sum::<u128>(), u128::from(PERCENT) * den);
        let expected = by_definition(recipients, &gifts);
        for (&num, &share) in nums.iter().zip(&expected) {
            assert_eq!(compare((num, den), share), Ordering::Equal, "{gifts:?}");
        }
    }
}

// The split is Independent Markets exactly, with each token given as a voter. For `n` voters the
// paper adds `n + 1` phantoms at `min(t · (n − k), 1)`, for `k` from 0 to `n`, and gives each
// recipient the median of the voters' asks and the phantoms, at the `t` where the medians add up
// to the whole. In percent, `t` is the split's rate `spare / rising`. On 300 random pools of up to
// 180 tokens, every share is that median.
#[test]
fn it_is_independent_markets_with_a_voter_per_token() {
    let mut rng = Rng(0x5eed_0008);
    for _ in 0..300 {
        let recipients = usize::try_from(rng.between(2, 8)).unwrap();
        let givers = rng.between(1, 6);
        let gifts = random_gifts(&mut rng, recipients, givers, 30);
        let shares = solve(recipients, &gifts);
        let rate = (
            u128::from(shares.spare),
            u128::try_from(shares.rising).unwrap(),
        );
        let (nums, den) = fractions(&shares);
        for (k, &num) in nums.iter().enumerate() {
            let median = paper_median(&gifts, k, rate);
            assert_eq!(compare(median, (num, den)), Ordering::Equal, "{gifts:?}");
        }
    }
}

// The paper's median for recipient `k`, in percent: the `(n + 1)`th smallest of the `n` voters'
// asks and the `n + 1` phantoms at `min(rate · i, 100)`, for `i` from 0 to `n`.
fn paper_median(gifts: &[Gift], k: usize, (spare, rising): (u128, u128)) -> (u128, u128) {
    let voters: u128 = gifts.iter().map(|g| g.0).sum();
    // How many of the `2n + 1` points are at or below `num / den`.
    let at_or_below = |(num, den): (u128, u128)| -> u128 {
        let asks: u128 = gifts
            .iter()
            .filter(|(_, split)| u128::from(split[k]) * den <= num)
            .map(|(weight, _)| weight)
            .sum();
        let phantoms = if num >= u128::from(PERCENT) * den {
            voters + 1
        } else {
            (num * rising / (den * spare)).min(voters) + 1
        };
        asks + phantoms
    };
    // The median is an ask or a phantom: the least of them with `n + 1` points at or below.
    let asks = (0..=u128::from(PERCENT)).map(|x| (x, 1));
    let phantoms = (0..=voters).map(|i| (spare * i, rising));
    asks.chain(phantoms)
        .filter(|&point| compare(point, (u128::from(PERCENT), 1)) != Ordering::Greater)
        .filter(|&point| at_or_below(point) > voters)
        .min_by(|&a, &b| compare(a, b))
        .unwrap()
}

// Asking for each recipient's counts only up to the level it reaches, `solve` reads at most 100 of
// them, however many gave.
#[test]
fn solving_reads_at_most_a_hundred_counts() {
    let mut rng = Rng(0x5eed_0002);
    for givers in [1, 10, 100, 1_000] {
        for _ in 0..20 {
            let gifts = random_gifts(&mut rng, MAX_RECIPIENTS, givers, 1_000);
            let (_, asked) = solve_counting(MAX_RECIPIENTS, &gifts);
            assert!(asked <= PERCENT, "{asked} counts read");
        }
    }
}

#[test]
fn nothing_given_is_nothing_split() {
    let shares = solve(3, &[]);
    assert_eq!(shares.slices.as_slice(), [Slice::Level(0); 3]);
    assert_eq!(shares.rising, U256::ZERO);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Why split a pot this way
/////////////////////////////////////////////////////////////////////////////////////////////////

// Givers who agree get the split they agree on.
#[test]
fn givers_who_agree_get_their_split() {
    let mut rng = Rng(0x5eed_0003);
    for _ in 0..200 {
        let recipients = usize::try_from(rng.between(2, 8)).unwrap();
        let agreed = rng.split(recipients);
        let gifts: Vec<Gift> = (0..rng.between(1, 10))
            .map(|_| (u128::from(rng.between(1, 1_000)), agreed.clone()))
            .collect();
        let (nums, den) = fractions(&solve(recipients, &gifts));
        let wanted: Vec<u128> = agreed.iter().map(|&p| u128::from(p) * den).collect();
        assert_eq!(nums, wanted);
    }
}

// When each giver backs one recipient, each recipient gets exactly the share of the pot given
// for it, as if each had given to it directly.
#[test]
fn one_cause_each_gets_what_was_given_for_it() {
    let mut rng = Rng(0x5eed_0004);
    for _ in 0..500 {
        let recipients = usize::try_from(rng.between(2, 8)).unwrap();
        let gifts: Vec<Gift> = (0..rng.between(1, 12))
            .map(|_| {
                let mut only = Split::from_slice(&vec![0; recipients]).unwrap();
                only[usize::try_from(rng.below(u64::try_from(recipients).unwrap())).unwrap()] =
                    PERCENT;
                (u128::from(rng.between(1, 1_000_000)), only)
            })
            .collect();
        let total: u128 = gifts.iter().map(|g| g.0).sum();
        let (nums, den) = fractions(&solve(recipients, &gifts));
        for (k, &num) in nums.iter().enumerate() {
            let given: u128 = gifts
                .iter()
                .filter(|g| g.1[k] == PERCENT)
                .map(|g| g.0)
                .sum();
            assert_eq!(num * total, u128::from(PERCENT) * given * den);
        }
    }
}

// On two recipients and on three, no giver gets nearer their ideal by saying any other split:
// every split in whole percents is tried, on 100 pools of two and 4 of three.
#[test]
fn no_lie_helps_on_two_or_three_recipients() {
    let mut rng = Rng(0x5eed_0005);
    let every_split = |recipients: usize| -> Vec<Split> {
        match recipients {
            2 => (0..=PERCENT).map(|a| split(&[a, PERCENT - a])).collect(),
            _ => (0..=PERCENT)
                .flat_map(|a| (0..=PERCENT - a).map(move |b| split(&[a, b, PERCENT - a - b])))
                .collect(),
        }
    };
    for (recipients, pools) in [(2, 100), (3, 4)] {
        let splits = every_split(recipients);
        for _ in 0..pools {
            let givers = rng.between(1, 6);
            let gifts = random_gifts(&mut rng, recipients, givers, 1_000);
            let who = usize::try_from(rng.below(u64::try_from(gifts.len()).unwrap())).unwrap();
            for lie in &splits {
                assert_no_better(recipients, &gifts, who, lie);
            }
        }
    }
}

// On 300 random pools of every size, no giver gets nearer their ideal by overstating what they
// want, moving a little or a lot between recipients, or saying something at random.
#[test]
fn naming_your_ideal_is_your_best_move() {
    let mut rng = Rng(0x5eed_0006);
    for _ in 0..300 {
        let (recipients, gifts) = random_pool(&mut rng);
        let who = usize::try_from(rng.below(u64::try_from(gifts.len()).unwrap())).unwrap();
        for lie in lies(&mut rng, &gifts[who].1) {
            assert_no_better(recipients, &gifts, who, &lie);
        }
    }
}

// The usual way to pool a pot, the mean of the givers' splits weighted by what they gave, pays a
// giver to overstate. In the README's circle, Ana wants 30/20/50. The mean gives 18⅓/21⅔/60, but
// if she says 65/15/20 it gives exactly 30/20/50. Here, saying 65/15/20 moves the pot from
// 25/25/50 to 30/30/40, twice as far from what she wants.
#[test]
fn the_mean_pays_to_overstate_and_this_does_not() {
    let others = [(200, split(&[50, 0, 50])), (600, split(&[0, 30, 70]))];
    let ana = split(&[30, 20, 50]);
    let lie = split(&[65, 15, 20]);
    let with = |said: &Split| {
        let mut gifts = vec![(400, said.clone())];
        gifts.extend(others.iter().cloned());
        gifts
    };
    // The mean, times the 1,200 given.
    let mean = |said: &Split| -> Vec<u128> {
        (0..3)
            .map(|k| with(said).iter().map(|(w, s)| w * u128::from(s[k])).sum())
            .collect()
    };
    assert_eq!(mean(&ana), [22_000, 26_000, 72_000]);
    assert_eq!(mean(&lie), [36_000, 24_000, 60_000]);

    let honest = solve(3, &with(&ana));
    let lied = solve(3, &with(&lie));
    let percents = |shares: &Shares| {
        let (nums, den) = fractions(shares);
        nums.iter().map(|num| num / den).collect::<Vec<_>>()
    };
    assert_eq!(percents(&honest), [25, 25, 50]);
    assert_eq!(percents(&lied), [30, 30, 40]);
    assert_eq!(compare(distance(&honest, &ana), (10, 1)), Ordering::Equal);
    assert_eq!(compare(distance(&lied, &ana), (20, 1)), Ordering::Equal);
}

// A recipient that gives to the pot and backs itself with all of it, or with any split, gets back
// no more than it gave: nobody profits by giving to themselves. Checked on 2,000 random pools,
// with gifts from 1 unit to three times the pot.
#[test]
fn giving_to_yourself_returns_at_most_the_gift() {
    let mut rng = Rng(0x5eed_0007);
    for _ in 0..2_000 {
        let (recipients, gifts) = random_pool(&mut rng);
        let total: u128 = gifts.iter().map(|g| g.0).sum();
        let me = usize::try_from(rng.below(u64::try_from(recipients).unwrap())).unwrap();
        let gift = u128::from(rng.between(1, u64::try_from(3 * total).unwrap()));
        let said = match rng.below(2) {
            0 => {
                let mut all = Split::from_slice(&vec![0; recipients]).unwrap();
                all[me] = PERCENT;
                all
            }
            _ => rng.split(recipients),
        };
        let (before, before_den) = fractions(&solve(recipients, &gifts));
        let mut with = gifts.clone();
        with.push((gift, said));
        let (after, after_den) = fractions(&solve(recipients, &with));
        // `(total + gift) · after − total · before ≤ 100 · gift`, as shares of 100.
        let paid_after = (total + gift) * after[me] * before_den;
        let paid_before = total * before[me] * after_den;
        assert!(
            paid_after <= paid_before + u128::from(PERCENT) * gift * before_den * after_den,
            "{gifts:?}: recipient {me} profits from giving {gift}"
        );
    }
}
