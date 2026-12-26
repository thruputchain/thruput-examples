mod common;

use brier::score::{self, Sums};
use brier::*;
use common::{FEE, MIN_WAGER, addr, entry_id, forecast, forecaster, forecaster_name, salt, start};
use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// A forecast's chances, and the wager on it.
type Forecast<'a> = (&'a [u32], i128);

// What each forecaster starts with.
const FUNDS: i128 = 1_000_000;

// Committing, revealing and resolving run for a minute each. Blocks are a second apart.
const COMMITTING: TimeSpan = TimeSpan::from_secs(60);
const REVEALING: TimeSpan = TimeSpan::from_secs(60);
const RESOLVING: TimeSpan = TimeSpan::from_secs(60);

fn terms(currency: ContractAddress, outcomes: u32, entries: u32) -> Terms {
    Terms {
        currency: Address::new(currency),
        question: SHA256Hash::from([1; 32]),
        outcomes,
        resolver: addr("resolver"),
        entries,
        min_wager: MIN_WAGER,
        fee: FEE,
        commit_end: start() + COMMITTING,
        reveal_end: start() + COMMITTING + REVEALING,
        resolve_end: start() + COMMITTING + REVEALING + RESOLVING,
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
    pool: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // A pool of `entries` entries on `outcomes` outcomes, started by "creator", with forecasters
    // `0..forecasters` each holding `FUNDS` and letting the pool take all of it.
    fn new(outcomes: u32, entries: u32, forecasters: u32) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let creator = addr("creator");

        env.advance_block_at(start() - TimeSpan::from_secs(2));
        let mut currency = creator;
        env.transact(|tx| {
            tx.call(&creator).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                ERC20MetadataClient::new(&currency).initialize(&creator, None, None, Some(0));
                for k in 0..forecasters {
                    ERC20Client::new(&currency).mint(&forecaster(k), FUNDS);
                }
            }))
        })
        .assert_success();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));

        // The creator deploys and starts the pool in one transaction, so nobody can start it
        // first.
        let terms = terms(currency, outcomes, entries);
        let mut pool = creator;
        env.transact(|tx| {
            tx.call(&creator).run(AssertUnwindSafe(|| {
                pool = deploy_contract(&sha256_static!("brier"), code.as_hash());
                BrierClient::new(&pool).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();
        for k in 0..forecasters {
            env.transact(|tx| {
                tx.call(&forecaster(k)).run(AssertUnwindSafe(|| {
                    ERC20Client::new(&currency).adjust_allowance(&pool, FUNDS);
                }))
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            code,
            _token_code: token_code,
            pool,
            currency,
        }
    }

    // Run `f` against the pool as `caller`, in the current block, require it to succeed, and
    // return what it returned.
    fn call<R: Send + 'static>(&self, caller: &str, f: impl FnOnce(BrierClient) -> R) -> R {
        let pool = self.pool;
        let out = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&out);
        self.env
            .transact(|tx| {
                tx.call(&addr(caller)).run(AssertUnwindSafe(move || {
                    *sink.lock().unwrap() = Some(f(BrierClient::new(&pool)));
                }))
            })
            .assert_success();
        let value = out.lock().unwrap().take();
        value.unwrap()
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(BrierClient) + 'static,
    ) -> MockTransactionHandler {
        let pool = self.pool;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(BrierClient::new(&pool))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: BrierError, f: impl FnOnce(BrierClient) -> CallError) {
        self.call(caller, move |c| {
            assert_eq!(f(c).try_as::<BrierError>(), Some(error));
        });
    }

    // The commitment that seals `chances` in forecaster `k`'s entry 0, with their salt.
    fn commitment(&self, k: u32, chances: &[u32]) -> SHA256Hash {
        let pool = self.pool;
        let sealed = forecast(chances);
        self.call("tester", move |_| {
            commitment(&pool, &entry_id(k), &sealed, &salt(k))
        })
    }

    // Forecaster `k` seals `chances` in their entry 0, wagering `wager`.
    fn commit(&self, k: u32, chances: &[u32], wager: i128) {
        let sealed = self.commitment(k, chances);
        self.call(&forecaster_name(k), move |c| c.commit(0, sealed, wager));
    }

    // Forecaster `k` reveals `chances`.
    fn reveal(&self, k: u32, chances: &[u32]) {
        let revealed = forecast(chances);
        self.call(&forecaster_name(k), move |c| {
            c.reveal(entry_id(k), revealed, salt(k))
        });
    }

    fn to_revealing(&self) {
        self.env.advance_block_at(start() + COMMITTING);
    }

    fn to_resolving(&self) {
        self.env.advance_block_at(start() + COMMITTING + REVEALING);
    }

    fn to_void(&self) {
        self.env
            .advance_block_at(start() + COMMITTING + REVEALING + RESOLVING);
    }

    fn resolve(&self, outcome: u32) {
        self.call("resolver", move |c| c.resolve(outcome));
        self.env.advance_block();
    }

    // Commit every forecast, reveal every forecast, and move to resolving. Forecast `k` is
    // forecaster `k`'s.
    fn run(&self, forecasts: &[Forecast<'_>]) {
        for (k, &(chances, wager)) in (0..).zip(forecasts) {
            self.commit(k, chances, wager);
        }
        self.to_revealing();
        for (k, &(chances, _)) in (0..).zip(forecasts) {
            self.reveal(k, chances);
        }
        self.to_resolving();
    }

    fn claim(&self, k: u32) -> i128 {
        let payout = self.call("claimer", move |c| c.claim(entry_id(k)));
        self.env.advance_block();
        payout
    }

    fn quote(&self, k: u32, outcome: u32) -> i128 {
        self.call("viewer", move |c| c.quote(entry_id(k), outcome))
    }

    fn totals(&self) -> Totals {
        self.call("viewer", |c| c.totals())
    }

    fn balance(&self, who: &ContractAddress) -> i128 {
        let currency = self.currency;
        let who = *who;
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&who)
        })
    }
}

// The payouts the scoring module computes for `forecasts`, all revealed, if `outcome` happens.
fn expected_payouts(forecasts: &[Forecast<'_>], forfeited: i128, outcome: u32) -> Vec<i128> {
    common::in_frame({
        let forecasts: Vec<(Vec<u32>, i128)> = forecasts
            .iter()
            .map(|&(chances, wager)| (chances.to_vec(), wager))
            .collect();
        move || {
            let mut sums = Sums {
                forfeited: forfeited as u128,
                ..Sums::default()
            };
            for (chances, wager) in &forecasts {
                sums.add(*wager as u128, chances);
            }
            forecasts
                .iter()
                .map(|(chances, wager)| {
                    score::payout(*wager as u128, chances, outcome as usize, &sums) as i128
                })
                .collect()
        }
    })
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// What a pool pays
/////////////////////////////////////////////////////////////////////////////////////////////////

// Forecasts of 90%, 60% and 20% rain, and it rains: they score 0.99, 0.84 and 0.36 of the best,
// the crowd 0.73, and each wager moves by its score less the crowd's.
#[test]
fn the_better_forecast_takes_from_the_worse() {
    let f = Fixture::new(2, 10, 3);
    let forecasts: [Forecast<'_>; 3] = [
        (&[9_000, 1_000], 1_000),
        (&[6_000, 4_000], 1_000),
        (&[2_000, 8_000], 1_000),
    ];
    f.run(&forecasts);
    f.resolve(0);

    let payouts: Vec<i128> = (0..3).map(|k| f.claim(k)).collect();
    assert_eq!(payouts, expected_payouts(&forecasts, 0, 0));
    assert_eq!(payouts, [1_260, 1_110, 630]);

    // Each paid the creator its fee and wagered 1,000.
    assert_eq!(f.balance(&addr("creator")), 3 * FEE);
    for (k, payout) in (0..).zip(payouts) {
        assert_eq!(f.balance(&forecaster(k)), FUNDS - FEE - 1_000 + payout);
    }
    assert_eq!(f.balance(&f.pool), 0);
}

// While forecasts are being revealed, the crowd's forecast is the revealed chances averaged by
// wager, and a forecaster can see what they would be paid either way.
#[test]
fn the_crowd_and_the_quotes_follow_the_reveals() {
    let f = Fixture::new(3, 10, 2);
    f.commit(0, &[5_000, 3_000, 2_000], 100);
    f.commit(1, &[2_000, 3_000, 5_000], 300);
    f.to_revealing();
    assert_eq!(f.call("viewer", |c| c.crowd()), None);

    f.reveal(0, &[5_000, 3_000, 2_000]);
    f.env.advance_block();
    assert_eq!(
        f.call("viewer", |c| c.crowd()),
        Some(forecast(&[5_000, 3_000, 2_000]))
    );
    // Alone, the forecast scores the crowd's score, so it would get its wager back, and the
    // wager not yet revealed.
    assert_eq!(f.quote(0, 0), 400);

    f.reveal(1, &[2_000, 3_000, 5_000]);
    f.env.advance_block();
    assert_eq!(
        f.call("viewer", |c| c.crowd()),
        Some(forecast(&[2_750, 3_000, 4_250]))
    );
    assert_eq!(
        f.totals(),
        Totals {
            entries: 2,
            committed: 400,
            revealed: 400,
        }
    );

    f.to_resolving();
    let forecasts: [Forecast<'_>; 2] =
        [(&[5_000, 3_000, 2_000], 100), (&[2_000, 3_000, 5_000], 300)];
    for outcome in 0..3 {
        let expected = expected_payouts(&forecasts, 0, outcome);
        assert_eq!([f.quote(0, outcome), f.quote(1, outcome)], expected[..]);
    }
    f.resolve(2);
    assert_eq!(f.claim(0), expected_payouts(&forecasts, 0, 2)[0]);
}

// A wager not revealed is lost, and shared by the forecasts that were revealed, by wager.
#[test]
fn wagers_not_revealed_go_to_those_who_reveal() {
    let f = Fixture::new(2, 10, 3);
    f.commit(0, &[7_000, 3_000], 100);
    f.commit(1, &[7_000, 3_000], 300);
    f.commit(2, &[10_000, 0], 1_000);
    f.to_revealing();
    f.reveal(0, &[7_000, 3_000]);
    f.reveal(1, &[7_000, 3_000]);
    f.to_resolving();
    f.resolve(0);

    // The two revealed agree, so each gets its wager back, and its share of the 1,000.
    assert_eq!(f.claim(0), 100 + 250);
    assert_eq!(f.claim(1), 300 + 750);
    assert_eq!(f.claim(2), 0);
    assert_eq!(f.balance(&f.pool), 0);
}

// With no forecast revealed, there is nothing to score against, and every wager comes back.
#[test]
fn with_no_reveals_every_wager_comes_back() {
    let f = Fixture::new(2, 10, 2);
    f.commit(0, &[7_000, 3_000], 100);
    f.commit(1, &[2_000, 8_000], 200);
    f.to_resolving();
    f.resolve(1);
    assert_eq!([f.claim(0), f.claim(1)], [100, 200]);
    assert_eq!(f.balance(&f.pool), 0);
}

// A resolver that never resolves cannot keep the wagers: once its time runs out, the pool is void
// and every wager comes back, revealed or not. Fees stay with the creator.
#[test]
fn a_pool_nobody_resolves_returns_every_wager() {
    let f = Fixture::new(2, 10, 2);
    f.commit(0, &[9_000, 1_000], 100);
    f.commit(1, &[1_000, 9_000], 200);
    f.to_revealing();
    f.reveal(0, &[9_000, 1_000]);
    f.to_resolving();
    f.refused("claimer", BrierError::NotSettled, |c| {
        c.try_claim(entry_id(0)).unwrap_err()
    });

    f.to_void();
    assert!(f.call("viewer", |c| c.is_void()));
    f.refused("resolver", BrierError::NotResolving, |c| {
        c.try_resolve(0).unwrap_err()
    });
    assert_eq!([f.claim(0), f.claim(1)], [100, 200]);
    assert_eq!(f.balance(&forecaster(0)), FUNDS - FEE);
    assert_eq!(f.balance(&f.pool), 0);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// A crowd at once
/////////////////////////////////////////////////////////////////////////////////////////////////

// 64 forecasters commit in one block, reveal in another, and claim in a third: each writes its own
// entry and only adds to the shared sums, so nothing conflicts.
#[test]
fn a_crowd_commits_reveals_and_claims_in_one_block_each() {
    const CROWD: u32 = 64;
    let f = Fixture::new(4, CROWD, CROWD);
    let chances = |k: u32| -> Vec<u32> {
        let lean = 100 * (k % 25);
        vec![2_500 + lean, 2_500, 2_500, 2_500 - lean]
    };

    let commits: Vec<_> = (0..CROWD)
        .map(|k| {
            let sealed = f.commitment(k, &chances(k));
            f.pending(&forecaster_name(k), move |c| {
                c.commit(0, sealed, 100 + i128::from(k));
            })
        })
        .collect();
    for mut tx in commits {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    f.to_revealing();
    let reveals: Vec<_> = (0..CROWD)
        .map(|k| {
            let revealed = forecast(&chances(k));
            f.pending(&forecaster_name(k), move |c| {
                c.reveal(entry_id(k), revealed, salt(k))
            })
        })
        .collect();
    for mut tx in reveals {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    f.to_resolving();
    f.resolve(0);

    let claims: Vec<_> = (0..CROWD)
        .map(|k| {
            f.pending("claimer", move |c| {
                c.claim(entry_id(k));
            })
        })
        .collect();
    for mut tx in claims {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    f.env.advance_block();

    let wagered: i128 = (0..CROWD).map(|k| 100 + i128::from(k)).sum();
    let paid: i128 = (0..CROWD)
        .map(|k| f.balance(&forecaster(k)) - (FUNDS - FEE - 100 - i128::from(k)))
        .sum();
    let left = f.balance(&f.pool);
    assert_eq!(paid + left, wagered);
    assert!(left < i128::from(CROWD));
}

// The sums are sums: revealing in one order or the opposite pays everyone the same.
#[test]
fn the_order_of_the_reveals_does_not_matter() {
    let forecasts: [Forecast<'_>; 4] = [
        (&[8_000, 2_000], 50),
        (&[4_000, 6_000], 70),
        (&[5_500, 4_500], 20),
        (&[1_000, 9_000], 90),
    ];
    let payouts = |reverse: bool| -> Vec<i128> {
        let f = Fixture::new(2, 10, 4);
        for (k, &(chances, wager)) in (0..).zip(&forecasts) {
            f.commit(k, chances, wager);
        }
        f.to_revealing();
        let mut order: Vec<u32> = (0..4).collect();
        if reverse {
            order.reverse();
        }
        for k in order {
            f.reveal(k, forecasts[k as usize].0);
            f.env.advance_block();
        }
        f.to_resolving();
        f.resolve(1);
        (0..4).map(|k| f.claim(k)).collect()
    };
    assert_eq!(payouts(false), payouts(true));
    assert_eq!(payouts(false), expected_payouts(&forecasts, 0, 1));
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// The same block, twice
/////////////////////////////////////////////////////////////////////////////////////////////////

// A commit sent twice in one block writes equal entries. Without its lock they would merge, and
// the wager would be taken twice.
#[test]
fn a_retried_commit_lands_once() {
    let f = Fixture::new(2, 10, 1);
    let sealed = f.commitment(0, &[5_000, 5_000]);
    let mut first = f.pending(&forecaster_name(0), move |c| {
        c.commit(0, sealed, 100);
    });
    let mut again = f.pending(&forecaster_name(0), move |c| {
        c.commit(0, sealed, 100);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(again.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, again));
    f.env.advance_block();
    assert_eq!(f.balance(&forecaster(0)), FUNDS - FEE - 100);
    assert_eq!(f.totals().committed, 100);
}

// A reveal sent twice in one block, by the forecaster and by someone they gave the salt to, adds
// the forecast to the sums once.
#[test]
fn an_entry_revealed_twice_in_a_block_counts_once() {
    let f = Fixture::new(2, 10, 1);
    f.commit(0, &[6_000, 4_000], 100);
    f.to_revealing();
    let mut first = f.pending("relayer", |c| {
        c.reveal(entry_id(0), forecast(&[6_000, 4_000]), salt(0))
    });
    let mut again = f.pending(&forecaster_name(0), |c| {
        c.reveal(entry_id(0), forecast(&[6_000, 4_000]), salt(0))
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    let second = again.try_commit_transaction();
    drop((first, again));
    f.env.advance_block();
    assert_eq!(f.totals().revealed, 100);
    assert!(conflicts(second).contains(&DbConflictCode::ExclusiveLockDenied));
}

// Two claims of one entry in a block would both delete it, and deletes merge: its lock lets one
// through.
#[test]
fn an_entry_is_claimed_once() {
    let f = Fixture::new(2, 10, 1);
    f.run(&[(&[6_000, 4_000], 100)]);
    f.resolve(0);
    let mut one = f.pending("claimer", |c| {
        c.claim(entry_id(0));
    });
    let mut two = f.pending(&forecaster_name(0), |c| {
        c.claim(entry_id(0));
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.balance(&forecaster(0)), FUNDS - FEE);
}

// Two resolutions of different outcomes in one block write the outcome differently, and conflict:
// one lands. Two of the same outcome write the same value, and land harmlessly.
#[test]
fn a_pool_resolves_to_one_outcome() {
    let f = Fixture::new(2, 10, 1);
    f.run(&[(&[6_000, 4_000], 100)]);
    let mut one = f.pending("resolver", |c| c.resolve(0));
    let mut other = f.pending("resolver", |c| c.resolve(1));
    let mut same = f.pending("resolver", |c| c.resolve(0));
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(other.try_commit_transaction()).contains(&DbConflictCode::ValueMismatch));
    assert_eq!(same.try_commit_transaction(), TryCommitResult::Ok);
    drop((one, other, same));
    f.env.advance_block();
    assert_eq!(f.call("viewer", |c| c.outcome()), Some(0));
    f.refused("resolver", BrierError::AlreadyResolved, |c| {
        c.try_resolve(1).unwrap_err()
    });
}

// The last entry, raced for by two commits in one block, goes to one of them: each subtracts from
// the count at the block's start, and the runtime admits no more than it holds.
#[test]
fn the_last_entry_goes_to_one_commit() {
    let f = Fixture::new(2, 2, 3);
    f.commit(0, &[5_000, 5_000], 100);
    f.env.advance_block();
    let mut racers: Vec<_> = (1..3)
        .map(|k| {
            let sealed = f.commitment(k, &[5_000, 5_000]);
            f.pending(&forecaster_name(k), move |c| {
                c.commit(0, sealed, 100);
            })
        })
        .collect();
    assert_eq!(racers[0].try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(racers[1].try_commit_transaction()).contains(&DbConflictCode::BoundsExceeded)
    );
    drop(racers);
    f.env.advance_block();
    assert_eq!(f.totals().entries, 2);
    assert_eq!(f.balance(&forecaster(2)), FUNDS);

    let sealed = f.commitment(2, &[5_000, 5_000]);
    f.refused(&forecaster_name(2), BrierError::PoolFull, move |c| {
        c.try_commit(0, sealed, 100).unwrap_err()
    });
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// What a call must get right
/////////////////////////////////////////////////////////////////////////////////////////////////

#[test]
fn a_reveal_must_open_its_commitment() {
    let f = Fixture::new(2, 10, 1);
    f.commit(0, &[6_000, 4_000], 100);
    f.to_revealing();
    f.refused("relayer", BrierError::WrongReveal, |c| {
        c.try_reveal(entry_id(0), forecast(&[4_000, 6_000]), salt(0))
            .unwrap_err()
    });
    f.refused("relayer", BrierError::WrongReveal, |c| {
        c.try_reveal(entry_id(0), forecast(&[6_000, 4_000]), salt(1))
            .unwrap_err()
    });
    f.refused("relayer", BrierError::InvalidForecast, |c| {
        c.try_reveal(entry_id(0), forecast(&[6_000, 4_001]), salt(0))
            .unwrap_err()
    });
    f.refused("relayer", BrierError::InvalidForecast, |c| {
        c.try_reveal(entry_id(0), forecast(&[6_000, 4_000, 0]), salt(0))
            .unwrap_err()
    });
    f.refused("relayer", BrierError::NoSuchEntry, |c| {
        c.try_reveal(entry_id(1), forecast(&[6_000, 4_000]), salt(0))
            .unwrap_err()
    });
    f.reveal(0, &[6_000, 4_000]);
    f.env.advance_block();
    f.refused("relayer", BrierError::AlreadyRevealed, |c| {
        c.try_reveal(entry_id(0), forecast(&[6_000, 4_000]), salt(0))
            .unwrap_err()
    });
}

// A copier who commits someone else's commitment as their own cannot reveal it, even once the
// forecast and salt are public: the commitment names its forecaster.
#[test]
fn a_copied_commitment_cannot_be_revealed() {
    let f = Fixture::new(2, 10, 2);
    let sealed = f.commitment(0, &[8_000, 2_000]);
    f.call(&forecaster_name(0), move |c| c.commit(0, sealed, 100));
    f.call(&forecaster_name(1), move |c| c.commit(0, sealed, 100));
    f.to_revealing();
    f.reveal(0, &[8_000, 2_000]);
    f.refused(&forecaster_name(1), BrierError::WrongReveal, |c| {
        c.try_reveal(entry_id(1), forecast(&[8_000, 2_000]), salt(0))
            .unwrap_err()
    });
}

#[test]
fn a_wager_must_be_in_bounds_and_an_entry_free() {
    let f = Fixture::new(2, 10, 1);
    let sealed = f.commitment(0, &[5_000, 5_000]);
    f.refused(&forecaster_name(0), BrierError::BadWager, move |c| {
        c.try_commit(0, sealed, MIN_WAGER - 1).unwrap_err()
    });
    f.refused(&forecaster_name(0), BrierError::BadWager, move |c| {
        c.try_commit(0, sealed, MAX_WAGER + 1).unwrap_err()
    });
    f.call(&forecaster_name(0), move |c| c.commit(0, sealed, MIN_WAGER));
    f.env.advance_block();
    f.refused(&forecaster_name(0), BrierError::EntryTaken, move |c| {
        c.try_commit(0, sealed, MIN_WAGER).unwrap_err()
    });
    // Another number is another entry.
    f.call(&forecaster_name(0), move |c| c.commit(1, sealed, MIN_WAGER));
    f.env.advance_block();
    assert_eq!(f.totals().entries, 2);
}

#[test]
fn each_phase_has_its_time() {
    let f = Fixture::new(2, 10, 2);
    f.commit(0, &[5_000, 5_000], 100);
    f.refused("relayer", BrierError::NotRevealing, |c| {
        c.try_reveal(entry_id(0), forecast(&[5_000, 5_000]), salt(0))
            .unwrap_err()
    });
    f.refused("resolver", BrierError::NotResolving, |c| {
        c.try_resolve(0).unwrap_err()
    });

    f.to_revealing();
    let sealed = f.commitment(1, &[5_000, 5_000]);
    f.refused(
        &forecaster_name(1),
        BrierError::CommittingClosed,
        move |c| c.try_commit(0, sealed, 100).unwrap_err(),
    );
    f.refused("resolver", BrierError::NotResolving, |c| {
        c.try_resolve(0).unwrap_err()
    });
    f.refused("claimer", BrierError::NotSettled, |c| {
        c.try_claim(entry_id(0)).unwrap_err()
    });

    f.to_resolving();
    f.refused("relayer", BrierError::NotRevealing, |c| {
        c.try_reveal(entry_id(0), forecast(&[5_000, 5_000]), salt(0))
            .unwrap_err()
    });
    f.refused("creator", BrierError::NotResolver, |c| {
        c.try_resolve(0).unwrap_err()
    });
    f.refused("resolver", BrierError::NoSuchOutcome, |c| {
        c.try_resolve(2).unwrap_err()
    });
    f.resolve(1);
    assert_eq!(f.call("viewer", |c| c.outcome()), Some(1));
    assert!(!f.call("viewer", |c| c.is_void()));
}

#[test]
fn terms_must_make_sense() {
    let f = Fixture::new(2, 10, 0);
    let code = *f.code.as_hash();
    let good = terms(f.currency, 2, 10);
    let deployed = std::cell::Cell::new(0u8);
    let refused = |change: &dyn Fn(&mut Terms)| {
        let mut bad = good.clone();
        change(&mut bad);
        // Each try deploys a fresh copy of the contract.
        deployed.set(deployed.get() + 1);
        let nonce = SHA256Hash::from([deployed.get(); 32]);
        f.env
            .transact(|tx| {
                tx.call(&addr("creator")).run(AssertUnwindSafe(|| {
                    let pool = deploy_contract(&nonce, &code);
                    let error = BrierClient::new(&pool)
                        .try_initialize(bad)
                        .unwrap_err()
                        .try_as::<BrierError>();
                    assert_eq!(error, Some(BrierError::InvalidTerms));
                }))
            })
            .assert_success();
    };
    refused(&|t| t.currency = Address::new(ContractAddress::default()));
    refused(&|t| t.outcomes = 1);
    refused(&|t| t.outcomes = score::MAX_OUTCOMES + 1);
    refused(&|t| t.resolver = ContractAddress::default());
    refused(&|t| t.entries = 0);
    refused(&|t| t.entries = MAX_ENTRIES + 1);
    refused(&|t| t.min_wager = 0);
    refused(&|t| t.min_wager = MAX_WAGER + 1);
    refused(&|t| t.fee = -1);
    refused(&|t| t.commit_end = start());
    refused(&|t| t.reveal_end = t.commit_end);
    refused(&|t| t.resolve_end = t.reveal_end);

    assert_eq!(f.call("viewer", |c| c.pool().creator), addr("creator"));
    f.refused("creator", BrierError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
}
