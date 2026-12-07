//! The largest trade, compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively, with the host's memory. This runs the artifact
//! `thruput build` produced, in the guest's 64 KiB, so a trade that allocated more than fits would
//! fault here. Run it with `thruput test -p barter`, after building `barter` and `erc20`.

use barter::*;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn run<T>(env: &TestEnvironmentHandle, who: &ContractAddress, f: impl Fn() -> T) -> T {
    use std::sync::{Arc, Mutex};
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    env.transact(|tx| {
        tx.call(who).run(|| {
            *Arc::clone(&out).lock().unwrap() = Some((*f)());
        })
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

/// Every seat taken, and every trader ranking as many lots as a ranking holds: the most a trade
/// reads, and the most it holds in memory at once. The guest's allocator never frees, so the
/// traders, their rankings and the algorithm's working arrays (about 55 bytes a trader) have to
/// fit together, beside the 30 KiB stack reserve and what the runtime and the SDK take.
///
/// Each trader ranks the next eight round a ring, so the trade follows one path through every
/// trader before it closes the cycle, and every lot moves: the longest path, and a record written
/// for every trader.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_trade_fits_the_guest_rv32() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/erc20.rv32a"));
    let barter_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/barter.rv32a"));

    let organizer = ContractAddress::named("organizer");
    let n = MAX_TRADERS as usize;
    let traders: Vec<_> = (0..n)
        .map(|i| ContractAddress::named(&format!("trader-{i}")))
        .collect();
    let ranking_end = start() + TimeSpan::from_secs(120);
    let terms = Terms {
        listing_end: start() + TimeSpan::from_secs(60),
        ranking_end,
        trade_by: start() + TimeSpan::from_secs(3_600),
        max_traders: MAX_TRADERS,
        listing_fee: 0,
        bond: 0,
    };

    let (barter, token) = run(&env, &organizer, || {
        let token = deploy_contract(&sha256_static!("goods"), &token_hash);
        ERC20Client::new(&token).initialize(&organizer);
        for trader in &traders {
            ERC20Client::new(&token).mint(trader, 1_000);
        }
        let barter = deploy_contract(&sha256_static!("barter"), &barter_hash);
        BarterClient::new(&barter).initialize(terms);
        (barter, token)
    });
    env.advance_block();
    for trader in &traders {
        run(&env, trader, || {
            ERC20Client::new(&token).adjust_allowance(&barter, 1_000)
        });
    }
    env.advance_block();

    // A queue takes 250 inserts a block, so the crowd lists over several.
    for (i, trader) in traders.iter().enumerate() {
        if i > 0 && i % 200 == 0 {
            env.advance_block();
        }
        run(&env, trader, || {
            BarterClient::new(&barter).list(Lot {
                token: Address::new(token),
                amount: 1 + i as i128,
            })
        });
    }
    env.advance_block();
    for (i, trader) in traders.iter().enumerate() {
        let wants: Wants = (1..=cycles::MAX_WANTS)
            .map(|step| traders[(i + step) % n])
            .collect();
        run(&env, trader, || {
            BarterClient::new(&barter).rank(wants.clone())
        });
    }

    env.advance_block_at(ranking_end);
    let (outcome, gas) = run(&env, &organizer, || {
        let before = stats::gas_remaining();
        let outcome = BarterClient::new(&barter).trade();
        (outcome, before - stats::gas_remaining())
    });
    println!("a trade of {n} traders with full rankings took {gas} gas");
    assert_eq!(
        outcome,
        Outcome {
            traders: MAX_TRADERS,
            moved: MAX_TRADERS,
        }
    );
    env.advance_block();

    // Everyone gets the next trader's lot.
    let lot = run(&env, &organizer, || {
        BarterClient::new(&barter).claim(&traders[0])
    });
    assert_eq!(lot.amount, 2);
}
