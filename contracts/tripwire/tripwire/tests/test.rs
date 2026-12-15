use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;
use tripwire::*;
use tripwire_vault::{Config, VaultClient, VaultError};
use tripwire_vault_harness::{DEPOSIT, STAKE};

const BOUNTY: i128 = 1_000_000;

// The gas the harness's check gets.
const CHECK_GAS: u64 = 10_000_000;

const NOTICE: TimeSpan = TimeSpan::from_days(7);

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

// When storage is priced: what a claim gives each contract it deploys, in item fees. The token
// writes the most, seven items in all.
const SANDBOX_ITEMS: i128 = 10;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(hunter: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(hunter.as_bytes()).into())
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every commitment in these tests is checked against the contract's own.
fn commitment_of(
    wire: &ContractAddress,
    hunter: &str,
    exploit: &ContractHash<ExploitClient>,
) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(wire.as_ref());
    hasher.update(addr(hunter).as_ref());
    hasher.update(**exploit.as_hash());
    hasher.update(*salt(hunter));
    SHA256Hash::new(hasher.finalize().into())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

// The registered code of every contract the tests deploy.
struct Mocks {
    tripwire: MockContract,
    vault: MockContract,
    erc20: MockContract,
    harness: MockContract,
    donation: MockContract,
    overdraw: MockContract,
}

impl Mocks {
    fn register(env: &TestEnvironmentHandle) -> Self {
        Self {
            tripwire: tripwire::register_mock_contract(env),
            vault: tripwire_vault::register_mock_contract(env),
            erc20: erc20::register_mock_contract(env),
            harness: tripwire_vault_harness::register_mock_contract(env),
            donation: tripwire_donation::register_mock_contract(env),
            overdraw: tripwire_overdraw::register_mock_contract(env),
        }
    }

    // The system the tripwire covers: the vault's code, and its token's.
    fn system(&self) -> Codes {
        Codes::from_slice(&[*self.vault.as_hash(), *self.erc20.as_hash()]).unwrap()
    }
}

struct Fixture {
    env: TestEnvironmentHandle,
    mocks: Mocks,
    // The tripwire.
    wire: ContractAddress,
    // The vault it guards, which people use.
    vault: ContractAddress,
    // The token the bounty is paid in and the vault holds.
    dollar: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    // A tripwire over the vault's code and the token's, started at `start()` by the sponsor, and a
    // vault it guards. Each of `people` holds dollars, and grants the tripwire and the vault
    // allowances on them and, under priced storage, the tripwire one on the native token for item
    // fees and the sandbox's funds.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let sponsor = addr("sponsor");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let (item_fee, sandbox_funds) = match storage {
            Storage::Free => (0, 0),
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&sponsor, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                let fee =
                    item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte);
                (fee, SANDBOX_ITEMS * fee)
            }
        };
        let mocks = Mocks::register(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The dollar, a block before the tripwire starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut dollar = sponsor;
        let holders = people.clone();
        let erc20_code = mocks.erc20.as_hash();
        env.transact(|tx| {
            tx.call(&sponsor).run(AssertUnwindSafe(|| {
                dollar = deploy_contract(&sha256_static!("dollar"), erc20_code);
                if storage == Storage::Priced {
                    native.transfer(&dollar, NATIVE / 10);
                }
                ERC20Client::new(&dollar).initialize(&sponsor);
                for holder in holders.iter().chain([&sponsor]) {
                    ERC20Client::new(&dollar).mint(holder, 100 * BOUNTY);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            harness: ContractHash::of_mock(&mocks.harness),
            check_gas: CHECK_GAS,
            currency: Address::new(dollar),
            notice: NOTICE,
            item_fee,
            sandbox_funds,
        };

        // Deploy and start the tripwire in one transaction, so nobody can start it first, and the
        // vault it guards.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let (mut wire, mut vault) = (sponsor, sponsor);
        let system = mocks.system();
        let (wire_code, vault_code) = (mocks.tripwire.as_hash(), mocks.vault.as_hash());
        env.transact(|tx| {
            tx.call(&sponsor).run(AssertUnwindSafe(|| {
                wire = deploy_contract(&sha256_static!("tripwire"), wire_code);
                vault = deploy_contract(&sha256_static!("vault"), vault_code);
                if storage == Storage::Priced {
                    // For their own items, with room to spare.
                    native.transfer(&wire, NATIVE / 100);
                    native.transfer(&vault, NATIVE / 100);
                }
                TripwireClient::new(&wire).initialize(terms, &system);
                VaultClient::new(&vault).initialize(Config {
                    token: Address::new(dollar),
                    guard: Some(Address::new(wire)),
                });
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, wire, vault) = (*who, wire, vault);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&dollar).adjust_allowance(&wire, 100 * BOUNTY);
                    ERC20Client::new(&dollar).adjust_allowance(&vault, 100 * BOUNTY);
                    if storage == Storage::Priced {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&wire, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            mocks,
            wire,
            vault,
            dollar,
            terms,
        }
    }

    fn donation(&self) -> ContractHash<ExploitClient> {
        ContractHash::of_mock(&self.mocks.donation)
    }

    fn overdraw(&self) -> ContractHash<ExploitClient> {
        ContractHash::of_mock(&self.mocks.overdraw)
    }

    // Run `f` against the tripwire as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(TripwireClient) -> R,
    ) -> TransactResult {
        let wire = self.wire;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(TripwireClient::new(&wire))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(TripwireClient) + 'static,
    ) -> MockTransactionHandler {
        let wire = self.wire;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(TripwireClient::new(&wire))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: TripwireError,
        f: impl FnOnce(TripwireClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<TripwireError>(), Some(error));
        });
    }

    // Run `f` in a call frame, where the host answers hashes and calls.
    fn within<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce() -> R) -> R {
        self.call("viewer", move |_| f()).assert_return_as::<R>()
    }

    fn fund(&self, funder: &str, amount: i128) {
        self.call(funder, move |c| c.fund(amount));
        self.env.advance_block();
    }

    // Commit, as `hunter`, to a claim with `exploit`. Checks the commitment against the contract's.
    fn commit(&self, hunter: &str, exploit: ContractHash<ExploitClient>) {
        let (wire, salt, who) = (self.wire, salt(hunter), addr(hunter));
        let hash = commitment_of(&wire, hunter, &exploit);
        self.call(hunter, move |c| {
            assert_eq!(commitment(&wire, &who, &exploit, &salt), hash);
            c.commit(hash)
        });
    }

    // Claim with `exploit` as `hunter`, who committed to it.
    fn claimed(&self, hunter: &str, exploit: ContractHash<ExploitClient>) -> i128 {
        let salt = salt(hunter);
        self.call(hunter, move |c| c.claim(exploit, salt))
            .assert_return_as::<i128>()
    }

    // Commit to a claim with `exploit` as `hunter`, and claim in the next block.
    fn claim(&self, hunter: &str, exploit: ContractHash<ExploitClient>) -> i128 {
        self.commit(hunter, exploit);
        self.env.advance_block();
        let paid = self.claimed(hunter, exploit);
        self.env.advance_block();
        paid
    }

    // The error claiming with `exploit` as `hunter` throws, once they have committed.
    fn claim_refused(
        &self,
        hunter: &str,
        exploit: ContractHash<ExploitClient>,
        error: TripwireError,
    ) {
        let salt = salt(hunter);
        self.refused(hunter, error, move |c| {
            c.try_claim(exploit, salt).unwrap_err()
        });
    }

    fn collect(&self, caller: &str) -> i128 {
        let paid = self
            .call(caller, |c| c.collect())
            .assert_return_as::<i128>();
        self.env.advance_block();
        paid
    }

    fn tripped(&self) -> bool {
        self.call("viewer", |c| c.tripped()).assert_return_as()
    }

    fn breach(&self) -> Option<Breach> {
        self.call("viewer", |c| c.breach()).assert_return_as()
    }

    fn wreck(&self) -> Option<System> {
        self.call("viewer", |c| c.wreck()).assert_return_as()
    }

    fn pot(&self) -> i128 {
        self.call("viewer", |c| c.pot()).assert_return_as()
    }

    fn pledge(&self, funder: &str) -> i128 {
        let funder = addr(funder);
        self.call("viewer", move |c| c.pledge(funder))
            .assert_return_as()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.within(move || ERC20Client::new(&token).get_balance_of(&holder))
    }

    // How many dollars `holder` has, past the 100 bounties' worth each started with.
    fn earned(&self, holder: &str) -> i128 {
        self.balance(&self.dollar, &addr(holder)) - 100 * BOUNTY
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }

    // Deposit `amount` in the guarded vault as `owner`, and return the shares it bought.
    fn deposit(&self, owner: &str, amount: i128) -> i128 {
        let vault = self.vault;
        let shares = self
            .call(owner, move |_| VaultClient::new(&vault).deposit(amount))
            .assert_return_as();
        self.env.advance_block();
        shares
    }

    fn redeem(&self, owner: &str, shares: i128) -> i128 {
        let vault = self.vault;
        let amount = self
            .call(owner, move |_| VaultClient::new(&vault).redeem(shares))
            .assert_return_as();
        self.env.advance_block();
        amount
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

/////////////////////// Exploits //////////////////////////////////////////////////////////////////

// Mallory finds the vault's bug, and claims with the donation exploit. The claim breaks a fresh copy
// of the vault: the harness's deposit buys no shares. The tripwire trips and pays her the bounty,
// and the copy stays on chain as the exploit left it.
#[test]
fn the_donation_trips_the_wire_and_takes_the_bounty() {
    let f = Fixture::new(&["mallory", "funder"]);
    f.fund("funder", BOUNTY);
    assert!(!f.tripped());

    assert_eq!(f.claim("mallory", f.donation()), BOUNTY);
    assert_eq!(f.earned("mallory"), BOUNTY);
    assert_eq!(f.pot(), 0);
    assert!(f.tripped());
    let breach = f.breach().unwrap();
    assert_eq!(breach.hunter, addr("mallory"));
    assert_eq!(breach.exploit, f.donation());

    // In the copy, the attacker's one share is all there are, and owns the depositor's money.
    let wreck = f.wreck().unwrap();
    let (vault, token) = (wreck[0], wreck[1]);
    let (attacker, harness) = (breach.attacker, breach.harness);
    let (shares, harness_shares, total) = f.within(move || {
        let vault = VaultClient::new(&vault);
        (
            vault.shares_of(attacker),
            vault.shares_of(harness),
            vault.total_shares(),
        )
    });
    assert_eq!((shares, harness_shares, total), (1, 0, 1));
    assert_eq!(f.balance(&token, &vault), STAKE + DEPOSIT);
}

// An exploit that breaks nothing trips nothing. The claim fails, and leaves nothing behind: none of
// the contracts it deployed is there, and the bounty is whole.
#[test]
fn an_exploit_that_breaks_nothing_trips_nothing() {
    let f = Fixture::new(&["alice", "funder"]);
    f.fund("funder", BOUNTY);
    f.commit("alice", f.overdraw());
    f.env.advance_block();
    f.claim_refused("alice", f.overdraw(), TripwireError::Holds);

    assert!(!f.tripped());
    assert_eq!(f.pot(), BOUNTY);
    let digest = commitment_of(&f.wire, "alice", &f.overdraw());
    let wire = f.wire;
    let codes = [
        (0, *f.mocks.vault.as_hash()),
        (1, *f.mocks.erc20.as_hash()),
        (HARNESS_SLOT, *f.mocks.harness.as_hash()),
        (EXPLOIT_SLOT, *f.overdraw().as_hash()),
    ];
    for (slot, code) in codes {
        let deployed = f.within(move || {
            let address = ContractHash::<()>::new(code)
                .deploy_address_for(&wire, &sandbox_nonce(&digest, slot));
            address.contract_hash().is_some()
        });
        assert!(!deployed, "slot {slot}");
    }
}

/////////////////////// The guarded vault //////////////////////////////////////////////////////////

// Alice and Bob use the vault the tripwire guards. Once Mallory's claim trips it, the vault takes no
// more deposits, which is how the donation attack takes money, and everyone can still leave.
#[test]
fn the_tripped_vault_takes_no_deposits_and_lets_everyone_leave() {
    let f = Fixture::new(&["alice", "bob", "mallory"]);
    assert_eq!(f.deposit("alice", 500), 500);
    assert_eq!(f.deposit("bob", 300), 300);
    let vault = f.vault;
    assert!(!f.within(move || VaultClient::new(&vault).frozen()));

    f.claim("mallory", f.donation());
    assert!(f.within(move || VaultClient::new(&vault).frozen()));
    f.call("alice", move |_| {
        let refused = VaultClient::new(&vault).try_deposit(100).unwrap_err();
        assert_eq!(refused.try_as::<VaultError>(), Some(VaultError::Frozen));
    });
    assert_eq!(f.redeem("alice", 500), 500);
    assert_eq!(f.redeem("bob", 300), 300);
    assert_eq!(f.earned("alice"), 0);
    assert_eq!(f.earned("bob"), 0);
}

// Every deposit reads the tripwire, and a read conflicts with nothing: a deposit in the block of the
// trip lands beside the claim, since it reads the tripwire as the block began. From the next
// block, the vault takes none.
#[test]
fn a_deposit_in_the_block_of_the_trip_lands() {
    let f = Fixture::new(&["alice", "mallory"]);
    let (vault, donation) = (f.vault, f.donation());
    f.commit("mallory", donation);
    f.env.advance_block();

    let mut claiming = f.pending("mallory", move |c| {
        c.claim(donation, salt("mallory"));
    });
    let mut depositing = f.pending("alice", move |_| {
        VaultClient::new(&vault).deposit(500);
    });
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(depositing.try_commit_transaction(), TryCommitResult::Ok);
    drop((claiming, depositing));
    f.env.advance_block();

    f.call("alice", move |_| {
        let refused = VaultClient::new(&vault).try_deposit(500).unwrap_err();
        assert_eq!(refused.try_as::<VaultError>(), Some(VaultError::Frozen));
    });
    assert_eq!(f.redeem("alice", 500), 500);
}

// A guard is worth something only if an exploit of the vault would trip it: a tripwire whose system
// includes the vault's code. The vault takes no other.
#[test]
fn a_vault_takes_only_a_guard_that_covers_its_code() {
    let f = Fixture::new(&[]);
    let (vault_code, wire_code) = (f.mocks.vault.as_hash(), f.mocks.tripwire.as_hash());
    let only_the_token = Codes::from_slice(&[*f.mocks.erc20.as_hash()]).unwrap();
    let terms = f.terms;
    f.call("sponsor", move |_| {
        let other = deploy_contract(&sha256_static!("another tripwire"), wire_code);
        TripwireClient::new(&other).initialize(terms, &only_the_token);
        let vault = deploy_contract(&sha256_static!("another vault"), vault_code);
        let refused = VaultClient::new(&vault)
            .try_initialize(Config {
                token: terms.currency,
                guard: Some(Address::new(other)),
            })
            .unwrap_err();
        assert_eq!(
            refused.try_as::<VaultError>(),
            Some(VaultError::InvalidGuard)
        );
    });
}

/////////////////////// Claims ////////////////////////////////////////////////////////////////////

// A claim reveals its exploit. So it needs a commitment from an earlier block, made before anyone
// could have seen the claim: not one from the same block, nor the same transaction.
#[test]
fn a_claim_needs_a_commitment_from_an_earlier_block() {
    let f = Fixture::new(&["mallory"]);
    let donation = f.donation();
    f.claim_refused("mallory", donation, TripwireError::NotCommitted);

    let (wire, salt, mallory) = (f.wire, salt("mallory"), addr("mallory"));
    f.call("mallory", move |c| {
        c.commit(commitment(&wire, &mallory, &donation, &salt));
        let refused = c.try_claim(donation, salt).unwrap_err();
        assert_eq!(
            refused.try_as::<TripwireError>(),
            Some(TripwireError::NotCommitted)
        );
    });
    f.claim_refused("mallory", donation, TripwireError::NotCommitted);

    f.env.advance_block();
    assert_eq!(f.claimed("mallory", donation), 0);
}

// Eve watches for claims. Alice's reveals the exploit, but Eve's own commitment to it is from
// Alice's block at the earliest, and by the next block the tripwire has tripped. Copying Alice's
// salt does not help, since a commitment names its hunter. Nor does re-committing Alice's
// commitment, which Alice's earlier one made public, ahead of her claim in its block: the claim
// reads commitments as the block began, and writes none, so nothing conflicts.
#[test]
fn a_copied_claim_takes_nothing() {
    let f = Fixture::new(&["alice", "eve", "funder"]);
    f.fund("funder", BOUNTY);
    let donation = f.donation();
    f.commit("alice", donation);
    f.env.advance_block();

    let alices = commitment_of(&f.wire, "alice", &donation);
    let eves = commitment_of(&f.wire, "eve", &donation);
    let mut copying = f.pending("eve", move |c| {
        c.commit(alices);
        c.commit(eves);
        let refused = c.try_claim(donation, salt("alice")).unwrap_err();
        assert_eq!(
            refused.try_as::<TripwireError>(),
            Some(TripwireError::NotCommitted)
        );
    });
    let mut claiming = f.pending("alice", move |c| {
        assert_eq!(c.claim(donation, salt("alice")), BOUNTY);
    });
    assert_eq!(copying.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    drop((copying, claiming));
    f.env.advance_block();

    f.claim_refused("eve", donation, TripwireError::Tripped);
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.earned("eve"), 0);
}

// Alice and Bob find the bug in one block. Each claim deploys its own copy of the system, so they
// share nothing there, but each records the breach exclusively: one lands.
#[test]
fn two_claims_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "bob", "funder"]);
    f.fund("funder", BOUNTY);
    let donation = f.donation();
    f.commit("alice", donation);
    f.commit("bob", donation);
    f.env.advance_block();

    let mut alice = f.pending("alice", move |c| {
        c.claim(donation, salt("alice"));
    });
    let mut bob = f.pending("bob", move |c| {
        c.claim(donation, salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(bob.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((alice, bob));
    f.env.advance_block();

    assert_eq!(f.breach().unwrap().hunter, addr("alice"));
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.earned("bob"), 0);
}

// Once the tripwire has tripped, its bounty is paid: it takes no more bounties, notices,
// withdrawals, commitments or claims.
#[test]
fn a_tripped_wire_takes_nothing_more() {
    let f = Fixture::new(&["mallory", "funder", "alice"]);
    f.fund("funder", BOUNTY);
    f.call("funder", |c| c.give_notice());
    f.commit("alice", f.donation());
    f.claim("mallory", f.donation());
    f.env.advance_block_at(start() + NOTICE + NOTICE);

    use TripwireError::Tripped;
    f.refused("funder", Tripped, |c| c.try_withdraw().unwrap_err());
    f.refused("alice", Tripped, |c| c.try_fund(BOUNTY).unwrap_err());
    f.refused("alice", Tripped, |c| c.try_give_notice().unwrap_err());
    let hash = commitment_of(&f.wire, "alice", &f.overdraw());
    f.refused("alice", Tripped, move |c| c.try_commit(hash).unwrap_err());
    f.claim_refused("alice", f.donation(), Tripped);
    assert_eq!(f.earned("funder"), -BOUNTY);
}

// A bounty that lands in the block the tripwire trips finds it standing, and the claim, which read
// the pot as the block began, does not pay it. It is the hunter's: anyone may collect it for them.
#[test]
fn a_bounty_in_the_block_of_the_trip_goes_to_the_hunter() {
    let f = Fixture::new(&["mallory", "funder", "late"]);
    f.fund("funder", BOUNTY);
    let donation = f.donation();
    f.commit("mallory", donation);
    f.env.advance_block();
    f.refused("viewer", TripwireError::NotTripped, |c| {
        c.try_collect().unwrap_err()
    });

    let mut claiming = f.pending("mallory", move |c| {
        assert_eq!(c.claim(donation, salt("mallory")), BOUNTY);
    });
    let mut funding = f.pending("late", |c| c.fund(7));
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(funding.try_commit_transaction(), TryCommitResult::Ok);
    drop((claiming, funding));
    f.env.advance_block();

    assert_eq!(f.pot(), 7);
    assert_eq!(f.collect("viewer"), 7);
    assert_eq!(f.earned("mallory"), BOUNTY + 7);
    assert_eq!(f.collect("viewer"), 0);
}

/////////////////////// Bounties //////////////////////////////////////////////////////////////////

// Thirty funders add to the bounty in one block. Each adds to the pot and to their own pledge, and
// additions merge: all thirty land.
#[test]
fn a_crowd_funds_the_bounty_in_one_block() {
    let crowd = names("funder", 30);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&people);

    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(n, funder)| f.pending(funder, move |c| c.fund(n as i128 + 1)))
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();

    assert_eq!(f.pot(), (1..=30).sum::<i128>());
    assert_eq!(f.pledge("funder-9"), 10);
    assert_eq!(f.balance(&f.dollar, &f.wire), (1..=30).sum::<i128>());
}

// A funder takes their part back, but only a notice's length after saying so, which every hunter
// can see. Under notice, they add nothing: a bounty that can leave the moment it is added promises
// nobody anything. Other funders' parts stay.
#[test]
fn a_funder_takes_their_part_back_after_notice() {
    let f = Fixture::new(&["alice", "bob"]);
    f.fund("alice", BOUNTY);
    f.fund("bob", 2 * BOUNTY);
    f.refused("alice", TripwireError::NoNotice, |c| {
        c.try_withdraw().unwrap_err()
    });

    let after = f
        .call("alice", |c| c.give_notice())
        .assert_return_as::<TimePoint>();
    f.env.advance_block();
    let alice = addr("alice");
    assert_eq!(
        f.call("viewer", move |c| c.notice(alice))
            .assert_return_as::<Option<TimePoint>>(),
        Some(after)
    );
    f.refused("alice", TripwireError::NoticeRunning, |c| {
        c.try_withdraw().unwrap_err()
    });
    f.refused("alice", TripwireError::NoticeGiven, |c| {
        c.try_fund(BOUNTY).unwrap_err()
    });
    f.refused("alice", TripwireError::NoticeGiven, |c| {
        c.try_give_notice().unwrap_err()
    });

    f.env.advance_block_at(after);
    assert_eq!(
        f.call("alice", |c| c.withdraw()).assert_return_as::<i128>(),
        BOUNTY
    );
    f.env.advance_block();
    assert_eq!(f.earned("alice"), 0);
    assert_eq!(f.pledge("alice"), 0);
    assert_eq!(f.pot(), 2 * BOUNTY);

    // Her notice is spent: she may fund again, and must give notice again to leave.
    f.fund("alice", BOUNTY);
    f.refused("alice", TripwireError::NoNotice, |c| {
        c.try_withdraw().unwrap_err()
    });
}

// A funder whose notice has run withdraws in the block a hunter claims. Each takes from the bounty
// as the block began, and both together would take more than it held: one lands.
#[test]
fn a_withdrawal_and_a_claim_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "mallory"]);
    f.fund("alice", BOUNTY);
    let after = f
        .call("alice", |c| c.give_notice())
        .assert_return_as::<TimePoint>();
    let donation = f.donation();
    f.commit("mallory", donation);
    f.env.advance_block_at(after);

    let mut claiming = f.pending("mallory", move |c| {
        assert_eq!(c.claim(donation, salt("mallory")), BOUNTY);
    });
    let mut withdrawing = f.pending("alice", |c| {
        assert_eq!(c.withdraw(), BOUNTY);
    });
    assert_eq!(claiming.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(withdrawing.try_commit_transaction()).is_empty());
    drop((claiming, withdrawing));
    f.env.advance_block();

    assert_eq!(f.earned("mallory"), BOUNTY);
    assert_eq!(f.earned("alice"), -BOUNTY);
}

#[test]
fn a_bounty_is_more_than_nothing() {
    let f = Fixture::new(&["alice"]);
    for amount in [0, -1] {
        f.refused("alice", TripwireError::InvalidAmount, move |c| {
            c.try_fund(amount).unwrap_err()
        });
    }
    f.refused("alice", TripwireError::NothingPledged, |c| {
        c.try_give_notice().unwrap_err()
    });
}

/////////////////////// The harness ///////////////////////////////////////////////////////////////

// The exploit runs between the harness's setup and its check, and can call anything. So the
// harness takes calls only from the tripwire that set it up, and is set up once.
#[test]
fn only_its_tripwire_calls_the_harness() {
    let f = Fixture::new(&[]);
    let harness_code = f.mocks.harness.as_hash();
    let harness = f
        .call("sponsor", move |_| {
            let harness = deploy_contract(&sha256_static!("a harness"), harness_code);
            let refused = HarnessClient::new(&harness)
                .try_setup(
                    &System::from_slice(&[addr("vault")]).unwrap(),
                    &addr("attacker"),
                )
                .unwrap_err();
            assert_eq!(
                refused.try_as::<HarnessError>(),
                Some(HarnessError::WrongSystem)
            );
            harness
        })
        .assert_return_as::<ContractAddress>();
    f.env.advance_block();

    let (erc20_code, vault_code) = (f.mocks.erc20.as_hash(), f.mocks.vault.as_hash());
    f.call("sponsor", move |_| {
        let vault = deploy_contract(&sha256_static!("a vault"), vault_code);
        let token = deploy_contract(&sha256_static!("a token"), erc20_code);
        let system = System::from_slice(&[vault, token]).unwrap();
        HarnessClient::new(&harness).setup(&system, &addr("attacker"));
        let again = HarnessClient::new(&harness)
            .try_setup(&system, &addr("attacker"))
            .unwrap_err();
        assert_eq!(
            again.try_as::<HarnessError>(),
            Some(HarnessError::AlreadySetUp)
        );
    });
    f.env.advance_block();
    f.call("attacker", move |_| {
        let refused = HarnessClient::new(&harness).try_holds().unwrap_err();
        assert_eq!(
            refused.try_as::<HarnessError>(),
            Some(HarnessError::NotTripwire)
        );
    });
    // With no exploit, the property holds for the caller that set the harness up.
    let held = f.call("sponsor", move |_| HarnessClient::new(&harness).holds());
    assert!(held.assert_return_as::<bool>());
}

/////////////////////// Terms ////////////////////////////////////////////////////////////////////

#[test]
fn terms_are_checked() {
    let f = Fixture::new(&[]);
    let (good, system) = (f.terms, f.mocks.system());
    let wire_code = f.mocks.tripwire.as_hash();
    let empty = Codes::new();
    let zero = Codes::from_slice(&[SHA256Hash::default()]).unwrap();
    let bad_terms = [
        Terms {
            harness: ContractHash::default(),
            ..good
        },
        Terms {
            check_gas: 0,
            ..good
        },
        Terms {
            check_gas: MAX_CHECK_GAS + 1,
            ..good
        },
        Terms {
            currency: Address::new(ADDRESS_NATIVE_TOKEN),
            ..good
        },
        Terms {
            notice: MAX_NOTICE + TimeSpan::from_secs(1),
            ..good
        },
        Terms {
            item_fee: -1,
            ..good
        },
        Terms {
            sandbox_funds: -1,
            ..good
        },
    ];
    let cases = bad_terms
        .into_iter()
        .map(|terms| (terms, system.clone()))
        .chain([(good, empty), (good, zero)]);
    for (n, (terms, system)) in (0u8..).zip(cases) {
        f.call("sponsor", move |_| {
            let wire = deploy_contract(&SHA256Hash::new([n; 32]), wire_code);
            let refused = TripwireClient::new(&wire)
                .try_initialize(terms, &system)
                .unwrap_err();
            assert_eq!(
                refused.try_as::<TripwireError>(),
                Some(TripwireError::InvalidTerms),
                "case {n}"
            );
        });
    }
    let system = f.mocks.system();
    f.refused("sponsor", TripwireError::AlreadyInitialized, move |c| {
        c.try_initialize(good, &system).unwrap_err()
    });
}

/////////////////////// Storage fees //////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let wreck = System::from_slice(&[addr("part"); MAX_PARTS]).unwrap();
    let breach = Breach {
        hunter: addr("hunter"),
        exploit: ContractHash::new(SHA256Hash::new([0xff; 32])),
        harness: addr("harness"),
        attacker: addr("attacker"),
        tripped_at: TimePoint::new(u64::MAX),
    };
    assert_eq!(encode_xdr(&breach).unwrap().len(), MAX_ITEM_BYTES as usize);
    assert!(encode_xdr(&wreck).unwrap().len() <= MAX_ITEM_BYTES as usize);
    assert!(encode_xdr(&TimePoint::new(u64::MAX)).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, every call that stores something pays for it. Once the bounty's pot exists,
// the tripwire's native balance never falls below what it had: callers' item fees cover their
// pledges, notices, commitments, and the breach and its wreck. A claim gives each contract it
// deploys the terms' funds from the hunter, which pay for what they store. A claim that fails costs
// nothing but gas.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["alice", "mallory", "funder"]);
    let (fee, funds) = (f.terms.item_fee, f.terms.sandbox_funds);
    assert!(fee > 0 && funds > 0);
    let before = |who: &str| f.native(&addr(who));
    let (alice, mallory, funder) = (before("alice"), before("mallory"), before("funder"));

    // A pledge, the first time, and a notice. The first bounty creates the pot, which the sponsor
    // pays for, with the tripwire's other items, in the native tokens it sent before the start.
    f.fund("funder", BOUNTY);
    let wire = f.native(&f.wire);
    f.fund("funder", BOUNTY);
    f.call("funder", |c| c.give_notice());
    f.env.advance_block();
    assert_eq!(funder - f.native(&addr("funder")), 2 * fee);

    // A commitment, and nothing for a claim that fails.
    f.commit("alice", f.overdraw());
    f.env.advance_block();
    f.claim_refused("alice", f.overdraw(), TripwireError::Holds);
    assert_eq!(alice - f.native(&addr("alice")), fee);

    // A commitment, a breach and a wreck, and the funds of the four contracts the claim deployed.
    assert_eq!(f.claim("mallory", f.donation()), 2 * BOUNTY);
    assert_eq!(mallory - f.native(&addr("mallory")), 3 * fee + 4 * funds);
    assert!(f.native(&f.wire) >= wire);
    let breach = f.breach().unwrap();
    for part in f
        .wreck()
        .unwrap()
        .iter()
        .chain([&breach.harness, &breach.attacker])
    {
        let left = f.native(part);
        assert!(left > 0 && left <= funds, "{part:?}: {left}");
    }
}
