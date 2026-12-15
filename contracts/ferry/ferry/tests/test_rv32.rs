//! The ferry and its relay compiled to RV32 and run by the mock executor: the same path as on
//! chain.
//!
//! `cargo test` runs the contracts natively. This runs the artifacts `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a sale costs, and shows that
//! the largest payment fits. Run it with `thruput test -p ferry`, after building `ferry`,
//! `ferry-relay` and `erc20`.

#[path = "../../relay/tests/common/mod.rs"]
mod common;

use common::*;
use ferry::*;
use ferry_relay::{Config, RelayClient, TxProof};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::xdr::BytesM;
use thruput_sdk::*;

const NOW: u32 = ORIGIN + 30_000_000;
const AMOUNT: i128 = 1_000;
const PRICE: u64 = 1_000_000;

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

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and the gas it took.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, u64) {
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
    env.advance_block();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_sale_costs() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(NOW.into()));
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let codes = ["erc20.rv32a", "ferry_relay.rv32a", "ferry.rv32a"]
        .map(|name| env.setup_create_contract(&load_rv32_contract(artifact(name))));
    let (sam, alice) = (addr("sam"), addr("alice"));
    env.setup_grant_storage_tokens(&alice, 1_000_000);
    let checkpoint = test_checkpoint(0);
    let start = checkpoint.header;
    let ((token, relay, ferry), _) = run(&env, "founder", || {
        let [token, relay, ferry] = [
            sha256_static!("token"),
            sha256_static!("relay"),
            sha256_static!("ferry"),
        ]
        .into_iter()
        .zip(&codes)
        .map(|(nonce, code)| deploy_contract(&nonce, code))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
        ERC20Client::new(&token).initialize(&addr("founder"));
        ERC20Client::new(&token).mint(&sam, 10 * AMOUNT);
        RelayClient::new(&relay).initialize(Config {
            rules: regtest(),
            checkpoint: checkpoint.clone(),
            item_fee: 0,
        });
        FerryClient::new(&ferry).initialize(Terms {
            relay: Address::new(relay),
            item_fee: 0,
        });
        (token, relay, ferry)
    });
    run(&env, "sam", || {
        ERC20Client::new(&token).adjust_allowance(&ferry, 10 * AMOUNT)
    });
    run(&env, "alice", || {
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&ferry, 1_000_000)
    });

    let offer = Offer {
        seller: sam,
        token: Address::new(token),
        amount: AMOUNT,
        price: PRICE,
        script: BytesM(p2wpkh("sam")),
        confirmations: 6,
        deposit: 5_000,
        window: TimeSpan::from_hours(3),
    };
    let list = |name: &'static str| {
        let offer = offer.clone();
        run(&env, "sam", move || {
            FerryClient::new(&ferry).list(sha256d(name.as_bytes()), offer.clone())
        })
    };
    let (id, listed) = list("small");
    let (big, _) = list("big");
    println!("list: {listed} gas");
    let (tag, held) = run(&env, "alice", || FerryClient::new(&ferry).hold(id));
    println!("hold: {held} gas");
    let (big_tag, _) = run(&env, "alice", || FerryClient::new(&ferry).hold(big));

    // A payment with two inputs, and one as large as the ferry takes, with 97 inputs: each in a
    // block of 2^15 transactions, with five blocks on top.
    let small = transaction(2, &[(PRICE, p2wpkh("sam")), (0, op_return(&*tag))]);
    let large = transaction(97, &[(PRICE, p2wpkh("sam")), (0, op_return(&*big_tag))]);
    assert!(large.len() <= MAX_TX_BYTES as usize);
    let mut txids: Vec<_> = (0..1u32 << 15).map(|i| sha256d(&i.to_le_bytes())).collect();
    let (last, second_last) = (txids.len() - 1, txids.len() - 2);
    txids[last] = sha256d(&small);
    txids[second_last] = sha256d(&large);
    let (root, branches) = merkle_tree(&txids);
    let block = mine(&sha256d(&start), &root, ORIGIN + 600, EASY);
    let headers = VecM([vec![block], extend(&block, 5, 600, "top")].concat());
    run(&env, "relayer", || {
        RelayClient::new(&relay).submit(headers.clone())
    });

    for (name, id, tx, index) in [
        ("two inputs", id, small, last),
        ("97 inputs", big, large, second_last),
    ] {
        let proof = TxProof {
            block: sha256d(&block),
            branch: VecM(branches[index].clone()),
            index: index as u32,
        };
        let bytes = tx.len();
        let tx = BytesM(tx);
        let ((), settled) = run(&env, "alice", move || {
            FerryClient::new(&ferry).settle(id, alice, tx.clone(), proof.clone())
        });
        println!("settle a payment with {name}, {bytes} bytes: {settled} gas");
    }
    let (owned, _) = run(&env, "viewer", || {
        ERC20Client::new(&token).get_balance_of(&alice)
    });
    assert_eq!(owned, 2 * AMOUNT);
}
