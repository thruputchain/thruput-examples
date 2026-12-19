//! The survey compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what each call costs with the
//! largest panel and the most options. Run it with `thruput test -p hunch`, after
//! `thruput build -p hunch`.

use hunch::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

const START: u64 = 4_000_000_000;

const NATIVE: i128 = 1_000_000_000;

// Panelists who answer. The rest of the panel of 256 stays silent.
const ANSWERING: u32 = 8;

fn artifact() -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput/hunch.rv32a")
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

fn panelist(i: u32) -> String {
    format!("panelist-{i}")
}

// A survey with eight options and a panel of 256, of whom eight answer, each with a different
// answer and a lopsided prediction.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_full_survey_costs() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(at(0));
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let code = env.setup_create_contract(&load_rv32_contract(artifact()));
    let people: Vec<String> = (0..ANSWERING)
        .map(panelist)
        .chain(["creator".to_string(), "founder".to_string()])
        .collect();
    for who in &people {
        env.setup_grant_storage_tokens(&ContractAddress::named(who), NATIVE as i64);
    }

    let (hunch, _) = run(&env, "founder", || {
        let hunch = deploy_contract(&sha256_static!("hunch"), &code);
        HunchClient::new(&hunch).initialize(Prices {
            item: 0,
            per_byte: 0,
        });
        hunch
    });
    for who in &people {
        run(&env, who, || {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&hunch, NATIVE)
        });
    }
    let client = HunchClient::new(&hunch);

    let options: Options = VecM(
        ["A", "B", "C", "D", "E", "F", "G", "H"]
            .iter()
            .map(|o| (*o).try_into().unwrap())
            .collect(),
    );
    let terms = Terms {
        question: "Which will it be?".try_into().unwrap(),
        options,
        bond: 1_000,
        reward: 1_000,
        reveals_from: at(100),
        closes_at: at(200),
    };
    let panel: Panel = VecM(
        (0..MAX_PANEL)
            .map(|i| ContractAddress::named(&panelist(i)))
            .collect(),
    );
    let (id, created) = run(&env, "creator", || {
        client.create(terms.clone(), panel.clone())
    });

    let response = |i: u32| {
        let mut prediction = [1u32; 8];
        prediction[i as usize] = serum::BASIS - 7;
        Response {
            answer: i,
            prediction: VecM(prediction.to_vec()),
        }
    };
    let salt = |i: u32| SHA256Hash::from([i as u8 + 1; 32]);
    let mut costs = vec![("create, 256 panelists", created)];
    for i in 0..ANSWERING {
        let who = ContractAddress::named(&panelist(i));
        let sealed = commitment(&hunch, id, &who, &response(i), &salt(i));
        let (_, cost) = run(&env, &panelist(i), || client.commit(id, sealed));
        costs.push(("commit", cost));
    }
    env.advance_block_at(at(100));
    for i in 0..ANSWERING {
        let (_, cost) = run(&env, &panelist(i), || {
            client.reveal(id, response(i), salt(i))
        });
        costs.push(("reveal", cost));
    }
    env.advance_block_at(at(200));
    let (verdict, cost) = run(&env, "viewer", || client.verdict(id));
    assert_eq!(
        verdict, None,
        "eight answers, each as surprising as the next"
    );
    costs.push(("verdict", cost));
    let mut paid = 0;
    for i in 0..ANSWERING {
        let (payout, cost) = run(&env, &panelist(i), || client.claim(id));
        paid += payout;
        costs.push(("claim", cost));
    }
    assert!(paid <= 8 * 1_000 + 1_000);

    // Creating the largest survey stays under 12M gas, and each of a panelist's calls under
    // 1.5M: none of them grows with the panel.
    for (call, cost) in &costs {
        println!("{call}: {cost:?}");
        let budget = if call.starts_with("create") {
            12_000_000
        } else {
            1_500_000
        };
        assert!(cost.gas < budget, "{call}: {cost:?}");
        assert!(cost.stack < STACK, "{call}: {cost:?}");
    }
}
