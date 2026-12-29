//! The pool end to end, including the same-block cases.

mod common;

use common::*;
use drip::curve::{self, Boundaries, RATE_BITS, State};
use drip::*;
use erc20::ERC20Client;
use std::collections::BTreeMap;
use thruput_sdk::*;

// What the pure walk says a pool on `INTERVAL` and `FEE_BPS` comes to: the reference the contract's
// storage is checked against.
struct Model {
    ending: BTreeMap<u64, [u128; 2]>,
    marks: BTreeMap<u64, [U256; 2]>,
}

impl Boundaries for Model {
    fn ending(&self, boundary: u64) -> [u128; 2] {
        self.ending.get(&boundary).copied().unwrap_or([0, 0])
    }

    fn mark(&mut self, boundary: u64, earned: [U256; 2]) {
        self.marks.insert(boundary, earned);
    }
}

// What an order with `rate` earned between two readings of `earned`.
fn earned_between(rate: u128, from: U256, to: U256) -> i128 {
    i128::try_from(curve::earnings(rate, from, to)).unwrap()
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// One order
/////////////////////////////////////////////////////////////////////////////////////////////////

// Ana sells 10 million of token 0 over four intervals. Her order sells a sliver every block until
// its boundary, and earns exactly what the walk says, less nothing: her last withdrawal pays it
// all and returns what her rate could not sell.
#[test]
fn an_order_sells_a_sliver_every_block() {
    let f = Fixture::new();
    let placed_at = f.now();
    let order = f.place("ana", 1, 0, 10_000_000, 4);
    // It ends at the fourth boundary from here, and sells evenly until then.
    let end = (placed_at / u64::from(INTERVAL) + 4) * u64::from(INTERVAL);
    assert_eq!(order.end, end);
    let blocks = end - placed_at;
    assert_eq!(
        order.rate,
        (10_000_000u128 << RATE_BITS) / u128::from(blocks)
    );
    let sold = i128::try_from(((order.rate * u128::from(blocks)) >> RATE_BITS) + 1).unwrap();
    assert_eq!(order.leftover, 10_000_000 - sold.min(10_000_000));
    assert_eq!(f.pool().rates, [order.rate, 0]);
    let before = f.holdings("ana");

    // Halfway, the order has sold half, and the price has moved half as far.
    f.wait_until(placed_at + blocks / 2);
    let halfway = f.payout("ana", 1);
    assert!(!halfway.ended);
    let unsold_halfway =
        i128::try_from((order.rate * u128::from(blocks - blocks / 2)) >> RATE_BITS).unwrap();
    assert_eq!(halfway.unsold, unsold_halfway + order.leftover);

    f.wait_until(end);
    let payout = f.payout("ana", 1);
    assert!(payout.ended);
    assert_eq!(payout.unsold, order.leftover);

    // The walk, on its own, from the pool as the order found it.
    let expected = f.call("viewer", move |_| {
        let mut state = State {
            time: placed_at,
            reserves: [DEPTH.unsigned_abs(); 2],
            rates: [order.rate, 0],
            earned: [U256::ZERO; 2],
            shares: DEPTH.unsigned_abs(),
            fees_per_share: [U256::ZERO; 2],
        };
        let mut model = Model {
            ending: BTreeMap::from([(end, [order.rate, 0])]),
            marks: BTreeMap::new(),
        };
        curve::advance(&mut state, end, u64::from(INTERVAL), FEE_BPS, &mut model);
        (state, model.marks[&end][0])
    });
    let (state, mark) = expected;
    assert_eq!(
        payout.proceeds,
        earned_between(order.rate, U256::ZERO, mark)
    );
    assert_eq!(
        f.pool().reserves,
        state
            .reserves
            .map(|reserve| i128::try_from(reserve).unwrap())
    );

    // Selling one way, slowly, gets what one swap of all of it would have, but for rounding: a
    // constant-product pool's price depends only on its reserves. 9.97 million after the fee,
    // into 10^9 each way.
    let swap_of_all: i128 = 1_000_000_000 * 9_970_000 / (1_000_000_000 + 9_970_000);
    assert_eq!(payout.proceeds, swap_of_all - 2);

    assert_eq!(f.withdraw("ana", 1), payout);
    assert_eq!(
        f.holdings("ana"),
        [before[0] + order.leftover, before[1] + payout.proceeds]
    );
    assert_eq!(f.call("viewer", |c| c.order(addr("ana"), 1)), None);
    assert_eq!(f.pool().rates, [0, 0]);
}

// Withdrawing along the way pays, in all, what one withdrawal at the end would have, within a unit
// a withdrawal: each takes what has been earned so far.
#[test]
fn withdrawing_along_the_way_adds_up() {
    let once = Fixture::new();
    let often = Fixture::new();
    for f in [&once, &often] {
        f.place("ana", 1, 1, 50_000_000, 6);
        f.place("ben", 1, 0, 20_000_000, 3);
    }
    let mut collected = 0;
    let mut withdrawals = 0;
    loop {
        once.wait(7);
        often.wait(7);
        // The pool in `once` is touched as often, so both walk the same stretches.
        once.call("poker", |c| c.poke());
        once.env.advance_block();
        let payout = often.withdraw("ana", 1);
        collected += payout.proceeds;
        withdrawals += 1;
        if payout.ended {
            break;
        }
    }
    let whole = once.withdraw("ana", 1);
    assert!(whole.ended);
    assert!(
        (whole.proceeds - collected).abs() <= withdrawals + 1,
        "{} {collected}",
        whole.proceeds
    );
    assert!(collected <= whole.proceeds);
}

// Cancelling stops the order: it gets what it earned and what it had not sold, and the pool's
// rates drop at once.
#[test]
fn cancelling_returns_what_was_not_sold() {
    let f = Fixture::new();
    let order = f.place("ana", 7, 0, 30_000_000, 6);
    let before = f.holdings("ana");
    f.wait(17);
    let quoted = f.payout("ana", 7);
    let payout = f.cancel("ana", 7);
    assert_eq!(payout, quoted);
    assert!(!payout.ended);
    assert!(payout.proceeds > 0 && payout.unsold > 0);
    assert_eq!(f.pool().rates, [0, 0]);
    assert_eq!(
        f.holdings("ana"),
        [before[0] + payout.unsold, before[1] + payout.proceeds]
    );
    // Sold and unsold add up to what was placed, but for the fraction of a unit a block the
    // rate could not sell.
    let sold = 30_000_000 - payout.unsold;
    let rate_sold = i128::try_from((order.rate * 18) >> RATE_BITS).unwrap();
    assert!((sold - rate_sold).abs() <= 1, "{sold} {rate_sold}");

    // It is gone, and its boundary no longer counts it.
    f.refused("ana", DripError::NoOrder, |c| c.try_cancel(7).unwrap_err());
    f.refused("ana", DripError::NoOrder, |c| {
        c.try_withdraw(7).unwrap_err()
    });
    f.wait(100);
    assert_eq!(f.pool().rates, [0, 0]);
}

// Two orders, one each way, meet at the pool's price: most of what each sells goes to the other,
// and only their difference moves the price.
#[test]
fn opposite_orders_meet_at_the_price() {
    let f = Fixture::new();
    // In one block, so that they run side by side from the start.
    f.call("ana", |c| c.place(1, 0, 10_000_000, 4));
    f.call("ben", |c| c.place(1, 1, 10_000_000, 4));
    f.wait(50);
    let ana = f.withdraw("ana", 1);
    let ben = f.withdraw("ben", 1);
    // Each gets what they sold, less the fee, at a price of 1, but for rounding: the price never
    // moved.
    for payout in [ana, ben] {
        assert_eq!(payout.proceeds, 9_969_998);
    }
    // The price never moved, and the fee went to the provider, whose shares are all but the locked
    // ones.
    let reserves = f.pool().reserves;
    assert_eq!(reserves[0], reserves[1]);
    let fees = f.call("viewer", |c| c.fees_of(addr("provider")));
    for fee in fees {
        assert!((29_990..=30_000).contains(&fee), "{fees:?}");
    }
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// A crowd at once
/////////////////////////////////////////////////////////////////////////////////////////////////

#[derive(Clone, Copy)]
struct Plan {
    side: u32,
    amount: i128,
    intervals: u32,
}

fn crowd(seed: u64) -> Vec<Plan> {
    let mut rng = Rng(seed);
    (0..CROWD)
        .map(|_| Plan {
            side: u32::try_from(rng.between(0, 1)).unwrap(),
            amount: i128::from(rng.between(1_000_000, 50_000_000)),
            intervals: u32::try_from(rng.between(1, u64::from(MAX_INTERVALS))).unwrap(),
        })
        .collect()
}

// What a fixture comes to: the pool, and every trader's payout.
fn outcome(f: &Fixture) -> (Pool, Vec<Payout>) {
    let payouts = (0..CROWD).map(|k| f.payout(&trader_name(k), 1)).collect();
    (f.pool(), payouts)
}

// The crowd places its orders in one block, then half of it withdraws while the other half
// cancels, a swap goes through and the provider adds liquidity, in another. Committed in
// either order, the blocks leave the pool, and every order, exactly as the other order does.
#[test]
fn a_crowd_trades_in_one_block_in_any_order() {
    let plans = crowd(0xc0de);
    let mut outcomes = Vec::new();
    for reversed in [false, true] {
        let f = Fixture::new();
        let mut block: Vec<_> = (0..CROWD)
            .map(|k| {
                let plan = plans[usize::try_from(k).unwrap()];
                f.pending(&trader_name(k), move |c| {
                    c.place(1, plan.side, plan.amount, plan.intervals);
                })
            })
            .collect();
        if reversed {
            block.reverse();
        }
        for tx in &mut block {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(block);
        f.wait(25);

        let mut block: Vec<_> = (0..CROWD)
            .map(|k| {
                f.pending(&trader_name(k), move |c| {
                    if k % 2 == 0 {
                        c.withdraw(1);
                    } else {
                        c.cancel(1);
                    }
                })
            })
            .chain([
                f.pending("arb", |c| {
                    c.swap(0, 3_000_000, 0);
                }),
                f.pending("ana", |c| {
                    c.place(2, 1, 5_000_000, 2);
                }),
            ])
            .collect();
        if reversed {
            block.reverse();
        }
        for tx in &mut block {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(block);
        f.wait(1);
        let mut deposits = [
            f.pending("provider", |c| {
                c.deposit([2_000_000, 3_000_000], 0);
            }),
            f.pending("ben", |c| {
                c.deposit([1_000_000, 1_000_000], 0);
            }),
        ];
        if reversed {
            deposits.reverse();
        }
        for tx in &mut deposits {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(deposits);
        f.wait(700);
        let even: Vec<u32> = (0..CROWD).filter(|k| k % 2 == 0).collect();
        let payouts: Vec<Payout> = even.iter().map(|&k| f.payout(&trader_name(k), 1)).collect();
        assert!(payouts.iter().all(|payout| payout.ended));
        outcomes.push((f.pool(), payouts, f.payout("ana", 2), f.held()));
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

// Committed one at a time, a block each, the crowd's orders still all land, and the pool ends up
// as the walk computes it. One order a block or sixty-four in one: the contract does the same
// work for each.
#[test]
fn a_crowd_in_one_block_matches_the_walk() {
    let plans = crowd(0xbeef);
    let f = Fixture::new();
    let start = f.now();
    let mut block: Vec<_> = (0..CROWD)
        .map(|k| {
            let plan = plans[usize::try_from(k).unwrap()];
            f.pending(&trader_name(k), move |c| {
                c.place(1, plan.side, plan.amount, plan.intervals);
            })
        })
        .collect();
    for tx in &mut block {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(block);
    f.env.advance_block();

    let orders: Vec<Order> = (0..CROWD)
        .map(|k| {
            let owner = addr(&trader_name(k));
            f.call("viewer", move |c| c.order(owner, 1)).unwrap()
        })
        .collect();
    let mut ending = BTreeMap::new();
    let mut rates = [0u128; 2];
    for order in &orders {
        let side = usize::try_from(order.side).unwrap();
        ending.entry(order.end).or_insert([0u128; 2])[side] += order.rate;
        rates[side] += order.rate;
    }
    assert_eq!(f.pool().rates, rates);

    let last = orders.iter().map(|order| order.end).max().unwrap();
    f.wait_until(last + 5);
    let (pool, payouts) = outcome(&f);
    let (state, marks) = f.call("viewer", move |_| {
        let mut state = State {
            time: start,
            reserves: [DEPTH.unsigned_abs(); 2],
            rates,
            earned: [U256::ZERO; 2],
            shares: DEPTH.unsigned_abs(),
            fees_per_share: [U256::ZERO; 2],
        };
        let mut model = Model {
            ending,
            marks: BTreeMap::new(),
        };
        curve::advance(
            &mut state,
            last + 5,
            u64::from(INTERVAL),
            FEE_BPS,
            &mut model,
        );
        (state, model.marks)
    });
    assert_eq!(
        pool.reserves,
        state
            .reserves
            .map(|reserve| i128::try_from(reserve).unwrap())
    );
    for (order, payout) in orders.iter().zip(&payouts) {
        let side = usize::try_from(order.side).unwrap();
        assert!(payout.ended);
        assert_eq!(
            payout.proceeds,
            earned_between(order.rate, U256::ZERO, marks[&order.end][side])
        );
    }
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// What must not share a block
/////////////////////////////////////////////////////////////////////////////////////////////////

// A swap prices against the reserves the block started with, so two in one block would both. The
// second fails at commit.
#[test]
fn one_swap_a_block() {
    let f = Fixture::new();
    let mut one = f.pending("arb", |c| {
        c.swap(0, 1_000_000, 0);
    });
    let mut two = f.pending("ana", |c| {
        c.swap(0, 1_000_000, 0);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.wait(1);
    // One transaction may swap twice: the second prices against the first.
    let first = f.call("viewer", |c| c.quote(0, 1_000_000));
    let both = f.call("ana", |c| {
        let a = c.swap(0, 1_000_000, 0);
        let b = c.swap(0, 1_000_000, 0);
        (a, b)
    });
    assert_eq!(both.0, first);
    assert!(both.1 < both.0);
}

// Deposits and redemptions share a block with each other and with the block's swap. Those who
// leave are paid in the next block, at the reserves the swap left: exactly what they would have
// got had they redeemed in the block after it.
#[test]
fn liquidity_changes_share_a_block_with_the_swap() {
    // The swap and the deposit in one block, and the redemption in the next.
    let redeem_after = Fixture::new();
    let shares = redeem_after.call("viewer", |c| c.shares_of(addr("provider")));
    redeem_after.call("arb", |c| c.swap(1, 50_000_000, 0));
    redeem_after.call("ben", |c| c.deposit([1_000_000, 1_000_000], 0));
    redeem_after.env.advance_block();
    let expected = redeem_after.leave("provider", shares / 2);

    for reversed in [false, true] {
        let f = Fixture::new();
        let mut block = vec![
            f.pending("arb", |c| {
                c.swap(1, 50_000_000, 0);
            }),
            f.pending("ben", |c| {
                c.deposit([1_000_000, 1_000_000], 0);
            }),
            f.pending("provider", move |c| {
                assert_eq!(c.redeem(shares / 2), 0);
            }),
        ];
        if reversed {
            block.reverse();
        }
        for tx in &mut block {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(block);
        f.wait(1);
        let paid = f.call("provider", |c| c.claim(0));
        assert_eq!(paid, expected);
    }
}

// A redemption beside a swap, if it were paid at once, would let the swap price against reserves
// that are leaving. Paid a block later, the providers who stay are no worse off for the swap than
// if those leaving had waited a block.
#[test]
fn those_who_stay_do_not_pay_for_those_who_leave() {
    let shares = Fixture::new().call("viewer", |c| c.shares_of(addr("provider")));
    let stay_value = |f: &Fixture| {
        let pool = f.pool();
        let k = U256::widening_mul_u128(
            pool.reserves[0].unsigned_abs(),
            pool.reserves[1].unsigned_abs(),
        );
        let root = f.call("viewer", move |_| k.integer_sqrt());
        (root, pool.shares)
    };

    // The provider gives Cy half, and leaves with the rest in the block of a large swap.
    let together = Fixture::new();
    together.call("provider", move |c| c.redeem(shares / 2));
    together.swap("arb", 0, 300_000_000);
    together.wait(1);
    together.call("provider", |c| c.claim(0));
    together.env.advance_block();

    let apart = Fixture::new();
    apart.swap("arb", 0, 300_000_000);
    apart.leave("provider", shares / 2);

    assert_eq!(stay_value(&together), stay_value(&apart));
}

// Two claims of one redemption in a block would each pay it: the runtime lets only one commit.
#[test]
fn a_redemption_is_claimed_once() {
    let f = Fixture::new();
    let batch = f.call("provider", |c| c.redeem(5_000_000));
    f.wait(1);
    f.call("poker", |c| c.poke());
    f.env.advance_block();
    let paid = f.call("viewer", move |c| c.redemption(addr("provider"), batch));
    assert!(paid.is_some_and(|paid| paid[0] > 0 && paid[1] > 0));
    let mut one = f.pending("provider", move |c| {
        c.claim(batch);
    });
    let mut two = f.pending("provider", move |c| {
        c.claim(batch);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert_ne!(two.try_commit_transaction(), TryCommitResult::Ok);
    drop((one, two));
    f.wait(1);
    assert_eq!(
        f.call("viewer", move |c| c.redemption(addr("provider"), batch)),
        None
    );
    f.refused("provider", DripError::NothingToClaim, move |c| {
        c.try_claim(batch).unwrap_err()
    });
}

// Orders, withdrawals and cancels share a block with a swap: none of them moves the reserves the
// swap priced against.
#[test]
fn a_swap_shares_its_block_with_orders() {
    let f = Fixture::new();
    f.place("ana", 1, 0, 5_000_000, 2);
    f.place("ben", 1, 1, 5_000_000, 2);
    f.wait(5);
    let mut block = [
        f.pending("arb", |c| {
            c.swap(0, 2_000_000, 0);
        }),
        f.pending("ana", |c| {
            c.withdraw(1);
        }),
        f.pending("ben", |c| {
            c.cancel(1);
        }),
        f.pending("cy", |c| {
            c.place(1, 0, 3_000_000, 1);
        }),
    ];
    for tx in &mut block {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
}

// Two collections of one order in a block would each pay from the record the block started with.
// The second fails at commit, whatever the two are.
#[test]
fn an_order_is_collected_once_a_block() {
    type Collect = fn(DripClient);
    let collections: [(Collect, Collect); 3] = [
        (|c| _ = c.withdraw(1), |c| _ = c.withdraw(1)),
        (|c| _ = c.withdraw(1), |c| _ = c.cancel(1)),
        (|c| _ = c.cancel(1), |c| _ = c.cancel(1)),
    ];
    for (first, second) in collections {
        let f = Fixture::new();
        f.place("ana", 1, 0, 5_000_000, 3);
        f.wait(12);
        let mut one = f.pending("ana", first);
        let mut two = f.pending("ana", second);
        assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
        assert!(
            conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
        );
    }
}

// Two collections of one provider's fees in a block would each pay from the same mark. The second
// fails at commit.
#[test]
fn fees_are_collected_once_a_block() {
    let f = Fixture::new();
    f.place("ana", 1, 0, 50_000_000, 2);
    f.wait(30);
    let mut one = f.pending("provider", |c| {
        c.collect_fees();
    });
    let mut two = f.pending("provider", |c| {
        c.collect_fees();
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
}

// Two orders with one id in a block would each find the id free.
#[test]
fn an_id_is_taken_once_a_block() {
    let f = Fixture::new();
    let mut one = f.pending("ana", |c| {
        c.place(1, 0, 5_000_000, 3);
    });
    let mut two = f.pending("ana", |c| {
        c.place(1, 1, 5_000_000, 3);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.wait(1);
    f.refused("ana", DripError::OrderExists, |c| {
        c.try_place(1, 0, 5_000_000, 3).unwrap_err()
    });
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Catching up
/////////////////////////////////////////////////////////////////////////////////////////////////

// Orders end at every one of the 64 boundaries ahead, and then nobody touches the pool for a
// million blocks. The next call walks the 64 boundaries, one stretch each, and stops: the rest of
// the gap is free. Every order then collects what the walk marked for it.
#[test]
fn a_long_idle_pool_catches_up_in_one_call() {
    let f = Fixture::new();
    for intervals in 1..=MAX_INTERVALS {
        let side = intervals % 2;
        f.call(&trader_name(intervals - 1), move |c| {
            c.place(1, side, 1_000_000, intervals)
        });
    }
    f.wait(1_000_000);
    f.call("poker", |c| c.poke());
    assert_eq!(f.pool().rates, [0, 0]);
    let mut paid = 0;
    for intervals in 1..=MAX_INTERVALS {
        let payout = f.withdraw(&trader_name(intervals - 1), 1);
        assert!(payout.ended && payout.proceeds > 0);
        paid += payout.proceeds;
    }
    assert!(paid > 60_000_000);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Money
/////////////////////////////////////////////////////////////////////////////////////////////////

// Whatever happens, the pool holds its reserves, all that its orders have not sold and have earned,
// and the fees its provider has earned, none of it collected. When every order is closed and
// every share redeemed, what is left is dust: the fractions of a unit rates could not sell or
// earn, and the locked shares.
#[test]
fn the_pool_always_holds_what_it_owes() {
    let f = Fixture::new();
    let mut rng = Rng(0xdeb7);
    let mut open: Vec<(String, u64)> = Vec::new();
    for round in 0..40u64 {
        for _ in 0..4 {
            let trader = trader_name(u32::try_from(rng.between(0, u64::from(CROWD) - 1)).unwrap());
            match rng.between(0, 5) {
                0..=2 => {
                    let side = u32::try_from(rng.between(0, 1)).unwrap();
                    let amount = i128::from(rng.between(1_000, 40_000_000));
                    let intervals = u32::try_from(rng.between(1, 8)).unwrap();
                    f.place(&trader, round, side, amount, intervals);
                    open.push((trader, round));
                }
                3 if !open.is_empty() => {
                    let at = rng.index_below(open.len());
                    let (owner, id) = open.swap_remove(at);
                    f.cancel(&owner, id);
                }
                4 if !open.is_empty() => {
                    let at = rng.index_below(open.len());
                    let (owner, id) = open[at].clone();
                    if f.withdraw(&owner, id).ended {
                        open.swap_remove(at);
                    }
                }
                _ => {
                    let side = u32::try_from(rng.between(0, 1)).unwrap();
                    f.swap("arb", side, i128::from(rng.between(1, 5_000_000)));
                }
            }
            f.wait(1);
        }
        f.wait(rng.between(1, 15));

        let pool = f.pool();
        let owed = open.iter().fold([0i128; 2], |mut owed, (owner, id)| {
            let order = f.call("viewer", {
                let owner = addr(owner);
                let id = *id;
                move |c| c.order(owner, id).unwrap()
            });
            let payout = f.payout(owner, *id);
            let side = usize::try_from(order.side).unwrap();
            owed[side] += payout.unsold;
            owed[1 - side] += payout.proceeds;
            owed
        });
        let fees = f.call("viewer", |c| c.fees_of(addr("provider")));
        let held = f.held();
        for side in 0..2 {
            assert!(
                held[side] >= pool.reserves[side] + owed[side] + fees[side],
                "round {round}: held {held:?}, reserves {:?}, owed {owed:?}",
                pool.reserves
            );
        }
    }

    // Close everything.
    f.wait(200);
    for (owner, id) in open {
        assert!(f.withdraw(&owner, id).ended);
    }
    let shares = f.call("viewer", |c| c.shares_of(addr("provider")));
    f.leave("provider", shares);
    let pool = f.pool();
    let held = f.held();
    for side in 0..2 {
        // The locked shares' part of the reserves, and dust.
        let locked = pool.reserves[side];
        assert!(locked > 0);
        assert!(held[side] - locked < 1_000, "{held:?} {:?}", pool.reserves);
    }
}

// An order's fee is paid to the shares as each sliver sells, so a provider earns it only while in.
// Ben deposits halfway through Ana's order, and earns his part of the second half's fees. Cy
// deposits after it ends, and earns none.
#[test]
fn a_provider_earns_the_fee_only_while_in() {
    let f = Fixture::new();
    let placed_at = f.now();
    let order = f.place("ana", 1, 0, 100_000_000, 4);
    let halfway = placed_at + (order.end - placed_at) / 2;
    f.wait_until(halfway);
    let (_, bens) = f.call("ben", |c| c.deposit([DEPTH; 2], 0));
    f.wait_until(order.end + 5);
    f.call("cy", |c| c.deposit([DEPTH; 2], 0));
    f.wait(100);

    let fees_of = |name: &str| {
        let owner = addr(name);
        f.call("viewer", move |c| c.fees_of(owner))
    };
    // 0.3% of 100 million, in token 0, the token Ana sells.
    let all = 300_000;
    let (provider, ben, cy) = (fees_of("provider"), fees_of("ben"), fees_of("cy"));
    assert_eq!(cy, [0, 0]);
    assert_eq!([provider[1], ben[1]], [0, 0]);
    assert!(
        (provider[0] + ben[0] - all).abs() <= 2,
        "{provider:?} {ben:?}"
    );
    // Ben earns his part of the shares' fees from halfway on, to within the rounding of the
    // slivers.
    let total = DEPTH + bens;
    let after_halfway = i128::from(order.end - halfway) * all / i128::from(order.end - placed_at);
    let expected = after_halfway * bens / total;
    assert!((ben[0] - expected).abs() <= 2, "{ben:?} {expected}");

    // Collecting pays it, and leaves nothing to collect.
    let before = f.holdings("ben");
    assert_eq!(f.call("ben", |c| c.collect_fees()), ben);
    f.env.advance_block();
    assert_eq!(f.holdings("ben"), [before[0] + ben[0], before[1]]);
    assert_eq!(fees_of("ben"), [0, 0]);
}

// How often the pool is touched does not change what an order gets, or what the shares earn,
// fee and all: one pool is caught up every second, the other only at the end.
#[test]
fn how_often_the_pool_is_touched_does_not_matter() {
    let mut outcomes = Vec::new();
    for every_second in [false, true] {
        // A 1% fee, and an order selling the pool's depth over 100 seconds.
        let f = Fixture::with(INTERVAL, 100, [DEPTH; 2]);
        let order = f.place("ana", 1, 0, DEPTH, 10);
        if every_second {
            while f.now() < order.end {
                f.call("poker", |c| c.poke());
                f.wait(1);
            }
        } else {
            f.wait_until(order.end);
        }
        let payout = f.payout("ana", 1);
        let fees = f.call("viewer", |c| c.fees_of(addr("provider")));
        outcomes.push((payout.proceeds, fees[0], f.pool().reserves));
    }
    let [
        (once, once_fees, once_pool),
        (often, often_fees, often_pool),
    ] = outcomes[..]
    else {
        unreachable!();
    };
    assert!((once - often).abs() <= 100, "{once} {often}");
    assert!(
        (once_fees - often_fees).abs() <= 100,
        "{once_fees} {often_fees}"
    );
    for side in 0..2 {
        assert!(
            (once_pool[side] - often_pool[side]).abs() <= 100,
            "{once_pool:?} {often_pool:?}"
        );
    }
}

// Ana's selling pushes the pool's price away from the market's. In the block where she stops, an
// arbitrageur's swap brings it back: a cancel does not move the reserves a swap prices against, so
// the two share the block.
#[test]
fn arbitrage_brings_the_price_back() {
    let f = Fixture::new();
    f.place("ana", 1, 0, 200_000_000, 8);
    f.wait(40);
    let pushed = f.pool().reserves;
    assert!(pushed[0] > pushed[1] + 150_000_000, "{pushed:?}");
    // The swap that brings `y` up to `√(x·y)`, where the price is 1 again, grossed up for the fee.
    let k = U256::widening_mul_u128(pushed[0].unsigned_abs(), pushed[1].unsigned_abs());
    let root = f.call("viewer", move |_| k.integer_sqrt());
    let needed = i128::try_from(u128::try_from(root).unwrap()).unwrap() - pushed[1];
    let amount_in = needed * 10_000 / (10_000 - i128::from(FEE_BPS));
    let mut block = [
        f.pending("ana", |c| {
            c.cancel(1);
        }),
        f.pending("arb", move |c| {
            c.swap(1, amount_in, 0);
        }),
    ];
    for tx in &mut block {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(block);
    f.env.advance_block();
    // Level again, but for the swap's fee, which stays in the pool.
    let level = f.pool().reserves;
    let fee = needed * i128::from(FEE_BPS) / 10_000;
    assert!((level[0] - level[1]).abs() <= fee + 1_000, "{level:?}");
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Refusals
/////////////////////////////////////////////////////////////////////////////////////////////////

#[test]
fn bad_orders_are_refused() {
    let f = Fixture::new();
    f.refused("ana", DripError::InvalidSide, |c| {
        c.try_place(1, 2, 5_000_000, 3).unwrap_err()
    });
    f.refused("ana", DripError::TooSmall, |c| {
        c.try_place(1, 0, MIN_ORDER - 1, 3).unwrap_err()
    });
    f.refused("ana", DripError::InvalidDuration, |c| {
        c.try_place(1, 0, 5_000_000, 0).unwrap_err()
    });
    f.refused("ana", DripError::InvalidDuration, |c| {
        c.try_place(1, 0, 5_000_000, MAX_INTERVALS + 1).unwrap_err()
    });
    f.refused("ana", DripError::NoOrder, |c| {
        c.try_withdraw(9).unwrap_err()
    });
    // Without an allowance, the token refuses.
    let pool = f.pool;
    let token = f.tokens[0];
    f.call("ana", move |_| {
        ERC20Client::new(&token).adjust_allowance(&pool, -BALANCE)
    });
    f.wait(1);
    f.call("ana", |c| {
        assert!(c.try_place(1, 0, 5_000_000, 3).is_err());
    });
}

#[test]
fn bad_swaps_and_liquidity_are_refused() {
    let f = Fixture::new();
    f.refused("arb", DripError::TooSmall, |c| {
        c.try_swap(0, 0, 0).unwrap_err()
    });
    f.refused("arb", DripError::InvalidSide, |c| {
        c.try_swap(5, 1_000, 0).unwrap_err()
    });
    let quote = f.call("viewer", |c| c.quote(0, 1_000_000));
    f.refused("arb", DripError::Slippage, move |c| {
        c.try_swap(0, 1_000_000, quote + 1).unwrap_err()
    });
    // A swap too small to buy a unit.
    f.refused("arb", DripError::Slippage, |c| {
        c.try_swap(0, 1, 0).unwrap_err()
    });
    f.refused("ben", DripError::TooSmall, |c| {
        c.try_deposit([0, 1_000], 0).unwrap_err()
    });
    f.refused("ben", DripError::Slippage, |c| {
        c.try_deposit([1_000, 1_000], 1_001).unwrap_err()
    });
    f.refused("ben", DripError::TooSmall, |c| c.try_redeem(0).unwrap_err());
    // Ben has no shares to redeem.
    f.call("ben", |c| assert!(c.try_redeem(1_000).is_err()));
    f.refused("ben", DripError::NothingToClaim, |c| {
        c.try_claim(0).unwrap_err()
    });
    // A batch is paid by the first call in a later second, so not in the block it was redeemed in.
    f.call("provider", |c| {
        let batch = c.redeem(1_000);
        let refused = c.try_claim(batch).unwrap_err();
        assert_eq!(refused.try_as::<DripError>(), Some(DripError::NotSettled));
    });
}

// An empty pool takes no orders and no swaps, and its first deposit sets the price.
#[test]
fn an_empty_pool_waits_for_liquidity() {
    let f = Fixture::with(INTERVAL, FEE_BPS, [0, 0]);
    f.refused("ana", DripError::EmptyPool, |c| {
        c.try_place(1, 0, 5_000_000, 3).unwrap_err()
    });
    f.refused("arb", DripError::EmptyPool, |c| {
        c.try_swap(0, 5_000_000, 0).unwrap_err()
    });
    // Too small to lock its shares.
    f.refused("ben", DripError::TooSmall, |c| {
        c.try_deposit([1_000, 1_000], 0).unwrap_err()
    });
    // Two first deposits in one block would each set a price.
    let mut one = f.pending("ben", |c| {
        c.deposit([4_000_000, 1_000_000], 0);
    });
    let mut two = f.pending("cy", |c| {
        c.deposit([1_000_000, 4_000_000], 0);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.wait(1);
    assert_eq!(f.pool().reserves, [4_000_000, 1_000_000]);
    assert_eq!(f.pool().shares, 2_000_000);
    assert_eq!(
        f.call("viewer", |c| c.shares_of(addr("ben"))),
        2_000_000 - LOCKED_SHARES
    );
}

#[test]
fn bad_terms_are_refused() {
    let f = Fixture::new();
    let tokens = f.tokens.map(Address::new);
    let good = Terms {
        tokens,
        interval: INTERVAL,
        fee_bps: FEE_BPS,
        min_order: MIN_ORDER,
    };
    f.refused("creator", DripError::AlreadyInitialized, {
        let good = good.clone();
        move |c| c.try_initialize(good).unwrap_err()
    });
    let bad = [
        Terms {
            tokens: [tokens[0]; 2],
            ..good.clone()
        },
        Terms {
            tokens: [tokens[0], Address::default()],
            ..good.clone()
        },
        Terms {
            interval: 0,
            ..good.clone()
        },
        Terms {
            fee_bps: MAX_FEE_BPS + 1,
            ..good.clone()
        },
        Terms {
            min_order: 0,
            ..good.clone()
        },
    ];
    let code = f.code();
    for (k, terms) in bad.into_iter().enumerate() {
        f.call("creator", move |_| {
            let nonce = SHA256Hash::from([u8::try_from(k).unwrap(); 32]);
            let pool = deploy_contract(&nonce, &code);
            let refused = DripClient::new(&pool).try_initialize(terms).unwrap_err();
            assert_eq!(refused.try_as::<DripError>(), Some(DripError::InvalidTerms));
        });
    }
}

// While a batch of redemptions waits, the views see the pool as the next call will leave it: a
// quote is what the swap gets, and the redemption shows what it will be paid.
#[test]
fn views_include_the_batch_waiting() {
    let f = Fixture::new();
    let shares = f.call("viewer", |c| c.shares_of(addr("provider")));
    let batch = f.call("provider", move |c| c.redeem(shares / 2));
    f.wait(1);
    let quote = f.call("viewer", |c| c.quote(0, 100_000_000));
    let due = f.call("viewer", move |c| c.redemption(addr("provider"), batch));
    assert_eq!(f.swap("arb", 0, 100_000_000), quote);
    assert_eq!(f.call("provider", move |c| c.claim(batch)), due.unwrap());
}

// A view that reads the payout and the pool brings them forward without writing anything.
#[test]
fn views_see_the_pool_as_of_now() {
    let f = Fixture::new();
    f.place("ana", 1, 0, 10_000_000, 2);
    f.wait(7);
    let viewed = (f.pool(), f.payout("ana", 1));
    f.call("poker", |c| c.poke());
    assert_eq!((f.pool(), f.payout("ana", 1)), viewed);
    // `quote` is what the next swap in this block gets.
    let quote = f.call("viewer", |c| c.quote(1, 2_000_000));
    assert_eq!(f.swap("arb", 1, 2_000_000), quote);
    // Past the order's end, before anyone touches the pool: the view finds its mark itself.
    f.wait(50);
    let ended = f.payout("ana", 1);
    assert!(ended.ended);
    assert_eq!(f.withdraw("ana", 1), ended);
}
