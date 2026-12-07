//! The heaviest calls, run in the RV32 guest, on the largest grid: building it, opening a period,
//! and a buy that puts power on all 32 lines. The same calls run natively, and the guest must
//! reach exactly the shift factors and line flows the native build does.
//!
//! Run with `thruput test -p microgrid`, which builds the artifact first.

mod common;

use common::*;
use microgrid::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// What each call spent, by name.
type Gas = [(&'static str, u64); 5];

// The two buses a transfer between puts power on the most lines, and how many.
fn widest() -> (u32, u32, usize) {
    let shifts = shift_factors(&largest());
    let mut best = (0, 0, 0);
    for from in 0..16 {
        for to in 0..16 {
            let loaded = flow::transfer(&shifts[from], &shifts[to])
                .iter()
                .filter(|f| **f != 0)
                .count();
            if loaded > best.2 {
                best = (from as u32, to as u32, loaded);
            }
        }
    }
    best
}

// Build the largest grid, with a meter at every bus; build a second one, measuring it; open a
// period; offer; buy across the widest transfer from every other bus's meter; close. Return every
// shift column, every line's state after the buys, and the gas each call spent.
fn heaviest(code: Code) -> (Vec<flow::Column>, Vec<LineState>, Gas) {
    let meters = names("meter", 16);
    let at: Vec<(&str, u32)> = meters
        .iter()
        .enumerate()
        .map(|(bus, m)| (m.as_str(), bus as u32))
        .collect();
    let f = Fixture::with(Storage::Free, code, largest(), &at);
    let (from, to, loaded) = widest();
    assert_eq!(loaded, 32);

    let hash = f.hash;
    let r = f.env.transact(|tx| {
        tx.call(&addr("operator")).run(AssertUnwindSafe(|| {
            let grid = deploy_contract(&sha256_static!("another"), &hash);
            let before = stats::gas_remaining();
            MicrogridClient::new(&grid).initialize(largest());
            before - stats::gas_remaining()
        }))
    });
    r.assert_success();
    let build: u64 = r.assert_return_as();

    let open = f.gas("operator", |c| c.open(NEXT));
    f.next();
    let seller = meters[from as usize].clone();
    let offer = f.gas(&seller, |c| c.offer(NEXT, 1, 1 << 30));
    f.next();
    let seller = addr(&seller);
    let buy = f.gas(&meters[to as usize], move |c| {
        c.buy(NEXT, &seller, 1_000, 1);
    });
    // And a buy from every other bus, so the lines carry a mix.
    for (bus, m) in meters.iter().enumerate() {
        if bus as u32 != from && bus as u32 != to {
            f.buy(m, NEXT, &meters[from as usize], 100 + bus as u64, 1);
        }
    }
    f.next();

    let shifts = (0..16).map(|bus| f.shift(bus)).collect();
    let lines = (0..32).map(|l| f.line(NEXT, l)).collect();

    f.at(HOUR);
    let close = f.gas("stranger", |c| c.close(NEXT));
    (
        shifts,
        lines,
        [
            ("build", build),
            ("open", open),
            ("offer", offer),
            ("buy", buy),
            ("close", close),
        ],
    )
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_computes_the_same_grid_within_its_gas() {
    let (guest_shifts, guest_lines, gas) = heaviest(Code::Rv32);
    let (native_shifts, native_lines, _) = heaviest(Code::Native);
    assert_eq!(guest_shifts, native_shifts);
    assert_eq!(guest_lines, native_lines);

    for (name, spent) in gas {
        println!("{name}: {spent} gas");
    }
    let [build, open, offer, buy, close] = gas.map(|(_, g)| g);
    // Building the largest grid inverts a 15 by 15 matrix, and a buy across it writes all 64
    // rooms. Each bound is about one and a half times what the call spent when it was written.
    assert!(build < 2_000_000, "build: {build}");
    assert!(open < 300_000, "open: {open}");
    assert!(offer < 200_000, "offer: {offer}");
    assert!(buy < 2_600_000, "buy: {buy}");
    assert!(close < 250_000, "close: {close}");
}
