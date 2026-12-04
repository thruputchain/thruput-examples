//! The beacon compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what verifying a proof costs. Run
//! it with `thruput test -p beacon`, after `thruput build -p beacon`.

use beacon::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

const START: u64 = 4_000_000_000;

const ROUNDS: u64 = 8;

fn artifact() -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput/beacon.rv32a")
}

// What a call cost, in gas, and the deepest stack its transaction reached, in bytes.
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
        tx.call(&ContractAddress::named(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    env.advance_block();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

fn at(secs: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(START + secs)
}

// Eight rounds, each finalized with a real proof. The cost of a finalization depends mostly on two
// 128-bit exponentiations modulo RSA-2048, and a little on how far the proof's prime is from where
// its hash lands, so it varies from round to round. Each stays under half of `FINALIZE_GAS`.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn finalizing_costs() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(at(0));
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let code = env.setup_create_contract(&load_rv32_contract(artifact()));
    let schedule = Schedule {
        origin: at(0),
        period: TimeSpan::from_secs(100),
        commit_span: TimeSpan::from_secs(60),
        reveal_span: TimeSpan::from_secs(30),
        delay: 1 << 12,
    };
    let (beacon, _) = run(&env, "founder", || {
        let beacon = deploy_contract(&sha256_static!("beacon"), &code);
        BeaconClient::new(&beacon).initialize(Terms {
            schedule,
            item_fee: 0,
        });
        beacon
    });
    let client = BeaconClient::new(&beacon);
    let contributor = ContractAddress::named("contributor");
    let secret = |round: u64| SHA256Hash::from([round as u8 + 1; 32]);

    for round in 0..ROUNDS {
        let (_, committed) = run(&env, "contributor", || {
            client.commit(
                round,
                commitment(&beacon, round, &contributor, &secret(round)),
            )
        });
        env.advance_block_at(at(100 * round + 60));
        let (_, revealed) = run(&env, "contributor", || client.reveal(round, secret(round)));
        env.advance_block_at(at(100 * round + 90));
        let (seed, _) = run(&env, "prover", || client.seed(round).unwrap());
        let (y, pi) = vdf::prove(&seed, schedule.delay);
        let evaluation = Evaluation {
            y: vdf::to_bytes(&y),
            pi: vdf::to_bytes(&pi),
        };
        let (output, finalized) = run(&env, "prover", || client.finalize(round, evaluation));
        assert_eq!(output, vdf::output(&y));
        println!(
            "round {round}: commit {committed:?}, reveal {revealed:?}, finalize {finalized:?}"
        );
        assert!(finalized.gas < FINALIZE_GAS / 2, "{finalized:?}");
        for cost in [committed, revealed, finalized] {
            assert!(cost.stack < STACK, "{cost:?}");
        }
        env.advance_block_at(at(100 * (round + 1)));
    }
}
