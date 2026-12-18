//! The draw compiled to RV32 and run by the mock executor, as on chain: in the guest's 64 KiB, and
//! under its gas meter. At sixteen members, the most a draw allows, this measures what each call
//! costs. Run it with `thruput test -p secret-santa --show-output`.

// Each test target uses part of the shared harness.
#[allow(dead_code)]
mod common;

use common::*;
use curve25519_dalek::scalar::Scalar;
use secret_santa::{MAX_MEMBERS, Scalars};
use thruput_sdk::{ContractAddress, Named};

// The most members a draw allows, and so the most seats.
const SEATS: usize = MAX_MEMBERS as usize;

fn full_draw() -> Draw {
    let names: Vec<String> = (0..SEATS).map(|i| format!("member {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let draw = Draw::rv32(&names);
    draw.join(&(0..SEATS).collect::<Vec<_>>());
    draw.enter(0);
    draw
}

fn report(call: &str, gas: u64) {
    println!("RV32 {call}: {gas} gas");
}

// A whole draw. Every call but `decode` is a member's own, and costs the same for each member.
#[test]
#[ignore = "run with thruput test"]
fn rv32_a_draw_of_sixteen() {
    let draw = full_draw();
    let first = &draw.members[0];
    let rest: Vec<usize> = (1..SEATS).collect();

    let keys = first.keys(&draw.address(), 1);
    report(
        "post_keys",
        draw.cost(&first.account, |c| c.post_keys(keys)),
    );
    draw.post_keys(&rest);

    let members = draw.view(|c| c.members());
    let post = first.post(&draw.address(), 1, 0, &members);
    report("mix", draw.cost(&first.account, |c| c.mix(post)));
    draw.mix(&rest, |_, post| post);

    let pseudonyms = draw.solve().unwrap();
    let bystander = ContractAddress::named("bystander");
    report("decode", draw.cost(&bystander, |c| c.decode(pseudonyms)));
    draw.env.advance_block();

    report("accept", draw.cost(&first.account, |c| c.accept()));
    draw.accept(&rest);

    let circle = draw.view(|c| c.circle()).to_vec();
    let letters = first.letters(&draw.address(), &circle, "a scarf");
    report(
        "send_letters",
        draw.cost(&first.account, |c| c.send_letters(letters)),
    );
}

// A jammed run, revealed. Checking a member's post recomputes their pads with all fifteen others:
// the costliest call in the contract.
#[test]
#[ignore = "run with thruput test"]
fn rv32_a_reveal_among_sixteen() {
    let draw = full_draw();
    let everyone: Vec<usize> = (0..SEATS).collect();
    draw.post_keys(&everyone);
    draw.mix(&everyone, |i, post| {
        if i != SEATS - 1 {
            return post;
        }
        let mut values = post.to_vec();
        let last = Scalar::from_canonical_bytes(values[SEATS - 1]).unwrap();
        values[SEATS - 1] = (last + Scalar::ONE).to_bytes();
        Scalars::try_from(values).unwrap()
    });
    assert!(draw.spoiled(&(0..SEATS - 1).collect::<Vec<_>>()));

    draw.enter(3);
    let (secret, pseudonym, salt) = draw.members[0].reveal();
    report(
        "reveal",
        draw.cost(&draw.members[0].account, |c| {
            c.reveal(secret, pseudonym, salt)
        }),
    );
}
