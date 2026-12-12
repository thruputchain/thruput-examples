//! The relay compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what headers and proofs cost, and shows
//! that the largest batch fits. Run it with `thruput test -p ferry-relay`, after building
//! `ferry-relay`.

mod common;

use common::*;
use ferry_relay::bitcoin::RawHeader;
use ferry_relay::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

const NOW: u32 = ORIGIN + 30_000_000;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and the gas it took.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, u64) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named(who)).run(|| {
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

struct Fixture {
    env: TestEnvironmentHandle,
    relay: ContractAddress,
}

impl Fixture {
    // A relay on the RV32 artifact, started at `checkpoint`, with storage free.
    fn new(rules: Rules, checkpoint: Checkpoint) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(NOW.into()));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("ferry_relay.rv32a")));
        let (relay, _) = run(&env, "founder", || {
            let relay = deploy_contract(&sha256_static!("relay"), &code);
            RelayClient::new(&relay).initialize(Config {
                rules,
                checkpoint: checkpoint.clone(),
                item_fee: 0,
            });
            relay
        });
        Self { env, relay }
    }

    fn submit(&self, headers: &[RawHeader]) -> (Tip, u64) {
        let relay = self.relay;
        let headers = VecM(headers.to_vec());
        run(&self.env, "relayer", move || {
            RelayClient::new(&relay).submit(headers.clone())
        })
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_headers_cost() {
    // Bitcoin's blocks 1 to 5, on mainnet's rules: about the cost of a header in a batch.
    let mainnet = Fixture::new(mainnet(), genesis());
    let headers: Vec<_> = MAINNET.iter().map(|h| header_from_hex(h)).collect();
    let (tip, five) = mainnet.submit(&headers[1..]);
    assert_eq!(tip.height, 5);
    println!("Bitcoin's blocks 1 to 5: {five} gas");

    // One header, and a full batch that crosses a retarget, on a test chain whose checkpoint is
    // six blocks before the end of a period.
    let chain = Fixture::new(retargeting(), test_checkpoint(2010));
    let checkpoint = test_checkpoint(2010).header;
    let mut headers = extend(&checkpoint, 5, 60, "a");
    let (_, one) = chain.submit(&headers[..1]);
    println!("one header: {one} gas");
    let last = *headers.last().unwrap();
    let crossing = mine(
        &sha256d(&last),
        &filler_root("x", 2016),
        time_of(&last) + 60,
        0x201fffff,
    );
    headers.push(crossing);
    headers.extend(extend(&crossing, MAX_BATCH as usize - 5, 60, "b"));
    let (tip, full) = chain.submit(&headers[1..]);
    assert_eq!(tip.height, 2010 + 1 + MAX_BATCH);
    println!("{MAX_BATCH} headers, across a retarget: {full} gas");

    // A reorganization: a full batch that replaces most of the chain above.
    let fork = headers[10];
    let branch = extend(&fork, MAX_BATCH as usize, 61, "c");
    let (tip, reorg) = chain.submit(&branch);
    assert_eq!(tip.hash, sha256d(branch.last().unwrap()));
    println!(
        "{MAX_BATCH} headers, replacing {}: {reorg} gas",
        headers.len() - 11
    );
    println!("SUBMIT_GAS: {SUBMIT_GAS}");
    assert!(full.max(reorg) * 3 / 2 < SUBMIT_GAS);
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_proof_costs() {
    let f = Fixture::new(regtest(), test_checkpoint(0));
    // A block of 2^15 transactions: as deep a branch as a full block has.
    let leaves = 1 << 15;
    let txids: Vec<_> = (0..leaves as u32)
        .map(|i| sha256d(&i.to_le_bytes()))
        .collect();
    let (root, branches) = merkle_tree(&txids);
    let block = mine(
        &sha256d(&test_checkpoint(0).header),
        &root,
        ORIGIN + 600,
        EASY,
    );
    f.submit(&[block]);
    let (relay, txid) = (f.relay, txids[leaves - 1]);
    let proof = TxProof {
        block: sha256d(&block),
        branch: VecM(branches[leaves - 1].clone()),
        index: leaves as u32 - 1,
    };
    let (depth, gas) = run(&f.env, "prover", move || {
        RelayClient::new(&relay).verify_tx(txid, proof.clone())
    });
    assert_eq!(depth, 1);
    println!("a proof with 15 levels: {gas} gas");
}
