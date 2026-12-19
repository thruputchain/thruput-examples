mod common;

use common::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;
use truss::design::Design;
use truss::field::Field;
use truss::site::Site;
use truss::*;

// Divides by 17 and by 15, so that the shares in these tests come out whole.
const PRIZE: i128 = 25_500;

// What each contestant holds in the currency, which they need only for an exercise.
const HOLDING: i128 = 1_000_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// A contest closes 100 blocks after it starts: blocks here are a second apart.
fn closes() -> TimePoint {
    start() + TimeSpan::from_secs(100)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn salt(who: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(who.as_bytes()).into())
}

fn ratio(num: u128, den: u64) -> Ratio {
    Ratio { num, den }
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

/// An entry: a design or a field.
#[derive(Clone)]
enum Entry {
    Design(Design),
    Field(Field),
}

impl Entry {
    fn digest(&self) -> SHA256Hash {
        match self {
            Entry::Design(design) => design_digest_of(design),
            Entry::Field(field) => field_digest_of(field),
        }
    }
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

/// Whether storage is free, as in most of these tests, or priced as the network prices it, with
/// every commitment paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    truss: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(site: Site, people: &[&str]) -> Self {
        Self::with(Storage::Free, site, people)
    }

    // A contest on `site`, started at `start()` by the founder, who puts up the prize, half for
    // the designer and half for the prover. Under priced storage, each of `people` grants the
    // contest an allowance on the native token for the item fee.
    fn with(storage: Storage, site: Site, people: &[&str]) -> Self {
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
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the contest starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in holders.iter().chain([&founder]) {
                    ERC20Client::new(&currency).mint(holder, HOLDING);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            currency: Address::new(currency),
            prize: PRIZE,
            design_share: WHOLE / 2,
            closes: closes(),
            item_fee,
        };

        // Deploy and start the contest in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut truss = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                truss = deploy_contract(&sha256_static!("truss"), code.as_hash());
                if storage == Storage::Priced {
                    // For the contest's own items, with room to spare.
                    native.transfer(&truss, NATIVE / 100);
                }
                ERC20Client::new(&currency).adjust_allowance(&truss, PRIZE);
                TrussClient::new(&truss).initialize(site.clone(), terms);
            }))
        })
        .assert_success();
        env.advance_block();

        if item_fee > 0 {
            for who in &people {
                let (who, truss) = (*who, truss);
                env.transact(|tx| {
                    tx.call(&who).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&truss, NATIVE / 2);
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _codes: [code, token_code],
            truss,
            currency,
            terms,
        }
    }

    // Run `f` against the contest as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(TrussClient) -> R) -> TransactResult {
        let truss = self.truss;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(TrussClient::new(&truss))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(TrussClient) + 'static,
    ) -> MockTransactionHandler {
        let truss = self.truss;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(TrussClient::new(&truss))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: TrussError, f: impl FnOnce(TrussClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<TrussError>(), Some(error));
        });
    }

    // Commit, as `who`, to `entry`. Checks the digest and the commitment against the contract's.
    fn commit(&self, who: &str, entry: &Entry) {
        let (truss, salt, contestant) = (self.truss, salt(who), addr(who));
        let digest = entry.digest();
        let hash = commitment_of(&truss, &contestant, &salt, &digest);
        let entry = entry.clone();
        self.call(who, move |c| {
            let on_chain = match &entry {
                Entry::Design(design) => design_digest(design),
                Entry::Field(field) => field_digest(field),
            };
            assert_eq!(on_chain, digest);
            assert_eq!(commitment(&truss, &contestant, &salt, &digest), hash);
            c.commit(hash)
        });
    }

    // Submit `entry`, committed to already, as `who`. Returns its volume or bound.
    fn submitted(&self, who: &str, entry: &Entry) -> Ratio {
        let (salt, entry) = (salt(who), entry.clone());
        self.call(who, move |c| match entry {
            Entry::Design(design) => c.submit_design(design, salt),
            Entry::Field(field) => c.submit_bound(field, salt),
        })
        .assert_return_as::<Ratio>()
    }

    // Commit to `entry` as `who`, and submit it in the next block.
    fn submit(&self, who: &str, entry: &Entry) -> Ratio {
        self.commit(who, entry);
        self.env.advance_block();
        let value = self.submitted(who, entry);
        self.env.advance_block();
        value
    }

    // The error submitting `entry` as `who` throws, once they have committed to it.
    fn submit_refused(&self, who: &str, entry: &Entry, error: TrussError) {
        let (salt, entry) = (salt(who), entry.clone());
        self.refused(who, error, move |c| match entry {
            Entry::Design(design) => c.try_submit_design(design, salt).unwrap_err(),
            Entry::Field(field) => c.try_submit_bound(field, salt).unwrap_err(),
        });
    }

    fn design(&self) -> Option<Record> {
        self.call("viewer", |c| c.design())
            .assert_return_as::<Option<Record>>()
    }

    fn bound(&self) -> Option<Record> {
        self.call("viewer", |c| c.bound())
            .assert_return_as::<Option<Record>>()
    }

    fn proven(&self) -> bool {
        self.call("viewer", |c| c.proven())
            .assert_return_as::<bool>()
    }

    fn committed(&self, who: &str, entry: &Entry) -> Option<i64> {
        let hash = commitment_of(&self.truss, &addr(who), &salt(who), &entry.digest());
        self.call("viewer", move |c| c.committed(hash))
            .assert_return_as::<Option<i64>>()
    }

    fn close(&self) {
        self.env.advance_block_at(closes());
    }

    fn settle(&self) -> Settlement {
        let settlement = self
            .call("anyone", |c| c.settle())
            .assert_return_as::<Settlement>();
        self.env.advance_block();
        settlement
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How much of the currency `holder` has gained, past what they started with.
    fn earned(&self, holder: &str) -> i128 {
        self.balance(&self.currency, &addr(holder)) - HOLDING
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }
}

fn design(design: Design) -> Entry {
    Entry::Design(design)
}

fn field(field: Field) -> Entry {
    Entry::Field(field)
}

/////////////////////// Starting a contest ////////////////////////////////////////////////////////

// The founder puts up the prize when the contest starts, and nobody can start it again.
#[test]
fn a_contest_holds_the_founders_prize() {
    let f = Fixture::new(bracket(), &[]);
    assert_eq!(f.earned("founder"), -PRIZE);
    assert_eq!(f.balance(&f.currency, &f.truss), PRIZE);

    let contest = f
        .call("viewer", |c| c.contest())
        .assert_return_as::<Contest>();
    assert_eq!(contest.founder, addr("founder"));
    assert_eq!(contest.site, bracket());
    assert_eq!(contest.terms, f.terms);

    let terms = f.terms;
    f.refused("founder", TrussError::AlreadyInitialized, move |c| {
        c.try_initialize(bracket(), terms).unwrap_err()
    });
}

// A contest needs a site that passes the checks, and terms it can pay out on.
#[test]
fn a_contest_needs_a_sound_site_and_terms() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    env.advance_block_at(start());
    let currency = Address::new(addr("currency"));
    let terms = Terms {
        currency,
        prize: PRIZE,
        design_share: WHOLE / 2,
        closes: closes(),
        item_fee: 0,
    };
    let mut truss = addr("founder");
    env.transact(|tx| {
        tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
            truss = deploy_contract(&sha256_static!("truss"), code.as_hash());
        }))
    })
    .assert_success();
    env.advance_block();
    let refused = |site: Site, terms: Terms, error: TrussError| {
        env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let e = TrussClient::new(&truss)
                    .try_initialize(site.clone(), terms)
                    .unwrap_err();
                assert_eq!(e.try_as::<TrussError>(), Some(error));
            }))
        })
        .assert_success();
    };

    let mut lopsided = bracket();
    lopsided.loads[0].node = node(0, 0);
    refused(lopsided, terms, TrussError::Loads);

    let bad = [
        Terms { prize: 0, ..terms },
        Terms {
            design_share: WHOLE + 1,
            ..terms
        },
        Terms {
            item_fee: -1,
            ..terms
        },
        Terms {
            closes: start(),
            ..terms
        },
        Terms {
            currency: Address::new(ADDRESS_NATIVE_TOKEN),
            ..terms
        },
        Terms {
            currency: Address::new(ContractAddress::default()),
            ..terms
        },
    ];
    for terms in bad {
        refused(bracket(), terms, TrussError::InvalidTerms);
    }
}

/////////////////////// Records ///////////////////////////////////////////////////////////////////

// The bracket, from start to finish. A detour of 17 takes the design record, and two bars of 15
// take it from the detour. A shear proves 12, and the best field 15: two bars are proved the
// lightest, and the prize pays out in full, half to each.
#[test]
fn the_bracket_is_proved_and_pays_in_full() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    assert_eq!(f.submit("alice", &design(detour())), ratio(17, 1));
    assert_eq!(f.submit("alice", &design(two_bars())), ratio(15, 1));
    assert_eq!(f.submit("bob", &field(shear(&bracket()))), ratio(12, 1));
    assert!(!f.proven());
    assert_eq!(f.submit("bob", &field(bracket_proof())), ratio(15, 1));
    assert!(f.proven());

    let best = f.design().unwrap();
    assert_eq!(best.holder, addr("alice"));
    assert_eq!(best.value, ratio(15, 1));
    assert_eq!(best.digest, design_digest_of(&two_bars()));
    assert_eq!(f.bound().unwrap().holder, addr("bob"));

    f.close();
    let paid = f.settle();
    assert_eq!(
        paid,
        Settlement {
            designer: PRIZE / 2,
            prover: PRIZE / 2,
            founder: 0,
        }
    );
    assert_eq!(f.earned("alice"), PRIZE / 2);
    assert_eq!(f.earned("bob"), PRIZE / 2);
    assert_eq!(f.balance(&f.currency, &f.truss), 0);
}

// Short of a proof, the prize pays what the bound certifies: the detour's 17 against the shear's
// 12 is twelve seventeenths of the prize, split in half. The founder has the other five back.
#[test]
fn the_prize_pays_what_the_bound_certifies() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    f.submit("alice", &design(detour()));
    f.submit("bob", &field(shear(&bracket())));
    f.close();

    let paid = PRIZE * 12 / 17;
    assert_eq!(
        f.settle(),
        Settlement {
            designer: paid / 2,
            prover: paid / 2,
            founder: PRIZE - paid,
        }
    );
    assert_eq!(f.earned("alice"), paid / 2);
    assert_eq!(f.earned("bob"), paid / 2);
    assert_eq!(f.earned("founder"), -paid);
}

// An entry has to take the record: no heavier design and no lower bound. Nor an equal one, unless
// committed to first.
#[test]
fn only_a_record_is_taken() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    f.submit("alice", &design(two_bars()));
    f.submit("alice", &field(bracket_proof()));

    for (entry, who) in [
        (design(detour()), "bob"),
        (design(two_bars()), "bob"),
        (field(shear(&bracket())), "bob"),
        (field(bracket_proof()), "bob"),
    ] {
        f.commit(who, &entry);
        f.env.advance_block();
        f.submit_refused(who, &entry, TrussError::NotARecord);
    }
    assert_eq!(f.design().unwrap().holder, addr("alice"));
    assert_eq!(f.bound().unwrap().holder, addr("alice"));
}

// A field that proves a bound above a design that exists cannot pass: the knight field passes
// every neighbor, and fails a knight's move.
#[test]
fn a_false_bound_is_refused() {
    let f = Fixture::new(anchor(), &["alice", "mallory"]);
    f.submit("alice", &design(tie()));

    let knight = field(knight());
    f.commit("mallory", &knight);
    f.env.advance_block();
    f.submit_refused("mallory", &knight, TrussError::Overstrained);

    assert_eq!(f.submit("alice", &field(anchor_proof())), ratio(5, 1));
    assert!(f.proven());
}

// The record is checked before the pairs, so a field that would not take it is refused for that,
// for the cost of its loads: overstrained or not, it never reaches the pairs.
#[test]
fn a_field_that_would_not_take_the_record_is_not_checked() {
    let f = Fixture::new(anchor(), &["alice", "mallory"]);
    f.submit("alice", &field(anchor_proof()));

    // The record, with a wild move at (1, 0): it proves the same 5, and would fail its pairs.
    let mut weak = anchor_proof();
    weak.moves[2] = 1_000_000;
    assert_eq!(weak.check(&anchor()), Err(TrussError::Overstrained));
    let weak = field(weak);
    f.commit("mallory", &weak);
    f.env.advance_block();
    f.submit_refused("mallory", &weak, TrussError::NotARecord);
}

/////////////////////// Commitments ///////////////////////////////////////////////////////////////

// An entry needs a commitment from an earlier block: not none, not one in the same transaction,
// and not someone else's.
#[test]
fn an_entry_needs_a_commitment_from_an_earlier_block() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    let entry = design(two_bars());
    f.submit_refused("alice", &entry, TrussError::NotCommitted);

    let (truss, digest) = (f.truss, entry.digest());
    let hash = commitment_of(&truss, &addr("alice"), &salt("alice"), &digest);
    f.call("alice", move |c| {
        c.commit(hash);
        let e = c.try_submit_design(two_bars(), salt("alice")).unwrap_err();
        assert_eq!(e.try_as::<TrussError>(), Some(TrussError::NotCommitted));
    });
    f.env.advance_block();

    // Bob cannot use Alice's commitment, even with her salt.
    f.refused("bob", TrussError::NotCommitted, |c| {
        c.try_submit_design(two_bars(), salt("alice")).unwrap_err()
    });
    assert_eq!(f.submitted("alice", &entry), ratio(15, 1));
}

// Mallory copies Alice's design from her submission while it waits, commits to it, and lands
// first. Alice, committed earlier, submits after, and takes the record back: as light, and
// committed to first. Mallory cannot take it again.
#[test]
fn a_copy_never_beats_its_original() {
    let f = Fixture::new(bracket(), &["alice", "mallory"]);
    let entry = design(two_bars());
    f.commit("alice", &entry);
    f.env.advance_block();
    f.commit("mallory", &entry);
    f.env.advance_block();

    assert_eq!(f.submitted("mallory", &entry), ratio(15, 1));
    f.env.advance_block();
    assert_eq!(f.design().unwrap().holder, addr("mallory"));

    f.submitted("alice", &entry);
    f.env.advance_block();
    let record = f.design().unwrap();
    assert_eq!(record.holder, addr("alice"));
    assert_eq!(Some(record.committed), f.committed("alice", &entry));

    f.submit_refused("mallory", &entry, TrussError::NotARecord);
}

// A commitment keeps the block it was first made in. Mallory, who can read Alice's commitment,
// makes it again later, to make Alice's look as late as her own copy: it changes nothing.
#[test]
fn making_a_commitment_again_changes_nothing() {
    let f = Fixture::new(bracket(), &["alice", "mallory"]);
    let entry = design(two_bars());
    f.commit("alice", &entry);
    f.env.advance_block();
    let first = f.committed("alice", &entry).unwrap();
    f.env.advance_block();

    let hash = commitment_of(&f.truss, &addr("alice"), &salt("alice"), &entry.digest());
    f.call("mallory", move |c| c.commit(hash));
    f.env.advance_block();
    assert_eq!(f.committed("alice", &entry), Some(first));
}

// Two records in one block write one value differently, so one lands. The other, still a record
// against the one that landed, lands in the next block.
#[test]
fn two_records_in_one_block_conflict() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    let (detour, two_bars) = (design(detour()), design(two_bars()));
    f.commit("alice", &detour);
    f.commit("bob", &two_bars);
    f.env.advance_block();

    let mut alice = f.pending("alice", |c| {
        c.submit_design(common::detour(), salt("alice"));
    });
    let mut bob = f.pending("bob", |c| {
        c.submit_design(common::two_bars(), salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(bob.try_commit_transaction()).is_empty());
    drop((alice, bob));
    f.env.advance_block();
    assert_eq!(f.design().unwrap().holder, addr("alice"));

    assert_eq!(f.submitted("bob", &two_bars), ratio(15, 1));
    f.env.advance_block();
    assert_eq!(f.design().unwrap().holder, addr("bob"));
}

// A design and a bound write different records, so they land in one block.
#[test]
fn a_design_and_a_bound_share_a_block() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    let (two_bars, proof) = (design(two_bars()), field(bracket_proof()));
    f.commit("alice", &two_bars);
    f.commit("bob", &proof);
    f.env.advance_block();

    let mut alice = f.pending("alice", |c| {
        c.submit_design(common::two_bars(), salt("alice"));
    });
    let mut bob = f.pending("bob", |c| {
        c.submit_bound(bracket_proof(), salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    drop((alice, bob));
    f.env.advance_block();
    assert!(f.proven());
}

/////////////////////// The close /////////////////////////////////////////////////////////////////

// The contest takes nothing at or after the close, and pays out only then, and once.
#[test]
fn the_close_ends_entries_and_starts_the_payout() {
    let f = Fixture::new(bracket(), &["alice"]);
    let entry = design(two_bars());
    f.commit("alice", &entry);
    f.refused("anyone", TrussError::NotClosed, |c| {
        c.try_settle().unwrap_err()
    });

    f.close();
    let hash = commitment_of(&f.truss, &addr("alice"), &salt("alice"), &entry.digest());
    f.refused("alice", TrussError::Closed, move |c| {
        c.try_commit(hash).unwrap_err()
    });
    f.submit_refused("alice", &entry, TrussError::Closed);

    f.settle();
    f.refused("anyone", TrussError::AlreadySettled, |c| {
        c.try_settle().unwrap_err()
    });
}

// Without a design, or without a bound, nothing is certified, and the founder has the prize back.
#[test]
fn without_a_proof_the_founder_has_the_prize_back() {
    let f = Fixture::new(bracket(), &["alice"]);
    f.submit("alice", &design(two_bars()));
    f.close();
    assert_eq!(
        f.settle(),
        Settlement {
            designer: 0,
            prover: 0,
            founder: PRIZE,
        }
    );
    assert_eq!(f.earned("founder"), 0);
    assert_eq!(f.earned("alice"), 0);
}

// A contest that took a design in its last block, and closed, pays on that design: the close is
// a time, and an entry in a block before it counts.
#[test]
fn the_last_block_before_the_close_counts() {
    let f = Fixture::new(bracket(), &["alice", "bob"]);
    f.submit("bob", &field(bracket_proof()));
    f.commit("alice", &design(two_bars()));
    f.env.advance_block_at(closes() - TimeSpan::from_secs(1));
    f.submitted("alice", &design(two_bars()));
    f.close();
    assert_eq!(f.settle().designer, PRIZE / 2);
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

// A commitment is the only item a contestant stores, and pays the item fee for it. Making it again
// stores nothing and pays nothing, and so does a submission, which only replaces a record. The
// founder pays for the contest's own items, in the native tokens it sends before it starts.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, bracket(), &["alice", "bob"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let before = |who: &str| f.native(&addr(who));
    let (alice, bob) = (before("alice"), before("bob"));

    f.submit("alice", &design(detour()));
    f.submit("alice", &design(two_bars()));
    f.submit("bob", &field(bracket_proof()));
    f.commit("bob", &field(bracket_proof()));
    f.env.advance_block();

    assert_eq!(alice - f.native(&addr("alice")), 2 * fee);
    assert_eq!(bob - f.native(&addr("bob")), fee);

    f.close();
    f.settle();
    assert_eq!(f.earned("alice"), PRIZE / 2);
}

// The item fee covers what a commitment stores.
#[test]
fn the_item_fee_covers_a_commitment() {
    let f = Fixture::with(Storage::Priced, bracket(), &["alice"]);
    let truss = f.native(&f.truss);
    f.commit("alice", &design(two_bars()));
    f.env.advance_block();
    let spent = truss + f.terms.item_fee - f.native(&f.truss);
    assert!(spent > 0 && spent <= f.terms.item_fee, "{spent}");
}
