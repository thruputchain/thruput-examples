//! The line compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. These run the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, and measure what the largest calls cost in gas. The
//! token runs as a native mock, so the figures are mostly the line's own. Run them with
//! `thruput test -p trunk`.

mod common;
use common::*;
use std::sync::{Arc, Mutex};

fn trunk_hash(env: &TestEnvironmentHandle) -> ContractHash<TrunkClient> {
    let artifact = load_rv32_contract("../../target/thruput/trunk.rv32a");
    ContractHash::new(env.setup_create_contract(&artifact))
}

// Run `f` as `caller` in a transaction of its own, in the open block, require it to succeed, and
// return the gas it used.
fn gas(t: &Test, caller: ContractAddress, f: impl FnOnce(TrunkClient)) -> u64 {
    let measured = Arc::new(Mutex::new(0));
    let recorder = Arc::clone(&measured);
    let client = t.setup.trunk.client();
    t.env
        .transact(move |tx| {
            tx.call(&caller).run(std::panic::AssertUnwindSafe(move || {
                let before = stats::gas_remaining();
                f(client);
                *recorder.lock().unwrap() = before - stats::gas_remaining();
            }))
        })
        .assert_success();
    *measured.lock().unwrap()
}

#[test]
#[ignore = "run via thruput test -p trunk"]
fn guest_mill_lane() {
    mill_lane(trunk_hash);
}

#[test]
#[ignore = "run via thruput test -p trunk"]
fn guest_street() {
    street(trunk_hash, MAX_SEGMENTS - 1);
}

// The calls at their largest: a full plan of one shared segment and a drop to each of 63 houses,
// whose bids are staggered so that settling drops one house a round, for 63 rounds, until one
// house pays for the shared segment alone.
#[test]
#[ignore = "run via thruput test -p trunk"]
fn guest_costs() {
    const SHARED: u64 = 1_000_000_000;
    // The segment whose house ends up paying for the shared segment alone, and the first of
    // those whose houses are left off.
    const PAYING_SEGMENT: u32 = 1;
    const LEFT_OFF_SEGMENT: u32 = 2;
    let t = Test::new(trunk_hash);
    let houses = named("house", MAX_SEGMENTS - 1);
    t.extend(segment_from(None, SHARED, None)).assert_success();
    // Keep the last measurement: the segment that fills the plan.
    let mut extend = 0;
    for (&house, second) in houses.iter().zip(2..) {
        t.at(second);
        extend = gas(&t, who("builder"), move |c| {
            c.extend(segment_from(Some(0), 0, Some(house)));
        });
    }
    t.fund(&houses, SHARED);

    // With `n` houses connected, each pays `SHARED / n`, rounded up. The house at segment `n` bids
    // a unit less than that, so it is the one dropped when `n` are left.
    // Keep the last measurement: the bid beside every other house's.
    let mut bid = 0;
    for (&house, n) in houses.iter().zip(1..) {
        let amount = if n == 1 {
            SHARED
        } else {
            SHARED.div_ceil(n) - 1
        };
        let segment = u32::try_from(n).unwrap();
        bid = gas(&t, house, move |c| c.bid(segment, amount));
    }
    t.at(1_000);
    let quote = gas(&t, who("viewer"), |c| {
        c.quote(PAYING_SEGMENT);
    });
    let preview = gas(&t, who("viewer"), |c| {
        c.preview();
    });

    t.close();
    let settle = gas(&t, who("settler"), |c| {
        c.settle();
    });
    t.at(BIDDING.as_secs() + 1);
    let outcome = t.outcome().unwrap();
    assert_eq!(outcome.prices.0[to_index(PAYING_SEGMENT)], Some(SHARED));
    assert!(
        outcome.prices.0[to_index(LEFT_OFF_SEGMENT)..]
            .iter()
            .all(Option::is_none)
    );
    let claim_connected = gas(&t, who("claimer"), |c| {
        c.claim(PAYING_SEGMENT);
    });
    let claim_left_off = gas(&t, who("claimer"), |c| {
        c.claim(LEFT_OFF_SEGMENT);
    });

    println!("extend, the {MAX_SEGMENTS}th segment: {extend} gas");
    println!("bid, beside {} others: {bid} gas", MAX_SEGMENTS - 2);
    println!("quote, {MAX_SEGMENTS} segments: {quote} gas");
    let rounds = MAX_SEGMENTS - 1;
    println!("preview, {MAX_SEGMENTS} segments, {rounds} rounds: {preview} gas");
    println!("settle, {MAX_SEGMENTS} segments, {rounds} rounds: {settle} gas");
    println!("claim, connected: {claim_connected} gas");
    println!("claim, left off: {claim_left_off} gas");
    for used in [
        extend,
        bid,
        quote,
        preview,
        settle,
        claim_connected,
        claim_left_off,
    ] {
        assert!(used < 10_000_000, "{used}");
    }
}
