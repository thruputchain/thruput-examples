//! The crossword compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what the costliest placement the
//! contract allows takes. Run it with `thruput test -p crossword`.

mod common;

use common::*;
use crossword::dictionary::MAX_PROOF;
use crossword::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// Run `call` against the crossword as `caller`, require it to succeed, and return the gas it took.
fn cost(f: &Fixture, caller: &str, call: impl FnOnce(CrosswordClient)) -> u64 {
    let crossword = f.crossword;
    let result = f.env.transact(|tx| {
        tx.call(&addr(caller)).run(AssertUnwindSafe(|| {
            let before = stats::gas_remaining();
            call(CrosswordClient::new(&crossword));
            before - stats::gas_remaining()
        }))
    });
    result.assert_success();
    result.assert_return_as()
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_placing_costs() {
    // Two 16-letter words and a short one, in a dictionary as deep as a proof may be: the long
    // words' proofs have `MAX_PROOF` siblings. Storage is priced, so placements pay item fees.
    let words = ["characterization", "internationalism", "hut"];
    let depth = MAX_PROOF as usize - 2;
    let dictionary = Dictionary::new(&words).deepened(depth);
    let f = Fixture::with(
        Storage::Priced,
        Code::Rv32,
        32,
        32,
        dictionary,
        across(4, 10, "characterization"),
        &["alice", "bob"],
    );
    assert!(f.terms.item_fee > 0);
    assert_eq!(
        f.dictionary.proof("internationalism").len(),
        MAX_PROOF as usize
    );

    // The costliest word: 16 letters down from the seed's last "i", so it adds 15 letters, each
    // with a square beside it that nobody has written, and a block below them. The block above
    // goes on a square the seed has written.
    let longest = down(13, 10, "internationalism");
    let proof = f.dictionary.proof("internationalism");
    let mut costs = Vec::new();
    let mut measure = |name: &str, gas: u64| {
        println!("{name}: {gas}");
        costs.push(gas);
    };

    let (word, check) = (longest.clone(), proof.clone());
    measure(
        "quote 16 letters",
        cost(&f, "alice", |c| {
            c.quote(word, check);
        }),
    );
    let quote = f.quote("alice", longest.clone());
    // With the word's entry and alice's first score.
    assert_eq!(quote.items, 15 + 15 + 1 + 2);
    measure(
        "place 16 letters",
        cost(&f, "alice", |c| {
            c.place(longest, proof);
        }),
    );
    f.next();
    assert_eq!(f.score("alice"), 16);

    // For scale: a short word, down from the seed's "h", and a square read.
    let (short, proof) = (down(5, 10, "hut"), f.dictionary.proof("hut"));
    measure(
        "place 3 letters",
        cost(&f, "bob", |c| {
            c.place(short, proof);
        }),
    );
    measure(
        "read a square",
        cost(&f, "bob", |c| {
            c.square(13, 12);
        }),
    );

    let costliest = costs.into_iter().max().unwrap();
    println!("costliest: {costliest}, PLACE_GAS: {PLACE_GAS}");
    assert!(costliest * 3 / 2 < PLACE_GAS);
}
