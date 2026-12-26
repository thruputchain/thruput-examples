//! A pool run as the RV32 artifact under the guest's gas meter, with the largest forecasts and
//! wagers it takes. Build `brier` and `erc20` first, then run `thruput test -p brier`.

mod common;

use brier::score::{self, MAX_OUTCOMES, Sums};
use brier::*;
use common::{Rng, addr, entry_id, forecast, forecaster, salt, start};
use erc20::ERC20Client;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

const FORECASTERS: u32 = 32;

const COMMITTING: TimeSpan = TimeSpan::from_secs(3_600);
const REVEALING: TimeSpan = TimeSpan::from_secs(3_600);
const RESOLVING: TimeSpan = TimeSpan::from_secs(3_600);

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// Run `f` as `who`, require it to succeed, and return what it returned and the gas it used. Leaves
// the block open, so that several calls can share it.
fn run<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    who: &ContractAddress,
    f: impl Fn() -> T,
) -> (T, u64) {
    let f = AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(who).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *out.lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

#[test]
#[ignore = "run via thruput test -p brier"]
fn guest_a_pool_of_the_largest_forecasts() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("brier.rv32a")));
    let creator = addr("creator");

    // Every question has the most outcomes, and every entry wagers the most it may.
    let mut rng = Rng(0x9e37_79b9);
    let forecasts: Vec<Vec<u32>> = (0..FORECASTERS)
        .map(|_| rng.chances(MAX_OUTCOMES))
        .collect();
    let (currency, _) = run(&env, &creator, || {
        let token = deploy_contract(&sha256_static!("currency"), &token_code);
        ERC20Client::new(&token).initialize(&creator);
        for k in 0..FORECASTERS {
            ERC20Client::new(&token).mint(&forecaster(k), MAX_WAGER);
        }
        token
    });
    env.advance_block();
    let (pool, _) = run(&env, &creator, || {
        let pool = deploy_contract(&sha256_static!("brier"), &code);
        BrierClient::new(&pool).initialize(Terms {
            currency: Address::new(currency),
            question: SHA256Hash::from([1; 32]),
            outcomes: MAX_OUTCOMES,
            resolver: addr("resolver"),
            entries: FORECASTERS,
            min_wager: 1,
            fee: 0,
            commit_end: start() + COMMITTING,
            reveal_end: start() + COMMITTING + REVEALING,
            resolve_end: start() + COMMITTING + REVEALING + RESOLVING,
        });
        pool
    });
    env.advance_block();

    // The least and the most each call cost, over the 32 entries.
    let mut commit_gas = (u64::MAX, 0);
    for k in 0..FORECASTERS {
        // The commit's own gas, without the allowance and the commitment the forecaster computes.
        let (commit_only, _) = run(&env, &forecaster(k), || {
            ERC20Client::new(&currency).adjust_allowance(&pool, MAX_WAGER);
            let sealed = commitment(&pool, &entry_id(k), &forecasts[k as usize], &salt(k));
            let before = stats::gas_remaining();
            BrierClient::new(&pool).commit(0, sealed, MAX_WAGER);
            before - stats::gas_remaining()
        });
        commit_gas = (commit_gas.0.min(commit_only), commit_gas.1.max(commit_only));
    }

    env.advance_block_at(start() + COMMITTING);
    let mut reveal_gas = (u64::MAX, 0);
    for k in 0..FORECASTERS {
        let revealed = forecast(&forecasts[k as usize]);
        let (_, gas) = run(&env, &forecaster(k), || {
            BrierClient::new(&pool).reveal(entry_id(k), revealed.clone(), salt(k))
        });
        reveal_gas = (reveal_gas.0.min(gas), reveal_gas.1.max(gas));
    }

    env.advance_block_at(start() + COMMITTING + REVEALING);
    let outcome = 3;
    run(&env, &addr("resolver"), || {
        BrierClient::new(&pool).resolve(outcome)
    });
    env.advance_block();

    // The guest pays what the scoring module computes natively.
    let (expected, _) = run(&env, &addr("viewer"), || {
        let mut sums = Sums::default();
        for chances in &forecasts {
            sums.add(MAX_WAGER as u128, chances);
        }
        forecasts
            .iter()
            .map(|chances| {
                score::payout(MAX_WAGER as u128, chances, outcome as usize, &sums) as i128
            })
            .collect::<Vec<i128>>()
    });
    let mut claim_gas = (u64::MAX, 0);
    for k in 0..FORECASTERS {
        let (payout, gas) = run(&env, &addr("claimer"), || {
            BrierClient::new(&pool).claim(entry_id(k))
        });
        assert_eq!(payout, expected[k as usize]);
        claim_gas = (claim_gas.0.min(gas), claim_gas.1.max(gas));
    }
    env.advance_block();
    let (left, _) = run(&env, &addr("viewer"), || {
        ERC20Client::new(&currency).get_balance_of(&pool)
    });
    assert!(left < i128::from(FORECASTERS));

    println!("gas: commit {commit_gas:?}, reveal {reveal_gas:?}, claim {claim_gas:?}");
    // The last entry costs what the first did: nothing grows with the pool. What varies, under a
    // hundred gas, is the encoding of the forecasts.
    for (least, most) in [commit_gas, reveal_gas, claim_gas] {
        assert!(most - least < 100, "{least} to {most}");
    }
}
