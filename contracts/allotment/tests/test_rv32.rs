//! The largest auction, run as the RV32 artifact under the guest's gas meter and 64 KiB. Build
//! `allotment` and `erc20` first, then run `thruput test -p allotment`.

mod common;

use allotment::solve::{Bid, MAX_LOTS, solve};
use allotment::*;
use common::{Rng, addr, bidder, salt, start};
use erc20::ERC20Client;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

const FUNDS: i128 = 1 << 40;
const RESERVES: [i128; MAX_LOTS as usize] = [500; MAX_LOTS as usize];
const DEPOSIT: i128 = 1 << 30;

// The guest's stack: 30 KiB of its 64, by default.
const MAX_STACK: u32 = 30 * 1024;

const SEALING: TimeSpan = TimeSpan::from_secs(3_600);
const REVEALING: TimeSpan = TimeSpan::from_secs(3_600);

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug, Clone, Copy)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who`, require it to succeed, and return what it returned and what it cost. Leaves
// the block open, so that several calls can share it.
fn run<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    who: &ContractAddress,
    f: impl Fn() -> T,
) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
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
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

// The most costly auction to close: every lot, every seat revealed, and as many winners as there
// are lots, since each winner takes one more solve. Each lot has a bid on it alone that wins it;
// the rest are bundles of two to five lots, which lose.
fn largest_bids() -> Vec<Bid> {
    let mut rng = Rng(0x9e37_79b9);
    (0..MAX_SEATS)
        .map(|seat| {
            if seat < MAX_LOTS {
                Bid {
                    bundle: 1 << seat,
                    value: 10_000 + rng.below(1_000) as i128,
                }
            } else {
                let size = 2 + rng.below(4) as u32;
                let mut bundle = 0u32;
                while bundle.count_ones() < size {
                    bundle |= 1 << rng.below(MAX_LOTS.into());
                }
                Bid {
                    bundle,
                    value: 1_000 + rng.below(9_000) as i128,
                }
            }
        })
        .collect()
}

#[test]
#[ignore = "run via thruput test -p allotment"]
fn guest_the_largest_auction() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("allotment.rv32a")));
    let seller = addr("seller");

    let (currency, _) = run(&env, &seller, || {
        let token = deploy_contract(&sha256_static!("currency"), &token_code);
        ERC20Client::new(&token).initialize(&seller);
        for k in 0..MAX_SEATS {
            ERC20Client::new(&token).mint(&bidder(k), FUNDS);
        }
        token
    });
    env.advance_block();
    let (auction, _) = run(&env, &seller, || {
        let auction = deploy_contract(&sha256_static!("allotment"), &code);
        AllotmentClient::new(&auction).initialize(Terms {
            currency: Address::new(currency),
            reserves: VecM(RESERVES.to_vec()),
            seats: MAX_SEATS,
            fee: 10,
            bond: 100,
            commit_end: start() + SEALING,
            reveal_end: start() + SEALING + REVEALING,
        });
        auction
    });
    env.advance_block();

    let bids = largest_bids();
    let mut seal = Cost { gas: 0, stack: 0 };
    for k in 0..MAX_SEATS {
        let b = bids[k as usize];
        // The seal's own gas, without the allowance and the commitment the bidder computes.
        let (gas, cost) = run(&env, &bidder(k), || {
            ERC20Client::new(&currency).adjust_allowance(&auction, DEPOSIT);
            let sealed = commitment(&auction, k, &bidder(k), &b, &salt(k));
            let before = stats::gas_remaining();
            AllotmentClient::new(&auction).seal(k, sealed, DEPOSIT);
            before - stats::gas_remaining()
        });
        seal = Cost {
            gas: seal.gas.max(gas),
            stack: seal.stack.max(cost.stack),
        };
    }

    env.advance_block_at(start() + SEALING);
    let mut reveal = Cost { gas: 0, stack: 0 };
    for k in 0..MAX_SEATS {
        let b = bids[k as usize];
        let (_, cost) = run(&env, &bidder(k), || {
            AllotmentClient::new(&auction).reveal(k, b, salt(k))
        });
        reveal = Cost {
            gas: reveal.gas.max(cost.gas),
            stack: reveal.stack.max(cost.stack),
        };
    }

    env.advance_block_at(start() + SEALING + REVEALING);
    let (outcome, close) = run(&env, &addr("closer"), || {
        AllotmentClient::new(&auction)
            .with_gas_limit(CLOSE_GAS)
            .close()
    });
    env.advance_block();

    // The guest found what the solver finds natively: every lot sold alone.
    let solution = solve(&bids, &RESERVES);
    assert_eq!(outcome.wins.len(), MAX_LOTS as usize);
    assert_eq!(outcome.welfare, solution.welfare);
    for (win, award) in outcome.wins.iter().zip(&solution.awards) {
        assert_eq!((win.seat, win.price), (award.bid as u32, award.price));
    }

    let mut claim = Cost { gas: 0, stack: 0 };
    for seat in 0..MAX_SEATS {
        let (_, cost) = run(&env, &addr("claimer"), || {
            AllotmentClient::new(&auction).claim(seat)
        });
        claim = Cost {
            gas: claim.gas.max(cost.gas),
            stack: claim.stack.max(cost.stack),
        };
    }
    env.advance_block();
    let (left, _) = run(&env, &addr("viewer"), || {
        ERC20Client::new(&currency).get_balance_of(&auction)
    });
    assert_eq!(left, 0);

    println!("seal (most): {seal:?}");
    println!("reveal (most): {reveal:?}");
    println!("close: {close:?}");
    println!("claim (most): {claim:?}");
    assert!(close.gas * 2 < CLOSE_GAS, "close took {} gas", close.gas);
    for cost in [seal, reveal, close, claim] {
        assert!(cost.stack < MAX_STACK, "{cost:?}");
    }
}
