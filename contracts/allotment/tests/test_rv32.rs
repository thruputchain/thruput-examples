//! The costliest auctions, run as the RV32 artifact under the guest's gas meter and 64 KiB. Build
//! `allotment` and `erc20` first, then run `thruput test -p allotment`.

mod common;

use allotment::solve::{Bid, MAX_LOTS, solve};
use allotment::*;
use common::{BOND, FEE, Rng, addr, bidder, salt, start};
use erc20::ERC20Client;
use std::panic::AssertUnwindSafe;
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
#[derive(Debug, Clone, Copy, Default)]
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
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

// Auctions as costly to close as the contract allows: every seat revealed, and every lot won by a
// bid on it alone, so each of the ten winners takes one more solve. The other 118 bids lose.
fn costliest_auctions() -> [Vec<Bid>; 2] {
    let mut rng = Rng(0x9e37_79b9);
    let winners: Vec<Bid> = (0..MAX_LOTS)
        .map(|lot| Bid {
            bundle: 1 << lot,
            value: 10_000 + rng.below(1_000) as i128,
        })
        .collect();
    let losers = MAX_SEATS - MAX_LOTS;
    // Bundles of two to five lots.
    let mixed_losers = (0..losers).map(|_| {
        let size = 2 + rng.below(4) as u32;
        let mut bundle = 0u32;
        while bundle.count_ones() < size {
            bundle |= 1 << rng.below(MAX_LOTS.into());
        }
        Bid {
            bundle,
            value: 1_000 + rng.below(9_000) as i128,
        }
    });
    let mixed = winners.iter().copied().chain(mixed_losers).collect();
    // Lot 0 alone: a bid fits half of all sets of lots, the most any bid can, so the solver weighs
    // it most often.
    let losers_on_lot_0 = (0..losers).map(|_| Bid {
        bundle: 1,
        value: 1_000 + rng.below(9_000) as i128,
    });
    let on_lot_0 = winners.iter().copied().chain(losers_on_lot_0).collect();
    [mixed, on_lot_0]
}

// The most each call costs in an auction of `bids`, one to a seat: a seal, a reveal, the close,
// and a claim.
fn costs(bids: &[Bid]) -> [Cost; 4] {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("allotment.rv32a")));
    let seller = addr("seller");
    let seats = bids.len() as u32;

    let (currency, _) = run(&env, &seller, || {
        let token = deploy_contract(&sha256_static!("currency"), &token_code);
        ERC20Client::new(&token).initialize(&seller);
        for k in 0..seats {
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
            seats,
            fee: FEE,
            bond: BOND,
            commit_end: start() + SEALING,
            reveal_end: start() + SEALING + REVEALING,
        });
        auction
    });
    env.advance_block();

    let record_max = |all: &mut Cost, gas: u64, stack: u32| {
        *all = Cost {
            gas: all.gas.max(gas),
            stack: all.stack.max(stack),
        };
    };
    let mut seal_cost = Cost::default();
    for (k, &b) in (0u32..).zip(bids) {
        // The seal's own gas, without the allowance and the commitment the bidder computes.
        let (seal_gas, whole) = run(&env, &bidder(k), || {
            ERC20Client::new(&currency).adjust_allowance(&auction, DEPOSIT);
            let sealed = commitment(&auction, k, &bidder(k), &b, &salt(k));
            let before = stats::gas_remaining();
            AllotmentClient::new(&auction).seal(k, sealed, DEPOSIT);
            before - stats::gas_remaining()
        });
        record_max(&mut seal_cost, seal_gas, whole.stack);
    }

    env.advance_block_at(start() + SEALING);
    let mut reveal_cost = Cost::default();
    for (k, &b) in (0u32..).zip(bids) {
        let (_, cost) = run(&env, &bidder(k), || {
            AllotmentClient::new(&auction).reveal(k, b, salt(k))
        });
        record_max(&mut reveal_cost, cost.gas, cost.stack);
    }

    env.advance_block_at(start() + SEALING + REVEALING);
    let (outcome, close_cost) = run(&env, &addr("closer"), || {
        AllotmentClient::new(&auction)
            .with_gas_limit(CLOSE_GAS)
            .close()
    });
    env.advance_block();

    // The guest found what the solver finds natively: every lot sold alone.
    let solution = solve(bids, &RESERVES);
    assert_eq!(outcome.wins.len(), MAX_LOTS as usize);
    assert_eq!(outcome.welfare, solution.welfare);
    for (win, award) in outcome.wins.iter().zip(&solution.awards) {
        assert_eq!((win.seat, win.price), (award.bid_index as u32, award.price));
    }

    let mut claim_cost = Cost::default();
    for seat in 0..seats {
        let (_, cost) = run(&env, &addr("claimer"), || {
            AllotmentClient::new(&auction).claim(seat)
        });
        record_max(&mut claim_cost, cost.gas, cost.stack);
    }
    env.advance_block();
    let (left, _) = run(&env, &addr("viewer"), || {
        ERC20Client::new(&currency).get_balance_of(&auction)
    });
    assert_eq!(left, 0);
    [seal_cost, reveal_cost, close_cost, claim_cost]
}

#[test]
#[ignore = "run via thruput test -p allotment"]
fn guest_the_costliest_auctions() {
    for bids in costliest_auctions() {
        let [seal_cost, reveal_cost, close_cost, claim_cost] = costs(&bids);
        println!(
            "seal {seal_cost:?}, reveal {reveal_cost:?}, close {close_cost:?}, claim {claim_cost:?}"
        );
        assert!(
            close_cost.gas * 2 < CLOSE_GAS,
            "close took {} gas",
            close_cost.gas
        );
        for cost in [seal_cost, reveal_cost, close_cost, claim_cost] {
            assert!(cost.stack < MAX_STACK, "{cost:?}");
        }
    }
}
