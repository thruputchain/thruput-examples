//! The Method of Equal Shares on its own, off chain: worked examples, and agreement with an
//! independent floating-point version on random rounds.

use equal_shares::mes::{self, BALLOTS, MAX_PROJECTS, Selection};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::{ContractAddress, Named, TestEnvironment};

// Run `f` in a call frame, where the host answers the 256-bit divisions, and return what it
// returns.
fn within<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("tester"))
            .run(AssertUnwindSafe(move || {
                *sink.lock().unwrap() = Some(f());
            }))
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

fn equal_shares(budget: u128, costs: &[u128], stakes: &[u128]) -> Selection {
    let (costs, stakes) = (costs.to_vec(), stakes.to_vec());
    within(move || mes::equal_shares(budget, &costs, &stakes))
}

// A ballot approving `projects`.
fn ballot(projects: &[usize]) -> usize {
    projects.iter().map(|project| 1 << project).sum()
}

// The stakes for `projects` projects, with `stake` behind each `(ballot, stake)`.
fn stakes(projects: usize, votes: &[(usize, u128)]) -> Vec<u128> {
    let mut stakes = vec![0; 1 << projects];
    for &(ballot, stake) in votes {
        stakes[ballot] += stake;
    }
    stakes
}

/////////////////////// Worked examples ///////////////////////////////////////////////////////////

// A bloc with 51% of the stake approves projects 0 to 5; one with 49% approves 6 to 9. Every
// project costs 100 of a budget of 1,000.
//
// Approval voting would buy the bloc's six projects before any of the others, and then four of
// the others, or with a budget of 600, the bloc's six and nothing else. Here the bloc's share is
// 510, which buys five of its projects, and the others' share is 490, which buys four of theirs.
#[test]
fn a_majority_spends_only_its_share() {
    let costs = [100; 10];
    let stakes = stakes(
        10,
        &[
            (ballot(&[0, 1, 2, 3, 4, 5]), 51),
            (ballot(&[6, 7, 8, 9]), 49),
        ],
    );
    let selection = equal_shares(1_000, &costs, &stakes);
    assert_eq!(selection.order(), &[0, 1, 2, 3, 4, 6, 7, 8, 9]);
    assert_eq!(selection.spent, 900);

    // With a budget of 600, the bloc's share buys three, and the others' share two.
    let selection = equal_shares(600, &costs, &stakes);
    assert_eq!(selection.order(), &[0, 1, 2, 6, 7]);
    assert_eq!(selection.spent, 500);
}

// Alice has 10 of the stake and Bob 30, so their shares of 400 are 100 and 300. Both approve the
// park, which costs 120; Bob alone approves the pool, at 200, and Alice alone the library, at 90.
//
// The park would cost each 3 a unit of stake, which Alice can pay: 30, and Bob 90. The library
// would cost Alice 9 a unit, and the pool Bob 6.67, so the park goes first. Then Alice has 70,
// not enough for the library, and Bob 210, enough for the pool.
#[test]
fn shared_projects_are_cheapest() {
    let (park, pool, library) = (0, 1, 2);
    let costs = [120, 200, 90];
    let stakes = stakes(
        3,
        &[(ballot(&[park, library]), 10), (ballot(&[park, pool]), 30)],
    );
    let selection = equal_shares(400, &costs, &stakes);
    assert_eq!(selection.order(), &[park as u8, pool as u8]);
    assert_eq!(selection.spent, 320);
}

// A supporter who cannot pay the price pays all they have, and the others make up the rest.
//
// Carol stakes 10 and approves the mural and the bridge; Dan and Erin stake 45 each and approve
// the bridge. With a budget of 100, Carol's share is 10. The mural costs her 8, all of it, at 0.8
// a unit of stake; the bridge would cost everyone 0.9, so the mural goes first. Then the bridge,
// at 90, would cost Carol 9, but she has 2: she pays those, and Dan and Erin pay 44 each, 0.98 a
// unit.
#[test]
fn a_supporter_short_of_the_price_pays_what_they_have() {
    let (mural, bridge) = (0, 1);
    let costs = [8, 90];
    let stakes = stakes(
        2,
        &[(ballot(&[mural, bridge]), 10), (ballot(&[bridge]), 90)],
    );
    let selection = equal_shares(100, &costs, &stakes);
    assert_eq!(selection.order(), &[mural as u8, bridge as u8]);
    assert_eq!(selection.spent, 98);

    // Had everyone had to pay the same price, Carol could not have, and the bridge would have gone
    // unbuilt. A bridge of 93 does: it is more than Carol's 2 and Dan and Erin's 90 together.
    let selection = equal_shares(100, &[8, 93], &stakes);
    assert_eq!(selection.order(), &[mural as u8]);
}

// A project nobody can afford stays unbought, and what was not spent is left over.
#[test]
fn what_nobody_can_afford_is_left_over() {
    let costs = [300, 50];
    let stakes = stakes(2, &[(ballot(&[0]), 1), (ballot(&[1]), 1)]);
    let selection = equal_shares(400, &costs, &stakes);
    // Each has 200. One cannot afford 300; the other buys the 50.
    assert_eq!(selection.order(), &[1]);
    assert_eq!(selection.spent, 50);
}

// Of two projects at one price, the one with more stake behind it goes first; with the same stake
// too, the lower index.
#[test]
fn ties_go_to_more_stake_then_the_lower_index() {
    // Projects 0 and 1 both cost 1 a unit of stake, and project 2 costs 2: project 1 has more
    // stake behind it than project 0.
    let stakes1 = stakes(
        3,
        &[(ballot(&[0]), 10), (ballot(&[1]), 20), (ballot(&[2]), 30)],
    );
    let selection = equal_shares(600, &[10, 20, 60], &stakes1);
    assert_eq!(selection.order(), &[1, 0, 2]);

    let stakes2 = stakes(2, &[(ballot(&[0]), 10), (ballot(&[1]), 10)]);
    let selection = equal_shares(20, &[10, 10], &stakes2);
    assert_eq!(selection.order(), &[0, 1]);
}

#[test]
fn nothing_to_spend_or_nobody_to_spend_it_buys_nothing() {
    let none = Selection::default();
    assert_eq!(equal_shares(0, &[1], &stakes(1, &[(1, 5)])), none);
    assert_eq!(equal_shares(100, &[1], &stakes(1, &[])), none);
    // Stake behind the empty ballot supports nothing, and takes its share with it.
    assert_eq!(
        equal_shares(100, &[60], &stakes(1, &[(0, 1), (1, 1)])),
        none
    );
}

/////////////////////// Exact budgets /////////////////////////////////////////////////////////////

// A voter with all the stake approves two projects that cost exactly the budget between them, and
// buys both. Rounding the first price up would have left them two units of fixed point short of
// the second.
#[test]
fn a_budget_spent_exactly_buys_everything() {
    let selection = equal_shares(3, &[1, 2], &stakes(2, &[(ballot(&[0, 1]), 3)]));
    assert_eq!(selection.order(), &[0, 1]);
    assert_eq!(selection.spent, 3);
}

// Split `total` into `projects` random costs of at least a unit each, onto `costs`.
fn split(rng: &mut Rng, total: u128, projects: usize, costs: &mut Vec<u128>) {
    let mut left = total;
    for after in (0..projects as u128).rev() {
        // Leave a unit for each project after this one.
        let cost = if after == 0 {
            left
        } else {
            1 + (left - after - 1) * u128::from(rng.below(1_000)) / 1_000
        };
        costs.push(cost);
        left -= cost;
    }
}

// Two groups, each approving projects that cost exactly its share: every project is bought, and the
// budget is spent to the unit. A unit less, and something is left unbought: rounding never spends
// more than the budget. Five hundred random rounds, with stakes and costs up to a billion times a
// billion.
#[test]
fn groups_buy_exactly_what_their_shares_pay_for() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut rounds = vec![];
    for _ in 0..500 {
        let unit = 1 + u128::from(rng.below(1_000_000_000));
        let (a, b) = (1 + rng.below(1_000) as u128, 1 + rng.below(1_000) as u128);
        // Group A's projects cost its share between them, and group B's its share.
        let mut costs = vec![];
        let (for_a, for_b) = (1 + rng.below(5) as usize, 1 + rng.below(5) as usize);
        split(&mut rng, unit * a * 1_000_000_000, for_a, &mut costs);
        split(&mut rng, unit * b * 1_000_000_000, for_b, &mut costs);
        let ballots = 1 << costs.len();
        let mut stakes = vec![0u128; ballots];
        stakes[(1 << for_a) - 1] = a * unit;
        stakes[ballots - (1 << for_a)] = b * unit;
        let budget: u128 = costs.iter().sum();
        rounds.push((budget, costs.clone(), stakes.clone()));
        rounds.push((budget - 1, costs, stakes));
    }
    let selections = within({
        let rounds = rounds.clone();
        move || {
            let tally = |(budget, costs, stakes): &(u128, Vec<u128>, Vec<u128>)| {
                mes::equal_shares(*budget, costs, stakes)
            };
            rounds.iter().map(tally).collect::<Vec<_>>()
        }
    });
    for (pair, selections) in rounds.chunks(2).zip(selections.chunks(2)) {
        let ((budget, costs, _), [exact, short]) = (&pair[0], selections) else {
            unreachable!("rounds come in pairs");
        };
        assert_eq!(exact.count, costs.len(), "costs {costs:?}");
        assert_eq!(exact.spent, *budget);
        assert!(short.count < costs.len() && short.spent < *budget);
    }
}

/////////////////////// The extremes //////////////////////////////////////////////////////////////

// Every ballot has stake, every project is bought, and the arithmetic is at its widest: a budget
// just under 2^122, and stakes that add up past 2^127, which the method halves.
#[test]
fn the_widest_numbers_fit() {
    let costs = [1u128 << 118; MAX_PROJECTS];
    let stakes = vec![u128::MAX >> 1; BALLOTS];
    let budget = (1 << 122) - 1;
    let selection = equal_shares(budget, &costs, &stakes);
    assert!(selection.spent <= budget);
    assert_eq!(selection.count, MAX_PROJECTS);

    // A budget of one unit against the largest stakes.
    let selection = equal_shares(1, &[1], &[0, u128::MAX >> 1]);
    assert_eq!(selection.order(), &[0]);

    // The largest budget against a single unit of stake, and against a stake that does not divide
    // it: a voter with all the stake can spend all the budget.
    for stake in [1, 3, u128::MAX >> 1] {
        let selection = equal_shares(budget, &[budget], &[0, stake]);
        assert_eq!(selection.order(), &[0]);
    }

    // A budget past 2^122 spends as one just under it.
    let selection = equal_shares(u128::MAX >> 1, &[budget, 1], &[0, 1, 1, 0]);
    assert_eq!(selection.order(), &[1]);
}

/////////////////////// Against a reference ///////////////////////////////////////////////////////

// The method as the paper states it, in floating point, keeping each ballot's balance in currency.
// Returns the order it buys in, or `None` if some choice was too close to call: two prices, or a
// project's cost and what its supporters have, within a part in 10^9.
fn reference(budget: f64, costs: &[f64], stakes: &[f64]) -> Option<Vec<u8>> {
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs());
    let total: f64 = stakes.iter().sum();
    let mut left: Vec<f64> = stakes.iter().map(|s| budget * s / total).collect();
    let mut order = vec![];
    loop {
        // (price, support, project) of the cheapest, and the price of the runner-up.
        let mut prices: Vec<(f64, f64, usize)> = vec![];
        for (project, &cost) in costs.iter().enumerate() {
            if order.contains(&(project as u8)) {
                continue;
            }
            let mut supporters: Vec<usize> = (0..stakes.len())
                .filter(|&b| b & (1 << project) != 0 && stakes[b] > 0.0)
                .collect();
            let affordable: f64 = supporters.iter().map(|&b| left[b]).sum();
            if close(affordable, cost) {
                return None;
            }
            if affordable < cost {
                continue;
            }
            supporters.sort_by(|&a, &b| (left[a] / stakes[a]).total_cmp(&(left[b] / stakes[b])));
            let support: f64 = supporters.iter().map(|&b| stakes[b]).sum();
            let (mut owed, mut rest) = (cost, support);
            for &b in &supporters {
                if owed <= left[b] / stakes[b] * rest {
                    break;
                }
                owed -= left[b];
                rest -= stakes[b];
            }
            prices.push((owed / rest, support, project));
        }
        prices.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
        let Some(&(price, support, project)) = prices.first() else {
            return Some(order);
        };
        if prices
            .get(1)
            .is_some_and(|&(next, next_support, _)| close(price, next) && support != next_support)
        {
            return None;
        }
        for (b, stake) in stakes.iter().enumerate() {
            if b & (1 << project) != 0 {
                left[b] -= left[b].min(price * stake);
            }
        }
        order.push(project as u8);
    }
}

// A small, fixed pseudo-random sequence, so that the rounds are the same every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

// Two thousand random rounds, of up to ten projects and up to forty ballots, with budgets and
// stakes from a unit to a billion. The method buys what the reference does, in the same order,
// in every round the reference can call.
#[test]
fn it_agrees_with_a_reference_on_random_rounds() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut rounds = vec![];
    for _ in 0..2_000 {
        let projects = 1 + rng.below(MAX_PROJECTS as u64) as usize;
        let scale = 10u128.pow(rng.below(10) as u32);
        let costs: Vec<u128> = (0..projects)
            .map(|_| 1 + u128::from(rng.below(200)) * scale)
            .collect();
        let budget = u128::from(rng.below(1_000)) * scale;
        let mut stakes = vec![0u128; 1 << projects];
        for _ in 0..1 + rng.below(40) {
            let ballot = 1 + rng.below((1 << projects) - 1) as usize;
            stakes[ballot] += 1 + u128::from(rng.below(1_000_000_000));
        }
        rounds.push((budget, costs, stakes));
    }
    let selections = within({
        let rounds = rounds.clone();
        move || {
            let tally = |(budget, costs, stakes): &(u128, Vec<u128>, Vec<u128>)| {
                mes::equal_shares(*budget, costs, stakes)
            };
            rounds.iter().map(tally).collect::<Vec<_>>()
        }
    });

    let (mut compared, mut bought) = (0, 0);
    for ((budget, costs, stakes), selection) in rounds.iter().zip(selections) {
        let budget = *budget;
        let spent: u128 = selection
            .order()
            .iter()
            .map(|&j| costs[usize::from(j)])
            .sum();
        assert_eq!(selection.spent, spent);
        assert!(spent <= budget);

        let as_f64 = |v: &[u128]| v.iter().map(|&x| x as f64).collect::<Vec<_>>();
        let Some(order) = reference(budget as f64, &as_f64(costs), &as_f64(stakes)) else {
            continue;
        };
        assert_eq!(
            selection.order(),
            &order[..],
            "budget {budget}, costs {costs:?}"
        );
        compared += 1;
        bought += order.len();
    }
    // Nearly every round is one the reference can call, and they buy plenty between them.
    assert!(compared > 1_900, "{compared}");
    assert!(bought > 3_000, "{bought}");
}
