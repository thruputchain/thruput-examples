//! The sky compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what booking costs at the largest plan
//! the contract allows. Run it with `thruput test -p airspace`, after building `airspace` and
//! `erc20`.

mod common;

use airspace::sky::*;
use airspace::*;
use common::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` against the sky as `caller`, require it to succeed, and return what it cost.
fn cost(f: &Fixture, caller: &str, call: impl FnOnce(AirspaceClient)) -> Cost {
    let airspace = f.airspace;
    let result = f.env.transact(|tx| {
        tx.call(&addr(caller)).run(AssertUnwindSafe(|| {
            let before = stats::gas_remaining();
            call(AirspaceClient::new(&airspace));
            before - stats::gas_remaining()
        }))
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    Cost {
        gas: result.assert_return_as(),
        stack,
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_booking_costs() {
    // The largest sky, booked as far ahead as a sky allows, with room for two. Storage is priced,
    // so bookings charge item fees, and clearing pays a bounty: the costs include those calls.
    let mut largest = terms(sky(MAX_SIDE, MAX_SIDE, MAX_LAYERS), 2);
    largest.horizon = MAX_HORIZON;
    let f = Fixture::with(
        Storage::Priced,
        Code::Rv32,
        largest,
        &["alice", "bob", "carol"],
    );
    assert!(f.terms.item_fee > 0);
    let ring = f.terms.horizon + 1;
    let depart = f.now() + 2;

    // The costliest plan: a move into a new cell in every slot, through rooms nobody has used.
    let zigzag = plan((0, 0, 0), depart, &"EN".repeat(MAX_MOVES as usize / 2));
    let held = f.terms.sky.held(&zigzag).unwrap().len();
    assert_eq!(held, MAX_HELD as usize);
    let mut costs = Vec::new();
    let mut measure = |name: &str, cost: Cost| {
        println!("{name}: {cost:?}");
        assert!(cost.stack < STACK, "{name}: {cost:?}");
        costs.push(cost.gas);
    };

    let quote = cost(&f, "viewer", |c| {
        c.quote(zigzag.clone());
    });
    measure("quote the zigzag, new rooms", quote);
    let first = cost(&f, "alice", |c| {
        c.book(zigzag.clone());
    });
    measure("book the zigzag, new rooms", first);
    f.next();

    // Bob's booking takes from the rooms Alice's set up.
    let second = cost(&f, "bob", |c| {
        c.book(zigzag.clone());
    });
    measure("book the zigzag, rooms in use", second);
    f.next();

    let id = f.id("bob", &zigzag);
    let cancel = cost(&f, "bob", |c| c.cancel(id));
    measure("cancel the zigzag", cancel);

    // A plan of one move, for scale.
    let hop = cost(&f, "carol", |c| {
        c.book(plan((10, 10, 0), depart, "E"));
    });
    measure("book one move, new rooms", hop);

    // Once the zigzag has landed, Carol resets every room of it for her own slots, a ring on.
    f.at_slot(zigzag.arrival() + 1);
    let later = plan(
        (0, 0, 0),
        depart + ring,
        &"EN".repeat(MAX_MOVES as usize / 2),
    );
    let reset = cost(&f, "carol", |c| {
        c.book(later.clone());
    });
    measure("book the zigzag, resetting rooms", reset);

    let id = f.id("alice", &zigzag);
    let clear = cost(&f, "viewer", |c| {
        c.clear(id);
    });
    measure("clear a landed flight", clear);

    let costliest = costs.into_iter().max().unwrap();
    println!("costliest: {costliest}, BOOK_GAS: {BOOK_GAS}");
    assert!(costliest * 3 / 2 < BOOK_GAS);
}
