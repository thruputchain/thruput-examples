use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;
use vouch::web::{Capacities, MAX_MEMBERS, MAX_VOUCHES, Vouches};
use vouch::*;

const STIPEND: i128 = 10;

// What the stipend pool starts with: enough for every member of the largest web, twice.
const POOL: i128 = 2 * MAX_MEMBERS as i128 * STIPEND;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

const EPOCH: TimeSpan = TimeSpan::from_secs(3_600);

// Capacities that admit everyone the largest web can hold: what a full web below each level holds.
const AMPLE: Capacities = [259, 43, 7, 1];

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/////////////////////// The fixture ///////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every vouch paying the fee its storage needs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    vouch: ContractAddress,
    token: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(capacities: Capacities) -> Self {
        Self::with_storage(capacities, &[], Storage::Free, POOL)
    }

    fn with_storage(
        capacities: Capacities,
        people: &[String],
        storage: Storage,
        pool: i128,
    ) -> Self {
        Self::build(capacities, EPOCH, people, storage, pool)
    }

    fn with_epoch(capacities: Capacities, epoch: TimeSpan) -> Self {
        Self::build(capacities, epoch, &[], Storage::Free, POOL)
    }

    // A community started by "seed" at `start()`, with epochs of `epoch` and a stipend pool of
    // `pool`. Under priced storage, `people` are given native tokens and grant the community an
    // allowance for their vouch fees. Returns in the next block, in epoch 0 if epochs are longer
    // than a second.
    fn build(
        capacities: Capacities,
        epoch: TimeSpan,
        people: &[String],
        storage: Storage,
        pool: i128,
    ) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let seed = addr("seed");
        let people: Vec<_> = people.iter().map(|p| addr(p)).chain([seed]).collect();
        let vouch_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                vouch_fee_needed(list_cost(&env))
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let mut terms = Terms {
            capacities,
            epoch,
            vouch_fee,
            stipend: Stipend {
                token: Address::new(ContractAddress::default()),
                amount: STIPEND,
            },
        };

        // Set up the stipend token a block before the community starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut token = seed;
        env.transact(|tx| {
            tx.call(&seed).run(AssertUnwindSafe(|| {
                token = deploy_contract(&sha256_static!("stipend"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&token, NATIVE / 10);
                }
                ERC20MetadataClient::new(&token).initialize(&seed, None, None, Some(0));
                ERC20Client::new(&token).mint(&seed, pool);
            }))
        })
        .assert_success();
        terms.stipend.token = Address::new(token);

        // Deploy and start the community in one transaction, so nobody can start it first, and
        // fund its stipends.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut vouch = seed;
        let starting = terms;
        env.transact(|tx| {
            tx.call(&seed).run(AssertUnwindSafe(|| {
                vouch = deploy_contract(&sha256_static!("vouch"), code.as_hash());
                if storage == Storage::Priced {
                    // For the community's own items, with room to spare.
                    native.transfer(&vouch, NATIVE / 100);
                }
                VouchClient::new(&vouch).initialize(starting);
                if pool > 0 {
                    ERC20Client::new(&token).transfer(&vouch, pool);
                }
            }))
        })
        .assert_success();
        env.advance_block();

        if vouch_fee > 0 {
            for who in &people {
                env.transact(|tx| {
                    tx.call(who).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&vouch, NATIVE / 2)
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _codes: [code, token_code],
            vouch,
            token,
            terms,
        }
    }

    // Run `f` against the community as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(VouchClient) -> R) -> TransactResult {
        let vouch = self.vouch;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(VouchClient::new(&vouch))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(VouchClient) + 'static,
    ) -> MockTransactionHandler {
        let vouch = self.vouch;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(VouchClient::new(&vouch))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: VouchError, f: impl FnOnce(VouchClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<VouchError>(), Some(error));
        });
    }

    fn vouch(&self, voucher: &str, named: &[&str]) {
        let vouches = vouches(named);
        self.call(voucher, move |c| c.vouch(vouches));
    }

    fn tally(&self) -> Tally {
        self.call("anyone", |c| c.tally())
            .assert_return_as::<Tally>()
    }

    fn claim(&self, member: &str) -> i128 {
        let member = addr(member);
        self.call("anyone", move |c| c.claim(&member))
            .assert_return_as::<i128>()
    }

    fn membership(&self, member: &str) -> Option<Membership> {
        let member = addr(member);
        self.call("viewer", move |c| c.membership(&member))
            .assert_return_as::<Option<Membership>>()
    }

    fn is_member(&self, member: &str) -> bool {
        let member = addr(member);
        self.call("viewer", move |c| c.is_member(&member))
            .assert_return_as::<bool>()
    }

    // Move to the first block of the next epoch.
    fn next_epoch(&self) {
        let epoch = self.call("viewer", |c| c.epoch()).assert_return_as::<u64>();
        self.env
            .advance_block_at(start() + self.terms.epoch * (epoch + 1));
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn stipends_of(&self, holder: &str) -> i128 {
        self.balance(&self.token, &addr(holder))
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }
}

fn vouches(named: &[&str]) -> Vouches {
    named.iter().map(|name| addr(name)).collect()
}

// The network's price of the largest item a vouch stores, a full list.
fn list_cost(env: &TestEnvironmentHandle) -> i128 {
    env.get_current_cost_model()
        .bytestring_cost(4 + 32 * MAX_VOUCHES)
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

// The full web, by name: everyone above the last level vouches for six people no one else
// vouches for, numbered level by level, so that member `i` vouches for `6i + 1` to `6i + 6`.
// Member 0 is the seed.
fn member(i: usize) -> String {
    if i == 0 {
        "seed".to_string()
    } else {
        format!("member-{i}")
    }
}

fn full_web() -> Vec<(String, Vec<String>)> {
    (0..(MAX_MEMBERS - 1) / MAX_VOUCHES)
        .map(|voucher| {
            let first = MAX_VOUCHES * voucher + 1;
            (voucher, (first..first + MAX_VOUCHES).map(member).collect())
        })
        .map(|(voucher, named)| (member(voucher), named))
        .collect()
}

/////////////////////// Tallying //////////////////////////////////////////////////////////////

// The seed vouches for Alice and Bob, and Alice for Carol. Dave vouches for Erin, but nobody within
// reach vouches for Dave. The tally admits everyone trust reaches, at their distance from the
// seed, and nobody it does not.
#[test]
fn a_tally_admits_everyone_trust_reaches() {
    let f = Fixture::new([10, 4, 2, 1]);
    f.vouch("seed", &["alice", "bob"]);
    f.vouch("alice", &["carol"]);
    f.vouch("dave", &["erin"]);
    f.env.advance_block();

    assert_eq!(
        f.tally(),
        Tally {
            epoch: 0,
            members: 4
        }
    );
    f.env.advance_block();
    for (member, level) in [("seed", 0), ("alice", 1), ("bob", 1), ("carol", 2)] {
        assert_eq!(f.membership(member), Some(Membership { epoch: 0, level }));
    }
    for outsider in ["dave", "erin"] {
        assert!(!f.is_member(outsider));
    }
}

// A tally reads the vouches as they stood when its block began. So a vouch in the same block as
// a tally conflicts with nothing: both land, and the vouch counts from the next tally.
#[test]
fn a_vouch_counts_from_the_next_tally() {
    let f = Fixture::new([10, 4, 2, 1]);
    let named = vouches(&["alice"]);
    let mut vouching = f.pending("seed", move |c| c.vouch(named));
    let mut tallying = f.pending("anyone", |c| {
        c.tally();
    });
    assert_eq!(vouching.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(tallying.try_commit_transaction(), TryCommitResult::Ok);
    drop((vouching, tallying));
    f.env.advance_block();
    assert!(f.is_member("seed"));
    assert!(!f.is_member("alice"));

    f.next_epoch();
    assert_eq!(
        f.tally(),
        Tally {
            epoch: 1,
            members: 2
        }
    );
    f.env.advance_block();
    assert!(f.is_member("alice"));
}

// One tally an epoch. Two in one block both find the epoch untallied, but the second conflicts
// with the first and cannot commit; a tally in a later block of the epoch is refused.
#[test]
fn one_tally_an_epoch() {
    let f = Fixture::new([10, 4, 2, 1]);
    f.vouch("seed", &["alice"]);
    f.env.advance_block();

    let mut a = f.pending("alice", |c| {
        c.tally();
    });
    let mut b = f.pending("bob", |c| {
        c.tally();
    });
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.env.advance_block();
    f.refused("anyone", VouchError::AlreadyTallied, |c| {
        c.try_tally().unwrap_err()
    });

    f.next_epoch();
    assert_eq!(
        f.tally(),
        Tally {
            epoch: 1,
            members: 2
        }
    );
}

// However short an epoch is, the count of epochs cannot run out. A time span is in nanoseconds, so
// with epochs of one, a block a second later is a billion epochs later, and a count of epochs in
// 32 bits would stop at its largest value within five blocks, refusing every tally after. The
// count is 64 bits, as a time span is, and every tally lands.
#[test]
fn a_short_epoch_never_stops_the_tallies() {
    let nanosecond = TimeSpan::from_duration(std::time::Duration::from_nanos(1)).unwrap();
    let f = Fixture::with_epoch([10, 4, 2, 1], nanosecond);
    f.vouch("seed", &["alice"]);
    f.env.advance_block();
    let mut last = None;
    for _ in 0..10 {
        let tally = f.tally();
        assert!(Some(tally.epoch) > last, "{tally:?}");
        assert_eq!(tally.members, 2);
        last = Some(tally.epoch);
        f.env.advance_block();
        assert_eq!(f.claim("alice"), STIPEND);
        f.env.advance_block();
    }
    assert!(last > Some(u64::from(u32::MAX)));
}

// Vouches name up to six other people, each once.
#[test]
fn a_vouch_names_others_once_each() {
    let f = Fixture::new([10, 4, 2, 1]);
    for named in [&["alice", "alice"][..], &["bob", "alice", "bob"], &["seed"]] {
        let named = vouches(named);
        f.refused("seed", VouchError::InvalidVouches, move |c| {
            c.try_vouch(named).unwrap_err()
        });
    }
    f.vouch("seed", &["a", "b", "c", "d", "e", "f"]);
    f.env.advance_block();
    assert_eq!(f.tally().members, 7);
}

/////////////////////// Fakes /////////////////////////////////////////////////////////////////

// Mallory is a member at level 1, and makes up a swarm of fakes: she vouches for three, and every
// fake vouches for six more. However large the swarm, the tally admits only what Mallory can pass
// on: her level's capacity, 6, less the unit she keeps. Everyone real is still admitted, and the
// fakes draw five stipends, no more.
//
// Once the seed stops vouching for Mallory, the next tally admits neither her nor her fakes.
#[test]
fn one_voucher_limits_the_fakes_it_lets_in() {
    let f = Fixture::new([40, 6, 3, 1]);
    f.vouch("seed", &["alice", "bob", "mallory"]);
    f.vouch("alice", &["carol", "dave"]);
    f.vouch("mallory", &["fake-0", "fake-1", "fake-2"]);
    let fake = |i: usize| format!("fake-{i}");
    for i in 0..200 {
        let named: Vec<String> = (3 + 6 * i..9 + 6 * i).map(fake).collect();
        let named: Vec<&str> = named.iter().map(String::as_str).collect();
        f.vouch(&fake(i), &named);
    }
    f.env.advance_block();

    // The seed, four real members, Mallory, and five fakes.
    assert_eq!(f.tally().members, 1 + 4 + 1 + 5);
    f.env.advance_block();
    for real in ["seed", "alice", "bob", "carol", "dave", "mallory"] {
        assert!(f.is_member(real), "{real}");
    }
    let admitted: Vec<String> = (0..1_203)
        .map(fake)
        .filter(|name| f.is_member(name))
        .collect();
    assert_eq!(admitted.len(), 5);
    for fake in &admitted {
        assert_eq!(f.claim(fake), STIPEND);
    }
    f.refused("anyone", VouchError::NotAMember, |c| {
        c.try_claim(&addr("fake-1202")).unwrap_err()
    });

    f.vouch("seed", &["alice", "bob"]);
    f.next_epoch();
    assert_eq!(f.tally().members, 5);
    f.env.advance_block();
    assert!(!f.is_member("mallory"));
    let fake = admitted[0].clone();
    f.refused("anyone", VouchError::NotAMember, move |c| {
        c.try_claim(&addr(&fake)).unwrap_err()
    });
}

/////////////////////// Stipends //////////////////////////////////////////////////////////////

// A member claims their stipend once a tally. Two claims in one block both find it unclaimed, but
// the second conflicts with the first and cannot commit; one in a later block is refused, until
// there is a new tally. Anyone may claim for a member: it is the member who is paid.
#[test]
fn a_member_claims_once_a_tally() {
    let f = Fixture::new([10, 4, 2, 1]);
    f.vouch("seed", &["alice"]);
    f.env.advance_block();
    f.refused("anyone", VouchError::NotAMember, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });
    f.tally();
    f.env.advance_block();

    let claim = |c: VouchClient| {
        c.claim(&addr("alice"));
    };
    let mut a = f.pending("alice", claim);
    let mut b = f.pending("bob", claim);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((a, b));
    f.env.advance_block();
    assert_eq!(f.stipends_of("alice"), STIPEND);
    f.refused("alice", VouchError::AlreadyClaimed, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });

    // A new epoch is not enough: the stipend is once a tally.
    f.next_epoch();
    f.refused("alice", VouchError::AlreadyClaimed, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });
    f.tally();
    f.env.advance_block();
    assert_eq!(f.claim("alice"), STIPEND);
    f.env.advance_block();
    assert_eq!(f.stipends_of("alice"), 2 * STIPEND);
}

// Stipends are paid from what the community holds. A claim it cannot cover fails, and can be made
// again once someone sends more.
#[test]
fn a_claim_waits_for_funds() {
    let f = Fixture::with_storage([10, 4, 2, 1], &[], Storage::Free, STIPEND);
    f.vouch("seed", &["alice"]);
    f.env.advance_block();
    f.tally();
    f.env.advance_block();

    assert_eq!(f.claim("seed"), STIPEND);
    f.env.advance_block();
    let token = f.token;
    let vouch = f.vouch;
    f.call("anyone", |c| assert!(c.try_claim(&addr("alice")).is_err()));
    f.env.advance_block();
    assert_eq!(f.stipends_of("alice"), 0);

    // The seed sends back what it was paid, and Alice's claim goes through.
    f.env
        .transact(|tx| {
            tx.call(&addr("seed"))
                .run(move || ERC20Client::new(&token).transfer(&vouch, STIPEND))
        })
        .assert_success();
    f.env.advance_block();
    assert_eq!(f.claim("alice"), STIPEND);
}

/////////////////////// A crowd ///////////////////////////////////////////////////////////////

// The largest web there can be, built in one block, under the network's storage prices: 43
// members vouch for six people each, each paying the vouch fee into the community's native
// balance while its storage deposits come out of it. Then a tally admits all 259 members, and
// all 259 claim their stipends in one block. Nobody's transaction conflicts with anybody's, and
// the order the block takes them in makes no difference. The fees pay for everything the crowd
// stores.
#[test]
fn a_crowd_vouches_and_claims_in_one_block_without_conflict_in_any_order() {
    let web = full_web();
    let everyone: Vec<String> = (0..MAX_MEMBERS).map(member).collect();
    let run = |forward: bool| {
        let f = Fixture::with_storage(AMPLE, &everyone, Storage::Priced, POOL);
        let reserve = f.native(&f.vouch);
        let order = |n: usize| -> Vec<usize> {
            if forward {
                (0..n).collect()
            } else {
                (0..n).rev().collect()
            }
        };

        let mut pending: Vec<_> = web
            .iter()
            .map(|(voucher, named)| {
                let named: Vec<&str> = named.iter().map(String::as_str).collect();
                let named = vouches(&named);
                Some(f.pending(voucher, move |c| c.vouch(named)))
            })
            .collect();
        for i in order(web.len()) {
            let mut tx = pending[i].take().unwrap();
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok, "{i}");
        }
        drop(pending);
        f.env.advance_block();

        let tally = f.tally();
        f.env.advance_block();

        let mut pending: Vec<_> = everyone
            .iter()
            .map(|member| {
                let member = addr(member);
                Some(f.pending("anyone", move |c| {
                    c.claim(&member);
                }))
            })
            .collect();
        for i in order(everyone.len()) {
            let mut tx = pending[i].take().unwrap();
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok, "{i}");
        }
        drop(pending);
        f.env.advance_block();

        // Each voucher paid the fee once, everyone was paid, and the fees covered the storage.
        // The seed also paid for the token's storage and the community's own.
        let fee = f.terms.vouch_fee;
        for (voucher, _) in &web {
            let setup = if voucher == "seed" {
                NATIVE / 10 + NATIVE / 100
            } else {
                0
            };
            assert_eq!(f.native(&addr(voucher)), NATIVE - setup - fee);
        }
        for member in &everyone {
            assert_eq!(f.stipends_of(member), STIPEND);
        }
        let after = f.native(&f.vouch);
        assert!(after >= reserve, "{after} < {reserve}");
        tally
    };

    let forward = run(true);
    assert_eq!(
        forward,
        Tally {
            epoch: 0,
            members: MAX_MEMBERS as u32
        }
    );
    assert_eq!(run(false), forward);
}

/////////////////////// Terms /////////////////////////////////////////////////////////////////

// The terms are checked when the community starts, and it starts once.
#[test]
fn terms_are_checked_once() {
    let f = Fixture::new([10, 4, 2, 1]);
    let code = register_mock_contract(&f.env);
    let good = f.terms;
    let mut fresh = addr("seed");
    f.env
        .transact(|tx| {
            tx.call(&addr("seed")).run(AssertUnwindSafe(|| {
                fresh = deploy_contract(&sha256_static!("fresh"), code.as_hash());
            }))
        })
        .assert_success();
    f.env.advance_block();

    let mut bad = Vec::new();
    for capacities in [[10, 4, 2, 2], [10, 11, 2, 1], [0, 0, 0, 1], [3, 2, 0, 1]] {
        bad.push(Terms { capacities, ..good });
    }
    bad.push(Terms {
        epoch: TimeSpan::ZERO,
        ..good
    });
    bad.push(Terms {
        vouch_fee: -1,
        ..good
    });
    for stipend in [
        Stipend {
            amount: 0,
            ..good.stipend
        },
        Stipend {
            token: Address::new(ADDRESS_NATIVE_TOKEN),
            ..good.stipend
        },
        Stipend {
            token: Address::new(fresh),
            ..good.stipend
        },
    ] {
        bad.push(Terms { stipend, ..good });
    }
    for terms in bad {
        f.env
            .transact(|tx| {
                tx.call(&addr("seed")).run(move || {
                    let error = VouchClient::new(&fresh).try_initialize(terms).unwrap_err();
                    assert_eq!(error.try_as::<VouchError>(), Some(VouchError::InvalidTerms));
                })
            })
            .assert_success();
    }
    f.refused("seed", VouchError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
}
