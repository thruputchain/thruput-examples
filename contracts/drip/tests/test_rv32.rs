//! The pool compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter: it checks the guest comes out exactly as the native
//! build does, and what each call costs, the longest catch-up included. Run it with
//! `thruput test -p drip`, after building `drip` and `erc20`.

mod common;

use common::{BALANCE, DEPTH, start, trader_name};
use drip::*;
use erc20::ERC20Client;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// An hour between boundaries, so that the longest order runs 64 hours.
const HOURLY: u32 = 3_600;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

// What any one call may cost here: a hundredth of a transaction's default budget.
const MOST_GAS: u64 = 10_000_000;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost. The block ends after it.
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

// Move to a block `seconds` from the start.
fn at(env: &TestEnvironmentHandle, seconds: u64) {
    env.advance_block_at(start() + TimeSpan::from_secs(seconds));
}

// What a run comes to, to compare the guest with the native build.
#[derive(Debug, PartialEq)]
struct Outcome {
    pool: Pool,
    payouts: Vec<Payout>,
    swapped: i128,
    claimed: [i128; 2],
    fees: [i128; 2],
    held: [i128; 2],
}

// The same run on `code`: a provider's deposit, 64 orders ending at each of the next 64
// boundaries, a swap, a redemption, a withdrawal and a cancel along the way, then nobody for a
// year, the call that catches the pool up across all 64 boundaries, and the provider collecting
// its fees. Returns what it came to, and what each call cost.
fn scenario(
    env: &TestEnvironmentHandle,
    code: ContractHash<DripClient>,
    token_code: &SHA256Hash,
) -> (Outcome, Vec<(String, Cost)>) {
    let creator = ContractAddress::named("creator");
    let names: Vec<String> = ["provider", "arb"]
        .iter()
        .map(|name| (*name).to_string())
        .chain((0..MAX_INTERVALS).map(trader_name))
        .collect();
    let traders: Vec<ContractAddress> = names
        .iter()
        .map(|name| ContractAddress::named(name))
        .collect();
    at(env, 0);
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let (tokens, _) = run(env, "creator", || {
        [sha256_static!("token-0"), sha256_static!("token-1")].map(|nonce| {
            let token = deploy_contract(&nonce, token_code);
            ERC20Client::new(&token).initialize(&creator);
            for trader in &traders {
                ERC20Client::new(&token).mint(trader, BALANCE);
            }
            token
        })
    });
    let terms = Terms {
        tokens: tokens.map(Address::new),
        interval: HOURLY,
        fee_bps: 30,
        min_order: 1_000,
    };
    let mut costs = Vec::new();
    let (pool, started) = run(env, "creator", || {
        let pool = code.deploy(&DeployNonce::new(sha256_static!("drip")));
        pool.client().initialize(terms.clone());
        pool.into_address()
    });
    costs.push(("initialize".to_string(), started));
    let client = move || DripClient::new(&pool);
    for name in &names {
        run(env, name, || {
            for token in tokens {
                ERC20Client::new(&token).adjust_allowance(&pool, BALANCE);
            }
        });
    }

    let (_, deposited) = run(env, "provider", || client().deposit([DEPTH; 2], 0));
    costs.push(("deposit, the first".to_string(), deposited));
    // One order ending at each of the next 64 boundaries, half each way.
    for intervals in 1..=MAX_INTERVALS {
        let amount = 1_000_000 * i128::from(intervals);
        let (_, cost) = run(env, &trader_name(intervals - 1), || {
            client().place(1, intervals % 2, amount, intervals)
        });
        costs.push((format!("place, for {intervals} intervals"), cost));
    }
    at(env, 5_000);
    let (swapped, swap) = run(env, "arb", || client().swap(0, 5_000_000, 0));
    costs.push(("swap".to_string(), swap));
    let (batch, redemption) = run(env, "provider", || client().redeem(DEPTH / 4));
    costs.push(("redeem".to_string(), redemption));
    let (_, withdrawal) = run(env, &trader_name(40), || client().withdraw(1));
    costs.push(("withdraw, midway".to_string(), withdrawal));
    let (_, cancel) = run(env, &trader_name(41), || client().cancel(1));
    costs.push(("cancel".to_string(), cancel));
    let (claimed, claim) = run(env, "provider", || client().claim(batch));
    costs.push(("claim".to_string(), claim));

    // A year with nobody: the next call crosses every boundary where an order ends.
    at(env, 365 * 24 * 3_600);
    let last = ContractAddress::named(&trader_name(MAX_INTERVALS - 1));
    let (_, payout_view) = run(env, "viewer", || client().payout(last, 1));
    costs.push((
        "payout view, a year on, across 64 boundaries".to_string(),
        payout_view,
    ));
    let (_, catch_up) = run(env, "poker", || client().poke());
    costs.push((
        "poke, a year on, across 64 boundaries".to_string(),
        catch_up,
    ));
    let mut payouts = Vec::new();
    for intervals in 1..=MAX_INTERVALS {
        // Trader 41 cancelled.
        if intervals == 42 {
            continue;
        }
        let (payout, cost) = run(env, &trader_name(intervals - 1), || client().withdraw(1));
        payouts.push(payout);
        if intervals == MAX_INTERVALS {
            costs.push(("withdraw, ended".to_string(), cost));
        }
    }
    let (fees, collection) = run(env, "provider", || client().collect_fees());
    costs.push(("collect fees".to_string(), collection));
    let (pool_view, _) = run(env, "viewer", || client().pool());
    let (held, _) = run(env, "viewer", || {
        tokens.map(|token| ERC20Client::new(&token).get_balance_of(&pool))
    });
    let outcome = Outcome {
        pool: pool_view,
        payouts,
        swapped,
        claimed,
        fees,
        held,
    };
    (outcome, costs)
}

#[test]
#[ignore = "requires RV32 build: run via `thruput test`"]
fn the_guest_comes_out_as_the_native_build_does() {
    let guest = TestEnvironment::no_cost();
    let token_code = guest.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = guest.setup_create_contract(&load_rv32_contract(artifact("drip.rv32a")));
    let (on_guest, costs) = scenario(&guest, ContractHash::new(code), &token_code);

    let native = TestEnvironment::no_cost();
    let token_code = *erc20::register_mock_contract(&native).as_hash();
    let mock = register_mock_contract(&native);
    let (on_native, _) = scenario(&native, ContractHash::of_mock(&mock), &token_code);

    assert_eq!(on_guest, on_native);
    assert!(
        on_guest
            .payouts
            .iter()
            .all(|payout| payout.ended && payout.proceeds > 0)
    );
    assert_eq!(on_guest.pool.rates, [0, 0]);
    for (call, cost) in &costs {
        println!("{call}: {cost:?}");
        assert!(
            cost.gas < MOST_GAS && cost.stack < STACK,
            "{call}: {cost:?}"
        );
    }
}
