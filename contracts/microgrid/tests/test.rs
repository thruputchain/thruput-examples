mod common;

use common::*;
use microgrid::flow::SHIFT_ONE;
use microgrid::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

const BIG: u64 = 1_000_000;

// The ring with every line at `BIG` but line `l`, at `limit`.
fn ring_with(l: usize, limit: u64) -> Terms {
    let mut limits = [BIG; 4];
    limits[l] = limit;
    ring(limits)
}

fn state(flow: i128, forward: i128, backward: i128) -> LineState {
    LineState {
        flow,
        forward,
        backward,
    }
}

#[test]
fn a_trade_pays_for_the_energy_and_for_every_line_it_crosses() {
    let f = Fixture::new(ring([1_200; 4]), &[("alice", 1), ("bob", 2)]);
    f.open(NEXT);
    f.offer("alice", NEXT, 3, 2_000);
    f.next();

    let alice = f.native(&addr("alice"));
    let bob = f.native(&addr("bob"));
    let operator = f.native(&f.operator);

    // 800 W for the hour at 3 a watt-hour. Three quarters of it, 600 W, crosses line 1 from bus 1
    // to bus 2; a quarter, 200 W, goes back over line 0, 3 and 2. That is 1,200 W on the lines for
    // an hour, at a tariff of 1 a watt-hour.
    let cost = f.buy("bob", NEXT, "alice", 800, 3);
    assert_eq!(
        cost,
        Cost {
            energy: 2_400,
            network: 1_200
        }
    );
    f.next();
    assert_eq!(f.native(&addr("alice")) - alice, 2_400);
    assert_eq!(bob - f.native(&addr("bob")), 3_600);
    assert_eq!(f.native(&f.operator) - operator, 1_200);

    assert_eq!(f.line(NEXT, 1), state(600, 600, 1_800));
    for l in [0, 2, 3] {
        assert_eq!(f.line(NEXT, l), state(-200, 1_400, 1_000));
    }
    assert_eq!(
        f.offer_of("alice", NEXT),
        Offer {
            price: 3,
            watts: 1_200
        }
    );
}

#[test]
fn a_trade_can_fill_a_line_that_neither_end_is_on() {
    // Line 3 joins buses 3 and 0. A trade from bus 1 to bus 2 sends a quarter of its watts over
    // it, so a limit of 100 W there caps the trade at 400 W.
    let f = Fixture::new(ring_with(3, 100), &[("alice", 1), ("bob", 2), ("carol", 2)]);
    f.open(NEXT);
    f.offer("alice", NEXT, 1, 2_000);
    f.next();

    let seller = addr("alice");
    f.refused("bob", MicrogridError::LineFull, move |c| {
        c.try_buy(NEXT, &seller, 404, 1).unwrap_err()
    });
    f.buy("bob", NEXT, "alice", 400, 1);
    f.next();
    assert_eq!(f.line(NEXT, 3), state(-100, 200, 0));
    // Line 1, the one between them, has room for more, but the trade does not fit.
    assert_eq!(
        f.line(NEXT, 1),
        state(300, BIG as i128 - 300, BIG as i128 + 300)
    );
    f.refused("carol", MicrogridError::LineFull, move |c| {
        c.try_buy(NEXT, &seller, 4, 1).unwrap_err()
    });
}

#[test]
fn a_crowd_buys_in_one_block_and_every_trade_lands() {
    let buyers = names("buyer", 40);
    let mut meters: Vec<(&str, u32)> = vec![("alice", 1), ("dave", 3)];
    meters.extend(
        buyers
            .iter()
            .enumerate()
            .map(|(i, b)| (b.as_str(), 2 + (i % 2) as u32)),
    );
    let f = Fixture::new(ring([BIG; 4]), &meters);
    f.open(NEXT);
    f.offer("alice", NEXT, 2, 10_000);
    f.offer("dave", NEXT, 3, 10_000);
    f.next();

    // Forty buyers at buses 2 and 3, each buying from both sellers, in one block: none of them
    // waits for another.
    let txs = buyers
        .iter()
        .map(|b| {
            f.pending(b, |c| {
                c.buy(NEXT, &addr("alice"), 10, 2);
                c.buy(NEXT, &addr("dave"), 20, 3);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 40);
    f.next();
    assert_eq!(f.offer_of("alice", NEXT).watts, 10_000 - 400);
    assert_eq!(f.offer_of("dave", NEXT).watts, 10_000 - 800);

    // Each line carries the sum of what every trade put on it.
    let shifts = shift_factors(&ring([BIG; 4]));
    for l in 0..4u32 {
        let mut total = 0i128;
        for i in 0..buyers.len() {
            let to = &shifts[2 + i % 2];
            let line = l as usize;
            total += 10 * i128::from(shifts[1][line] - to[line]);
            total += 20 * i128::from(shifts[3][line] - to[line]);
        }
        assert_eq!(f.line(NEXT, l).flow, total / i128::from(SHIFT_ONE));
    }
}

#[test]
fn a_block_that_would_overload_a_line_is_trimmed_to_fit() {
    let buyers = names("buyer", 20);
    let mut meters: Vec<(&str, u32)> = vec![("alice", 1)];
    meters.extend(buyers.iter().map(|b| (b.as_str(), 2)));
    // Line 1 takes 900 W, and each 100 W trade from bus 1 to bus 2 puts 75 W on it: room for 12.
    let f = Fixture::new(ring_with(1, 900), &meters);
    f.open(NEXT);
    f.offer("alice", NEXT, 1, 10_000);
    f.next();

    let txs = buyers
        .iter()
        .map(|b| {
            f.pending(b, |c| {
                c.buy(NEXT, &addr("alice"), 100, 1);
            })
        })
        .collect();
    let results = commit_all(txs);
    assert_eq!(admitted(&results), 12);
    // The first twelve fill the line, and the runtime turns the rest away.
    assert!(results[..12].iter().all(|r| *r == TryCommitResult::Ok));
    f.next();
    assert_eq!(f.line(NEXT, 1), state(900, 0, 1_800));
    // Only what landed was sold.
    assert_eq!(f.offer_of("alice", NEXT).watts, 10_000 - 1_200);
    let seller = addr("alice");
    f.refused("buyer-0", MicrogridError::LineFull, move |c| {
        c.try_buy(NEXT, &seller, 1, 1).unwrap_err()
    });
}

#[test]
fn power_sent_back_across_a_full_line_makes_room_from_the_next_block() {
    let f = Fixture::new(
        ring_with(1, 900),
        &[("alice", 1), ("bob", 2), ("dave", 2), ("erin", 1)],
    );
    f.open(NEXT);
    f.offer("alice", NEXT, 1, 10_000);
    f.offer("dave", NEXT, 1, 10_000);
    f.next();
    f.buy("bob", NEXT, "alice", 1_200, 1);
    f.next();
    assert_eq!(f.line(NEXT, 1), state(900, 0, 1_800));

    // Erin, at bus 1, buys 400 W from Dave, at bus 2: 300 W the other way over line 1. It lands
    // on a full line, and leaves 300 W of room toward bus 2, from the next block.
    f.buy("erin", NEXT, "dave", 400, 1);
    let seller = addr("alice");
    f.refused("bob", MicrogridError::LineFull, move |c| {
        c.try_buy(NEXT, &seller, 4, 1).unwrap_err()
    });
    f.next();
    assert_eq!(f.line(NEXT, 1), state(600, 300, 1_500));

    // Both trades last the whole period, so Bob can count on Erin's.
    f.buy("bob", NEXT, "alice", 400, 1);
    f.next();
    assert_eq!(f.line(NEXT, 1), state(900, 0, 1_800));
}

#[test]
fn a_seller_cannot_be_oversold() {
    let buyers = names("buyer", 5);
    let mut meters: Vec<(&str, u32)> = vec![("alice", 1)];
    meters.extend(buyers.iter().map(|b| (b.as_str(), 2)));
    let f = Fixture::new(ring([BIG; 4]), &meters);
    f.open(NEXT);
    f.offer("alice", NEXT, 1, 300);
    f.next();

    let txs = buyers
        .iter()
        .map(|b| {
            f.pending(b, |c| {
                c.buy(NEXT, &addr("alice"), 100, 1);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 3);
    f.next();
    assert_eq!(f.offer_of("alice", NEXT).watts, 0);
    // The lines carry only what was sold.
    assert_eq!(f.line(NEXT, 1).flow, 225);
    let seller = addr("alice");
    f.refused("buyer-0", MicrogridError::NotEnoughWatts, move |c| {
        c.try_buy(NEXT, &seller, 1, 1).unwrap_err()
    });
}

#[test]
fn a_withdrawal_and_buys_take_from_the_same_watts() {
    for reversed in [false, true] {
        let f = Fixture::new(ring([BIG; 4]), &[("alice", 1), ("bob", 2), ("carol", 2)]);
        f.open(NEXT);
        f.offer("alice", NEXT, 1, 300);
        f.next();

        let mut txs = vec![
            f.pending("alice", |c| c.withdraw(NEXT, 200)),
            f.pending("bob", |c| {
                c.buy(NEXT, &addr("alice"), 100, 1);
            }),
            f.pending("carol", |c| {
                c.buy(NEXT, &addr("alice"), 100, 1);
            }),
        ];
        if reversed {
            txs.reverse();
        }
        let results = commit_all(txs);
        assert_eq!(
            results
                .iter()
                .map(|r| *r == TryCommitResult::Ok)
                .collect::<Vec<_>>(),
            [true, true, false]
        );
        f.next();
        // The withdrawal went first and landed, or went last and did not.
        let left = if reversed { 100 } else { 0 };
        assert_eq!(f.offer_of("alice", NEXT).watts, left);
    }
}

#[test]
fn a_new_price_holds_from_the_next_block_and_buyers_set_their_limit() {
    let f = Fixture::new(ring([BIG; 4]), &[("alice", 1), ("bob", 2), ("carol", 2)]);
    f.open(NEXT);
    f.offer("alice", NEXT, 3, 1_000);
    f.next();

    // A new price and a buy in one block: the buy pays the old price.
    let txs = vec![
        f.pending("alice", |c| c.offer(NEXT, 5, 0)),
        f.pending("bob", |c| {
            assert_eq!(c.buy(NEXT, &addr("alice"), 100, 3).energy, 300);
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.next();

    let seller = addr("alice");
    f.refused("carol", MicrogridError::PriceMoved, move |c| {
        c.try_buy(NEXT, &seller, 100, 3).unwrap_err()
    });
    assert_eq!(f.buy("carol", NEXT, "alice", 100, 5).energy, 500);
}

#[test]
fn trading_closes_when_the_period_starts_and_its_storage_can_then_go() {
    let f = Fixture::new(ring([BIG; 4]), &[("alice", 1), ("bob", 2)]);
    let seller = addr("alice");
    f.refused("alice", MicrogridError::PeriodNotOpen, |c| {
        c.try_offer(NEXT, 1, 100).unwrap_err()
    });
    f.open(NEXT);
    f.offer("alice", NEXT, 1, 1_000);
    f.next();
    f.buy("bob", NEXT, "alice", 100, 1);
    f.refused("stranger", MicrogridError::PeriodNotStarted, |c| {
        c.try_close(NEXT).unwrap_err()
    });
    f.refused("stranger", MicrogridError::PeriodNotStarted, move |c| {
        c.try_clear(&seller, NEXT).unwrap_err()
    });

    // The period starts: its trades are settled, and no more can be made.
    f.at(HOUR);
    f.refused("bob", MicrogridError::PeriodStarted, move |c| {
        c.try_buy(NEXT, &seller, 100, 1).unwrap_err()
    });
    f.refused("alice", MicrogridError::PeriodStarted, |c| {
        c.try_offer(NEXT, 1, 100).unwrap_err()
    });
    f.refused("alice", MicrogridError::PeriodStarted, |c| {
        c.try_withdraw(NEXT, 100).unwrap_err()
    });
    f.refused("operator", MicrogridError::PeriodStarted, |c| {
        c.try_open(NEXT).unwrap_err()
    });

    // Anyone may delete its rooms and offers now.
    f.call("stranger", |c| c.close(NEXT));
    f.call("stranger", move |c| c.clear(&seller, NEXT));
    f.next();
    assert!(!f.is_open(NEXT));
    assert_eq!(f.offer_of("alice", NEXT), Offer::default());
    f.refused("stranger", MicrogridError::PeriodNotOpen, |c| {
        c.try_close(NEXT).unwrap_err()
    });
    f.refused("stranger", MicrogridError::NoOffer, move |c| {
        c.try_clear(&seller, NEXT).unwrap_err()
    });
}

#[test]
fn only_the_operator_registers_meters_and_opens_periods() {
    let f = Fixture::new(ring([BIG; 4]), &[("alice", 1)]);
    let stranger = addr("stranger");
    f.refused("stranger", MicrogridError::NotOperator, move |c| {
        c.try_register(&stranger, 1).unwrap_err()
    });
    f.refused("stranger", MicrogridError::NotOperator, |c| {
        c.try_open(NEXT).unwrap_err()
    });
    f.refused("operator", MicrogridError::NoSuchBus, move |c| {
        c.try_register(&stranger, 4).unwrap_err()
    });
    f.refused("operator", MicrogridError::InvalidAmount, |c| {
        c.try_open(u64::MAX).unwrap_err()
    });

    // Two opens of one period in one block set the same rooms, and both land. Later, it is open.
    let txs = vec![
        f.pending("operator", |c| c.open(NEXT)),
        f.pending("operator", |c| c.open(NEXT)),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.next();
    assert!(f.is_open(NEXT));
    assert_eq!(f.line(NEXT, 0), state(0, BIG as i128, BIG as i128));
    f.refused("operator", MicrogridError::AlreadyOpen, |c| {
        c.try_open(NEXT).unwrap_err()
    });

    // A meter moves when the operator moves it.
    let alice = addr("alice");
    f.call("operator", move |c| c.register(&alice, 3));
    f.next();
    assert_eq!(
        f.call("viewer", move |c| c.meter(&alice))
            .assert_return_as::<u32>(),
        3
    );
}

#[test]
fn meters_trade_from_where_they_are_wired() {
    let f = Fixture::new(ring([BIG; 4]), &[("alice", 1), ("bob", 2), ("frank", 1)]);
    f.open(NEXT);
    f.offer("alice", NEXT, 2, 1_000);
    f.next();
    let alice = addr("alice");
    let stranger = addr("stranger");

    f.refused("stranger", MicrogridError::NotAMeter, move |c| {
        c.try_buy(NEXT, &alice, 100, 2).unwrap_err()
    });
    f.refused("bob", MicrogridError::NotAMeter, move |c| {
        c.try_buy(NEXT, &stranger, 100, 2).unwrap_err()
    });
    f.refused("stranger", MicrogridError::NotAMeter, |c| {
        c.try_offer(NEXT, 2, 100).unwrap_err()
    });
    f.refused("alice", MicrogridError::SelfTrade, move |c| {
        c.try_buy(NEXT, &alice, 100, 2).unwrap_err()
    });
    let bob = addr("bob");
    f.refused("alice", MicrogridError::NoOffer, move |c| {
        c.try_buy(NEXT, &bob, 100, 2).unwrap_err()
    });
    for watts in [0, MAX_WATTS + 1] {
        f.refused("bob", MicrogridError::InvalidAmount, move |c| {
            c.try_buy(NEXT, &alice, watts, 2).unwrap_err()
        });
    }
    f.refused("alice", MicrogridError::InvalidAmount, |c| {
        c.try_offer(NEXT, 0, 100).unwrap_err()
    });
    f.refused("alice", MicrogridError::NotEnoughWatts, |c| {
        c.try_withdraw(NEXT, 1_001).unwrap_err()
    });

    // Neighbours on one bus use no line, and pay nothing for the lines.
    assert_eq!(
        f.buy("frank", NEXT, "alice", 100, 2),
        Cost {
            energy: 200,
            network: 0
        }
    );
    f.next();
    for l in 0..4 {
        assert_eq!(f.line(NEXT, l).flow, 0);
    }
}

// Deploy a second grid from the same code, and try to build it from `terms`.
fn build_refused(f: &Fixture, terms: Terms) -> Option<MicrogridError> {
    let hash = f.hash;
    let r = f.env.transact(|tx| {
        tx.call(&addr("operator")).run(AssertUnwindSafe(|| {
            let grid = deploy_contract(&sha256_static!("another"), &hash);
            MicrogridClient::new(&grid)
                .try_initialize(terms)
                .unwrap_err()
                .try_as::<MicrogridError>()
        }))
    });
    r.assert_success();
    r.assert_return_as()
}

#[test]
fn grids_and_terms_that_are_not_one_are_refused() {
    let f = Fixture::new(ring([BIG; 4]), &[]);
    f.refused("operator", MicrogridError::AlreadyInitialized, |c| {
        c.try_initialize(ring([BIG; 4])).unwrap_err()
    });

    let mut short = ring([BIG; 4]);
    short.period_secs = MIN_PERIOD_SECS - 1;
    let mut long = ring([BIG; 4]);
    long.period_secs = MAX_PERIOD_SECS + 1;
    let cases = [
        (ring([BIG, BIG, 0, BIG]), MicrogridError::InvalidTerms),
        (
            ring([BIG, MAX_WATTS + 1, BIG, BIG]),
            MicrogridError::InvalidTerms,
        ),
        (short, MicrogridError::InvalidTerms),
        (long, MicrogridError::InvalidTerms),
        (
            terms(4, vec![line(0, 1, 1, 1), line(2, 3, 1, 1)]),
            MicrogridError::Disconnected,
        ),
        (
            terms(2, vec![line(0, 2, 1, 1)]),
            MicrogridError::InvalidGrid,
        ),
        (
            terms(2, vec![line(0, 1, 0, 1)]),
            MicrogridError::InvalidGrid,
        ),
        (
            terms(17, vec![line(0, 1, 1, 1)]),
            MicrogridError::InvalidGrid,
        ),
    ];
    for (terms, error) in cases {
        let f = Fixture::new(ring([BIG; 4]), &[]);
        assert_eq!(build_refused(&f, terms), Some(error));
    }
}

#[test]
fn across_a_large_grid_every_line_stays_within_its_limit() {
    // The largest grid, with low limits, and a meter at every bus. In each block, every meter
    // buys from the meter some way round the grid from it, so many trades load the same lines,
    // some of them against each other.
    let mut t = largest();
    for (l, line) in t.lines.0.iter_mut().enumerate() {
        line.limit = 400 + 200 * (l as u64 % 5);
    }
    let meters = names("meter", 16);
    let at: Vec<(&str, u32)> = meters
        .iter()
        .enumerate()
        .map(|(bus, m)| (m.as_str(), bus as u32))
        .collect();
    let f = Fixture::new(t.clone(), &at);
    f.open(NEXT);
    for m in &meters {
        f.offer(m, NEXT, 1, BIG);
    }
    f.next();

    let shifts = shift_factors(&t);
    let mut flows = vec![0i128; t.lines.len()];
    let (mut landed, mut refused, mut trimmed) = (0, 0, 0);
    for round in 1..=6usize {
        // The trades the contract lets through, by buyer: those that fit the lines as of the
        // block's start, each on its own.
        let mut txs = Vec::new();
        for buyer in 0..16usize {
            let seller = (buyer + round * 3) % 16;
            let watts = 500 + 100 * ((buyer * round) % 7) as u64;
            let from = addr(&meters[seller]);
            match f.attempt(&meters[buyer], move |c| {
                c.buy(NEXT, &from, watts, 1);
            }) {
                Some(tx) => txs.push((buyer, seller, watts, tx)),
                None => refused += 1,
            }
        }
        let (trades, handlers): (Vec<_>, Vec<_>) = txs
            .into_iter()
            .map(|(buyer, seller, watts, tx)| ((buyer, seller, watts), tx))
            .unzip();
        // And of those, the ones the runtime admits together.
        for ((buyer, seller, watts), result) in trades.into_iter().zip(commit_all(handlers)) {
            if result != TryCommitResult::Ok {
                trimmed += 1;
                continue;
            }
            landed += 1;
            for (l, flow) in flows.iter_mut().enumerate() {
                *flow += i128::from(watts) * i128::from(shifts[seller][l] - shifts[buyer][l]);
            }
        }
        f.next();
        for (l, line) in t.lines.iter().enumerate() {
            let s = f.line(NEXT, l as u32);
            assert_eq!(s.flow, flows[l] / i128::from(SHIFT_ONE), "line {l}");
            assert!(s.flow.abs() <= i128::from(line.limit), "line {l}: {s:?}");
            assert!(s.forward >= 0 && s.backward >= 0, "line {l}: {s:?}");
        }
    }
    // Some trades landed. The contract turned away some that could not fit on their own, and the
    // runtime some that did not fit with the rest of their block.
    println!("{landed} landed, {refused} refused, {trimmed} trimmed");
    assert!(landed > 16 && refused > 0 && trimmed > 0);
}

#[test]
fn buys_store_nothing_and_closing_returns_what_opening_stored() {
    let buyers = names("buyer", 10);
    let mut meters: Vec<(&str, u32)> = vec![("alice", 1)];
    meters.extend(buyers.iter().map(|b| (b.as_str(), 2)));
    let f = Fixture::with(Storage::Priced, Code::Native, ring([BIG; 4]), &meters);

    let before_open = f.native(&f.grid);
    f.open(NEXT);
    f.next();
    let opened = f.native(&f.grid);
    assert!(opened < before_open, "opening a period stores its rooms");
    f.offer("alice", NEXT, 1, BIG);
    f.next();
    let offered = f.native(&f.grid);
    assert!(offered < opened, "an offer stores its price and watts");

    let txs = buyers
        .iter()
        .map(|b| {
            f.pending(b, |c| {
                c.buy(NEXT, &addr("alice"), 100, 1);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 10);
    f.next();
    assert_eq!(f.native(&f.grid), offered, "buys store nothing new");

    f.at(HOUR);
    f.call("stranger", |c| c.close(NEXT));
    f.next();
    assert_eq!(f.native(&f.grid) - offered, before_open - opened);
    let alice = addr("alice");
    f.call("stranger", move |c| c.clear(&alice, NEXT));
    f.next();
    assert_eq!(f.native(&f.grid), before_open);
}
