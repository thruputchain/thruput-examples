//! The account compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what checking a passkey's signature
//! costs. Run it with `thruput test -p passkey`, after building `passkey`.

mod common;

use common::*;
use passkey::*;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// The guest's stack: 30 KiB of its 64, by default.
const STACK_LIMIT: u32 = 30 * 1024;

const NATIVE: Address<ERC20Client> = Address::new(ADDRESS_NATIVE_TOKEN);

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

/// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

/// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
/// returned and what it cost.
fn run<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    who: ContractAddress,
    f: impl Fn() -> T,
) -> (T, Cost) {
    let f = AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&who).run(|| {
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

struct Fixture {
    env: TestEnvironmentHandle,
    account: ContractAddress,
    passkey: Signer,
    initialized: Cost,
}

impl Fixture {
    /// An account on the RV32 artifact, with storage free and some native tokens, whose passkey
    /// comes from `seed`.
    fn new(seed: &[u8]) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("passkey.rv32a")));
        let (account, _) = run(&env, ContractAddress::named("deployer"), || {
            deploy_contract(&sha256_static!("passkey"), &code)
        });
        env.setup_grant_storage_tokens(&account, 1_000_000);

        let passkey = Signer::new(seed);
        let key = passkey.public_key();
        let ((), initialized) = run(&env, ContractAddress::named("deployer"), || {
            PasskeyAccountClient::new(&account).initialize(key, RP_ID.as_bytes(), ORIGIN.as_bytes())
        });
        Self {
            env,
            account,
            passkey,
            initialized,
        }
    }

    /// Sign `action` with the passkey, and submit it as the relayer. Returns what it cost.
    fn execute(&self, action: Action, nonce: u64) -> Cost {
        let relayer = ContractAddress::named("relayer");
        let request = Request {
            relayer,
            tip: 10,
            action,
        };
        let op = operation(&request, 1_000_000, nonce);
        let assertion = Browser::default().assert(&self.passkey, &challenge(self.account, &op));
        let account = self.account;
        let ((), cost) = run(&self.env, relayer, move || {
            PasskeyAccountClient::new(&account).execute(
                copy(&op),
                &assertion.authenticator_data,
                &assertion.client_data_json,
                assertion.signature,
            )
        });
        cost
    }
}

fn pay(amount: i128) -> Action {
    Action::Pay(Payment {
        token: NATIVE,
        to: ContractAddress::named("shop"),
        amount,
    })
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_taking_a_passkey_costs() {
    let fixture = Fixture::new(b"a passkey");
    println!("initialize: {:?}", fixture.initialized);
    assert!(fixture.initialized.gas < 1_000_000);
}

// The signature check's cost depends on the bits of the numbers it multiplies by, so measure it
// over several keys and several operations each.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_passkey_operation_costs() {
    let mut costliest = 0;
    let mut deepest = 0;
    for seed in 0..4u8 {
        let fixture = Fixture::new(&[seed]);
        for nonce in 0..4 {
            let cost = fixture.execute(pay(1 + nonce as i128), nonce);
            costliest = costliest.max(cost.gas);
            deepest = deepest.max(cost.stack);
        }
    }
    println!(
        "costliest execute: {costliest}, EXECUTE_GAS: {EXECUTE_GAS}, deepest stack: {deepest}"
    );
    assert!(costliest * 3 / 2 < EXECUTE_GAS);
    assert!(deepest < STACK_LIMIT);
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_opening_a_session_costs() {
    let fixture = Fixture::new(b"a passkey");
    let session = Action::OpenSession(SessionTerms {
        key: Ed25519PublicKey::from([7; 32]),
        token: NATIVE,
        limit: 500,
        expires: TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_086_400),
    });
    let cost = fixture.execute(session, 1);
    println!("open a session: {cost:?}");
    assert!(cost.gas < EXECUTE_GAS);
}
