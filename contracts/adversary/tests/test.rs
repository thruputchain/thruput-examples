use adversary::model::{Chunk, Layer, Model};
use adversary::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const PRIZE: i128 = 100;

// Each pixel may move by 16, and eight pixels may move.
const EPSILON: u32 = 16;
const MAX_CHANGED: u32 = 8;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn deadline() -> TimePoint {
    start() + TimeSpan::from_hours(1)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/////////////////////// The model ///////////////////////////////////////////////////////////////

// An 8 × 8 image, its top half one brightness and its bottom half another.
fn image(top: u8, bottom: u8) -> Vec<u8> {
    [vec![top; 32], vec![bottom; 32]].concat()
}

const TOP: u32 = 0;
const BOTTOM: u32 = 1;

// A model that says which half of an 8 × 8 image is brighter: class 0 for the top, on a tie too,
// and class 1 for the bottom.
//
// Its hidden layer averages each half: unit 0 sums the top 32 pixels and unit 1 the bottom 32,
// each shifted right by 5, which divides by 32. Its last layer passes them on as the scores.
fn halves() -> Model {
    Model {
        inputs: 64,
        layers: VecM(vec![
            Layer {
                outputs: 2,
                shift: 5,
            },
            Layer {
                outputs: 2,
                shift: 0,
            },
        ]),
    }
}

// The model's weights, in the order the contract stores them.
fn halves_weights() -> Vec<u8> {
    let top: Vec<u8> = (0..64).map(|i| u8::from(i < 32)).collect();
    let bottom: Vec<u8> = (0..64).map(|i| u8::from(i >= 32)).collect();
    [top, bottom, vec![1, 0, 0, 1]].concat()
}

// The points: two far from the boundary between the classes, and two near it.
const SKY: u32 = 0; // top 200, bottom 40
const HAZE: u32 = 1; // top 102, bottom 100
const EARTH: u32 = 2; // top 30, bottom 220
const MIST: u32 = 3; // top 100, bottom 102

fn points() -> [(Vec<u8>, u32); 4] {
    [
        (image(200, 40), TOP),
        (image(102, 100), TOP),
        (image(30, 220), BOTTOM),
        (image(100, 102), BOTTOM),
    ]
}

// The strongest attack the terms allow on this model: move eight pixels by 16, half of them in
// each half of the image, all toward `class`. It shifts the halves' averages toward each other
// by 2 each, so it fools the model only on a point whose halves are within 4 of each other.
fn strongest(input: &[u8], class: u32) -> Vec<u8> {
    let (darken, brighten) = if class == BOTTOM { (0, 32) } else { (32, 0) };
    let mut moved = input.to_vec();
    for i in 0..MAX_CHANGED as usize / 2 {
        moved[darken + i] -= EPSILON as u8;
        moved[brighten + i] += EPSILON as u8;
    }
    moved
}

fn hash(bytes: &[u8]) -> SHA256Hash {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    SHA256Hash::from(digest)
}

fn salt(name: &str) -> SHA256Hash {
    hash(name.as_bytes())
}

// A commitment as a client makes it, off chain: the SHA-256 of the entry's XDR.
fn committed_to(entry: &Entry) -> SHA256Hash {
    hash(&encode_xdr(entry).unwrap())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every commitment paying the fee its storage needs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    bounty: ContractAddress,
    token: ContractAddress,
    terms: Terms,
}

impl Fixture {
    // A bounty on `halves()`, with the four points, opened at `start()`.
    fn new() -> Self {
        let f = Self::draft(Storage::Free, &[]);
        f.add_points();
        f.open();
        f
    }

    // A bounty on `halves()` with its model stored and no points, at `start()`. Under priced
    // storage, the publisher and `people` are given native tokens, and grant the bounty an
    // allowance for the commit fee.
    fn draft(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let publisher = addr("publisher");
        let people: Vec<_> = people.iter().map(|p| addr(p)).chain([publisher]).collect();
        let commit_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                commit_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The prize token, a block before the bounty starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut token = publisher;
        env.transact(|tx| {
            tx.call(&publisher).run(AssertUnwindSafe(|| {
                token = deploy_contract(&sha256_static!("prize"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&token, NATIVE / 10);
                }
                ERC20MetadataClient::new(&token).initialize(&publisher, None, None, Some(0));
                ERC20Client::new(&token).mint(&publisher, 1_000 * PRIZE);
            }))
        })
        .assert_success();

        let terms = Terms {
            model: halves(),
            epsilon: EPSILON,
            max_changed: MAX_CHANGED,
            prize: Prize {
                token: Address::new(token),
                amount: PRIZE,
            },
            deadline: deadline(),
            commit_fee,
        };

        // Deploy and start the bounty in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut bounty = publisher;
        let starting = terms.clone();
        env.transact(|tx| {
            tx.call(&publisher).run(AssertUnwindSafe(|| {
                bounty = deploy_contract(&sha256_static!("bounty"), code.as_hash());
                if storage == Storage::Priced {
                    // For the bounty's own items, with room to spare.
                    native.transfer(&bounty, NATIVE / 100);
                }
                AdversaryClient::new(&bounty).initialize(starting);
            }))
        })
        .assert_success();
        env.advance_block();

        let f = Self {
            env,
            _codes: [code, token_code],
            bounty,
            token,
            terms,
        };
        // The whole model in one transaction: each change rewrites the bounty exclusively, so
        // changes in separate transactions would each need a block.
        f.call("publisher", |c| {
            c.upload(0, BytesM(halves_weights()));
            c.set_biases(0, VecM(vec![0, 0]));
            c.set_biases(1, VecM(vec![0, 0]));
        });
        f.call("publisher", |_| {
            ERC20Client::new(&token).adjust_allowance(&bounty, 1_000 * PRIZE)
        });
        if commit_fee > 0 {
            for who in &people {
                f.env
                    .transact(|tx| {
                        tx.call(who).run(move || {
                            ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                                .adjust_allowance(&bounty, NATIVE / 2)
                        })
                    })
                    .assert_success();
            }
        }
        f.env.advance_block();
        f
    }

    fn add_points(&self) {
        for (input, label) in points() {
            self.call("publisher", move |c| c.add_point(BytesM(input), label));
            self.env.advance_block();
        }
    }

    fn open(&self) {
        self.call("publisher", |c| c.open());
        self.env.advance_block();
    }

    // Run `f` against the bounty as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(AdversaryClient) -> R,
    ) -> TransactResult {
        let bounty = self.bounty;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(AdversaryClient::new(&bounty))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(AdversaryClient) + 'static,
    ) -> MockTransactionHandler {
        let bounty = self.bounty;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(AdversaryClient::new(&bounty))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: AdversaryError,
        f: impl FnOnce(AdversaryClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<AdversaryError>(), Some(error));
        });
    }

    fn entry(&self, claimant: &str, point: u32, input: &[u8], salt: SHA256Hash) -> Entry {
        Entry {
            bounty: self.bounty,
            claimant: addr(claimant),
            point,
            input: BytesM(input.to_vec()),
            salt,
        }
    }

    // Commit, as `claimant`, to claiming `point` with `input`.
    fn commit(&self, claimant: &str, point: u32, input: &[u8]) {
        let hash = committed_to(&self.entry(claimant, point, input, salt(claimant)));
        self.call(claimant, move |c| c.commit(hash));
    }

    // Claim, as `claimant`, what they committed to. Returns the class the model gave the input.
    fn claim(&self, claimant: &str, point: u32, input: &[u8]) -> u32 {
        let (input, salt) = (BytesM(input.to_vec()), salt(claimant));
        self.call(claimant, move |c| c.claim(point, input, salt))
            .assert_return_as::<u32>()
    }

    // The error a claim as `claimant` throws.
    fn claim_refused(&self, claimant: &str, point: u32, input: &[u8], error: AdversaryError) {
        let (input, salt) = (BytesM(input.to_vec()), salt(claimant));
        self.refused(claimant, error, move |c| {
            c.try_claim(point, input, salt).unwrap_err()
        });
    }

    fn fooled_by(&self, point: u32) -> Option<ContractAddress> {
        self.call("viewer", move |c| c.fooled_by(point))
            .assert_return_as::<Option<ContractAddress>>()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn prizes_of(&self, holder: &str) -> i128 {
        self.balance(&self.token, &addr(holder))
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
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

/////////////////////// Claiming //////////////////////////////////////////////////////////////////

// Haze's halves are 102 and 100, so the strongest attack brings the bottom above the top. Alice
// commits to it, claims it in the next block, and is paid. The event shows what fooled the model.
#[test]
fn an_input_that_fools_the_model_wins_its_point() {
    let f = Fixture::new();
    let input = strongest(&points()[HAZE as usize].0, BOTTOM);

    f.commit("alice", HAZE, &input);
    f.env.advance_block();
    let (claim, salt) = (BytesM(input.clone()), salt("alice"));
    let result = f.call("alice", move |c| c.claim(HAZE, claim, salt));
    assert_eq!(result.assert_return_as::<u32>(), BOTTOM);
    let fooled = result.filter_events::<Fooled>(&f.bounty);
    assert_eq!(fooled.len(), 1);
    let event = fooled[0].payload();
    assert_eq!((event.claimant, event.class), (addr("alice"), BOTTOM));
    assert_eq!(event.input.0, input);
    f.env.advance_block();

    assert_eq!(f.prizes_of("alice"), PRIZE);
    assert_eq!(f.fooled_by(HAZE), Some(addr("alice")));
    assert_eq!(f.fooled_by(SKY), None);
}

// Sky's halves are 200 and 40, and Earth's 30 and 220. The strongest attack moves each half's
// average by 2, so the model holds on both.
#[test]
fn a_point_far_from_the_boundary_holds() {
    let f = Fixture::new();
    for (point, toward) in [(SKY, BOTTOM), (EARTH, TOP)] {
        let input = strongest(&points()[point as usize].0, toward);
        f.commit("mallory", point, &input);
        f.env.advance_block();
        f.claim_refused("mallory", point, &input, AdversaryError::NotFooled);
    }
}

// A claim reads the commitments as they stood when its block began. A commitment in the same
// block is not there yet, and a claim with no commitment at all is refused.
#[test]
fn a_claim_needs_a_commitment_from_an_earlier_block() {
    let f = Fixture::new();
    let input = strongest(&points()[MIST as usize].0, TOP);
    f.claim_refused("alice", MIST, &input, AdversaryError::NotCommitted);

    let hash = committed_to(&f.entry("alice", MIST, &input, salt("alice")));
    let mut committing = f.pending("alice", move |c| c.commit(hash));
    let (claim, salt) = (BytesM(input.clone()), salt("alice"));
    let mut claiming = f.pending("alice", move |c| {
        let error = c.try_claim(MIST, claim, salt).unwrap_err();
        assert_eq!(
            error.try_as::<AdversaryError>(),
            Some(AdversaryError::NotCommitted)
        );
    });
    assert_eq!(committing.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    drop((committing, claiming));
    f.env.advance_block();

    assert_eq!(f.claim("alice", MIST, &input), TOP);
}

// A client computes a commitment off chain, from the entry's XDR, and gets what the contract
// computes.
#[test]
fn a_commitment_is_the_hash_of_its_entry() {
    let f = Fixture::new();
    let entry = f.entry("alice", HAZE, &image(1, 2), salt("alice"));
    let off_chain = committed_to(&entry);
    f.call("alice", move |_| assert_eq!(commitment(&entry), off_chain));
}

// Mallory watches for claims, and copies Alice's as it is revealed: the input, the salt, even
// the commitment. None of it pays Mallory, because Alice's commitment names Alice. By the time
// Mallory could commit to the input in her own name and claim a block later, Alice has the prize.
#[test]
fn a_copied_claim_pays_only_its_finder() {
    let f = Fixture::new();
    let input = strongest(&points()[HAZE as usize].0, BOTTOM);
    let alices = committed_to(&f.entry("alice", HAZE, &input, salt("alice")));
    f.call("alice", move |c| c.commit(alices));
    // Mallory commits Alice's very hash too, in case it helps.
    f.call("mallory", move |c| c.commit(alices));
    f.env.advance_block();

    // In the same block as Alice's claim, Mallory submits it as her own, with Alice's salt.
    let (copy, alice_salt) = (BytesM(input.clone()), salt("alice"));
    let mut copying = f.pending("mallory", move |c| {
        let error = c.try_claim(HAZE, copy, alice_salt).unwrap_err();
        assert_eq!(
            error.try_as::<AdversaryError>(),
            Some(AdversaryError::NotCommitted)
        );
    });
    let (claim, alices_salt) = (BytesM(input.clone()), salt("alice"));
    let mut claiming = f.pending("alice", move |c| {
        c.claim(HAZE, claim, alices_salt);
    });
    // In one transaction, she commits to it in her own name and claims it. The transaction sees
    // its own commitment, but the commitment is from this block, not an earlier one.
    let hers = committed_to(&f.entry("mallory", HAZE, &input, salt("mallory")));
    let (copy, mallory_salt) = (BytesM(input.clone()), salt("mallory"));
    let mut racing = f.pending("mallory", move |c| {
        c.commit(hers);
        let error = c.try_claim(HAZE, copy, mallory_salt).unwrap_err();
        assert_eq!(
            error.try_as::<AdversaryError>(),
            Some(AdversaryError::NotCommitted)
        );
    });
    assert_eq!(copying.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(racing.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    drop((copying, racing, claiming));

    // With her commitment in place, Mallory claims in the next block. Alice was paid first.
    f.env.advance_block();
    f.claim_refused("mallory", HAZE, &input, AdversaryError::AlreadyFooled);
    assert_eq!(f.prizes_of("alice"), PRIZE);
    assert_eq!(f.prizes_of("mallory"), 0);
}

// The terms let a claim move eight pixels by 16 each. Moving one pixel by 17, or nine pixels, is
// refused before the model runs, even where it would fool it.
#[test]
fn a_claim_stays_within_reach_of_its_point() {
    let f = Fixture::new();
    let haze = &points()[HAZE as usize].0;

    // Brighten one bottom pixel by 17: the bottom's sum rises past the top's.
    let mut too_far = strongest(haze, BOTTOM);
    too_far[32] += 1;
    // Darken a ninth pixel, a top one, by 16.
    let mut too_many = strongest(haze, BOTTOM);
    too_many[4] -= EPSILON as u8;
    // An input of another size.
    let mut too_long = strongest(haze, BOTTOM);
    too_long.push(0);

    for (claimant, input) in [("a", &too_far), ("b", &too_many), ("c", &too_long)] {
        f.commit(claimant, HAZE, input);
        f.env.advance_block();
        f.claim_refused(claimant, HAZE, input, AdversaryError::TooFar);
    }
    // Within reach, but the model still gets it right: four pixels toward the bottom are not
    // enough.
    let mut too_weak = haze.clone();
    for pixel in &mut too_weak[32..36] {
        *pixel += EPSILON as u8;
    }
    f.commit("d", HAZE, &too_weak);
    f.env.advance_block();
    f.claim_refused("d", HAZE, &too_weak, AdversaryError::NotFooled);
    assert_eq!(f.fooled_by(HAZE), None);
}

// Alice and Bob each find a different input that fools the model on Haze, and claim in one
// block. Each claim writes Haze's record exclusively, so one lands and the other conflicts. A
// later claim is refused, and only one prize is paid.
#[test]
fn a_point_pays_once() {
    let f = Fixture::new();
    let haze = &points()[HAZE as usize].0;
    let alices = strongest(haze, BOTTOM);
    // Bob moves the bottom up from its other end.
    let mut bobs = haze.clone();
    for i in 0..4 {
        bobs[i] -= EPSILON as u8;
        bobs[63 - i] += EPSILON as u8;
    }
    f.commit("alice", HAZE, &alices);
    f.commit("bob", HAZE, &bobs);
    f.env.advance_block();

    let claim = |who: &'static str, input: &Vec<u8>| {
        let (input, salt) = (BytesM(input.clone()), salt(who));
        f.pending(who, move |c| {
            c.claim(HAZE, input, salt);
        })
    };
    let mut a = claim("alice", &alices);
    let mut b = claim("bob", &bobs);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((a, b));
    f.env.advance_block();

    f.claim_refused("bob", HAZE, &bobs, AdversaryError::AlreadyFooled);
    assert_eq!(f.prizes_of("alice"), PRIZE);
    assert_eq!(f.prizes_of("bob"), 0);
    assert_eq!(f.fooled_by(HAZE), Some(addr("alice")));
}

// Claims on different points touch different records, and the prizes they pay merge, so Alice's
// claim on Haze and Bob's on Mist land in one block, in either order.
#[test]
fn claims_on_different_points_land_together() {
    for alice_first in [true, false] {
        let f = Fixture::new();
        let alices = strongest(&points()[HAZE as usize].0, BOTTOM);
        let bobs = strongest(&points()[MIST as usize].0, TOP);
        f.commit("alice", HAZE, &alices);
        f.commit("bob", MIST, &bobs);
        f.env.advance_block();

        let claim = |who: &'static str, point, input: &Vec<u8>| {
            let (input, salt) = (BytesM(input.clone()), salt(who));
            f.pending(who, move |c| {
                c.claim(point, input, salt);
            })
        };
        let mut a = claim("alice", HAZE, &alices);
        let mut b = claim("bob", MIST, &bobs);
        let (first, second) = if alice_first {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
        assert_eq!(second.try_commit_transaction(), TryCommitResult::Ok);
        drop((a, b));
        f.env.advance_block();

        assert_eq!(f.prizes_of("alice"), PRIZE);
        assert_eq!(f.prizes_of("bob"), PRIZE);
        assert_eq!(f.balance(&f.token, &f.bounty), 2 * PRIZE);
    }
}

/////////////////////// The deadline ////////////////////////////////////////////////////////////

// At the deadline, claims and commitments stop, and anyone can send the publisher what is left:
// the prizes for the points nobody fooled the model on.
#[test]
fn the_deadline_returns_the_rest_to_the_publisher() {
    let f = Fixture::new();
    let input = strongest(&points()[HAZE as usize].0, BOTTOM);
    f.commit("alice", HAZE, &input);
    f.env.advance_block();
    f.claim("alice", HAZE, &input);
    f.refused("anyone", AdversaryError::NotClosed, |c| {
        c.try_reclaim().unwrap_err()
    });
    let late = strongest(&points()[MIST as usize].0, TOP);
    f.commit("bob", MIST, &late);

    f.env.advance_block_at(deadline());
    f.claim_refused("bob", MIST, &late, AdversaryError::Closed);
    let hash = committed_to(&f.entry("carol", MIST, &late, salt("carol")));
    f.refused("carol", AdversaryError::Closed, move |c| {
        c.try_commit(hash).unwrap_err()
    });

    let before = f.prizes_of("publisher");
    f.call("anyone", |c| c.reclaim());
    f.env.advance_block();
    assert_eq!(f.prizes_of("publisher"), before + 3 * PRIZE);
    assert_eq!(f.balance(&f.token, &f.bounty), 0);
    // Again, with nothing left, it does nothing.
    f.call("anyone", |c| c.reclaim());
}

// The publisher can take back nothing early. Before the deadline, the only way a prize leaves is
// a claim.
#[test]
fn the_publisher_cannot_take_the_prizes_back_early() {
    let f = Fixture::new();
    f.refused("publisher", AdversaryError::NotClosed, |c| {
        c.try_reclaim().unwrap_err()
    });
    // Nor change the model or the points, or open it again.
    f.refused("publisher", AdversaryError::WrongStatus, |c| {
        c.try_upload(0, BytesM(halves_weights())).unwrap_err()
    });
    f.refused("publisher", AdversaryError::WrongStatus, |c| {
        c.try_add_point(BytesM(image(9, 0)), TOP).unwrap_err()
    });
    f.refused("publisher", AdversaryError::WrongStatus, |c| {
        c.try_open().unwrap_err()
    });
    assert_eq!(f.balance(&f.token, &f.bounty), 4 * PRIZE);
}

/////////////////////// Drafting //////////////////////////////////////////////////////////////////

// Once the model has a point, it can't change: a point is a promise about this model.
#[test]
fn the_model_is_sealed_by_its_first_point() {
    let f = Fixture::draft(Storage::Free, &[]);
    // Before a point, the publisher may store the weights again.
    f.call("publisher", |c| c.upload(0, BytesM(halves_weights())));
    f.env.advance_block();
    f.call("publisher", |c| c.add_point(BytesM(image(200, 40)), TOP));
    f.env.advance_block();
    f.refused("publisher", AdversaryError::ModelSealed, |c| {
        c.try_upload(0, BytesM(halves_weights())).unwrap_err()
    });
    f.refused("publisher", AdversaryError::ModelSealed, |c| {
        c.try_set_biases(1, VecM(vec![0, 1_000])).unwrap_err()
    });
}

// A point is checked against the model as its block began. A change to the model in the same
// block would replace that model unchecked, so the two conflict: each rewrites the bounty
// exclusively, and whichever lands first, the other is left out.
#[test]
fn a_model_change_and_a_point_conflict() {
    for change_first in [true, false] {
        let f = Fixture::draft(Storage::Free, &[]);
        // A bias that makes the model call every image's bottom the brighter half.
        let mut changing = f.pending("publisher", |c| c.set_biases(1, VecM(vec![0, 1_000])));
        let mut adding = f.pending("publisher", |c| c.add_point(BytesM(image(200, 40)), TOP));
        let (first, second) = if change_first {
            (&mut changing, &mut adding)
        } else {
            (&mut adding, &mut changing)
        };
        assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
        assert!(
            conflicts(second.try_commit_transaction())
                .contains(&DbConflictCode::ExclusiveLockDenied)
        );
    }
}

// The contract runs the model on every point it adds: a point the model already gets wrong, or
// that it can't run on, is refused.
#[test]
fn a_point_is_one_the_model_gets_right() {
    let f = Fixture::draft(Storage::Free, &[]);
    f.refused("publisher", AdversaryError::Misclassified, |c| {
        c.try_add_point(BytesM(image(200, 40)), BOTTOM).unwrap_err()
    });
    // A tie is class 0.
    f.refused("publisher", AdversaryError::Misclassified, |c| {
        c.try_add_point(BytesM(image(50, 50)), BOTTOM).unwrap_err()
    });
    for (input, label) in [(image(1, 0), 2), (vec![0; 63], TOP), (vec![0; 65], TOP)] {
        f.refused("publisher", AdversaryError::InvalidPoint, move |c| {
            c.try_add_point(BytesM(input), label).unwrap_err()
        });
    }
    // A bounty with no points can't open.
    f.refused("publisher", AdversaryError::InvalidPoint, |c| {
        c.try_open().unwrap_err()
    });
    // Up to 32 points.
    for i in 0..MAX_POINTS {
        f.call("publisher", move |c| {
            c.add_point(BytesM(image(i as u8 + 1, 0)), TOP)
        });
        f.env.advance_block();
    }
    f.refused("publisher", AdversaryError::InvalidPoint, |c| {
        c.try_add_point(BytesM(image(200, 0)), TOP).unwrap_err()
    });
}

// Weights arrive in whole chunks, except the model's last, and biases one for each output.
#[test]
fn uploads_fit_the_model() {
    let f = Fixture::draft(Storage::Free, &[]);
    let weights = halves_weights();
    // The model has 132 weights, one short chunk.
    for bad in [
        weights[..131].to_vec(),
        [weights.clone(), vec![0]].concat(),
        Vec::new(),
    ] {
        f.refused("publisher", AdversaryError::InvalidModel, move |c| {
            c.try_upload(0, BytesM(bad)).unwrap_err()
        });
    }
    // Past the end of the model, however far.
    for first in [1, u32::MAX] {
        let piece = BytesM(weights[..1].to_vec());
        f.refused("publisher", AdversaryError::InvalidModel, move |c| {
            c.try_upload(first, piece).unwrap_err()
        });
    }
    for (layer, biases) in [
        (2, vec![0, 0]),
        (0, vec![0]),
        (0, vec![0, 0, 0]),
        (0, vec![0, (1 << 24) + 1]),
        (0, vec![0, -(1 << 24) - 1]),
        (0, vec![0, i32::MIN]),
    ] {
        f.refused("publisher", AdversaryError::InvalidModel, move |c| {
            c.try_set_biases(layer, VecM(biases)).unwrap_err()
        });
    }
    f.refused("mallory", AdversaryError::NotPublisher, |c| {
        c.try_upload(0, BytesM(halves_weights())).unwrap_err()
    });
    f.refused("mallory", AdversaryError::NotPublisher, |c| {
        c.try_add_point(BytesM(image(200, 40)), TOP).unwrap_err()
    });
}

// Claims wait for the bounty to open: until then there are no prizes.
#[test]
fn nothing_is_claimed_from_a_draft() {
    let f = Fixture::draft(Storage::Free, &[]);
    f.add_points();
    let hash = committed_to(&f.entry("alice", HAZE, &image(0, 0), salt("alice")));
    f.refused("alice", AdversaryError::WrongStatus, move |c| {
        c.try_commit(hash).unwrap_err()
    });
    f.claim_refused("alice", HAZE, &image(0, 0), AdversaryError::WrongStatus);
}

// The model is a view: anyone can ask it about an input by simulating the call, for nothing.
#[test]
fn anyone_can_query_the_model() {
    let f = Fixture::new();
    for (top, bottom, class) in [(10, 9, TOP), (9, 9, TOP), (9, 10, BOTTOM)] {
        let input = BytesM(image(top, bottom));
        let result = f.call("viewer", move |c| c.classify(input));
        assert_eq!(result.assert_return_as::<u32>(), class);
    }
    let point = f
        .call("viewer", |c| c.point(MIST))
        .assert_return_as::<Point>();
    assert_eq!((point.input.0, point.label), points()[MIST as usize]);
    let chunk = f
        .call("viewer", |c| c.weights(0))
        .assert_return_as::<Chunk>();
    assert_eq!(chunk[..132], halves_weights()[..]);
    assert!(chunk[132..].iter().all(|&weight| weight == 0));
}

/////////////////////// Storage /////////////////////////////////////////////////////////////////

// Under the network's storage prices, each commitment pays exactly what it stores, and a claim
// stores nothing new: it overwrites the record `add_point` paid for. So once the bounty is open,
// nothing anyone does spends its own native tokens, and a claim can always be stored.
#[test]
fn commitments_pay_for_their_storage() {
    let people: Vec<String> = (0..24).map(|i| format!("person-{i}")).collect();
    let names: Vec<&str> = people.iter().map(String::as_str).collect();
    let f = Fixture::draft(Storage::Priced, &names);
    f.add_points();
    f.open();
    let reserve = f.native(&f.bounty);
    assert!(f.terms.commit_fee > 0);

    // Everyone commits to something, in one block. Most of it is noise.
    let mut pending: Vec<_> = names
        .iter()
        .map(|&who| {
            let hash = committed_to(&f.entry(who, SKY, &image(0, 0), salt(who)));
            f.pending(who, move |c| c.commit(hash))
        })
        .collect();
    for tx in &mut pending {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(pending);
    f.env.advance_block();
    assert_eq!(f.native(&f.bounty), reserve);
    assert_eq!(f.native(&addr("person-0")), NATIVE - f.terms.commit_fee);

    // Two of them find inputs that fool the model, commit again, and claim.
    let haze = strongest(&points()[HAZE as usize].0, BOTTOM);
    let mist = strongest(&points()[MIST as usize].0, TOP);
    f.commit("person-0", HAZE, &haze);
    f.commit("person-1", MIST, &mist);
    f.env.advance_block();
    f.claim("person-0", HAZE, &haze);
    f.claim("person-1", MIST, &mist);
    f.env.advance_block();
    assert_eq!(f.prizes_of("person-0"), PRIZE);
    assert_eq!(f.native(&f.bounty), reserve);
}

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn terms_are_checked_once() {
    let f = Fixture::new();
    let good = f.terms.clone();
    let token = f.token;
    let mut bad = Vec::new();
    for change in [
        |t: &mut Terms| t.model.inputs = 0,
        |t: &mut Terms| t.model.layers.0[1].shift = 1,
        |t: &mut Terms| t.epsilon = 0,
        |t: &mut Terms| t.epsilon = 256,
        |t: &mut Terms| t.max_changed = 0,
        |t: &mut Terms| t.max_changed = 65,
        |t: &mut Terms| t.prize.amount = 0,
        |t: &mut Terms| t.prize.token = Address::new(ADDRESS_NATIVE_TOKEN),
        |t: &mut Terms| t.prize.token = Address::new(ContractAddress::default()),
        |t: &mut Terms| t.deadline = start(),
        |t: &mut Terms| t.commit_fee = -1,
    ] {
        let mut terms = good.clone();
        change(&mut terms);
        bad.push(terms);
    }
    assert_eq!(good.prize.token, Address::new(token));

    // Each is refused by a fresh contract, at a time after `start()`.
    let code = register_mock_contract(&f.env);
    for (i, terms) in bad.into_iter().enumerate() {
        f.call("publisher", |_| {
            let fresh = deploy_contract(&hash(&i.to_le_bytes()), code.as_hash());
            let error = AdversaryClient::new(&fresh)
                .try_initialize(terms)
                .unwrap_err();
            assert_eq!(
                error.try_as::<AdversaryError>(),
                Some(AdversaryError::InvalidTerms)
            );
        });
    }
    // A prize in the bounty's own address is refused too.
    f.call("publisher", |_| {
        let fresh = deploy_contract(&sha256_static!("own token"), code.as_hash());
        let mut terms = good.clone();
        terms.prize.token = Address::new(fresh);
        let error = AdversaryClient::new(&fresh)
            .try_initialize(terms)
            .unwrap_err();
        assert_eq!(
            error.try_as::<AdversaryError>(),
            Some(AdversaryError::InvalidTerms)
        );
    });
    // And the bounty can't start twice.
    f.refused("mallory", AdversaryError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
}
