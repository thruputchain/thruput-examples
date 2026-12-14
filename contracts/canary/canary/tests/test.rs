mod common;

use canary::curve::{Curve, Point};
use canary::*;
use common::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;
use token::{TokenClient, TokenMetadataClient};

const BOUNTY: i128 = 1_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(solver: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(solver.as_bytes()).into())
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every claim in these tests checks it against the contract's own.
fn commitment_of(canary: &ContractAddress, id: &RungId, solver: &str, log: U256) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(canary.as_ref());
    hasher.update(**id);
    hasher.update(addr(solver).as_ref());
    hasher.update(*salt(solver));
    hasher.update(log.to_be_bytes());
    SHA256Hash::new(hasher.finalize().into())
}

// A curve's id, computed here as a client off the chain would.
fn id_of(curve: &Curve) -> RungId {
    let mut hasher = Sha256::new();
    hasher.update(canary::curve::CURVE_DOMAIN);
    for number in [curve.p, curve.a, curve.b, curve.g.x, curve.g.y, curve.n] {
        hasher.update(number.to_be_bytes());
    }
    SHA256Hash::new(hasher.finalize().into())
}

fn ristretto_id() -> RungId {
    SHA256Hash::new(Sha256::digest(RISTRETTO255_DOMAIN).into())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    canary: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    // A canary started at `start()`. Each of `people` holds currency, and grants the canary
    // allowances on it and, under priced storage, on the native token for the item fee.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = token::register_mock_contract(&env);
        let native = TokenClient::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the canary starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                token::MetadataInitClient::new(&currency).initialize(
                    &founder,
                    "Bounty".try_into().unwrap(),
                    "BNT".try_into().unwrap(),
                    0,
                );
                for holder in &holders {
                    token::TokenMintClient::new(&currency).mint(holder, 100 * BOUNTY);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            currency: Address::new(currency),
            item_fee,
        };

        // Deploy and start the canary in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut canary = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                canary = deploy_contract(&sha256_static!("canary"), code.as_hash());
                if storage == Storage::Priced {
                    // For the canary's own items, with room to spare.
                    native.transfer(&canary, NATIVE / 100);
                }
                CanaryClient::new(&canary).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, canary) = (*who, canary);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    TokenClient::new(&currency).adjust_allowance(&canary, 100 * BOUNTY);
                    if item_fee > 0 {
                        TokenClient::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&canary, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            canary,
            currency,
            terms,
        }
    }

    // Run `f` against the canary as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(CanaryClient) -> R) -> TransactResult {
        let canary = self.canary;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(CanaryClient::new(&canary))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(CanaryClient) + 'static,
    ) -> MockTransactionHandler {
        let canary = self.canary;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(CanaryClient::new(&canary))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: CanaryError, f: impl FnOnce(CanaryClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<CanaryError>(), Some(error));
        });
    }

    fn open(&self, opener: &str, curve: Curve) -> RungId {
        let id = self
            .call(opener, move |c| c.open(curve))
            .assert_return_as::<RungId>();
        self.env.advance_block();
        id
    }

    fn open_refused(&self, curve: Curve, error: CanaryError) {
        self.refused("opener", error, move |c| c.try_open(curve).unwrap_err());
    }

    fn rung(&self, id: RungId) -> Option<Rung> {
        self.call("viewer", move |c| c.rung(id))
            .assert_return_as::<Option<Rung>>()
    }

    // The point rung `id` asks the logarithm of, and its curve.
    fn puzzle(&self, id: RungId) -> CurvePuzzle {
        match self.rung(id).unwrap().puzzle {
            Puzzle::Curve(puzzle) => puzzle,
            Puzzle::Ristretto255(_) => panic!("not a curve's rung"),
        }
    }

    // Solve rung `id`, on a small curve, as a solver would off the chain.
    fn solve(&self, id: RungId) -> U256 {
        let puzzle = self.puzzle(id);
        let small = Small::of(&puzzle.curve);
        U256::from(small.log(Small::point(&puzzle.point)))
    }

    fn fund(&self, funder: &str, id: RungId, amount: i128) {
        self.call(funder, move |c| c.fund(id, amount));
        self.env.advance_block();
    }

    fn fund_refused(&self, funder: &str, id: RungId, amount: i128, error: CanaryError) {
        self.refused(funder, error, move |c| c.try_fund(id, amount).unwrap_err());
    }

    // Commit, as `solver`, to `log` for rung `id`. Checks the commitment against the contract's.
    fn commit(&self, solver: &str, id: RungId, log: U256) {
        let (canary, salt, who) = (self.canary, salt(solver), addr(solver));
        let hash = commitment_of(&canary, &id, solver, log);
        self.call(solver, move |c| {
            assert_eq!(commitment(&canary, &id, &who, &salt, log), hash);
            c.commit(hash)
        });
    }

    // Claim rung `id` with `log` as `solver`, who committed to it.
    fn claimed(&self, solver: &str, id: RungId, log: U256) -> i128 {
        let salt = salt(solver);
        self.call(solver, move |c| c.claim(id, log, salt))
            .assert_return_as::<i128>()
    }

    // Commit to `log` for rung `id` as `solver`, and claim in the next block.
    fn claim(&self, solver: &str, id: RungId, log: U256) -> i128 {
        self.commit(solver, id, log);
        self.env.advance_block();
        let paid = self.claimed(solver, id, log);
        self.env.advance_block();
        paid
    }

    // The error claiming rung `id` with `log` as `solver` throws, once they have committed.
    fn claim_refused(&self, solver: &str, id: RungId, log: U256, error: CanaryError) {
        let salt = salt(solver);
        self.refused(solver, error, move |c| {
            c.try_claim(id, log, salt).unwrap_err()
        });
    }

    fn collect(&self, caller: &str, id: RungId) -> i128 {
        let paid = self
            .call(caller, move |c| c.collect(id))
            .assert_return_as::<i128>();
        self.env.advance_block();
        paid
    }

    fn pot(&self, id: RungId) -> i128 {
        self.call("viewer", move |c| c.pot(id))
            .assert_return_as::<i128>()
    }

    fn fall(&self, id: RungId) -> Option<Fall> {
        self.call("viewer", move |c| c.fall(id))
            .assert_return_as::<Option<Fall>>()
    }

    fn strongest(&self) -> Option<Breach> {
        self.call("viewer", |c| c.strongest())
            .assert_return_as::<Option<Breach>>()
    }

    fn breached(&self, bits: u32) -> bool {
        self.call("viewer", move |c| c.breached(bits))
            .assert_return_as::<bool>()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            TokenClient::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How much currency `holder` has, past the 100 bounties' worth each of `people` started with.
    fn earned(&self, holder: &str) -> i128 {
        self.balance(&self.currency, &addr(holder)) - 100 * BOUNTY
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }

    // Run `f` in a call frame, where the host answers hashes and arithmetic.
    fn within<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce() -> R) -> R {
        self.call("viewer", move |_| f()).assert_return_as::<R>()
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

/////////////////////// Rungs /////////////////////////////////////////////////////////////////////

// Every canary starts with a rung on Ristretto255, the group of Ed25519 keys: 253 bits, and a
// point hashed from the canary's address, so nobody knows its logarithm.
#[test]
fn a_canary_starts_with_a_rung_on_ed25519s_group() {
    let f = Fixture::new(&[]);
    let id = ristretto_id();
    let rung = f.rung(id).unwrap();
    assert_eq!(rung.bits, 253);
    assert_eq!(rung.opened_at, start());
    let Puzzle::Ristretto255(puzzle) = rung.puzzle else {
        panic!("not Ristretto255's rung");
    };
    let canary = f.canary;
    let expected = f.within(move || {
        ristretto::hash_to_point(&puzzle_seed(&canary, &ristretto255_rung())).unwrap()
    });
    assert_eq!(puzzle.point, expected);
    assert_eq!(f.strongest(), None);
    assert!(!f.breached(1));
}

// Anyone opens a rung on a sound curve, under the curve's id. Its point is on the curve, and
// hashed from the canary and the id: two canaries ask about different points on one curve.
#[test]
fn anyone_opens_a_rung_on_a_sound_curve() {
    let f = Fixture::new(&["opener"]);
    let curve = ladder_64();
    let id = f.open("opener", curve);
    assert_eq!(id, id_of(&curve));

    let rung = f.rung(id).unwrap();
    assert_eq!(rung.bits, 64);
    let Puzzle::Curve(puzzle) = rung.puzzle else {
        panic!("not a curve's rung");
    };
    assert_eq!(puzzle.curve, curve);
    let point = puzzle.point;
    assert!(f.within(move || curve.contains(&point)));
    let (canary, other) = (f.canary, addr("another canary"));
    let (here, there) = f.within(move || {
        (
            curve.hash_to_point(&puzzle_seed(&canary, &id)).unwrap(),
            curve.hash_to_point(&puzzle_seed(&other, &id)).unwrap(),
        )
    });
    assert_eq!(here, point);
    assert_ne!(there, point);

    f.open_refused(curve, CanaryError::AlreadyOpen);
}

// The curves that would let somebody take a rung without solving a logarithm of its size are
// refused, and leave nothing behind.
#[test]
fn a_weak_curve_opens_no_rung() {
    let f = Fixture::new(&["opener"]);
    let composite_order = Curve {
        n: ladder_64().n + U256::from(2),
        ..ladder_64()
    };
    for (curve, error) in [
        (anomalous_40(), CanaryError::Anomalous),
        (composite_order, CanaryError::OrderNotPrime),
        (
            Curve {
                n: ladder_64().p - U256::ONE,
                ..ladder_64()
            },
            CanaryError::SmallEmbeddingDegree,
        ),
        (
            Curve {
                g: Point {
                    x: ladder_64().g.x,
                    y: ladder_64().g.y + U256::ONE,
                },
                ..ladder_64()
            },
            CanaryError::NotOnCurve,
        ),
    ] {
        f.open_refused(curve, error);
        assert_eq!(f.rung(id_of(&curve)), None);
    }
}

/////////////////////// Bounties //////////////////////////////////////////////////////////////////

// Thirty funders add to one rung's bounty in one block. Each adds to its pot, and additions merge:
// all thirty land.
#[test]
fn a_crowd_funds_one_rung_in_one_block() {
    let crowd = names("funder", 30);
    let people: Vec<&str> = crowd.iter().map(String::as_str).chain(["opener"]).collect();
    let f = Fixture::new(&people);
    let id = f.open("opener", ladder_32());

    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(n, funder)| f.pending(funder, move |c| c.fund(id, n as i128 + 1)))
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();

    assert_eq!(f.pot(id), (1..=30).sum::<i128>());
    assert_eq!(f.balance(&f.currency, &f.canary), (1..=30).sum::<i128>());
}

#[test]
fn a_bounty_is_for_a_rung_and_more_than_nothing() {
    let f = Fixture::new(&["funder"]);
    let missing = id_of(&ladder_32());
    f.fund_refused("funder", missing, BOUNTY, CanaryError::NoSuchRung);
    let id = f.open("funder", ladder_32());
    f.fund_refused("funder", id, 0, CanaryError::InvalidAmount);
    f.fund_refused("funder", id, -1, CanaryError::InvalidAmount);
}

/////////////////////// Claims ////////////////////////////////////////////////////////////////////

// Alice solves a 32-bit rung, as anyone could in a second, and takes it: the bounty is hers, and
// the canary records the breach.
#[test]
fn the_solver_takes_the_rung_and_its_bounty() {
    let f = Fixture::new(&["alice", "funder", "opener"]);
    let id = f.open("opener", ladder_32());
    f.fund("funder", id, BOUNTY);
    let log = f.solve(id);

    assert_eq!(f.claim("alice", id, log), BOUNTY);
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.pot(id), 0);
    let fall = f.fall(id).unwrap();
    assert_eq!(fall.solver, addr("alice"));
    assert_eq!(fall.log, log);
    assert_eq!(
        f.strongest(),
        Some(Breach {
            rung: id,
            bits: 32,
            fell_at: fall.fell_at
        })
    );
    assert!(f.breached(32));
    assert!(!f.breached(33));

    // The rung is taken, and takes no more bounties.
    f.fund_refused("funder", id, BOUNTY, CanaryError::Fallen);
    f.commit("funder", id, log);
    f.env.advance_block();
    f.claim_refused("funder", id, log, CanaryError::Fallen);
}

#[test]
fn only_the_logarithm_takes_a_rung() {
    let f = Fixture::new(&["alice", "opener"]);
    let id = f.open("opener", ladder_32());
    let log = f.solve(id);
    let n = ladder_32().n;
    // Off by one, and right but for a multiple of the order.
    for wrong in [log + U256::ONE, log + n] {
        f.commit("alice", id, wrong);
        f.env.advance_block();
        f.claim_refused("alice", id, wrong, CanaryError::WrongLog);
    }
    // Nobody can solve the Ristretto255 rung, so any guess is wrong.
    let ristretto = ristretto_id();
    f.commit("alice", ristretto, log);
    f.env.advance_block();
    f.claim_refused("alice", ristretto, log, CanaryError::WrongLog);
    assert_eq!(f.fall(id), None);
}

// A claim reveals its logarithm. So it needs a commitment from an earlier block, made before anyone
// could have seen the claim: not one from the same block, nor the same transaction.
#[test]
fn a_claim_needs_a_commitment_from_an_earlier_block() {
    let f = Fixture::new(&["alice", "opener"]);
    let id = f.open("opener", ladder_32());
    let log = f.solve(id);
    f.claim_refused("alice", id, log, CanaryError::NotCommitted);

    let (canary, salt, alice) = (f.canary, salt("alice"), addr("alice"));
    f.call("alice", move |c| {
        c.commit(commitment(&canary, &id, &alice, &salt, log));
        let refused = c.try_claim(id, log, salt).unwrap_err();
        assert_eq!(
            refused.try_as::<CanaryError>(),
            Some(CanaryError::NotCommitted)
        );
    });
    f.claim_refused("alice", id, log, CanaryError::NotCommitted);

    f.env.advance_block();
    assert_eq!(f.claimed("alice", id, log), 0);
}

// Mallory watches for claims. Alice's reveals the logarithm, but Mallory's own commitment to it is
// from Alice's block at the earliest, and by the next block the rung is Alice's. Copying Alice's
// salt or commitment does not help, since a commitment names its solver. Nor does re-committing
// Alice's commitment, which Alice's earlier one made public, ahead of her claim in its block:
// the claim reads commitments as the block began, and writes none, so nothing conflicts.
#[test]
fn a_copied_claim_takes_nothing() {
    let f = Fixture::new(&["alice", "mallory", "opener", "funder"]);
    let id = f.open("opener", ladder_32());
    f.fund("funder", id, BOUNTY);
    let log = f.solve(id);
    f.commit("alice", id, log);
    f.env.advance_block();

    // In the block of Alice's claim, and ahead of it: Mallory re-commits Alice's commitment,
    // claims with Alice's salt, and commits to the logarithm herself.
    let alices = commitment_of(&f.canary, &id, "alice", log);
    let (canary, mallory, alice_salt) = (f.canary, addr("mallory"), salt("alice"));
    let mut copying = f.pending("mallory", move |c| {
        c.commit(alices);
        let refused = c.try_claim(id, log, alice_salt).unwrap_err();
        assert_eq!(
            refused.try_as::<CanaryError>(),
            Some(CanaryError::NotCommitted)
        );
        c.commit(commitment(&canary, &id, &mallory, &salt("mallory"), log));
    });
    let mut claiming = f.pending("alice", move |c| {
        c.claim(id, log, salt("alice"));
    });
    assert_eq!(copying.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    drop((copying, claiming));
    f.env.advance_block();

    f.claim_refused("mallory", id, log, CanaryError::Fallen);
    assert_eq!(f.fall(id).unwrap().solver, addr("alice"));
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.earned("mallory"), 0);
}

// Alice and Bob each solve the rung, and claim in one block. Both find it standing, and the
// first to commit takes it; the other conflicts on the fall and is left out of the block.
#[test]
fn two_claims_on_one_rung_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "bob", "opener", "funder"]);
    let id = f.open("opener", ladder_32());
    f.fund("funder", id, BOUNTY);
    let log = f.solve(id);
    f.commit("alice", id, log);
    f.commit("bob", id, log);
    f.env.advance_block();

    let mut alice = f.pending("alice", move |c| {
        c.claim(id, log, salt("alice"));
    });
    let mut bob = f.pending("bob", move |c| {
        c.claim(id, log, salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(bob.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((alice, bob));
    f.env.advance_block();

    assert_eq!(f.fall(id).unwrap().solver, addr("alice"));
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.earned("bob"), 0);
}

// A bounty that lands in the block a rung falls in finds it standing, and the claim, which read the
// pot as the block began, does not pay it. It is the solver's: anyone may collect it for them.
#[test]
fn a_bounty_in_the_block_of_the_fall_goes_to_the_solver() {
    let f = Fixture::new(&["alice", "opener", "funder", "late"]);
    let id = f.open("opener", ladder_32());
    f.fund("funder", id, BOUNTY);
    let log = f.solve(id);
    f.commit("alice", id, log);
    f.env.advance_block();
    f.refused("viewer", CanaryError::NotFallen, move |c| {
        c.try_collect(id).unwrap_err()
    });

    let mut claiming = f.pending("alice", move |c| {
        assert_eq!(c.claim(id, log, salt("alice")), BOUNTY);
    });
    let mut funding = f.pending("late", move |c| c.fund(id, 7));
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(funding.try_commit_transaction(), TryCommitResult::Ok);
    drop((claiming, funding));
    f.env.advance_block();

    assert_eq!(f.pot(id), 7);
    assert_eq!(f.collect("viewer", id), 7);
    assert_eq!(f.earned("alice"), BOUNTY + 7);
    assert_eq!(f.collect("viewer", id), 0);
}

// The canary keeps the largest rung taken. A smaller fall after a larger one leaves it.
#[test]
fn the_breach_is_the_largest_fall() {
    let f = Fixture::new(&["alice", "bob", "opener"]);
    let small = f.open("opener", ladder_32());
    let large = f.open("opener", ladder_36());
    let (small_log, large_log) = (f.solve(small), f.solve(large));

    f.claim("alice", large, large_log);
    assert_eq!(f.strongest().unwrap().bits, 36);
    f.claim("bob", small, small_log);
    let breach = f.strongest().unwrap();
    assert_eq!((breach.rung, breach.bits), (large, 36));
    assert!(f.breached(36) && !f.breached(37));
}

// The 32-bit curve again, but generated by `k·g`: another rung, with another point.
fn ladder_32_from(k: u128) -> Curve {
    let curve = ladder_32();
    let small = Small::of(&curve);
    let (x, y) = small.times(k, Some(small.g)).unwrap();
    Curve {
        g: Point {
            x: U256::from(x),
            y: U256::from(y),
        },
        ..curve
    }
}

// Claims on different rungs write different falls, and each pays from the canary's one balance in
// the currency, which the token checks as a total when they commit. When neither raises the
// breach, they land in one block. When both would, each writes the breach, and one waits a block.
#[test]
fn claims_on_different_rungs_share_a_block_unless_both_raise_the_breach() {
    let f = Fixture::new(&["alice", "bob", "carol", "opener", "funder"]);
    let large = f.open("opener", ladder_36());
    let ids: Vec<RungId> = (2..=3)
        .map(|k| f.open("opener", ladder_32_from(k)))
        .collect();
    for id in &ids {
        f.fund("funder", *id, BOUNTY);
    }
    let logs: Vec<U256> = ids.iter().map(|id| f.solve(*id)).collect();
    for (solver, (id, log)) in ["alice", "bob"].iter().zip(ids.iter().zip(&logs)) {
        f.commit(solver, *id, *log);
    }
    f.env.advance_block();

    // Both raise the breach from nothing: Bob's conflicts on it.
    let (a, b) = ((ids[0], logs[0]), (ids[1], logs[1]));
    let mut alice = f.pending("alice", move |c| {
        c.claim(a.0, a.1, salt("alice"));
    });
    let mut bob = f.pending("bob", move |c| {
        c.claim(b.0, b.1, salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(bob.try_commit_transaction()).is_empty());
    drop((alice, bob));
    f.env.advance_block();
    assert_eq!(f.fall(b.0), None);

    // Carol takes the 36-bit rung. Then Bob's claim, and another on a fresh 32-bit rung, raise
    // nothing, and land in one block.
    let large_log = f.solve(large);
    f.claim("carol", large, large_log);
    let c_id = f.open("opener", ladder_32_from(5));
    f.fund("funder", c_id, BOUNTY);
    let c_log = f.solve(c_id);
    f.commit("alice", c_id, c_log);
    f.env.advance_block();
    let mut alice = f.pending("alice", move |c| {
        c.claim(c_id, c_log, salt("alice"));
    });
    let mut bob = f.pending("bob", move |c| {
        c.claim(b.0, b.1, salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    drop((alice, bob));
    f.env.advance_block();

    assert_eq!(f.earned("alice"), 2 * BOUNTY);
    assert_eq!(f.earned("bob"), BOUNTY);
    assert_eq!(f.balance(&f.currency, &f.canary), 0);
    assert_eq!(f.strongest().unwrap().rung, large);
}

/////////////////////// Starting ////////////////////////////////////////////////////////////////

#[test]
fn a_canary_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(&[]);
    let terms = f.terms;
    f.refused("founder", CanaryError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    for currency in [ContractAddress::default(), ADDRESS_NATIVE_TOKEN] {
        let result = env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let canary = deploy_contract(&sha256_static!("canary"), code.as_hash());
                let refused = CanaryClient::new(&canary)
                    .try_initialize(Terms {
                        currency: Address::new(currency),
                        item_fee: 0,
                    })
                    .unwrap_err();
                assert_eq!(
                    refused.try_as::<CanaryError>(),
                    Some(CanaryError::InvalidTerms)
                );
            }))
        });
        result.assert_success();
    }
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let rung = Rung {
        puzzle: Puzzle::Curve(CurvePuzzle {
            curve: p256(),
            point: p256().g,
        }),
        bits: 256,
        opened_at: TimePoint::new(u64::MAX),
    };
    assert_eq!(encode_xdr(&rung).unwrap().len(), MAX_ITEM_BYTES as usize);
    let fall = Fall {
        solver: addr("alice"),
        log: p256().n,
        fell_at: TimePoint::new(u64::MAX),
    };
    assert!(encode_xdr(&fall).unwrap().len() <= MAX_ITEM_BYTES as usize);
    let breach = Breach {
        rung: SHA256Hash::new([0xff; 32]),
        bits: 256,
        fell_at: TimePoint::new(u64::MAX),
    };
    assert!(encode_xdr(&breach).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, every call that stores something pays for it. The canary's native balance
// never falls below what it had once it started: callers' item fees cover their rungs and pots,
// commitments, falls and breaches.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["alice", "opener", "funder"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let canary = f.native(&f.canary);
    let before = |who: &str| f.native(&addr(who));
    let (alice, opener, funder) = (before("alice"), before("opener"), before("funder"));

    let id = f.open("opener", ladder_32());
    f.fund("funder", id, BOUNTY);
    f.fund("funder", id, BOUNTY);
    let log = f.solve(id);
    assert_eq!(f.claim("alice", id, log), 2 * BOUNTY);
    assert!(f.native(&f.canary) >= canary);

    // A rung and its pot for the opener. A commitment, a fall and a breach for Alice. Nothing for
    // the funder, whose bounties go in a pot the opener paid for.
    assert_eq!(opener - f.native(&addr("opener")), 2 * fee);
    assert_eq!(alice - f.native(&addr("alice")), 3 * fee);
    assert_eq!(funder - f.native(&addr("funder")), 0);
}

// The founder pays for the canary's own items, in the native tokens it sends the canary before it
// starts: its terms, the Ristretto255 rung, and that rung's pot, which the first bounty on it
// creates. The funder pays nothing for it.
#[test]
fn the_founder_pays_for_the_ristretto255_rungs_pot() {
    let f = Fixture::with(Storage::Priced, &["funder"]);
    let (canary, funder) = (f.native(&f.canary), f.native(&addr("funder")));
    f.fund("funder", ristretto_id(), BOUNTY);
    assert_eq!(f.pot(ristretto_id()), BOUNTY);
    let spent = canary - f.native(&f.canary);
    assert!(spent > 0 && spent <= f.terms.item_fee);
    assert_eq!(f.native(&addr("funder")), funder);
}
