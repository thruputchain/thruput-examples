//! The tripwire, the vault, its harness and the exploits compiled to RV32 and run by the mock
//! executor: the same path as on chain.
//!
//! `cargo test` runs the contracts natively. This runs the artifacts `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a claim, the harness's check and
//! the guarded vault cost, and shows that gas decides no claim. Run it with
//! `thruput test -p tripwire`, after building `erc20`, `tripwire`, `tripwire-vault`,
//! `tripwire-vault-harness`, `tripwire-donation` and `tripwire-overdraw`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;
use tripwire::*;
use tripwire_vault::{Config, VaultClient};
use tripwire_vault_harness::CHECK_GAS;

const BOUNTY: i128 = 1_000;

// The guest's stack: 30 KiB of its 64, by default.
const MAX_STACK: u32 = 30 * 1024;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn salt() -> SHA256Hash {
    SHA256Hash::from([7; 32])
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&addr(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

// The code of every contract the tests deploy.
struct Artifacts {
    erc20: SHA256Hash,
    tripwire: SHA256Hash,
    vault: SHA256Hash,
    harness: SHA256Hash,
    donation: SHA256Hash,
    overdraw: SHA256Hash,
}

struct Fixture {
    env: TestEnvironmentHandle,
    artifacts: Artifacts,
    wire: ContractAddress,
    vault: ContractAddress,
    dollar: ContractAddress,
}

impl Fixture {
    // A tripwire on the RV32 artifacts, with storage free, whose harness's check gets `check_gas`,
    // and a vault it guards. "funder" holds dollars, and has given the tripwire and the vault
    // allowances on them.
    fn new(check_gas: u64) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let load = |name: &str| env.setup_create_contract(&load_rv32_contract(artifact(name)));
        let artifacts = Artifacts {
            erc20: load("erc20.rv32a"),
            tripwire: load("tripwire.rv32a"),
            vault: load("tripwire_vault.rv32a"),
            harness: load("tripwire_vault_harness.rv32a"),
            donation: load("tripwire_donation.rv32a"),
            overdraw: load("tripwire_overdraw.rv32a"),
        };
        let (dollar, _) = run(&env, "sponsor", || {
            let token = deploy_contract(&sha256_static!("dollar"), &artifacts.erc20);
            ERC20Client::new(&token).initialize(&addr("sponsor"));
            ERC20Client::new(&token).mint(&addr("funder"), 100 * BOUNTY);
            token
        });
        let terms = Terms {
            harness: ContractHash::new(artifacts.harness),
            check_gas,
            currency: Address::new(dollar),
            notice: TimeSpan::from_days(7),
            item_fee: 0,
            sandbox_funds: 0,
        };
        let system = Codes::from_slice(&[artifacts.vault, artifacts.erc20]).unwrap();
        let ((wire, vault), _) = run(&env, "sponsor", || {
            let wire = deploy_contract(&sha256_static!("tripwire"), &artifacts.tripwire);
            TripwireClient::new(&wire).initialize(terms, &system);
            let vault = deploy_contract(&sha256_static!("vault"), &artifacts.vault);
            VaultClient::new(&vault).initialize(Config {
                token: Address::new(dollar),
                guard: Some(Address::new(wire)),
            });
            (wire, vault)
        });
        run(&env, "funder", || {
            ERC20Client::new(&dollar).adjust_allowance(&wire, 100 * BOUNTY);
            ERC20Client::new(&dollar).adjust_allowance(&vault, 100 * BOUNTY);
        });
        Self {
            env,
            artifacts,
            wire,
            vault,
            dollar,
        }
    }

    fn client(&self) -> TripwireClient {
        TripwireClient::new(&self.wire)
    }

    // Commit to a claim with `exploit` as "hunter", in a block of its own.
    fn commit(&self, exploit: SHA256Hash) -> ContractHash<ExploitClient> {
        let exploit = ContractHash::new(exploit);
        let (wire, hunter) = (self.wire, addr("hunter"));
        run(&self.env, "hunter", || {
            self.client()
                .commit(commitment(&wire, &hunter, &exploit, &salt()))
        });
        exploit
    }

    // Claim with `exploit` as "hunter", with at most `gas`, in a transaction that is then dropped,
    // so that the tripwire stays as it was. Returns the claim's error, if it threw one: a fault,
    // such as running out of gas, is none.
    fn probe(
        &self,
        exploit: ContractHash<ExploitClient>,
        gas: u64,
    ) -> Result<(), Option<TripwireError>> {
        let wire = self.wire;
        let outcome = Arc::new(Mutex::new(None));
        let mut tx = self.env.transaction().build();
        let out = Arc::clone(&outcome);
        tx.call(&addr("hunter"))
            .run(move || {
                let claimed = TripwireClient::new(&wire)
                    .with_gas_limit(gas)
                    .try_claim(exploit, salt());
                *out.lock().unwrap() = Some(
                    claimed
                        .map(|_| ())
                        .map_err(|error| error.try_as::<TripwireError>()),
                );
            })
            .assert_success();
        tx.abort_transaction();
        drop(tx);
        Arc::into_inner(outcome)
            .unwrap()
            .into_inner()
            .unwrap()
            .unwrap()
    }

    // Claim with `exploit` as "hunter", who committed to it, and return the error, if the claim
    // fails, and what the claim cost.
    fn claim(&self, exploit: ContractHash<ExploitClient>) -> (Option<TripwireError>, Cost) {
        let ((refused, gas), cost) = run(&self.env, "hunter", || {
            let before = stats::gas_remaining();
            let claimed = self.client().try_claim(exploit, salt());
            let refused = claimed
                .err()
                .map(|error| error.try_as::<TripwireError>().unwrap());
            (refused, before - stats::gas_remaining())
        });
        (
            refused,
            Cost {
                gas,
                stack: cost.stack,
            },
        )
    }
}

// What a successful claim costs: four deployments, the harness's setup, the exploit and the check,
// then the breach and the bounty. And what one the harness refuses costs.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_claim_costs() {
    let f = Fixture::new(CHECK_GAS);
    run(&f.env, "funder", || f.client().fund(BOUNTY));
    let overdraw = f.commit(f.artifacts.overdraw);
    let (refused, holds) = f.claim(overdraw);
    println!("claim with overdraw, refused: {holds:?}");
    assert_eq!(refused, Some(TripwireError::Holds));
    assert!(holds.stack < MAX_STACK);

    let donation = f.commit(f.artifacts.donation);
    let (refused, trips) = f.claim(donation);
    println!("claim with donation, tripping the wire: {trips:?}");
    assert_eq!(refused, None);
    assert!(trips.stack < MAX_STACK);
    let dollar = f.dollar;
    let (paid, _) = run(&f.env, "viewer", || {
        ERC20Client::new(&dollar).get_balance_of(&addr("hunter"))
    });
    assert_eq!(paid, BOUNTY);
}

// What the harness's check costs, after each exploit: a deposit and a redemption, or a deposit
// that buys no shares and a redemption the vault refuses. `CHECK_GAS` is about twice the costlier.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_the_check_costs() {
    let f = Fixture::new(CHECK_GAS);
    let artifacts = &f.artifacts;
    let mut costliest = 0;
    for (round, name, exploit, holds) in [
        (0, "overdraw", artifacts.overdraw, true),
        (1, "donation", artifacts.donation, false),
    ] {
        // As the tripwire would: deploy, set up, attack, then check.
        let (harness, setup) = run(&f.env, "checker", || {
            let nonce = |n: u8| SHA256Hash::new([4 * round + n; 32]);
            let vault = deploy_contract(&nonce(0), &artifacts.vault);
            let token = deploy_contract(&nonce(1), &artifacts.erc20);
            let harness = deploy_contract(&nonce(2), &artifacts.harness);
            let attacker = deploy_contract(&nonce(3), &exploit);
            let system = System::from_slice(&[vault, token]).unwrap();
            HarnessClient::new(&harness).setup(&system, &attacker);
            ExploitClient::new(&attacker).run(&system);
            harness
        });
        println!("deploy, set up and run {name}: {setup:?}");
        let (held, check) = run(&f.env, "checker", || HarnessClient::new(&harness).holds());
        println!("check after {name}: {check:?}");
        assert_eq!(held, holds);
        assert!(check.stack < MAX_STACK);
        costliest = costliest.max(check.gas);
    }
    println!("costliest check: {costliest}, CHECK_GAS: {CHECK_GAS}");
    assert!(costliest * 3 / 2 < CHECK_GAS);
}

// A check the terms give too little gas runs out, and a check that fails trips nothing: only the
// harness's `false` does. The donation breaks the vault, and the claim still fails.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_check_that_runs_out_of_gas_trips_nothing() {
    let f = Fixture::new(50_000);
    let donation = f.commit(f.artifacts.donation);
    let (refused, _) = f.claim(donation);
    assert_eq!(refused, Some(TripwireError::CheckFailed));
    let (tripped, _) = run(&f.env, "viewer", || f.client().tripped());
    assert!(!tripped);
}

// A hunter cannot starve the check. However little gas a claim has, it either has the check's
// whole budget and what follows it once the exploit has run, or it is refused before the check
// runs: the least gas a claim succeeds with is the least the guard lets through, and with one unit
// less, the guard refuses it.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_claim_cannot_starve_the_check() {
    let f = Fixture::new(CHECK_GAS);
    let donation = f.commit(f.artifacts.donation);
    let (mut short, mut enough) = (0, 10 * CHECK_GAS);
    assert_eq!(f.probe(donation, enough), Ok(()));
    while enough - short > 1 {
        let gas = short + (enough - short) / 2;
        match f.probe(donation, gas) {
            Ok(()) => enough = gas,
            Err(_) => short = gas,
        }
    }
    println!("the least gas a claim succeeds with: {enough}");
    assert_eq!(f.probe(donation, short), Err(Some(TripwireError::OutOfGas)));
}

// What the guarded vault costs its users: each deposit asks the tripwire whether it has tripped.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_the_guarded_vault_costs() {
    let f = Fixture::new(CHECK_GAS);
    let vault = VaultClient::new(&f.vault);
    let (shares, deposit) = run(&f.env, "funder", || vault.deposit(BOUNTY));
    println!("deposit, asking the guard: {deposit:?}");
    let (_, redeem) = run(&f.env, "funder", || vault.redeem(shares));
    println!("redeem: {redeem:?}");
    assert!(deposit.stack < MAX_STACK && redeem.stack < MAX_STACK);
}
