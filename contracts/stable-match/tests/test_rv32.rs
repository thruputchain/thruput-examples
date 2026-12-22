//! The compiled RV32 contract on the mock executor, under the guest's memory and gas meter.
//! Run with `thruput test -p stable-match`.

mod common;

use common::*;
use stable_match::*;
use std::path::PathBuf;
use thruput_sdk::*;

fn new_match() -> Fixture {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    let artifact = workspace.join(target).join("thruput/stable_match.rv32a");
    let env = TestEnvironment::no_cost();
    let code = env.setup_create_contract(&load_rv32_contract(artifact));
    Fixture::new(env, ContractHash::new(code), None)
}

// Run `call` as `who`, require it to commit, and return the gas it used.
fn gas<T: WriteXDR>(
    f: &Fixture,
    who: &ContractAddress,
    call: impl FnOnce(StableMatchClient) -> T,
) -> u64 {
    f.call(who, |c| {
        let before = stats::gas_remaining();
        call(c);
        before - stats::gas_remaining()
    })
}

#[test]
#[ignore = "run via thruput test -p stable-match"]
fn guest_matches_the_reference() {
    for seed in 0..2 {
        let instance = Instance::random(seed, 12, 4);
        let f = new_match();
        f.enter(&instance);
        f.settle(&instance, Cranking::Random(seed));
        assert_eq!(f.placed(&instance), instance.deferred_acceptance());
    }
}

// The costliest calls: the longest lists opened, and a crank that reads a full batch in which
// every letter displaces someone, who applies on to another program.
#[test]
#[ignore = "run via thruput test -p stable-match"]
fn guest_costs() {
    let f = new_match();
    // 40 applicants want program 0, then program 1. Program 0 offers the most positions it can,
    // and ranks later applicants higher, so that once it is full each letter displaces someone.
    let applicants = 40;
    let mut instance = Instance {
        positions: vec![MAX_POSITIONS, 1],
        choices: vec![vec![0, 1]; applicants],
        rankings: vec![
            Some((0..applicants).rev().collect()),
            Some((0..applicants).collect()),
        ],
    };
    // Program 1 ranks the most it can, and one more applicant chooses the most programs, of which
    // all but programs 0 and 1 rank nobody.
    let programs = MAX_CHOICES as usize;
    instance.positions.resize(programs, 1);
    instance.rankings[1] = Some((0..MAX_RANKED as usize).collect());
    instance.rankings.resize(programs, Some(vec![]));
    instance.choices.push((0..programs).rev().collect());

    f.admit(&instance);
    f.seal(&instance);
    f.env.advance_block_at(sealing_ends());

    let longest_ranking = {
        let who = program(1);
        let ranking = VecM(addresses(instance.rankings[1].as_ref().unwrap(), applicant));
        gas(&f, &who, |c| c.open_ranking(ranking, salt(&who)))
    };
    let longest_choices = {
        let who = applicant(applicants);
        let choices = VecM(addresses(&instance.choices[applicants], program));
        gas(&f, &who, |c| c.open_choices(choices, salt(&who)))
    };
    f.env.advance_block();
    instance.rankings[1] = None;
    instance.choices.pop();
    f.open(&instance);
    f.env.advance_block_at(opening_ends());

    // The first crank fills program 0's positions and displaces with the rest of its batch; the
    // second displaces with a whole batch.
    let cranker = ContractAddress::named("cranker");
    let filling = gas(&f, &cranker, |c| c.crank(program(0)));
    f.env.advance_block();
    let displacing = gas(&f, &cranker, |c| c.crank(program(0)));
    f.env.advance_block();
    // No letter has reached program 5.
    let without_mail = program(5);
    let empty = gas(&f, &cranker, |c| c.crank(without_mail));

    println!("open_ranking, {MAX_RANKED} applicants: {longest_ranking}");
    println!("open_choices, {MAX_CHOICES} programs: {longest_choices}");
    let rest = CRANK_BATCH - MAX_POSITIONS;
    println!("crank, a batch that fills {MAX_POSITIONS} seats and displaces {rest}: {filling}");
    println!("crank, a batch in which all {CRANK_BATCH} displace: {displacing}");
    println!("crank, an empty mailbox: {empty}");

    // A crank reads one batch at most, so this is the most any crank costs, however large the
    // match. The bounds are about 1.5 times what was measured.
    assert!(displacing < 3_750_000, "{displacing}");
    assert!(filling < displacing);
    assert!(longest_ranking < 400_000, "{longest_ranking}");
    assert!(longest_choices < 1_000_000, "{longest_choices}");
}
