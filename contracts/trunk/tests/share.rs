//! The mechanism's claims, checked on random plans: truthful bids are best, for one house and for
//! a group; the result is the largest set of houses that can all pay; the builder is paid at least
//! its cost; and a new house never raises a price.

mod common;
use common::*;
use trunk::share::{connect, prices};

/// Random plans and what a connection is worth to each house in them.
const INSTANCES: u32 = 2_000;
/// Joint deviations each random group tries.
const GROUP_DEVIATIONS: u32 = 50;

/// A random plan of up to 10 segments, and the value of a connection to the house at each: `None`
/// where there is none.
fn instance(rng: &mut Rng) -> (Vec<Segment>, Vec<Option<u64>>) {
    let count = 1 + rng.index(10);
    let mut plan = Vec::with_capacity(count);
    let mut values = Vec::with_capacity(count);
    for i in 0..count {
        let from = (i > 0 && !rng.one_in(4)).then(|| u32::try_from(rng.index(i)).unwrap());
        let cost = if rng.one_in(8) { 0 } else { rng.below(1_000) };
        let value = (!rng.one_in(4)).then(|| rng.below(1_500));
        let house = value.map(|_| who(&format!("house{i}")));
        plan.push(segment_from(from, cost, house));
        values.push(value);
    }
    (plan, values)
}

/// What each house gains when the houses bid `bids` and a connection is worth `values` to them:
/// its value less its price if connected, and nothing otherwise.
fn gains(plan: &[Segment], values: &[Option<u64>], bids: &[Option<u64>]) -> Vec<i128> {
    let outcome = connect(plan, bids);
    values
        .iter()
        .zip(&outcome.prices.0)
        .map(|(&value, &price)| match (value, price) {
            (Some(value), Some(price)) => i128::from(value) - i128::from(price),
            _ => 0,
        })
        .collect()
}

/// What each house would pay if every house were connected.
fn truthful_prices(plan: &[Segment], values: &[Option<u64>]) -> Vec<u64> {
    let everyone: Vec<bool> = values.iter().map(Option::is_some).collect();
    prices(plan, &everyone)
}

/// Bids a house might make instead of its value: none, nothing, a random amount, near its value, or
/// near the price it would pay if every house were connected.
fn deviations(rng: &mut Rng, value: u64, truthful_price: u64) -> Vec<Option<u64>> {
    vec![
        None,
        Some(0),
        Some(rng.below(3_000)),
        Some(value / 2),
        Some(value.saturating_sub(1)),
        Some(value + 1),
        Some(value * 2),
        Some(truthful_price.saturating_sub(1)),
        Some(truthful_price),
        Some(truthful_price + 1),
    ]
}

// Whatever the others bid, a house never gains by bidding anything but its value.
#[test]
fn truthful_bidding_is_best() {
    let mut rng = Rng::new(1);
    for _ in 0..INSTANCES {
        let (plan, values) = instance(&mut rng);
        // The others bid their values, or something random.
        let mut bids: Vec<Option<u64>> = values
            .iter()
            .map(|&value| {
                value.map(|value| {
                    if rng.one_in(3) {
                        rng.below(1_500)
                    } else {
                        value
                    }
                })
            })
            .collect();
        for house in 0..plan.len() {
            let Some(value) = values[house] else { continue };
            bids[house] = Some(value);
            let honest = gains(&plan, &values, &bids)[house];
            let truthful_price = truthful_prices(&plan, &values)[house];
            for bid in deviations(&mut rng, value, truthful_price) {
                let mut deviation = bids.clone();
                deviation[house] = bid;
                let gain = gains(&plan, &values, &deviation)[house];
                assert!(gain <= honest, "{plan:?} {bids:?}: {house} bids {bid:?}");
            }
        }
    }
}

// No group of two or three houses can bid otherwise together so that each does at least as well
// as bidding its value, and one does better.
#[test]
fn no_group_gains_by_bidding_together() {
    let mut rng = Rng::new(2);
    for _ in 0..INSTANCES {
        let (plan, values) = instance(&mut rng);
        let houses: Vec<usize> = (0..plan.len()).filter(|&i| values[i].is_some()).collect();
        if houses.len() < 2 {
            continue;
        }
        let honest = gains(&plan, &values, &values);
        let size = 2 + rng.index(2).min(houses.len() - 2);
        let mut candidates = houses.clone();
        let group: Vec<usize> = (0..size)
            .map(|_| candidates.swap_remove(rng.index(candidates.len())))
            .collect();
        let honest_prices = truthful_prices(&plan, &values);
        for _ in 0..GROUP_DEVIATIONS {
            let mut deviation = values.clone();
            for &member in &group {
                let options = deviations(&mut rng, values[member].unwrap(), honest_prices[member]);
                deviation[member] = options[rng.index(options.len())];
            }
            let gain = gains(&plan, &values, &deviation);
            let none_worse = group.iter().all(|&member| gain[member] >= honest[member]);
            let one_better = group.iter().any(|&member| gain[member] > honest[member]);
            assert!(
                !(none_worse && one_better),
                "{plan:?} {values:?}: {group:?} bid {deviation:?}"
            );
        }
    }
}

// Against every subset of the bidders: the houses connected can all pay their prices together,
// and every other set that can is among them.
#[test]
fn the_line_reaches_the_largest_set_that_can_pay() {
    let mut rng = Rng::new(3);
    for _ in 0..INSTANCES {
        let (plan, bids) = instance(&mut rng);
        let outcome = connect(&plan, &bids);
        let connected: Vec<bool> = outcome.prices.0.iter().map(Option::is_some).collect();
        let bidders: Vec<usize> = (0..plan.len()).filter(|&i| bids[i].is_some()).collect();
        for subset in 0..1_u32 << bidders.len() {
            let mut members = vec![false; plan.len()];
            for (bit, &house) in bidders.iter().enumerate() {
                members[house] = subset >> bit & 1 == 1;
            }
            let subset_prices = prices(&plan, &members);
            let can_pay = (0..plan.len()).all(|i| !members[i] || bids[i] >= Some(subset_prices[i]));
            if can_pay {
                assert!(
                    (0..plan.len()).all(|i| !members[i] || connected[i]),
                    "{plan:?} {bids:?}: {members:?} can pay, but only {connected:?} is connected"
                );
            }
            if members == connected {
                assert!(can_pay, "{plan:?} {bids:?}: {connected:?} cannot pay");
            }
        }
    }
}

// Each connected house pays at most its bid. The builder is paid at least what it builds costs,
// and less than a unit more per connected house per segment built.
#[test]
fn the_builder_is_paid_at_least_its_cost() {
    let mut rng = Rng::new(4);
    for _ in 0..INSTANCES {
        let (plan, bids) = instance(&mut rng);
        let outcome = connect(&plan, &bids);
        for (bid, price) in bids.iter().zip(&outcome.prices.0) {
            assert!(price.is_none_or(|price| bid >= &Some(price)));
        }
        // How many connected houses are beyond each segment.
        let mut beyond: Vec<u128> = outcome
            .prices
            .0
            .iter()
            .map(|p| u128::from(p.is_some()))
            .collect();
        for (i, segment) in plan.iter().enumerate().rev() {
            if let Some(from) = segment.from {
                beyond[to_index(from)] += beyond[i];
            }
        }
        let cost: u128 = plan
            .iter()
            .zip(&beyond)
            .filter(|&(_, &houses)| houses > 0)
            .map(|(segment, _)| u128::from(segment.cost))
            .sum();
        assert_eq!(outcome.cost, cost);
        assert!(outcome.revenue >= cost);
        assert!(outcome.revenue - cost < beyond.iter().sum::<u128>().max(1));
    }
}

// Connecting one more house never raises the price of a house already connected.
#[test]
fn a_new_house_never_raises_a_price() {
    let mut rng = Rng::new(5);
    for _ in 0..INSTANCES {
        let (plan, _) = instance(&mut rng);
        let mut members: Vec<bool> = (0..plan.len()).map(|_| rng.one_in(2)).collect();
        let before = prices(&plan, &members);
        let newcomer = rng.index(plan.len());
        members[newcomer] = true;
        let after = prices(&plan, &members);
        for i in (0..plan.len()).filter(|&i| members[i] && i != newcomer) {
            assert!(
                after[i] <= before[i],
                "{plan:?} {members:?}: {newcomer} raised {i}"
            );
        }
    }
}

// The price of truthfulness and an exact budget: three houses value a 100 segment at 110 in all,
// but at 34 each, two cannot pay, and then the third cannot pay 100 alone. It is not built.
#[test]
fn a_segment_worth_building_can_go_unbuilt() {
    let plan = [
        segment_from(None, 100, None),
        segment_from(Some(0), 0, Some(who("ana"))),
        segment_from(Some(0), 0, Some(who("ben"))),
        segment_from(Some(0), 0, Some(who("cal"))),
    ];
    let outcome = connect(&plan, &[None, Some(70), Some(20), Some(20)]);
    assert!(outcome.prices.0.iter().all(Option::is_none));
    assert_eq!((outcome.cost, outcome.revenue), (0, 0));
}

// A full outcome is returned by `settle`, `preview` and `outcome`, so it must fit the chain's 1 KiB
// limit on a returned value.
#[test]
fn a_full_outcome_fits_a_return() {
    // A chain of segments, each costing as much as a full plan allows, so that the prices are as
    // long as they can be.
    let cost = u64::MAX / u64::from(MAX_SEGMENTS);
    let plan: Vec<Segment> = (0..MAX_SEGMENTS)
        .map(|i| segment_from(i.checked_sub(1), cost, Some(who(&format!("house{i}")))))
        .collect();
    let bids = vec![Some(u64::MAX); plan.len()];
    let outcome = connect(&plan, &bids);
    assert!(outcome.prices.0.iter().all(Option::is_some));
    assert_eq!(xdr::cxs::encode(&outcome).unwrap().len(), 656);
}
