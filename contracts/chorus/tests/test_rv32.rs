//! The chorus compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, with storage priced, so it measures what the calls cost
//! at the largest sizes the chorus allows. Run it with `thruput test -p chorus`.

mod common;

use chorus::ring::Point;
use chorus::*;
use common::*;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` against the chorus as `caller` in a transaction of its own, require it to succeed, and
// return what it returned and what the call cost.
fn measure<T: Send + 'static>(
    f: &Fixture,
    caller: &str,
    call: impl FnOnce(ChorusClient) -> T,
) -> (T, Cost) {
    let chorus = f.chorus;
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    let result = f.env.transact(|tx| {
        tx.call(&addr(caller)).run(AssertUnwindSafe(move || {
            let before = stats::gas_remaining();
            let value = call(ChorusClient::new(&chorus));
            let used = before - stats::gas_remaining();
            *sink.lock().unwrap() = Some((value, used));
        }))
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    f.next();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_enrolling_a_full_roll_costs() {
    let f = Fixture::with(Storage::Priced, Code::Rv32, 0, 1, &[]);
    let keys: Vec<Point> = members(MAX_MEMBERS as usize)
        .iter()
        .map(|m| m.key)
        .collect();
    let (size, cost) = measure(&f, "organizer", move |c| c.enroll(keys));
    println!("enroll {MAX_MEMBERS} keys: {cost:?}");
    assert_eq!(size, MAX_MEMBERS);
    assert!(cost.stack < STACK);
    assert!(cost.gas * 3 / 2 < ENROLL_GAS);
}

// A full roll's approval, and the calls around it. The guest checks every approval the signer in
// `common` makes, at either end of the ring.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_approving_with_a_full_ring_costs() {
    let f = Fixture::with(Storage::Priced, Code::Rv32, MAX_MEMBERS as usize, 2, &[]);
    let proposal = f.proposal(500, 10);
    let (id, cost) = measure(&f, "proposer", move |c| c.propose(proposal));
    println!("propose: {cost:?}");
    assert_eq!(f.motion(id).ring, MAX_MEMBERS);

    // Every approval walks the whole ring, so what it costs says nothing of who signed it.
    let mut costs = Vec::new();
    for index in [0, MAX_MEMBERS as usize - 1] {
        let approval = f.sign(id, index);
        let (tip, cost) = measure(&f, "relayer", move |c| c.approve(id, approval));
        println!("approve, ring of {MAX_MEMBERS}, member {index}: {cost:?}");
        assert_eq!(tip, 10);
        assert!(cost.stack < STACK);
        costs.push(cost.gas);
    }
    assert_eq!(costs[0], costs[1]);
    println!("approval: {}, APPROVE_GAS: {APPROVE_GAS}", costs[0]);
    assert!(costs[0] * 3 / 2 < APPROVE_GAS);

    // A forgery costs what an approval does: the whole ring is walked before it fails to close.
    let mut forgery = f.sign(id, 5);
    forgery.responses[MAX_MEMBERS as usize - 1][0] ^= 1;
    let (gas, _) = measure(&f, "relayer", move |c| {
        let before = stats::gas_remaining();
        let thrown = c.try_approve(id, forgery).unwrap_err();
        assert_eq!(
            thrown.try_as::<ChorusError>(),
            Some(ChorusError::BadSignature)
        );
        before - stats::gas_remaining()
    });
    println!("refused forgery: {gas}");
    assert!(gas * 3 / 2 < APPROVE_GAS);

    let ((), cost) = measure(&f, "anyone", move |c| c.execute(id));
    println!("execute: {cost:?}");
    let (released, cost) = measure(&f, "anyone", move |c| c.release(id));
    println!("release: {cost:?}");
    assert_eq!(released, (i128::from(MAX_MEMBERS) - 2) * 10);
}
