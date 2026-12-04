//! Sortition, run natively on a beacon: draws from enrollment to seats, the shuffle, what lands in
//! one block, and what each call pays for.

use beacon::{BeaconClient, Evaluation, Schedule, vdf};
use sha2::{Digest, Sha256};
use sortition::shuffle::{shuffled, unshuffled};
use sortition::*;
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

const DELAY: u64 = 64;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// Round `r` takes commitments until `100·r + 60` seconds after the start, reveals until
// `100·r + 90`, and is sealed from then.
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

fn hash(text: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(text.as_bytes()).into())
}

fn names(prefix: &str, n: usize) -> Vec<ContractAddress> {
    (0..n).map(|i| addr(&format!("{prefix}-{i}"))).collect()
}

fn batch(candidates: &[ContractAddress]) -> Candidates {
    candidates.to_vec().try_into().unwrap()
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    beacon: ContractAddress,
    sortition: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new() -> Self {
        Self::with(Storage::Free, &[])
    }

    // A beacon and a sortition contract on it, started at `start()`. Under priced storage, each
    // of `people` holds native tokens, and grants both an allowance on them for item fees.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let (beacon_fee, item_fee) = match storage {
            Storage::Free => (0, 0),
            Storage::Priced => {
                for who in people
                    .iter()
                    .map(|p| addr(p))
                    .chain([founder, ADDRESS_NATIVE_TOKEN])
                {
                    env.setup_grant_storage_tokens(&who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                let (base, per_byte) =
                    (prices.base_data_item_cost, prices.bytestring_cost_per_byte);
                (
                    beacon::item_fee_needed(base, per_byte),
                    item_fee_needed(base, per_byte),
                )
            }
        };
        let beacon_code = beacon::register_mock_contract(&env);
        let code = register_mock_contract(&env);

        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let (mut beacon, mut sortition) = (founder, founder);
        let mut terms = None;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
                beacon = deploy_contract(&sha256_static!("beacon"), beacon_code.as_hash());
                sortition = deploy_contract(&sha256_static!("sortition"), code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&beacon, NATIVE / 100);
                    native.transfer(&sortition, NATIVE / 100);
                }
                BeaconClient::new(&beacon).initialize(beacon::Terms {
                    schedule: schedule(),
                    item_fee: beacon_fee,
                });
                let sortition_terms = Terms {
                    beacon: Address::new(beacon),
                    item_fee,
                };
                SortitionClient::new(&sortition).initialize(sortition_terms);
                terms = Some(sortition_terms);
            }))
        })
        .assert_success();
        env.advance_block();

        if item_fee > 0 {
            for who in people {
                env.transact(|tx| {
                    tx.call(&addr(who)).run(move || {
                        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
                        native.adjust_allowance(&beacon, NATIVE / 4);
                        native.adjust_allowance(&sortition, NATIVE / 4);
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _codes: [beacon_code, code],
            beacon,
            sortition,
            terms: terms.unwrap(),
        }
    }

    fn at(&self, secs: u64) {
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(secs));
    }

    // Run `f` against the sortition contract as `caller`, in a block of its own, and require it
    // to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(SortitionClient) -> R,
    ) -> TransactResult {
        self.call_as(&addr(caller), f)
    }

    fn call_as<R: WriteXDR>(
        &self,
        caller: &ContractAddress,
        f: impl FnOnce(SortitionClient) -> R,
    ) -> TransactResult {
        let sortition = self.sortition;
        let result = self.env.transact(|tx| {
            tx.call(caller)
                .run(AssertUnwindSafe(|| f(SortitionClient::new(&sortition))))
        });
        result.assert_success();
        self.env.advance_block();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(SortitionClient) + 'static,
    ) -> MockTransactionHandler {
        let sortition = self.sortition;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || {
                f(SortitionClient::new(&sortition))
            }))
            .assert_success();
        tx
    }

    fn refused(
        &self,
        caller: &str,
        error: SortitionError,
        f: impl FnOnce(SortitionClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<SortitionError>(), Some(error));
        });
    }

    // Run `f` in a call frame, where the host answers hashes.
    fn within<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce() -> R) -> R {
        self.call("viewer", move |_| f()).assert_return_as()
    }

    fn create(&self, organizer: &str, label: &str, round: u64, seats: u32) -> DrawId {
        let label = hash(label);
        self.call(organizer, move |c| c.create(label, round, seats))
            .assert_return_as()
    }

    fn enroll(&self, organizer: &str, id: DrawId, candidates: &[ContractAddress]) -> u32 {
        let candidates = batch(candidates);
        self.call(organizer, move |c| c.enroll(id, candidates))
            .assert_return_as()
    }

    // Contribute to beacon round `round` as `who`: commit now, and reveal when it reveals.
    fn commit(&self, who: &str, round: u64) {
        let (beacon, secret) = (self.beacon, hash(who));
        let digest = beacon::commitment(&beacon, round, &addr(who), &secret);
        self.call(who, move |_| {
            BeaconClient::new(&beacon).commit(round, digest)
        });
    }

    fn reveal(&self, who: &str, round: u64) {
        let (beacon, secret) = (self.beacon, hash(who));
        self.call(who, move |_| {
            BeaconClient::new(&beacon).reveal(round, secret)
        });
    }

    // Finalize a sealed beacon round, doing its squarings as a prover would.
    fn finalize(&self, round: u64) -> SHA256Hash {
        let beacon = self.beacon;
        let seed: SHA256Hash = self
            .call("prover", move |_| {
                BeaconClient::new(&beacon).seed(round).unwrap()
            })
            .assert_return_as();
        let (y, pi) = vdf::prove(&seed, DELAY);
        let evaluation = Evaluation {
            y: vdf::to_bytes(&y),
            pi: vdf::to_bytes(&pi),
        };
        self.call("prover", move |_| {
            BeaconClient::new(&beacon).finalize(round, evaluation)
        })
        .assert_return_as()
    }

    // Run beacon round `round` from start to finish, with `contributor` revealing in it.
    fn run_round(&self, round: u64, contributor: &str) -> SHA256Hash {
        self.commit(contributor, round);
        self.at(100 * round + 60);
        self.reveal(contributor, round);
        self.at(100 * round + 90);
        self.finalize(round)
    }

    fn seated(&self, id: DrawId, candidate: &ContractAddress) -> bool {
        let candidate = *candidate;
        self.call("viewer", move |c| c.seated(id, candidate))
            .assert_return_as()
    }

    fn seat(&self, id: DrawId, seat: u32) -> ContractAddress {
        self.call("viewer", move |c| c.seat(id, seat))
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

/////////////////////// The shuffle /////////////////////////////////////////////////////////////

// The positions match Ethereum's `compute_shuffled_index`, as the consensus spec writes it in
// Python, for the seed 0, 1, …, 31.
#[test]
fn the_shuffle_is_ethereums() {
    let f = Fixture::new();
    let seed = SHA256Hash::new(core::array::from_fn(|i| i as u8));
    let positions = |count: u32| -> Vec<u32> {
        f.within(move || {
            (0..count.min(10))
                .map(|i| shuffled(i, count, &seed))
                .collect()
        })
    };
    assert_eq!(positions(1), [0]);
    assert_eq!(positions(2), [1, 0]);
    assert_eq!(positions(10), [5, 2, 3, 1, 9, 6, 7, 4, 0, 8]);
    assert_eq!(
        positions(300),
        [66, 47, 237, 12, 174, 62, 270, 173, 204, 210]
    );
    assert_eq!(
        positions(1000),
        [351, 409, 372, 695, 704, 12, 337, 122, 240, 944]
    );
}

// Running the rounds backwards undoes the shuffle, so a seat's holder is found directly.
#[test]
fn unshuffling_undoes_the_shuffle() {
    let f = Fixture::new();
    let undone: bool = f.within(|| {
        let seed = hash("seed");
        (0..300).all(|i| unshuffled(shuffled(i, 300, &seed), 300, &seed) == i)
    });
    assert!(undone);
}

// Over many seeds, each of ten candidates takes one of three seats about three times in ten.
#[test]
fn every_candidate_is_as_likely_to_be_seated() {
    let f = Fixture::new();
    const SEEDS: u32 = 400;
    let tally: Vec<u32> = f.within(|| {
        let mut tally = vec![0u32; 10];
        for s in 0..SEEDS {
            let seed = hash(&s.to_string());
            for (i, seated) in tally.iter_mut().enumerate() {
                if shuffled(i as u32, 10, &seed) < 3 {
                    *seated += 1;
                }
            }
        }
        tally
    });
    // 120 expected; a binomial's standard deviation here is about 9.
    for seated in tally {
        assert!(
            (80..=160).contains(&seated),
            "seated {seated} times in {SEEDS}"
        );
    }
}

/////////////////////// A draw ///////////////////////////////////////////////////////////////////

// Twenty candidates, five seats. Once round 0 is final, exactly five are seated, and the seats list
// the same five.
#[test]
fn a_draw_seats_exactly_its_seats() {
    let f = Fixture::new();
    let id = f.create("organizer", "panel", 0, 5);
    let pool = names("member", 20);
    assert_eq!(f.enroll("organizer", id, &pool[..12]), 12);
    assert_eq!(f.enroll("organizer", id, &pool[12..]), 20);

    f.refused("viewer", SortitionError::NotDrawn, |c| {
        c.try_seat(id, 0).unwrap_err()
    });
    let randomness = f.run_round(0, "organizer");

    let seated: Vec<_> = pool.iter().filter(|m| f.seated(id, m)).copied().collect();
    assert_eq!(seated.len(), 5);
    let mut seats: Vec<_> = (0..5).map(|s| f.seat(id, s)).collect();
    seats.sort();
    let mut expected = seated.clone();
    expected.sort();
    assert_eq!(seats, expected);
    f.refused("viewer", SortitionError::NoSuchSeat, |c| {
        c.try_seat(id, 5).unwrap_err()
    });

    // The seats are the shuffle's first positions, keyed by the draw and the round's randomness.
    let first: ContractAddress =
        f.within(move || pool[unshuffled(0, 20, &shuffle_seed(&id, &randomness)) as usize]);
    assert_eq!(f.seat(id, 0), first);
}

// With fewer candidates than seats, everyone is seated.
#[test]
fn a_small_pool_is_seated_whole() {
    let f = Fixture::new();
    let id = f.create("organizer", "small", 0, 5);
    let pool = names("member", 3);
    f.enroll("organizer", id, &pool);
    f.run_round(0, "organizer");
    assert!(pool.iter().all(|m| f.seated(id, m)));
    f.refused("viewer", SortitionError::NoSuchSeat, |c| {
        c.try_seat(id, 3).unwrap_err()
    });
    f.refused("viewer", SortitionError::NotEnrolled, |c| {
        c.try_seated(id, addr("stranger")).unwrap_err()
    });
}

// Two draws on one round, with one pool, shuffle independently.
#[test]
fn draws_on_one_round_are_independent() {
    let f = Fixture::new();
    let pool = names("member", 20);
    let a = f.create("organizer", "a", 0, 5);
    let b = f.create("organizer", "b", 0, 5);
    f.enroll("organizer", a, &pool);
    f.enroll("organizer", b, &pool);
    f.run_round(0, "organizer");
    let seats = |id| -> Vec<bool> { pool.iter().map(|m| f.seated(id, m)).collect() };
    assert_ne!(seats(a), seats(b));
}

/////////////////////// Who may do what, and when //////////////////////////////////////////////////

// A draw needs a round whose reveals have not begun, and enrollment closes when they do: the pool
// is fixed before anyone can know the seed.
#[test]
fn enrollment_closes_before_the_seed_can_be_known() {
    let f = Fixture::new();
    let id = f.create("organizer", "panel", 0, 2);
    f.at(60);
    let late = batch(&names("member", 1));
    f.refused("organizer", SortitionError::Closed, move |c| {
        c.try_enroll(id, late).unwrap_err()
    });
    f.refused("organizer", SortitionError::RoundTooLate, |c| {
        c.try_create(hash("too late"), 0, 2).unwrap_err()
    });
    // Round 1 reveals from 160: a draw may still use it.
    f.create("organizer", "next", 1, 2);
}

#[test]
fn only_the_organizer_enrolls_and_each_candidate_once() {
    let f = Fixture::new();
    let id = f.create("organizer", "panel", 0, 2);
    let pool = names("member", 3);
    let batch_of = |c: &[ContractAddress]| batch(c);
    let theirs = batch_of(&pool);
    f.refused("mallory", SortitionError::NotOrganizer, move |c| {
        c.try_enroll(id, theirs).unwrap_err()
    });
    let twice = batch_of(&[pool[0], pool[1], pool[0]]);
    f.refused("organizer", SortitionError::AlreadyEnrolled, move |c| {
        c.try_enroll(id, twice).unwrap_err()
    });
    f.enroll("organizer", id, &pool[..2]);
    let again = batch_of(&pool[1..]);
    f.refused("organizer", SortitionError::AlreadyEnrolled, move |c| {
        c.try_enroll(id, again).unwrap_err()
    });
    assert_eq!(
        f.call("viewer", |c| c.enrolled(id))
            .assert_return_as::<u32>(),
        2
    );

    let label = hash("panel");
    f.refused("organizer", SortitionError::AlreadyExists, move |c| {
        c.try_create(label, 0, 2).unwrap_err()
    });
    f.refused("organizer", SortitionError::NoSeats, |c| {
        c.try_create(hash("empty"), 0, 0).unwrap_err()
    });
}

// Two enrollments in one draw in one block both number their candidates from the count as the
// block began, so they would both take index 0. Those writes are exclusive: one lands.
#[test]
fn two_enrollments_in_one_block_conflict() {
    let f = Fixture::new();
    let id = f.create("organizer", "panel", 0, 2);
    let pool = names("member", 2);
    let (first_batch, second_batch) = (batch(&pool[..1]), batch(&pool[1..]));
    let mut first = f.pending("organizer", move |c| {
        c.enroll(id, first_batch);
    });
    let mut second = f.pending("organizer", move |c| {
        c.enroll(id, second_batch);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();
    assert_eq!(
        f.call("viewer", |c| c.enrolled(id))
            .assert_return_as::<u32>(),
        1
    );
}

// If nobody reveals in a draw's round, it has no randomness, and anyone moves the draw on to the
// first round whose reveals have not begun. A round with reveals never moves: whoever squares
// first would know its result, and could otherwise redraw one they disliked.
#[test]
fn a_draw_on_a_void_round_moves_on() {
    let f = Fixture::new();
    let id = f.create("organizer", "panel", 0, 2);
    let pool = names("member", 6);
    f.enroll("organizer", id, &pool);
    f.refused("anyone", SortitionError::NotVoid, |c| {
        c.try_move_on(id).unwrap_err()
    });

    // Nobody reveals in round 0. At 95 seconds, round 1 has not begun its reveals at 160.
    f.at(95);
    let round: u64 = f.call("anyone", |c| c.move_on(id)).assert_return_as();
    assert_eq!(round, 1);
    f.env.advance_block();
    let draw: Draw = f
        .call("viewer", |c| c.draw(id))
        .assert_return_as::<Option<Draw>>()
        .unwrap();
    assert_eq!(draw.round, 1);

    // Round 1 has a reveal, so it does not move again.
    f.run_round(1, "organizer");
    f.refused("anyone", SortitionError::NotVoid, |c| {
        c.try_move_on(id).unwrap_err()
    });
    let seated = pool.iter().filter(|m| f.seated(id, m)).count();
    assert_eq!(seated, 2);
}

/////////////////////// Fees /////////////////////////////////////////////////////////////////////

// With storage priced, the organizer pays for the draw, its count, and two items a candidate.
#[test]
fn the_organizer_pays_for_the_draw() {
    let f = Fixture::with(Storage::Priced, &["organizer"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let contract = f.native(&f.sortition);
    let before = f.native(&addr("organizer"));
    let id = f.create("organizer", "panel", 0, 2);
    f.enroll("organizer", id, &names("member", 5));
    assert_eq!(before - f.native(&addr("organizer")), (2 + 2 * 5) * fee);
    assert!(f.native(&f.sortition) >= contract);
}

// The item fee pays for the largest item the contract stores: a draw.
#[test]
fn the_largest_item_fits_the_fee() {
    let draw = Draw {
        organizer: ContractAddress::new([0xff; 32]),
        round: u64::MAX,
        closes: TimePoint::new(u64::MAX),
        seats: u32::MAX,
    };
    assert_eq!(encode_xdr(&draw).unwrap().len(), MAX_ITEM_BYTES as usize);
}
