mod common;

use allotment::solve::{Bid, MAX_LOTS, MAX_VALUE, solve};
use allotment::*;
use common::{BOND, FEE, Rng, addr, bid, bidder, bidder_name, salt, start};
use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// What each bidder starts with.
const FUNDS: i128 = 1_000_000;
// A deposit that covers any bid the tests make.
const DEPOSIT: i128 = 10_000;

// Sealing runs for a minute, then revealing for a minute. Blocks are a second apart.
const SEALING: TimeSpan = TimeSpan::from_secs(60);
const REVEALING: TimeSpan = TimeSpan::from_secs(60);

fn terms(currency: ContractAddress, reserves: &[i128], seats: u32) -> Terms {
    Terms {
        currency: Address::new(currency),
        reserves: VecM(reserves.to_vec()),
        seats,
        fee: FEE,
        bond: BOND,
        commit_end: start() + SEALING,
        reveal_end: start() + SEALING + REVEALING,
    }
}

fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

struct Fixture {
    env: TestEnvironmentHandle,
    code: MockContract,
    // Kept so that the token stays registered.
    _token_code: MockContract,
    auction: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // An auction of `reserves.len()` lots with `seats` seats, started at `start()` by "seller".
    // A bidder for each seat holds `FUNDS`, and has let the auction take all of it.
    fn new(reserves: &[i128], seats: u32) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let seller = addr("seller");

        env.advance_block_at(start() - TimeSpan::from_secs(2));
        let mut currency = seller;
        env.transact(|tx| {
            tx.call(&seller).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                ERC20MetadataClient::new(&currency).initialize(&seller, None, None, Some(0));
                for k in 0..seats {
                    ERC20Client::new(&currency).mint(&bidder(k), FUNDS);
                }
            }))
        })
        .assert_success();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));

        // The seller deploys and starts the auction in one transaction, so nobody can start it
        // first.
        let terms = terms(currency, reserves, seats);
        let mut auction = seller;
        env.transact(|tx| {
            tx.call(&seller).run(AssertUnwindSafe(|| {
                auction = deploy_contract(&sha256_static!("allotment"), code.as_hash());
                AllotmentClient::new(&auction).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();
        for k in 0..seats {
            env.transact(|tx| {
                tx.call(&bidder(k)).run(AssertUnwindSafe(|| {
                    ERC20Client::new(&currency).adjust_allowance(&auction, FUNDS);
                }))
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            code,
            _token_code: token_code,
            auction,
            currency,
        }
    }

    // Run `f` against the auction as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(AllotmentClient) -> R,
    ) -> TransactResult {
        let auction = self.auction;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(AllotmentClient::new(&auction))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(AllotmentClient) + 'static,
    ) -> MockTransactionHandler {
        let auction = self.auction;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(AllotmentClient::new(&auction))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: AllotmentError,
        f: impl FnOnce(AllotmentClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<AllotmentError>(), Some(error));
        });
    }

    // The commitment that seals `bid` in `seat` for bidder `bidder_index`, with their salt.
    // Computed in a call frame, where the host answers SHA-256.
    fn commitment(&self, seat: u32, bidder_index: u32, bid: Bid) -> SHA256Hash {
        let auction = self.auction;
        let out = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&out);
        self.env
            .transact(|tx| {
                tx.call(&addr("tester")).run(AssertUnwindSafe(move || {
                    *sink.lock().unwrap() = Some(commitment(
                        &auction,
                        seat,
                        &bidder(bidder_index),
                        &bid,
                        &salt(bidder_index),
                    ))
                }))
            })
            .assert_success();
        out.lock().unwrap().take().unwrap()
    }

    // The bidder of the same number as `seat` seals `bid` in it, with `DEPOSIT`.
    fn seal(&self, seat: u32, bid: Bid) {
        let sealed = self.commitment(seat, seat, bid);
        self.call(&bidder_name(seat), move |c| c.seal(seat, sealed, DEPOSIT));
    }

    // The bidder of the same number as `seat` reveals its bid.
    fn reveal(&self, seat: u32, bid: Bid) {
        self.call(&bidder_name(seat), move |c| c.reveal(seat, bid, salt(seat)));
    }

    fn to_revealing(&self) {
        self.env.advance_block_at(start() + SEALING);
    }

    fn to_closing(&self) {
        self.env.advance_block_at(start() + SEALING + REVEALING);
    }

    // Seal every bid, reveal every bid, and close. Bid `k` goes in seat `k`.
    fn run(&self, bids: &[Bid]) -> Outcome {
        for (k, &b) in bids.iter().enumerate() {
            self.seal(k as u32, b);
        }
        self.to_revealing();
        for (k, &b) in bids.iter().enumerate() {
            self.reveal(k as u32, b);
        }
        self.to_closing();
        self.close()
    }

    fn close(&self) -> Outcome {
        let outcome = self
            .call("closer", |c| c.close())
            .assert_return_as::<Outcome>();
        self.env.advance_block();
        outcome
    }

    fn claim(&self, seat: u32) -> i128 {
        self.call("claimer", move |c| c.claim(seat))
            .assert_return_as::<i128>()
    }

    fn outcome(&self) -> Outcome {
        self.call("viewer", |c| c.outcome())
            .assert_return_as::<Outcome>()
    }

    fn holder(&self, lot: u32) -> Option<ContractAddress> {
        self.call("viewer", move |c| c.holder(lot))
            .assert_return_as::<Option<ContractAddress>>()
    }

    fn balance(&self, who: &ContractAddress) -> i128 {
        let (currency, who) = (self.currency, *who);
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&who)
        })
        .assert_return_as::<i128>()
    }
}

// Each winner's seat and price.
fn prices(outcome: &Outcome) -> Vec<(u32, i128)> {
    outcome.wins.iter().map(|w| (w.seat, w.price)).collect()
}

/////////////////////// An auction /////////////////////////////////////////////////////////////////

// Three stalls in a row, reserves of 1. Bidder 0 wants stalls 0 and 1 together, for 50. Bidders 1
// and 2 want one each, for 20 and 25. Bidder 3 wants stall 2, for 7.
//
// The best packing sells the pair to bidder 0 (50 against 45) and stall 2 to bidder 3. Bidder 0
// pays 45: without it, bidders 1 and 2 would have had the pair. Bidder 3 pays 1, the reserve:
// without it, stall 2 would have stayed unsold.
#[test]
fn an_auction_sells_bundles_at_vcg_prices() {
    let f = Fixture::new(&[1, 1, 1], 8);
    let bids = [bid(&[0, 1], 50), bid(&[0], 20), bid(&[1], 25), bid(&[2], 7)];
    let outcome = f.run(&bids);

    assert_eq!(prices(&outcome), [(0, 45), (3, 1)]);
    assert_eq!(outcome.welfare, 57);
    assert_eq!(outcome.revenue, 46);
    assert_eq!(
        (outcome.sealed, outcome.revealed, outcome.bond_share),
        (4, 4, 0)
    );
    assert_eq!(f.holder(0), Some(bidder(0)));
    assert_eq!(f.holder(1), Some(bidder(0)));
    assert_eq!(f.holder(2), Some(bidder(3)));

    // The seller has the prices and every seat's fee.
    assert_eq!(f.balance(&addr("seller")), 46 + 4 * FEE);

    // The seats show their bids until they are claimed.
    let shown = f
        .call("viewer", |c| (c.seat(0).map(|s| s.bidder), c.bid(0)))
        .assert_return_as::<(Option<ContractAddress>, Option<Bid>)>();
    assert_eq!(shown, (Some(bidder(0)), Some(bids[0])));

    // Each seat gets back its deposit less the fee, and less the price if it won.
    let refunds: Vec<i128> = (0..bids.len() as u32).map(|seat| f.claim(seat)).collect();
    assert_eq!(
        refunds,
        [
            DEPOSIT - FEE - 45,
            DEPOSIT - FEE,
            DEPOSIT - FEE,
            DEPOSIT - FEE - 1
        ]
    );
    f.env.advance_block();
    assert_eq!(f.balance(&bidder(0)), FUNDS - FEE - 45);
    assert_eq!(f.balance(&bidder(1)), FUNDS - FEE);
    assert_eq!(f.balance(&f.auction), 0);

    // The record of who won stays after the claims; the seats do not.
    assert_eq!(f.holder(0), Some(bidder(0)));
    let shown = f
        .call("viewer", |c| (c.seat(0), c.bid(0)))
        .assert_return_as::<(Option<Seat>, Option<Bid>)>();
    assert_eq!(shown, (None, None));
}

// The outcome a close finds is the solver's, for the bids revealed, in the seats they were
// revealed in.
#[test]
fn the_close_finds_what_the_solver_finds() {
    let bids = [
        bid(&[0, 1, 2], 90),
        bid(&[0], 30),
        bid(&[1, 2], 55),
        bid(&[3], 12),
        bid(&[2, 3], 40),
        bid(&[1], 33),
    ];
    let reserves = [5; 4];
    let f = Fixture::new(&reserves, 8);
    let outcome = f.run(&bids);
    let solution = solve(&bids, &reserves);
    let expected: Vec<(u32, i128)> = solution
        .awards
        .iter()
        .map(|a| (a.bid_index as u32, a.price))
        .collect();
    assert_eq!(prices(&outcome), expected);
    assert_eq!(outcome.welfare, solution.welfare);
}

// While revealing, the outcome shows how the auction would come out on the bids revealed so far.
#[test]
fn the_outcome_is_live_until_the_close() {
    let f = Fixture::new(&[0, 0], 4);
    f.seal(0, bid(&[0, 1], 10));
    f.seal(1, bid(&[0], 4));
    f.seal(2, bid(&[1], 7));
    f.to_revealing();
    f.reveal(0, bid(&[0, 1], 10));
    f.env.advance_block();
    assert_eq!(prices(&f.outcome()), [(0, 0)]);
    f.reveal(1, bid(&[0], 4));
    f.reveal(2, bid(&[1], 7));
    f.env.advance_block();
    assert_eq!(prices(&f.outcome()), [(1, 3), (2, 6)]);
    f.to_closing();
    let outcome = f.close();
    assert_eq!(f.outcome(), outcome);
}

/////////////////////// Concurrency ////////////////////////////////////////////////////////////////

// Sixty-four bidders seal in one block, and reveal in another. Each writes only its own seat, and
// the count of seats only adds, so all of them land.
#[test]
fn a_crowd_seals_in_one_block_and_reveals_in_another() {
    let n = 64;
    let reserves = [1; MAX_LOTS as usize];
    let f = Fixture::new(&reserves, n);
    let mut rng = Rng(0xc20d);
    let bids: Vec<Bid> = (0..n)
        .map(|_| Bid {
            bundle: 1 + rng.below((1 << MAX_LOTS) - 1) as u32,
            value: 100 + rng.below(100) as i128,
        })
        .collect();

    let commitments: Vec<SHA256Hash> = (0..n)
        .map(|k| f.commitment(k, k, bids[k as usize]))
        .collect();
    let mut txs: Vec<_> = (0..n)
        .map(|k| {
            let sealed = commitments[k as usize];
            f.pending(&bidder_name(k), move |c| c.seal(k, sealed, DEPOSIT))
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);

    f.to_revealing();
    let mut txs: Vec<_> = (0..n)
        .map(|k| {
            let b = bids[k as usize];
            f.pending(&bidder_name(k), move |c| c.reveal(k, b, salt(k)))
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);

    f.to_closing();
    let outcome = f.close();
    assert_eq!((outcome.sealed, outcome.revealed), (n, n));
    let solution = solve(&bids, &reserves);
    assert_eq!(outcome.welfare, solution.welfare);
    assert_eq!(outcome.wins.len(), solution.awards.len());
}

// The same bids, revealed in opposite orders in two auctions, close the same way. Who wins and
// what they pay depends on the bids and their seats, not on when they arrived.
#[test]
fn the_order_of_the_reveals_does_not_matter() {
    let bids = [
        bid(&[0, 1], 30),
        bid(&[0], 12),
        bid(&[1], 12),
        bid(&[1, 2], 18),
        bid(&[2], 9),
        bid(&[0, 1], 30),
    ];
    let outcomes: Vec<Outcome> = [false, true]
        .into_iter()
        .map(|backward| {
            let f = Fixture::new(&[2, 2, 2], 8);
            for (k, &b) in bids.iter().enumerate() {
                f.seal(k as u32, b);
            }
            f.to_revealing();
            let mut txs: Vec<_> = (0u32..)
                .zip(bids)
                .map(|(k, b)| f.pending(&bidder_name(k), move |c| c.reveal(k, b, salt(k))))
                .collect();
            if backward {
                txs.reverse();
            }
            for tx in &mut txs {
                assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
            }
            drop(txs);
            f.to_closing();
            f.close()
        })
        .collect();
    assert_eq!(outcomes[0], outcomes[1]);
    // Seats 0 and 5 bid the same on the same pair. The lower seat wins, and pays its whole bid:
    // seat 5 would have done as well. Neither could have done better.
    assert_eq!(prices(&outcomes[0]), [(0, 30), (4, 2)]);
}

// A bidder who sends one seal twice in one block, a retry say, writes the same seat twice. Equal
// writes would merge; the lock lets one land, so the deposit is taken once.
#[test]
fn a_retried_seal_lands_once() {
    let f = Fixture::new(&[0], 4);
    let sealed = f.commitment(0, 0, bid(&[0], 50));
    let mut first = f.pending(&bidder_name(0), move |c| c.seal(0, sealed, DEPOSIT));
    let mut again = f.pending(&bidder_name(0), move |c| c.seal(0, sealed, DEPOSIT));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(again.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, again));
    f.env.advance_block();
    assert_eq!(f.balance(&bidder(0)), FUNDS - DEPOSIT);
    assert_eq!(f.outcome().sealed, 1);
}

// Two bidders who pick the same seat in one block: one gets it. The other's deposit stays with
// them, and they can take another seat.
#[test]
fn two_bidders_cannot_share_a_seat() {
    let f = Fixture::new(&[0], 4);
    let mine = f.commitment(0, 0, bid(&[0], 50));
    let theirs = f.commitment(0, 1, bid(&[0], 60));
    let mut first = f.pending(&bidder_name(0), move |c| c.seal(0, mine, DEPOSIT));
    let mut second = f.pending(&bidder_name(1), move |c| c.seal(0, theirs, DEPOSIT));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.balance(&bidder(1)), FUNDS);

    f.refused(&bidder_name(1), AllotmentError::SeatTaken, move |c| {
        c.try_seal(0, theirs, DEPOSIT).unwrap_err()
    });
    let elsewhere = f.commitment(1, 1, bid(&[0], 60));
    f.call(&bidder_name(1), move |c| c.seal(1, elsewhere, DEPOSIT));
}

// Two reveals of one seat in one block write the same bid. They merge, and the seat counts once.
#[test]
fn a_seat_revealed_twice_counts_once() {
    let f = Fixture::new(&[0], 4);
    f.seal(0, bid(&[0], 50));
    f.seal(1, bid(&[0], 30));
    f.to_revealing();
    let b = bid(&[0], 50);
    let mut first = f.pending("relayer", move |c| c.reveal(0, b, salt(0)));
    let mut again = f.pending(&bidder_name(0), move |c| c.reveal(0, b, salt(0)));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(again.try_commit_transaction(), TryCommitResult::Ok);
    drop((first, again));
    f.env.advance_block();
    f.refused(&bidder_name(0), AllotmentError::AlreadyRevealed, move |c| {
        c.try_reveal(0, b, salt(0)).unwrap_err()
    });

    f.to_closing();
    let outcome = f.close();
    // Seat 1 never revealed: its bond goes to seat 0, the one seat that did.
    assert_eq!(
        (outcome.sealed, outcome.revealed, outcome.bond_share),
        (2, 1, BOND)
    );
    assert_eq!(f.claim(0), DEPOSIT - FEE + BOND);
}

// Two closes in one block would write the same outcome. The lock lets one land, so the seller is
// paid once.
#[test]
fn two_closes_in_one_block_pay_once() {
    let f = Fixture::new(&[0], 4);
    f.seal(0, bid(&[0], 50));
    f.to_revealing();
    f.reveal(0, bid(&[0], 50));
    f.to_closing();
    let mut one = f.pending("closer", |c| {
        c.close();
    });
    let mut two = f.pending("other", |c| {
        c.close();
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.balance(&addr("seller")), FEE);
    f.refused("closer", AllotmentError::AlreadyClosed, |c| {
        c.try_close().unwrap_err()
    });
}

// Two claims for one seat in one block would both delete it, and deletes do not conflict. The
// lock lets one land, so the refund is paid once.
#[test]
fn a_seat_is_claimed_once() {
    let f = Fixture::new(&[0], 4);
    f.run(&[bid(&[0], 50), bid(&[0], 30)]);
    let mut one = f.pending("claimer", |c| {
        c.claim(1);
    });
    let mut two = f.pending(&bidder_name(1), |c| {
        c.claim(1);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.balance(&bidder(1)), FUNDS - FEE);
    f.refused("claimer", AllotmentError::NothingToClaim, |c| {
        c.try_claim(1).unwrap_err()
    });
}

// Claims for different seats do not conflict: every seat claims in one block.
#[test]
fn every_seat_claims_in_one_block() {
    let f = Fixture::new(&[0, 0], 8);
    let bids: Vec<Bid> = (0..6).map(|k| bid(&[k % 2], 10 + i128::from(k))).collect();
    f.run(&bids);
    let mut txs: Vec<_> = (0..bids.len() as u32)
        .map(|seat| {
            f.pending("claimer", move |c| {
                c.claim(seat);
            })
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();
    assert_eq!(f.balance(&f.auction), 0);
}

/////////////////////// Seats, bonds and fees //////////////////////////////////////////////////////

// A bid never revealed loses its bond to the bids that were. Here one of four: each of the three
// gets a third of it, and the seller what rounding leaves.
#[test]
fn bonds_not_revealed_go_to_those_who_reveal() {
    let f = Fixture::new(&[0, 0], 4);
    let bids = [
        bid(&[0], 40),
        bid(&[1], 30),
        bid(&[0, 1], 60),
        bid(&[0, 1], 90),
    ];
    for (k, &b) in bids.iter().enumerate() {
        f.seal(k as u32, b);
    }
    f.to_revealing();
    for k in 0..3 {
        f.reveal(k, bids[k as usize]);
    }
    f.to_closing();
    let outcome = f.close();

    // Bidder 3 would have won the pair. Without its reveal, bidders 0 and 1 win, and each pays
    // what the pair bid of 60 offered beyond the other's bid: 60 - 30 and 60 - 40.
    assert_eq!(prices(&outcome), [(0, 30), (1, 20)]);
    assert_eq!((outcome.sealed, outcome.revealed), (4, 3));
    assert_eq!(outcome.bond_share, BOND / 3);
    assert_eq!(
        f.balance(&addr("seller")),
        50 + 4 * FEE + BOND - 3 * (BOND / 3)
    );

    assert_eq!(f.claim(0), DEPOSIT - FEE - 30 + BOND / 3);
    assert_eq!(f.claim(2), DEPOSIT - FEE + BOND / 3);
    assert_eq!(f.claim(3), DEPOSIT - FEE - BOND);
    assert_eq!(f.claim(1), DEPOSIT - FEE - 20 + BOND / 3);
    f.env.advance_block();
    assert_eq!(f.balance(&f.auction), 0);
}

// If no bid is revealed, nothing sells, and the seller keeps every seat's fee and bond.
#[test]
fn with_no_reveals_nothing_sells() {
    let f = Fixture::new(&[0, 0], 4);
    f.seal(0, bid(&[0], 40));
    f.seal(1, bid(&[1], 40));
    f.to_closing();
    let outcome = f.close();
    assert!(outcome.wins.is_empty());
    assert_eq!(f.holder(0), None);
    assert_eq!(f.balance(&addr("seller")), 2 * (FEE + BOND));
    assert_eq!(f.claim(0), DEPOSIT - FEE - BOND);
}

// A deposit covers the fee and the bond, and a bid may be worth at most the deposit less the fee.
#[test]
fn deposits_back_their_bids() {
    let f = Fixture::new(&[0], 4);
    let b = bid(&[0], BOND + 1);
    let sealed = f.commitment(0, 0, b);
    f.refused(&bidder_name(0), AllotmentError::BadDeposit, move |c| {
        c.try_seal(0, sealed, FEE + BOND - 1).unwrap_err()
    });
    f.refused(&bidder_name(0), AllotmentError::BadDeposit, move |c| {
        c.try_seal(0, sealed, MAX_DEPOSIT + 1).unwrap_err()
    });
    // A deposit of 110 covers the fee of 10 and the bond of 100. Revealed, the bid may use the
    // bond's part of the deposit too: up to 100, but not 101.
    f.call(&bidder_name(0), move |c| c.seal(0, sealed, FEE + BOND));
    f.to_revealing();
    f.refused(&bidder_name(0), AllotmentError::NotCovered, move |c| {
        c.try_reveal(0, b, salt(0)).unwrap_err()
    });
}

/////////////////////// Refusals ///////////////////////////////////////////////////////////////////

// A reveal opens its seat's commitment and nothing else.
#[test]
fn a_reveal_must_open_its_seal() {
    let f = Fixture::new(&[0, 0], 4);
    let b = bid(&[0], 50);
    f.seal(0, b);
    f.to_revealing();
    let wrong = |error, seat, b, s| {
        f.refused("anyone", error, move |c| {
            c.try_reveal(seat, b, s).unwrap_err()
        });
    };
    wrong(AllotmentError::WrongReveal, 0, bid(&[0], 49), salt(0));
    wrong(AllotmentError::WrongReveal, 0, bid(&[1], 50), salt(0));
    wrong(AllotmentError::WrongReveal, 0, b, salt(1));
    wrong(AllotmentError::EmptySeat, 1, b, salt(0));
    wrong(AllotmentError::NoSuchSeat, 4, b, salt(0));
    wrong(AllotmentError::InvalidBid, 0, bid(&[], 50), salt(0));
    wrong(AllotmentError::InvalidBid, 0, bid(&[2], 50), salt(0));
    wrong(AllotmentError::InvalidBid, 0, bid(&[0], 0), salt(0));
    wrong(
        AllotmentError::InvalidBid,
        0,
        bid(&[0], MAX_VALUE + 1),
        salt(0),
    );
    // Anyone who knows the salt may reveal: a bidder can hand the reveal to someone else.
    f.call("relayer", move |c| c.reveal(0, b, salt(0)));
}

// A sealed bid is bound to its bidder: someone who copies another bidder's commitment into their
// own seat cannot reveal it.
#[test]
fn a_copied_seal_cannot_be_revealed() {
    let f = Fixture::new(&[0], 4);
    let b = bid(&[0], 50);
    let sealed = f.commitment(0, 0, b);
    f.call(&bidder_name(0), move |c| c.seal(0, sealed, DEPOSIT));
    f.call(&bidder_name(1), move |c| c.seal(1, sealed, DEPOSIT));
    f.to_revealing();
    f.refused(&bidder_name(1), AllotmentError::WrongReveal, move |c| {
        c.try_reveal(1, b, salt(0)).unwrap_err()
    });
}

// Each step has its time: sealing, then revealing, then closing and claiming.
#[test]
fn each_phase_has_its_time() {
    let f = Fixture::new(&[0], 4);
    let b = bid(&[0], 50);
    f.seal(0, b);
    f.refused("anyone", AllotmentError::NotRevealing, move |c| {
        c.try_reveal(0, b, salt(0)).unwrap_err()
    });
    f.refused("anyone", AllotmentError::StillRevealing, |c| {
        c.try_close().unwrap_err()
    });

    f.to_revealing();
    let late = f.commitment(1, 1, b);
    f.refused(&bidder_name(1), AllotmentError::SealingClosed, move |c| {
        c.try_seal(1, late, DEPOSIT).unwrap_err()
    });
    f.refused("anyone", AllotmentError::StillRevealing, |c| {
        c.try_close().unwrap_err()
    });
    f.refused("anyone", AllotmentError::NotClosed, |c| {
        c.try_claim(0).unwrap_err()
    });
    f.refused("anyone", AllotmentError::NotClosed, |c| {
        c.try_holder(0).unwrap_err()
    });

    f.to_closing();
    f.refused("anyone", AllotmentError::NotRevealing, move |c| {
        c.try_reveal(0, b, salt(0)).unwrap_err()
    });
    f.close();
    f.refused("anyone", AllotmentError::NoSuchLot, |c| {
        c.try_holder(1).unwrap_err()
    });
    f.refused("anyone", AllotmentError::NothingToClaim, |c| {
        c.try_claim(1).unwrap_err()
    });
}

#[test]
fn terms_must_make_sense() {
    let f = Fixture::new(&[0], 4);
    let code = *f.code.as_hash();
    let ok = terms(f.currency, &[0, 1], 4);
    let deployed = std::cell::Cell::new(0u8);
    let refused = |change: &dyn Fn(&mut Terms)| {
        let mut t = ok.clone();
        change(&mut t);
        // Each try deploys a fresh copy of the contract.
        deployed.set(deployed.get() + 1);
        let nonce = SHA256Hash::from([deployed.get(); 32]);
        f.env
            .transact(|tx| {
                tx.call(&addr("seller")).run(AssertUnwindSafe(|| {
                    let auction = deploy_contract(&nonce, &code);
                    let error = AllotmentClient::new(&auction)
                        .try_initialize(t)
                        .unwrap_err()
                        .try_as::<AllotmentError>();
                    assert_eq!(error, Some(AllotmentError::InvalidTerms));
                }))
            })
            .assert_success();
    };
    // More than `MAX_LOTS` reserves do not get this far: the type holds at most that many.
    refused(&|t| t.reserves = VecM(vec![]));
    refused(&|t| t.reserves = VecM(vec![-1]));
    refused(&|t| t.reserves = VecM(vec![MAX_VALUE + 1]));
    refused(&|t| t.seats = 0);
    refused(&|t| t.seats = MAX_SEATS + 1);
    refused(&|t| t.fee = -1);
    refused(&|t| t.bond = MAX_VALUE + 1);
    refused(&|t| t.currency = Address::new(ContractAddress::default()));
    refused(&|t| t.commit_end = start());
    refused(&|t| t.reveal_end = t.commit_end);

    let seller = f
        .call("viewer", |c| c.auction().seller)
        .assert_return_as::<ContractAddress>();
    assert_eq!(seller, addr("seller"));
    f.refused("seller", AllotmentError::AlreadyInitialized, move |c| {
        c.try_initialize(ok).unwrap_err()
    });
}
