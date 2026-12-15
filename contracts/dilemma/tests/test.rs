mod common;

use common::*;
use dilemma::game::{self, MAX_SEATS, Machine, POPULATION};
use dilemma::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const FEE: i128 = 100;

// The currency each party starts with.
const HOLDING: i128 = 100 * FEE;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn entries_close() -> TimePoint {
    start() + TimeSpan::from_secs(100)
}

fn reveals_close() -> TimePoint {
    start() + TimeSpan::from_secs(200)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(entrant: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(entrant.as_bytes()).into())
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every entry in these tests checks it against the contract's own.
fn commitment_of(
    tournament: &ContractAddress,
    entrant: &str,
    machine: &Machine,
    salt: &SHA256Hash,
) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(tournament.as_ref());
    hasher.update(addr(entrant).as_ref());
    hasher.update(**salt);
    hasher.update(machine.to_bytes());
    SHA256Hash::new(hasher.finalize().into())
}

// The seed of a tournament's noise, computed here as a client off the chain would.
fn seed_of(tournament: &ContractAddress, revealed: &[(u32, Machine)]) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(SEED_DOMAIN);
    hasher.update(tournament.as_ref());
    for (index, machine) in revealed {
        hasher.update(index.to_be_bytes());
        hasher.update(machine.to_bytes());
    }
    SHA256Hash::new(hasher.finalize().into())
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

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every entry paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

fn default_terms(currency: ContractAddress, item_fee: i128) -> Terms {
    Terms {
        currency: Address::new(currency),
        entry_fee: FEE,
        item_fee,
        organizer: addr("organizer"),
        seats: MAX_SEATS as u32,
        rounds: 200,
        noise: 0,
        generations: 1_000,
        entries_close: entries_close(),
        reveals_close: reveals_close(),
    }
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    dilemma: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, |_| {}, people)
    }

    // A tournament started at `start()`, on the default terms as `adjust` changes them. Each of
    // `people` holds currency, and grants the tournament allowances on it and, under priced
    // storage, on the native token for the item fee.
    fn with(storage: Storage, adjust: impl FnOnce(&mut Terms), people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let organizer = addr("organizer");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&organizer, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the tournament starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = organizer;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&organizer, None, None, Some(0));
                for holder in holders.iter().chain([&organizer]) {
                    ERC20Client::new(&currency).mint(holder, HOLDING);
                }
            }))
        })
        .assert_success();

        let mut terms = default_terms(currency, item_fee);
        adjust(&mut terms);

        // Deploy and start the tournament in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut dilemma = organizer;
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                dilemma = deploy_contract(&sha256_static!("dilemma"), code.as_hash());
                if storage == Storage::Priced {
                    // For the tournament's own items, with room to spare.
                    native.transfer(&dilemma, NATIVE / 100);
                }
                DilemmaClient::new(&dilemma).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in people.iter().chain([&organizer]) {
            let (who, dilemma) = (*who, dilemma);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&dilemma, HOLDING);
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&dilemma, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            dilemma,
            currency,
            terms,
        }
    }

    // Run `f` against the tournament as `caller`, in the current block, and require it to
    // succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(DilemmaClient) -> R,
    ) -> TransactResult {
        let dilemma = self.dilemma;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(DilemmaClient::new(&dilemma))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(DilemmaClient) + 'static,
    ) -> MockTransactionHandler {
        let dilemma = self.dilemma;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(DilemmaClient::new(&dilemma))))
            .assert_success();
        tx
    }

    // Commit each of `txs`, which ran in one block, require each to land, and end the block.
    fn land(&self, txs: Vec<MockTransactionHandler>) {
        for mut tx in txs {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        self.env.advance_block();
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: DilemmaError,
        f: impl FnOnce(DilemmaClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<DilemmaError>(), Some(error));
        });
    }

    // What `entrant` commits to, to enter `machine`, checked against the contract's commitment.
    fn commitment(&self, entrant: &str, machine: Machine) -> SHA256Hash {
        let (dilemma, who, salt) = (self.dilemma, addr(entrant), salt(entrant));
        let hash = commitment_of(&dilemma, entrant, &machine, &salt);
        let theirs = self.within(move || commitment(&dilemma, &who, &machine, &salt));
        assert_eq!(theirs, hash);
        hash
    }

    // Enter `machine` as `entrant`, in a block of its own.
    fn enter(&self, entrant: &str, machine: Machine) {
        let hash = self.commitment(entrant, machine);
        self.call(entrant, move |c| c.enter(hash));
        self.env.advance_block();
    }

    fn fund(&self, funder: &str, amount: i128) {
        self.call(funder, move |c| c.fund(amount));
        self.env.advance_block();
    }

    // Move to the block entries close at, and number the entries.
    fn seal(&self) -> u32 {
        self.env.advance_block_at(entries_close());
        let field = self.call("sealer", |c| c.seal()).assert_return_as::<u32>();
        self.env.advance_block();
        field
    }

    // The index `seal` gave `entrant`'s entry.
    fn index_of(&self, entrant: &str) -> u32 {
        let who = addr(entrant);
        (0..self.field().unwrap())
            .find(|&index| self.entry(index).unwrap().entrant == who)
            .unwrap()
    }

    fn reveal(&self, entrant: &str, machine: Machine) {
        let (index, salt) = (self.index_of(entrant), salt(entrant));
        self.call(entrant, move |c| c.reveal(index, machine, salt));
        self.env.advance_block();
    }

    fn reveal_refused(&self, entrant: &str, index: u32, machine: Machine, error: DilemmaError) {
        let salt = salt(entrant);
        self.refused(entrant, error, move |c| {
            c.try_reveal(index, machine, salt).unwrap_err()
        });
    }

    // Move to the block reveals close at, and settle.
    fn settle(&self) -> Outcome {
        self.env.advance_block_at(reveals_close());
        let outcome = self
            .call("settler", |c| c.settle())
            .assert_return_as::<Outcome>();
        self.env.advance_block();
        outcome
    }

    // Enter each of `field`, numbered as they are listed, then reveal them all and settle.
    fn play(&self, field: &[(&str, Machine)]) -> Outcome {
        for &(entrant, machine) in field {
            self.enter(entrant, machine);
        }
        assert_eq!(self.seal() as usize, field.len());
        for &(entrant, machine) in field {
            self.reveal(entrant, machine);
        }
        self.settle()
    }

    fn view<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce(DilemmaClient) -> R) -> R {
        self.call("viewer", f).assert_return_as::<R>()
    }

    fn field(&self) -> Option<u32> {
        self.view(|c| c.field())
    }

    fn entry(&self, index: u32) -> Option<Ticket> {
        self.view(move |c| c.entry(index))
    }

    fn standing(&self, index: u32) -> Option<Standing> {
        self.view(move |c| c.standing(index))
    }

    fn pool(&self) -> i128 {
        self.view(|c| c.pool())
    }

    fn seats_left(&self) -> u32 {
        self.view(|c| c.seats_left())
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How much currency `holder` has gained, past what each of the people started with.
    fn earned(&self, holder: &str) -> i128 {
        self.balance(&self.currency, &addr(holder)) - HOLDING
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }

    // Run `f` in a call frame, where the host answers hashes.
    fn within<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce() -> R) -> R {
        self.call("viewer", move |_| f()).assert_return_as::<R>()
    }
}

// The entrants of a field: each strategy is entered by an entrant named after it.
fn people_of(field: &[(&'static str, Machine)]) -> Vec<&'static str> {
    field.iter().map(|&(name, _)| name).collect()
}

/////////////////////// A tournament //////////////////////////////////////////////////////////////

// Eight classic strategies enter, reveal, and play. Tit for Tat scores the most in the round
// robin and has the largest population at the end, so it is paid the most. The strategies that
// exploit others die out, and are paid nothing. The pool is paid out to the last unit.
#[test]
fn a_tournament_from_entry_to_payout() {
    let field = classics();
    let f = Fixture::new(&people_of(&field));
    let outcome = f.play(&field);

    assert_eq!(outcome.revealed, 8);
    assert_eq!(outcome.pool, 8 * FEE);
    let tit_for_tat = f.index_of("tit for tat");
    assert_eq!(outcome.winner, Some(tit_for_tat));

    let standings: Vec<Standing> = (0..8).map(|i| f.standing(i).unwrap()).collect();
    let best_score = standings.iter().map(|s| s.score).max().unwrap();
    assert_eq!(standings[tit_for_tat as usize].score, best_score);
    for name in ["always defect", "suspicious tit for tat", "alternator"] {
        let standing = standings[f.index_of(name) as usize];
        assert_eq!((standing.share, standing.paid), (0, 0), "{name}");
        assert_eq!(f.earned(name), -FEE);
    }
    assert_eq!(outcome.survivors, 5);
    assert_eq!(standings.iter().map(|s| s.paid).sum::<i128>(), 8 * FEE);
    for &(name, _) in &field {
        let standing = standings[f.index_of(name) as usize];
        assert_eq!(f.earned(name), standing.paid - FEE, "{name}");
    }
    assert_eq!(f.balance(&f.currency, &f.dilemma), 0);
    assert_eq!(f.pool(), 0);
}

// The round robin's ranking is not the ecology's. Always Defect scores the most against Always
// Cooperate and Tit for Tat, by exploiting the first, so it wins the round robin. In the ecology it
// grows while there are suckers to exploit, then dies out once they are scarce, and Tit for Tat is
// paid the most.
#[test]
fn the_round_robins_winner_dies_out() {
    let field = [
        ("always cooperate", always_cooperate()),
        ("always defect", always_defect()),
        ("tit for tat", tit_for_tat()),
    ];
    let f = Fixture::new(&people_of(&field));
    let outcome = f.play(&field);

    let standing = |name| f.standing(f.index_of(name)).unwrap();
    let (cooperator, defector, tit) = (
        standing("always cooperate"),
        standing("always defect"),
        standing("tit for tat"),
    );
    assert!(defector.score > tit.score && tit.score > cooperator.score);
    assert_eq!(defector.share, 0);
    assert_eq!(outcome.winner, Some(f.index_of("tit for tat")));
    assert!(tit.paid > cooperator.paid && cooperator.paid > 0);
    assert_eq!(defector.paid, 0);
}

// The contract plays what a client computes off the chain: the seed from the revealed machines,
// then the round robin and the ecology, with the crate's own functions.
#[test]
fn the_contract_plays_what_a_client_computes() {
    let field = classics();
    let f = Fixture::with(
        Storage::Free,
        |terms| {
            terms.noise = 300;
            terms.rounds = 150;
            terms.generations = 40;
        },
        &people_of(&field),
    );
    let outcome = f.play(&field);

    let revealed: Vec<(u32, Machine)> = field
        .iter()
        .map(|&(name, machine)| (f.index_of(name), machine))
        .collect();
    let mut sorted = revealed.clone();
    sorted.sort_by_key(|&(index, _)| index);
    let seed = seed_of(&f.dilemma, &sorted);
    assert_eq!(outcome.seed, seed);

    let machines: Vec<Machine> = sorted.iter().map(|&(_, machine)| machine).collect();
    let first_eight = u64::from_be_bytes(seed[..8].try_into().unwrap());
    let results = game::tournament(&machines, 150, 300, first_eight, 40);
    let parts = game::split(8 * FEE, &results.shares[..8]);
    for (k, &(index, _)) in sorted.iter().enumerate() {
        assert_eq!(
            f.standing(index),
            Some(Standing {
                score: results.totals[k],
                share: results.shares[k],
                paid: parts[k],
            })
        );
    }
    assert_eq!(
        outcome.winner,
        game::leader(&results.shares[..8]).map(|k| sorted[k].0)
    );
}

/////////////////////// Entries ///////////////////////////////////////////////////////////////////

// Sixty-five entrants rush the last seats in one block. Each takes a seat, pays its fee into the
// pool and inserts its ticket in the queue, and none reads what the others write: the seats are a
// capacity the runtime keeps, the pool's additions merge, and the queue's inserts do too. So
// sixty-four land, and the runtime refuses the sixty-fifth, the one that would overfill the seats.
#[test]
fn sixty_five_rush_sixty_four_seats_in_one_block() {
    let crowd = names("entrant", 65);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&people);
    let hashes: Vec<_> = crowd
        .iter()
        .map(|who| f.commitment(who, tit_for_tat()))
        .collect();

    let mut txs: Vec<_> = crowd
        .iter()
        .zip(&hashes)
        .map(|(who, &hash)| f.pending(who, move |c| c.enter(hash)))
        .collect();
    let mut late = txs.pop().unwrap();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    // It found a seat as the block began, as the others did, but there is none left for it.
    let refused = conflicts(late.try_commit_transaction());
    assert!(
        refused.contains(&DbConflictCode::BoundsExceeded),
        "{refused:?}"
    );
    drop((txs, late));
    f.env.advance_block();

    assert_eq!(f.seats_left(), 0);
    assert_eq!(f.pool(), 64 * FEE);
    assert_eq!(f.balance(&f.currency, &f.dilemma), 64 * FEE);
    assert_eq!(f.earned("entrant-64"), 0);
    assert_eq!(f.seal(), 64);
    let mut numbered: Vec<_> = (0..64)
        .map(|index| f.entry(index).unwrap().entrant)
        .collect();
    let mut landed: Vec<_> = crowd[..64].iter().map(|who| addr(who)).collect();
    numbered.sort();
    landed.sort();
    assert_eq!(numbered, landed);
}

// Once the seats left as a block begins are taken, an entry is refused outright.
#[test]
fn a_full_field_refuses_an_entry() {
    let f = Fixture::with(
        Storage::Free,
        |terms| terms.seats = 2,
        &["alice", "bob", "carol"],
    );
    f.enter("alice", tit_for_tat());
    f.enter("bob", grim());
    assert_eq!(f.seats_left(), 0);
    let hash = f.commitment("carol", pavlov());
    f.refused("carol", DilemmaError::Full, move |c| {
        c.try_enter(hash).unwrap_err()
    });
}

#[test]
fn entries_and_reveals_keep_to_their_times() {
    let f = Fixture::new(&["alice", "bob", "carol"]);
    let refused_seal = |error| {
        f.refused("sealer", error, |c| c.try_seal().unwrap_err());
    };
    let refused_settle = |error| {
        f.refused("settler", error, |c| c.try_settle().unwrap_err());
    };
    f.enter("alice", tit_for_tat());
    f.enter("bob", grim());
    refused_seal(DilemmaError::EntriesOpen);
    refused_settle(DilemmaError::RevealsOpen);

    // Carol is a block late.
    assert_eq!(f.seal(), 2);
    let hash = f.commitment("carol", pavlov());
    f.refused("carol", DilemmaError::EntriesClosed, move |c| {
        c.try_enter(hash).unwrap_err()
    });
    refused_seal(DilemmaError::AlreadySealed);
    refused_settle(DilemmaError::RevealsOpen);

    f.reveal("alice", tit_for_tat());
    f.env.advance_block_at(reveals_close());
    f.reveal_refused(
        "bob",
        f.index_of("bob"),
        grim(),
        DilemmaError::RevealsClosed,
    );
    refused_seal(DilemmaError::RevealsClosed);
    f.refused("funder", DilemmaError::RevealsClosed, |c| {
        c.try_fund(FEE).unwrap_err()
    });
    let outcome = f.settle();
    assert_eq!(outcome.revealed, 1);
    refused_settle(DilemmaError::AlreadySettled);
}

/////////////////////// Seal and reveal ////////////////////////////////////////////////////////////

// Only one transaction a block may consume from a queue, and the field is written exclusively: of
// two seals in one block, one lands.
#[test]
fn two_seals_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "bob"]);
    f.enter("alice", tit_for_tat());
    f.enter("bob", grim());
    f.env.advance_block_at(entries_close());
    let mut first = f.pending("sealer", |c| {
        c.seal();
    });
    let mut second = f.pending("other sealer", |c| {
        c.seal();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    let refused = conflicts(second.try_commit_transaction());
    assert!(
        refused.contains(&DbConflictCode::QueueConsumer)
            || refused.contains(&DbConflictCode::ExclusiveLockDenied),
        "{refused:?}"
    );
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.field(), Some(2));
}

// Sixty-four entrants reveal in one block. Each writes only its own entry's machine, so all land.
#[test]
fn sixty_four_reveal_in_one_block() {
    let crowd = names("entrant", 64);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&people);
    let field = classics();
    let machine_of = |n: usize| field[n % field.len()].1;
    for (n, who) in crowd.iter().enumerate() {
        f.enter(who, machine_of(n));
    }
    assert_eq!(f.seal(), 64);

    let txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(n, who)| {
            let (index, machine, salt) = (f.index_of(who), machine_of(n), salt(who));
            f.pending(who, move |c| c.reveal(index, machine, salt))
        })
        .collect();
    f.land(txs);

    let outcome = f.settle();
    assert_eq!(outcome.revealed, 64);
    assert_eq!(outcome.pool, 64 * FEE);
}

// A reveal must be the entrant's own, of the machine and salt they committed to, once the entries
// are numbered, and once.
#[test]
fn only_the_committed_machine_reveals() {
    let f = Fixture::new(&["alice", "bob"]);
    f.enter("alice", tit_for_tat());
    f.enter("bob", grim());
    f.env.advance_block_at(entries_close());

    // Before the entries are numbered, and in the block they are numbered in: a reveal reads the
    // field as the block began.
    f.reveal_refused("alice", 0, tit_for_tat(), DilemmaError::NotSealed);
    let early_salt = salt("alice");
    f.land(vec![
        f.pending("sealer", |c| {
            c.seal();
        }),
        f.pending("alice", move |c| {
            let refused = c.try_reveal(0, tit_for_tat(), early_salt).unwrap_err();
            assert_eq!(
                refused.try_as::<DilemmaError>(),
                Some(DilemmaError::NotSealed)
            );
        }),
    ]);
    let alice = f.index_of("alice");
    let bob = 1 - alice;

    f.reveal_refused("alice", 2, tit_for_tat(), DilemmaError::NoSuchEntry);
    f.reveal_refused("alice", bob, grim(), DilemmaError::NotYourEntry);
    f.reveal_refused("alice", alice, grim(), DilemmaError::WrongReveal);
    let salt = salt("bob");
    f.refused("alice", DilemmaError::WrongReveal, move |c| {
        c.try_reveal(alice, tit_for_tat(), salt).unwrap_err()
    });
    let mut broken = tit_for_tat();
    broken.on_defect[1] = 16;
    f.reveal_refused("alice", alice, broken, DilemmaError::InvalidMachine);

    f.reveal("alice", tit_for_tat());
    f.reveal_refused("alice", alice, tit_for_tat(), DilemmaError::AlreadyRevealed);
    assert_eq!(f.view(move |c| c.machine(alice)), Some(tit_for_tat()));
    assert_eq!(f.view(move |c| c.machine(bob)), None);
}

// Mallory enters a copy of Alice's commitment. The commitment names Alice, so Mallory's copy can
// never be revealed: Mallory pays the fee and plays nothing, and Alice's entry plays as before.
#[test]
fn a_copied_commitment_reveals_nothing() {
    let f = Fixture::new(&["alice", "mallory", "bob"]);
    let hash = f.commitment("alice", tit_for_tat());
    f.call("alice", move |c| c.enter(hash));
    f.call("mallory", move |c| c.enter(hash));
    f.env.advance_block();
    f.enter("bob", grim());
    assert_eq!(f.seal(), 3);

    let mallory = f.index_of("mallory");
    let salt = salt("alice");
    f.refused("mallory", DilemmaError::WrongReveal, move |c| {
        c.try_reveal(mallory, tit_for_tat(), salt).unwrap_err()
    });
    f.reveal("alice", tit_for_tat());
    f.reveal("bob", grim());
    let outcome = f.settle();

    assert_eq!(outcome.revealed, 2);
    assert_eq!(f.standing(mallory), None);
    assert_eq!(f.earned("mallory"), -FEE);
    // Tit for Tat and Grim cooperate throughout, and split the pool, Mallory's fee too.
    assert_eq!(f.earned("alice") + f.earned("bob"), FEE);
}

/////////////////////// The pool ///////////////////////////////////////////////////////////////////

// An entry that is never revealed plays no match and is paid nothing: its fee stays in the pool,
// for those who revealed.
#[test]
fn an_unrevealed_entry_forfeits_its_fee() {
    let f = Fixture::new(&["alice", "bob", "carol"]);
    f.enter("alice", tit_for_tat());
    f.enter("bob", tit_for_tat());
    f.enter("carol", always_defect());
    assert_eq!(f.seal(), 3);
    f.reveal("alice", tit_for_tat());
    f.reveal("bob", tit_for_tat());
    let outcome = f.settle();

    assert_eq!((outcome.revealed, outcome.survivors), (2, 2));
    assert_eq!(outcome.pool, 3 * FEE);
    assert_eq!(f.standing(f.index_of("carol")), None);
    assert_eq!(f.earned("alice"), FEE / 2);
    assert_eq!(f.earned("bob"), FEE / 2);
    assert_eq!(f.earned("carol"), -FEE);
}

// If nobody reveals, or nobody even numbers the entries, the organizer gets the pool.
#[test]
fn if_nobody_reveals_the_organizer_gets_the_pool() {
    for sealed in [true, false] {
        let f = Fixture::new(&["alice", "sponsor"]);
        f.enter("alice", tit_for_tat());
        f.fund("sponsor", 5 * FEE);
        if sealed {
            assert_eq!(f.seal(), 1);
        }
        let outcome = f.settle();
        assert_eq!(
            outcome,
            Outcome {
                revealed: 0,
                survivors: 0,
                winner: None,
                seed: outcome.seed,
                pool: 6 * FEE,
            }
        );
        assert_eq!(f.earned("organizer"), 6 * FEE);
        assert_eq!(f.balance(&f.currency, &f.dilemma), 0);
    }
}

// Sponsors add to the prize, any number in one block: additions merge. The prize is paid out with
// the fees.
#[test]
fn a_crowd_of_sponsors_adds_to_the_prize_in_one_block() {
    let sponsors = names("sponsor", 20);
    let mut people: Vec<&str> = sponsors.iter().map(String::as_str).collect();
    people.extend(["alice", "bob"]);
    let f = Fixture::new(&people);
    f.enter("alice", tit_for_tat());
    f.enter("bob", pavlov());

    let txs: Vec<_> = sponsors
        .iter()
        .enumerate()
        .map(|(n, who)| {
            let amount = n as i128 + 1;
            f.pending(who, move |c| c.fund(amount))
        })
        .collect();
    f.land(txs);
    let prize = (1..=20).sum::<i128>();
    assert_eq!(f.pool(), 2 * FEE + prize);
    f.refused("sponsor-0", DilemmaError::InvalidAmount, |c| {
        c.try_fund(0).unwrap_err()
    });

    assert_eq!(f.seal(), 2);
    f.reveal("alice", tit_for_tat());
    f.reveal("bob", pavlov());
    f.settle();
    // Tit for Tat and Pavlov cooperate throughout, and split everything.
    assert_eq!(f.earned("alice") + f.earned("bob"), prize);
    assert_eq!(f.balance(&f.currency, &f.dilemma), 0);
}

// Of two settlements in one block, one lands, and the pool is paid out once.
#[test]
fn two_settlements_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "bob"]);
    f.enter("alice", tit_for_tat());
    f.enter("bob", grim());
    f.seal();
    f.reveal("alice", tit_for_tat());
    f.reveal("bob", grim());
    f.env.advance_block_at(reveals_close());

    let mut first = f.pending("settler", |c| {
        c.settle();
    });
    let mut second = f.pending("other settler", |c| {
        c.settle();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.earned("alice") + f.earned("bob"), 0);
    assert_eq!(f.balance(&f.currency, &f.dilemma), 0);
}

/////////////////////// Terms and fees /////////////////////////////////////////////////////////////

// What makes sound terms unsound.
type Breaks = fn(&mut Terms);

#[test]
fn a_tournament_needs_sound_terms() {
    let f = Fixture::new(&[]);
    let good = default_terms(f.currency, 0);
    let broken: [(&str, Breaks); 14] = [
        ("no currency", |t| {
            t.currency = Address::new(ContractAddress::default())
        }),
        ("the native token", |t| {
            t.currency = Address::new(ADDRESS_NATIVE_TOKEN)
        }),
        ("no organizer", |t| t.organizer = ContractAddress::default()),
        ("a free entry", |t| t.entry_fee = 0),
        ("a negative item fee", |t| t.item_fee = -1),
        ("an item fee that overflows", |t| t.item_fee = i128::MAX / 2),
        ("no seats", |t| t.seats = 0),
        ("too many seats", |t| t.seats = MAX_SEATS as u32 + 1),
        ("no rounds", |t| t.rounds = 0),
        ("too many rounds", |t| t.rounds = game::MAX_ROUNDS + 1),
        ("more noise than certainty", |t| {
            t.noise = game::NOISE_SCALE + 1
        }),
        ("too many generations", |t| {
            t.generations = game::MAX_GENERATIONS + 1
        }),
        ("entries closed already", |t| t.entries_close = start()),
        ("reveals closing first", |t| {
            t.reveals_close = t.entries_close
        }),
    ];
    let code = register_mock_contract(&f.env);
    // Start a fresh tournament on `terms`, and return what it threw, if anything.
    let start_on = |name: &str, terms: Terms| {
        let salt = SHA256Hash::new(Sha256::digest(name.as_bytes()).into());
        let result = f.env.transact(|tx| {
            tx.call(&addr("organizer")).run(AssertUnwindSafe(|| {
                let address = deploy_contract(&salt, code.as_hash());
                DilemmaClient::new(&address)
                    .try_initialize(terms)
                    .err()
                    .map(|error| error.try_as::<DilemmaError>())
            }))
        });
        result.assert_return_as::<Option<Option<DilemmaError>>>()
    };
    for (name, breaks) in broken {
        let mut terms = good;
        breaks(&mut terms);
        assert_eq!(
            start_on(name, terms),
            Some(Some(DilemmaError::InvalidTerms)),
            "{name}"
        );
    }
    assert_eq!(start_on("good", good), None);
    f.refused("organizer", DilemmaError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
}

// The largest item an entry stores is its ticket: the item fee is sized for it.
#[test]
fn the_largest_item_fits_the_fee() {
    let ticket = Ticket {
        entrant: addr("alice"),
        commitment: SHA256Hash::new([0xff; 32]),
    };
    assert_eq!(encode_xdr(&ticket).unwrap().len(), MAX_ITEM_BYTES as usize);
    let machine = Machine {
        moves: [1; game::STATES],
        on_cooperate: [15; game::STATES],
        on_defect: [15; game::STATES],
    };
    assert!(encode_xdr(&machine).unwrap().len() <= MAX_ITEM_BYTES as usize);
    let standing = Standing {
        score: u32::MAX,
        share: POPULATION,
        paid: i128::MAX,
    };
    assert!(encode_xdr(&standing).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, each entry pays for the items it stores, and the tournament's native
// balance never falls below what it had once it started. A sponsor stores nothing, and pays
// nothing.
#[test]
fn entrants_pay_for_what_they_store() {
    let field = classics();
    let mut people = people_of(&field);
    people.push("sponsor");
    let f = Fixture::with(Storage::Priced, |_| {}, &people);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let tournament = f.native(&f.dilemma);
    let before: Vec<i128> = people.iter().map(|who| f.native(&addr(who))).collect();

    // Entries a block apart, so that each block's queue costs what it costs.
    f.fund("sponsor", FEE);
    f.play(&field);
    assert!(f.native(&f.dilemma) >= tournament);
    for (who, before) in people.iter().zip(before) {
        let paid = before - f.native(&addr(who));
        let expected = if *who == "sponsor" {
            0
        } else {
            ITEMS_PER_ENTRY * fee
        };
        assert_eq!(paid, expected, "{who}");
    }
}
