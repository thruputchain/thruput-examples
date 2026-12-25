//! The solver against brute force, and the properties of VCG prices: on their own, without a
//! chain. `cargo test -p allotment --test solve`.

mod common;

use allotment::solve::{Award, Bid, Solution, best_welfare, solve};
use common::{Rng, bid};

// Each winner's bid index and price.
fn prices(solution: &Solution) -> Vec<(usize, i128)> {
    solution
        .awards
        .iter()
        .map(|&Award { bid_index, price }| (bid_index, price))
        .collect()
}

// An instance small enough for brute force, with small values, so that ties are common.
fn instance(rng: &mut Rng) -> (Vec<Bid>, Vec<i128>) {
    let lots = 1 + rng.below(6) as u32;
    let reserves = (0..lots).map(|_| rng.below(4) as i128).collect();
    let bids = (0..rng.below(9))
        .map(|_| Bid {
            bundle: 1 + rng.below((1 << lots) - 1) as u32,
            value: 1 + rng.below(12) as i128,
        })
        .collect();
    (bids, reserves)
}

// The welfare of selling to the bids in `chosen` (a set of bid indices), or `None` if two of them
// share a lot.
fn welfare_of(bids: &[Bid], reserves: &[i128], chosen: u32) -> Option<i128> {
    let mut sold = 0;
    let mut welfare = 0;
    for (k, bid) in bids.iter().enumerate() {
        if chosen >> k & 1 == 1 {
            if sold & bid.bundle != 0 {
                return None;
            }
            sold |= bid.bundle;
            welfare += bid.value;
        }
    }
    let kept = (0..reserves.len()).filter(|&lot| sold >> lot & 1 == 0);
    Some(welfare + kept.map(|lot| reserves[lot]).sum::<i128>())
}

// Every packing, by trying every set of bids, with the bids in `skip` left out.
fn packings(bids: &[Bid], reserves: &[i128], skip: u32) -> Vec<(u32, i128)> {
    (0..1u32 << bids.len())
        .filter(|chosen| chosen & skip == 0)
        .filter_map(|chosen| welfare_of(bids, reserves, chosen).map(|w| (chosen, w)))
        .collect()
}

fn best_by_brute_force(bids: &[Bid], reserves: &[i128], skip: u32) -> i128 {
    packings(bids, reserves, skip)
        .into_iter()
        .map(|(_, w)| w)
        .max()
        .unwrap()
}

#[test]
fn the_solver_finds_the_best_packing() {
    let mut rng = Rng(0x5eed);
    for _ in 0..2_000 {
        let (bids, reserves) = instance(&mut rng);
        let solution = solve(&bids, &reserves);
        assert_eq!(solution.welfare, best_by_brute_force(&bids, &reserves, 0));

        // The winners are a packing, and it reaches the best welfare.
        let chosen = solution.awards.iter().map(|a| 1 << a.bid_index).sum();
        assert_eq!(welfare_of(&bids, &reserves, chosen), Some(solution.welfare));

        // The table holds the best welfare of every set of lots, not just of all of them.
        let mut table = vec![0; 1 << reserves.len()];
        best_welfare(&bids, &reserves, None, &mut table);
        for set in 0..table.len() as u32 {
            let inside: Vec<Bid> = bids
                .iter()
                .copied()
                .filter(|bid| bid.bundle & !set == 0)
                .collect();
            let reserves_inside: Vec<i128> = (0..reserves.len())
                .map(|lot| {
                    if set >> lot & 1 == 1 {
                        reserves[lot]
                    } else {
                        0
                    }
                })
                .collect();
            assert_eq!(
                table[set as usize],
                best_by_brute_force(&inside, &reserves_inside, 0)
            );
        }
    }
}

#[test]
fn prices_are_the_harm_each_winner_does() {
    let mut rng = Rng(0xc1a2);
    for _ in 0..2_000 {
        let (bids, reserves) = instance(&mut rng);
        let solution = solve(&bids, &reserves);
        for &Award {
            bid_index: bid,
            price,
        } in &solution.awards
        {
            let without = best_by_brute_force(&bids, &reserves, 1 << bid);
            let others_now = solution.welfare - bids[bid].value;
            assert_eq!(price, without - others_now);

            // Never more than the bid, never less than the bundle's reserves.
            let bundle = bids[bid].bundle;
            let floor: i128 = (0..reserves.len())
                .filter(|&lot| bundle >> lot & 1 == 1)
                .map(|lot| reserves[lot])
                .sum();
            assert!(floor <= price && price <= bids[bid].value);
        }
    }
}

// What bidding `report` instead of its value gets a bidder: its value less its price if it wins,
// nothing if it loses.
fn payoff(bids: &[Bid], reserves: &[i128], bidder: usize, report: i128) -> i128 {
    let mut reported = bids.to_vec();
    reported[bidder].value = report;
    let solution = solve(&reported, reserves);
    solution
        .awards
        .iter()
        .find(|award| award.bid_index == bidder)
        .map_or(0, |award| bids[bidder].value - award.price)
}

#[test]
fn no_bid_beats_the_truth() {
    let mut rng = Rng(0x7a17);
    for _ in 0..500 {
        let (bids, reserves) = instance(&mut rng);
        for bidder in 0..bids.len() {
            let truth = payoff(&bids, &reserves, bidder, bids[bidder].value);
            assert!(truth >= 0);
            for report in 1..=2 * bids[bidder].value + 2 {
                assert!(payoff(&bids, &reserves, bidder, report) <= truth);
            }
        }
    }
}

// When several packings tie for the best, any of them would do: every bidder's payoff is the same
// in each, and so is the seller's.
#[test]
fn ties_change_nobodys_payoff() {
    let mut rng = Rng(0x71e5);
    let mut tied = 0;
    for _ in 0..2_000 {
        let (bids, reserves) = instance(&mut rng);
        let solution = solve(&bids, &reserves);
        let payoffs = |chosen: u32| -> Vec<i128> {
            (0..bids.len())
                .map(|k| {
                    if chosen >> k & 1 == 0 {
                        return 0;
                    }
                    let without = best_by_brute_force(&bids, &reserves, 1 << k);
                    bids[k].value - (without - (solution.welfare - bids[k].value))
                })
                .collect()
        };
        let chosen = solution.awards.iter().map(|a| 1 << a.bid_index).sum();
        let ours = payoffs(chosen);
        let best: Vec<u32> = packings(&bids, &reserves, 0)
            .into_iter()
            .filter(|&(_, w)| w == solution.welfare)
            .map(|(c, _)| c)
            .collect();
        if best.len() > 1 {
            tied += 1;
        }
        for other in best {
            assert_eq!(payoffs(other), ours);
        }
    }
    // Small values make ties common: the test is not vacuous.
    assert!(tied > 100);
}

// Two neighbouring lots. Alice needs both. Bob and Carol each want one. Sold one at a time, Alice
// would have to bid on each without knowing whether she would get the other. Here she bids on the
// pair, wins it, and pays what Bob and Carol together offered.
#[test]
fn a_pair_sells_as_a_pair() {
    let bids = [bid(&[0, 1], 10), bid(&[0], 4), bid(&[1], 4)];
    let solution = solve(&bids, &[0, 0]);
    assert_eq!(prices(&solution), [(0, 8)]);
    assert_eq!(solution.welfare, 10);
}

// The threshold problem. Bob and Carol each want one lot, at 10. Alice wants both, also at 10.
// Selling to Bob and Carol is worth 20, so they win. But either one alone could have lost the lot
// and the others would still have reached 10 without them: each does the others no harm, and pays
// nothing. Alice offered 10 and the seller gets 0. Reserves are the seller's floor.
#[test]
fn the_threshold_problem() {
    let bids = [bid(&[0, 1], 10), bid(&[0], 10), bid(&[1], 10)];
    let solution = solve(&bids, &[0, 0]);
    assert_eq!(prices(&solution), [(1, 0), (2, 0)]);

    let solution = solve(&bids, &[3, 3]);
    assert_eq!(prices(&solution), [(1, 3), (2, 3)]);
}

// False names. Alice wants both lots, at 10, and Bob at 8: Alice wins and pays 8. If Alice instead
// bids as two people, each wanting one lot at 10, her two names win, and each does the rest no
// harm: she gets both lots for nothing. VCG cannot tell one bidder from two. Reserves bound what
// she saves.
#[test]
fn false_names_pay_less() {
    let honest = [bid(&[0, 1], 10), bid(&[0, 1], 8)];
    assert_eq!(prices(&solve(&honest, &[0, 0])), [(0, 8)]);

    let two_names = [bid(&[0], 10), bid(&[1], 10), bid(&[0, 1], 8)];
    assert_eq!(prices(&solve(&two_names, &[0, 0])), [(0, 0), (1, 0)]);
    assert_eq!(prices(&solve(&two_names, &[4, 4])), [(0, 4), (1, 4)]);
}

// A bid below its bundle's reserves never wins: keeping the lots is worth more to the seller.
#[test]
fn reserves_keep_lots_from_low_bids() {
    let bids = [bid(&[0, 1], 9), bid(&[2], 2)];
    let solution = solve(&bids, &[5, 5, 1]);
    assert_eq!(prices(&solution), [(1, 1)]);
    assert_eq!(solution.welfare, 5 + 5 + 2);
}

// With no bids, nothing sells, and the welfare is the reserves.
#[test]
fn no_bids_sell_nothing() {
    let solution = solve(&[], &[1, 2, 3]);
    assert!(solution.awards.is_empty());
    assert_eq!(solution.welfare, 6);
}
