//! The jukebox compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. These run the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, and measure what the largest calls cost in gas. The
//! token runs as a native mock, so the figures are mostly the jukebox's own. Run them with
//! `thruput test -p jukebox`.

mod common;
use common::*;
use std::sync::{Arc, Mutex};

fn jukebox_hash(env: &TestEnvironmentHandle) -> ContractHash<JukeboxClient> {
    let artifact = load_rv32_contract("../../target/thruput/jukebox.rv32a");
    ContractHash::new(env.setup_create_contract(&artifact))
}

// Run `f` as `caller` in a transaction of its own, in the open block, require it to succeed, and
// return the gas it used.
fn gas(t: &Test, caller: ContractAddress, f: impl FnOnce(JukeboxClient)) -> u64 {
    let measured = Arc::new(Mutex::new(0));
    let recorder = Arc::clone(&measured);
    let client = t.setup.jukebox.client();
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
#[ignore = "run via thruput test -p jukebox"]
fn guest_click_farm() {
    click_farm(jukebox_hash);
}

#[test]
#[ignore = "run via thruput test -p jukebox"]
fn guest_crowd() {
    crowd(jukebox_hash, 64);
}

// The calls at their largest: a play that adds a ledger's last artist, and a settlement and a
// renewal that pay out a full ledger of `MAX_ARTISTS` artists.
#[test]
#[ignore = "run via thruput test -p jukebox"]
fn guest_costs() {
    let t = Test::new(jukebox_hash);
    let (ana, ben) = (who("ana"), who("ben"));
    let artists = people("artist", MAX_ARTISTS);
    t.fund(&[ana, ben], 2);
    let subscribe = gas(&t, ana, |c| {
        c.subscribe();
    });
    t.subscribe(ben).assert_success();
    let mut play = None;
    for (i, &artist) in artists.iter().enumerate() {
        t.at(0, 10 + i as u64);
        play = Some(gas(&t, ana, move |c| c.play(artist, 1)));
        t.play(ben, artist, 1).assert_success();
    }
    t.at(0, 100);
    let replay = gas(&t, ana, |c| c.play(artists[0], 1));
    t.at(1, 0);
    let settle = gas(&t, who("settler"), move |c| c.settle(ana));
    let renew = gas(&t, ben, |c| {
        c.subscribe();
    });
    t.at(1, 1);
    let withdraw = gas(&t, artists[0], |c| {
        c.withdraw();
    });
    let play = play.unwrap();
    println!("subscribe: {subscribe} gas");
    println!("play, adding the {MAX_ARTISTS}th artist: {play} gas");
    println!("play, of an artist already in a full ledger: {replay} gas");
    println!("settle, {MAX_ARTISTS} artists: {settle} gas");
    println!("renew, settling {MAX_ARTISTS} artists: {renew} gas");
    println!("withdraw: {withdraw} gas");
    // Well under a million: a full ledger is the most any one call pays out.
    for used in [subscribe, play, replay, settle, renew, withdraw] {
        assert!(used < 1_000_000, "{used}");
    }
    assert_eq!(t.held(), i128::from(3 * FEE) - t.balance(artists[0]));
}
