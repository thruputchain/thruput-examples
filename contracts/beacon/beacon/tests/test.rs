//! The beacon, run natively: rounds from commitments to randomness, the phases, what lands in one
//! block, and what each call pays for.

use beacon::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

// Squarings between a seed and its output. Small, so the tests prove quickly; the delay costs the
// verifier the same whatever it is.
const DELAY: u64 = 64;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// Round 0 takes commitments for its first 60 seconds and reveals for the next 30. Round `r` opens
// `100·r` seconds after the start.
fn schedule() -> Schedule {
    Schedule {
        origin: start(),
        period: TimeSpan::from_secs(100),
        commit_span: TimeSpan::from_secs(60),
        reveal_span: TimeSpan::from_secs(30),
        delay: DELAY,
    }
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn secret(name: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(name.as_bytes()).into())
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every commit in these tests uses it, so every reveal checks it against the
// contract's own.
fn commitment_of(beacon: &ContractAddress, round: u64, contributor: &str) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(beacon.as_ref());
    hasher.update(round.to_be_bytes());
    hasher.update(addr(contributor).as_ref());
    hasher.update(*secret(contributor));
    SHA256Hash::new(hasher.finalize().into())
}

// What `contributors`' reveals add up to.
fn entropy_of(contributors: &[&str]) -> Entropy {
    let mut sums = [0i128; 4];
    for name in contributors {
        for (i, sum) in sums.iter_mut().enumerate() {
            let part = u64::from_be_bytes(secret(name)[8 * i..8 * (i + 1)].try_into().unwrap());
            *sum += i128::from(part);
        }
    }
    Entropy {
        reveals: contributors.len() as i128,
        sums,
    }
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _code: MockContract,
    beacon: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new() -> Self {
        Self::with(Storage::Free, &[])
    }

    // A beacon started at `start()`. Under priced storage, each of `people` holds native tokens
    // and grants the beacon an allowance on them for the item fee.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people
                    .iter()
                    .map(|p| addr(p))
                    .chain([founder, ADDRESS_NATIVE_TOKEN])
                {
                    env.setup_grant_storage_tokens(&who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };
        let terms = Terms {
            schedule: schedule(),
            item_fee,
        };

        let code = register_mock_contract(&env);
        // Deploy and start the beacon in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut beacon = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                beacon = deploy_contract(&sha256_static!("beacon"), code.as_hash());
                if storage == Storage::Priced {
                    // For the beacon's own items, with room to spare.
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&beacon, NATIVE / 100);
                }
                BeaconClient::new(&beacon).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        if item_fee > 0 {
            for who in people {
                env.transact(|tx| {
                    tx.call(&addr(who)).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&beacon, NATIVE / 2)
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _code: code,
            beacon,
            terms,
        }
    }

    // Move to `secs` seconds after the start.
    fn at(&self, secs: u64) {
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(secs));
    }

    // Run `f` against the beacon as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(BeaconClient) -> R) -> TransactResult {
        let beacon = self.beacon;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(BeaconClient::new(&beacon))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(BeaconClient) + 'static,
    ) -> MockTransactionHandler {
        let beacon = self.beacon;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(BeaconClient::new(&beacon))))
            .assert_success();
        tx
    }

    // Require a call as `caller` to throw `error`.
    fn refused(&self, caller: &str, error: BeaconError, f: impl FnOnce(BeaconClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<BeaconError>(), Some(error));
        });
    }

    fn commit(&self, who: &str, round: u64) {
        let digest = commitment_of(&self.beacon, round, who);
        self.call(who, move |c| c.commit(round, digest));
    }

    fn reveal(&self, who: &str, round: u64) {
        let secret = secret(who);
        self.call(who, move |c| c.reveal(round, secret));
    }

    fn entropy(&self, round: u64) -> Entropy {
        self.call("viewer", move |c| c.entropy(round))
            .assert_return_as()
    }

    fn seed(&self, round: u64) -> Option<SHA256Hash> {
        self.call("viewer", move |c| c.seed(round))
            .assert_return_as()
    }

    fn output(&self, round: u64) -> Option<SHA256Hash> {
        self.call("viewer", move |c| c.output(round))
            .assert_return_as()
    }

    // What a prover computes off the chain: the output of the sealed round's seed, and its proof.
    fn evaluate(&self, round: u64) -> Evaluation {
        let seed = self.seed(round).expect("sealed");
        let (y, pi) = vdf::prove(&seed, DELAY);
        Evaluation {
            y: vdf::to_bytes(&y),
            pi: vdf::to_bytes(&pi),
        }
    }

    fn finalize(&self, who: &str, round: u64, evaluation: Evaluation) -> SHA256Hash {
        self.call(who, move |c| c.finalize(round, evaluation))
            .assert_return_as()
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as()
    }
}

// The codes of the conflicts that kept a transaction out of its block.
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

/////////////////////// A round ///////////////////////////////////////////////////////////////////

// Alice and Bob commit, then reveal. Once the round is sealed, its seed is a hash of what they
// revealed, and anyone who has done the squarings finalizes it. Its randomness is a hash of the
// output.
#[test]
fn a_round_runs_from_commitments_to_randomness() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.commit("bob", 0);
    assert_eq!(f.seed(0), None);

    f.at(60);
    f.reveal("alice", 0);
    f.reveal("bob", 0);
    assert_eq!(f.seed(0), None, "the reveal phase is open");

    f.at(90);
    let entropy = entropy_of(&["alice", "bob"]);
    assert_eq!(f.entropy(0), entropy);
    let seed = f.seed(0).unwrap();
    assert_eq!(seed, beacon::seed(&f.beacon, 0, &entropy));

    let evaluation = f.evaluate(0);
    let result = f.call("prover", move |c| c.finalize(0, evaluation));
    let output = vdf::output(&vdf::from_bytes(&evaluation.y));
    assert_eq!(result.assert_return_as::<SHA256Hash>(), output);
    result.assert_event::<Finalized>(0, |event| {
        let round: Topic = 0u64.into_topic().into();
        let prover: Topic = addr("prover").into_topic().into();
        assert_eq!(event.topic(1), Some(&round));
        assert_eq!(event.topic(2), Some(&prover));
        assert_eq!(event.payload().output, output);
    });
    f.env.advance_block();
    assert_eq!(f.output(0), Some(output));
    let randomness: SHA256Hash = f.call("consumer", |c| c.randomness(0)).assert_return_as();
    assert_eq!(output, randomness);
}

// Before a round is final, a consumer's read of its randomness is refused, and it can wait.
#[test]
fn randomness_waits_for_finalization() {
    let f = Fixture::new();
    f.refused("consumer", BeaconError::NotFinal, |c| {
        c.try_randomness(0).unwrap_err()
    });
    assert_eq!(f.output(0), None);
}

// Commitments are taken until the reveal phase, reveals only during it, and finalization only
// after it.
#[test]
fn each_phase_takes_its_own_calls() {
    let f = Fixture::new();
    // Round 1 opens at 100, but takes commitments from the start.
    f.commit("alice", 1);
    f.commit("alice", 0);
    f.refused("alice", BeaconError::NotRevealing, |c| {
        c.try_reveal(0, secret("alice")).unwrap_err()
    });

    f.at(60);
    let late = commitment_of(&f.beacon, 0, "bob");
    f.refused("bob", BeaconError::CommitClosed, move |c| {
        c.try_commit(0, late).unwrap_err()
    });
    f.refused("prover", BeaconError::NotSealed, |c| {
        c.try_finalize(
            0,
            Evaluation {
                y: [1; 256],
                pi: [1; 256],
            },
        )
        .unwrap_err()
    });
    f.reveal("alice", 0);

    f.at(90);
    f.refused("alice", BeaconError::NotRevealing, |c| {
        c.try_reveal(1, secret("alice")).unwrap_err()
    });
    let evaluation = f.evaluate(0);
    f.finalize("prover", 0, evaluation);

    f.at(160);
    f.reveal("alice", 1);
}

// A commitment names its contributor. Nobody else can reveal it, even with the secret, and it is
// revealed once.
#[test]
fn only_the_contributor_reveals_their_commitment_once() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.at(60);
    f.refused("mallory", BeaconError::NotCommitted, |c| {
        c.try_reveal(0, secret("alice")).unwrap_err()
    });
    f.refused("alice", BeaconError::NotCommitted, |c| {
        c.try_reveal(0, secret("bob")).unwrap_err()
    });
    f.reveal("alice", 0);
    f.env.advance_block();
    f.refused("alice", BeaconError::NotCommitted, |c| {
        c.try_reveal(0, secret("alice")).unwrap_err()
    });
    assert_eq!(f.entropy(0), entropy_of(&["alice"]));
}

// A commitment counts for the round it was made for. Mallory waits until round 0 takes reveals,
// so she has seen Alice's. Round 1 still takes commitments, so she sends one made for round 0
// under round 1. Her reveal in round 0 finds no commitment there.
#[test]
fn a_commitment_counts_only_in_the_round_it_was_made_for() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.at(60);
    f.reveal("alice", 0);
    let for_round_0 = commitment_of(&f.beacon, 0, "mallory");
    f.call("mallory", move |c| c.commit(1, for_round_0));
    f.env.advance_block();
    f.refused("mallory", BeaconError::NotCommitted, |c| {
        c.try_reveal(0, secret("mallory")).unwrap_err()
    });
    assert_eq!(f.entropy(0), entropy_of(&["alice"]));
}

// A round nobody revealed in has no output. Its seed was known to everyone from the start, so
// its output could have been computed long before: it would be no randomness at all.
#[test]
fn a_round_nobody_revealed_in_is_void() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.at(90);
    assert_eq!(f.entropy(0).reveals, 0);
    let evaluation = f.evaluate(0);
    f.refused("prover", BeaconError::Void, move |c| {
        c.try_finalize(0, evaluation).unwrap_err()
    });
}

// The contract checks the output and its proof. A wrong one is refused, and the round waits for
// the right one.
#[test]
fn a_wrong_evaluation_is_refused() {
    let f = Fixture::new();
    for round in [0, 1] {
        f.commit("alice", round);
    }
    f.at(60);
    f.reveal("alice", 0);
    f.at(160);
    f.reveal("alice", 1);
    f.at(190);
    let right = f.evaluate(0);

    let mut wrong_y = right;
    wrong_y.y[255] ^= 1;
    let mut wrong_pi = right;
    wrong_pi.pi[255] ^= 1;
    // The output and proof of round 1, which has another seed.
    let other_round = f.evaluate(1);
    // The output one squaring short, and its proof.
    let (y, pi) = vdf::prove(&f.seed(0).unwrap(), DELAY - 1);
    let short = Evaluation {
        y: vdf::to_bytes(&y),
        pi: vdf::to_bytes(&pi),
    };
    // RSA-2048 itself, which is not a residue below it.
    let unreduced = Evaluation {
        y: vdf::RSA_2048,
        pi: right.pi,
    };
    for wrong in [wrong_y, wrong_pi, other_round, short, unreduced] {
        f.refused("prover", BeaconError::InvalidEvaluation, move |c| {
            c.try_finalize(0, wrong).unwrap_err()
        });
    }
    assert_eq!(f.output(0), None);
    f.finalize("prover", 0, right);
}

// The output is a function of the round, so two provers who finalize it in one block write the
// same bytes, and both land. A round that is final returns its randomness without checking.
#[test]
fn two_finalizations_in_one_block_both_land() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.at(60);
    f.reveal("alice", 0);
    f.at(90);
    let evaluation = f.evaluate(0);
    // The same output with the other sign, and its proof with the other sign: a second prover may
    // well send that.
    let negated = {
        let negate = |bytes: &[u8; 256]| {
            vdf::to_bytes(&beacon::mont::sub(vdf::RSA.n(), &vdf::from_bytes(bytes)).0)
        };
        Evaluation {
            y: negate(&evaluation.y),
            pi: negate(&evaluation.pi),
        }
    };

    let mut first = f.pending("prover", move |c| {
        c.finalize(0, evaluation);
    });
    let mut second = f.pending("other-prover", move |c| {
        c.finalize(0, negated);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(second.try_commit_transaction(), TryCommitResult::Ok);
    drop((first, second));
    f.env.advance_block();

    let output = f.output(0).unwrap();
    assert_eq!(output, vdf::output(&vdf::from_bytes(&evaluation.y)));
    let junk = Evaluation {
        y: [0; 256],
        pi: [0; 256],
    };
    assert_eq!(f.finalize("late", 0, junk), output);
}

/////////////////////// One block ///////////////////////////////////////////////////////////////

// Commitments are separate items, and reveals add to the round's sums, so forty contributors
// commit in one block and reveal in another, and nobody conflicts.
#[test]
fn forty_contributors_commit_in_one_block_and_reveal_in_another() {
    let f = Fixture::new();
    let crowd = names("contributor", 40);
    let beacon = f.beacon;
    let mut committing: Vec<_> = crowd
        .iter()
        .map(|who| {
            let digest = commitment_of(&beacon, 0, who);
            f.pending(who, move |c| c.commit(0, digest))
        })
        .collect();
    for tx in &mut committing {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(committing);

    f.at(60);
    let mut revealing: Vec<_> = crowd
        .iter()
        .map(|who| {
            let secret = secret(who);
            f.pending(who, move |c| c.reveal(0, secret))
        })
        .collect();
    for tx in &mut revealing {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(revealing);
    f.env.advance_block();

    let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
    assert_eq!(f.entropy(0), entropy_of(&crowd));
}

// Two reveals of one commitment in one block both find it there, and both delete it. The delete
// is exclusive, so only one lands, and the secret is counted once.
#[test]
fn a_commitment_revealed_twice_in_one_block_counts_once() {
    let f = Fixture::new();
    f.commit("alice", 0);
    f.at(60);
    let secret = secret("alice");
    let mut first = f.pending("alice", move |c| c.reveal(0, secret));
    let mut second = f.pending("alice", move |c| c.reveal(0, secret));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.entropy(0), entropy_of(&["alice"]));
}

/////////////////////// Rounds and the schedule /////////////////////////////////////////////////

#[test]
fn rounds_follow_the_schedule() {
    let f = Fixture::new();
    let times: RoundTimes = f.call("viewer", |c| c.round_times(2)).assert_return_as();
    let secs = |s: u64| start() + TimeSpan::from_secs(s);
    assert_eq!(
        times,
        RoundTimes {
            opens: secs(200),
            reveals_from: secs(260),
            sealed_at: secs(290),
        }
    );

    // The first round whose reveals begin at a time or later: the soonest a draw closing then can
    // use.
    let first = |s: u64| -> u64 {
        f.call("viewer", move |c| c.first_round_revealing_after(secs(s)))
            .assert_return_as()
    };
    assert_eq!(first(0), 0);
    assert_eq!(first(60), 0);
    assert_eq!(first(61), 1);
    assert_eq!(first(160), 1);
    assert_eq!(first(161), 2);
    let before_start: u64 = f
        .call("viewer", |c| {
            c.first_round_revealing_after(TimePoint::UNIX_EPOCH)
        })
        .assert_return_as();
    assert_eq!(before_start, 0);

    // A round so far off that its time overflows has none.
    f.refused("viewer", BeaconError::NoSuchRound, |c| {
        c.try_round_times(u64::MAX).unwrap_err()
    });
}

#[test]
fn a_beacon_starts_once_on_sound_terms() {
    let f = Fixture::new();
    let terms = f.terms;
    f.refused("founder", BeaconError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let zero = TimeSpan::ZERO;
    let unsound = [
        Schedule {
            period: zero,
            ..schedule()
        },
        Schedule {
            commit_span: zero,
            ..schedule()
        },
        Schedule {
            reveal_span: zero,
            ..schedule()
        },
        Schedule {
            delay: 0,
            ..schedule()
        },
    ]
    .map(|schedule| Terms {
        schedule,
        item_fee: 0,
    })
    .into_iter()
    .chain([Terms {
        schedule: schedule(),
        item_fee: -1,
    }]);
    for (i, terms) in unsound.enumerate() {
        env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let nonce = SHA256Hash::new(Sha256::digest([i as u8]).into());
                let beacon = deploy_contract(&nonce, code.as_hash());
                let refused = BeaconClient::new(&beacon)
                    .try_initialize(terms)
                    .unwrap_err();
                assert_eq!(
                    refused.try_as::<BeaconError>(),
                    Some(BeaconError::InvalidTerms)
                );
            }))
        })
        .assert_success();
    }
}

/////////////////////// Fees /////////////////////////////////////////////////////////////////////

// With storage priced, every call that stores something pays for it: a commitment, a round's
// pool on its first reveals, and an output. The beacon's own native balance never falls below
// what it started with.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["alice", "bob", "carol", "prover"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let beacon = f.native(&f.beacon);
    let before: Vec<i128> = ["alice", "bob", "carol", "prover"]
        .iter()
        .map(|who| f.native(&addr(who)))
        .collect();
    let paid = |i: usize, who: &str| before[i] - f.native(&addr(who));

    for who in ["alice", "bob", "carol"] {
        f.commit(who, 0);
    }
    f.at(60);
    // Alice and Bob reveal in the round's first block with reveals: each sees no pool yet, so
    // each pays for it. Carol reveals later, into a pool already there.
    let mut alice = f.pending("alice", |c| c.reveal(0, secret("alice")));
    let mut bob = f.pending("bob", |c| c.reveal(0, secret("bob")));
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    drop((alice, bob));
    f.env.advance_block();
    f.reveal("carol", 0);

    f.at(90);
    let evaluation = f.evaluate(0);
    f.finalize("prover", 0, evaluation);
    f.env.advance_block();

    assert_eq!(paid(0, "alice"), (1 + POOL_ITEMS) * fee);
    assert_eq!(paid(1, "bob"), (1 + POOL_ITEMS) * fee);
    assert_eq!(paid(2, "carol"), fee);
    assert_eq!(paid(3, "prover"), fee);
    assert!(f.native(&f.beacon) >= beacon);
}

// The item fee pays for the largest item a caller stores: a round's output.
#[test]
fn the_largest_item_fits_the_fee() {
    let output = SHA256Hash::new([0xff; 32]);
    assert_eq!(encode_xdr(&output).unwrap().len(), MAX_ITEM_BYTES as usize);
    assert!(encode_xdr(&true).unwrap().len() <= MAX_ITEM_BYTES as usize);
}
