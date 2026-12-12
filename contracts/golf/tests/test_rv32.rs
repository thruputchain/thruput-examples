//! The longest entries and the deepest leaderboard walk, compiled to RV32 and run by the mock
//! executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a reveal costs per step and
//! what the walk costs at its worst. Run it with `thruput test -p golf`, after building `golf`
//! and `erc20`.

use golf::bf::{self, MAX_PROGRAM};
use golf::*;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

const HELLO: &[u8] = b"Hello, World!";
const HELLO_72: &[u8] = b"+[-->-[>>+>-----<<]<--<---]>-.>>>+.>>..+++[.>]<<<<.+++.------.<<-.>>>>+.";

fn run<T>(env: &TestEnvironmentHandle, who: &ContractAddress, f: impl Fn() -> T) -> T {
    use std::sync::{Arc, Mutex};
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    env.transact(|tx| {
        tx.call(who).run(|| {
            *Arc::clone(&out).lock().unwrap() = Some((*f)());
        })
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

// What a call took, in gas.
fn gas<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let before = stats::gas_remaining();
    let out = f();
    (out, before - stats::gas_remaining())
}

fn salt(golfer: &ContractAddress) -> SHA256Hash {
    SHA256Hash::new(**golfer)
}

struct Course {
    env: TestEnvironmentHandle,
    golf: ContractAddress,
    sponsor: ContractAddress,
    play_end: TimePoint,
    reveal_end: TimePoint,
}

// A hole on the RV32 artifacts, opened at `start()`, with play lasting `play` and reveals a minute
// after it.
fn open(target: &[u8], max_steps: u32, play: TimeSpan) -> Course {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/erc20.rv32a"));
    let golf_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/golf.rv32a"));

    let sponsor = ContractAddress::named("sponsor");
    let play_end = start() + play;
    let reveal_end = play_end + TimeSpan::from_secs(60);
    let target = Target::from_slice(target).unwrap();
    let golf = run(&env, &sponsor, || {
        let token = deploy_contract(&sha256_static!("prize"), &token_hash);
        ERC20Client::new(&token).initialize(&sponsor);
        ERC20Client::new(&token).mint(&sponsor, 1_000);
        let golf = deploy_contract(&sha256_static!("golf"), &golf_hash);
        ERC20Client::new(&token).adjust_allowance(&golf, 1_000);
        GolfClient::new(&golf).initialize(Terms {
            target: target.clone(),
            max_steps,
            play_end,
            reveal_end,
            prize: Prize {
                token: Address::new(token),
                amount: 1_000,
            },
            green_fee: 0,
        });
        golf
    });
    env.advance_block();
    Course {
        env,
        golf,
        sponsor,
        play_end,
        reveal_end,
    }
}

impl Course {
    fn commit(&self, golfer: &ContractAddress, entry: &[u8]) {
        let golf = self.golf;
        run(&self.env, golfer, || {
            let hash = commitment(&golf, golfer, &salt(golfer), entry);
            GolfClient::new(&golf).commit(hash)
        });
    }

    // Reveal `entry`, and return its card and the gas the reveal took.
    fn reveal(&self, golfer: &ContractAddress, entry: &[u8]) -> (Card, u64) {
        let (golf, entry) = (self.golf, Program::from_slice(entry).unwrap());
        run(&self.env, golfer, || {
            gas(|| GolfClient::new(&golf).reveal(entry.clone(), salt(golfer)))
        })
    }
}

// Burn steps, then print with the shortest "Hello, World!": three nested loops, the outer one run
// `rounds` times, each round counting two cells down from 255. The loops leave every cell they
// use at 0 and the pointer where it started, as the program after them expects.
fn burner(rounds: usize) -> Vec<u8> {
    let mut program = b">".to_vec();
    program.extend(std::iter::repeat_n(b'+', rounds));
    program.extend(b"[>-[>-[-]<-]<-]<");
    program.extend(HELLO_72);
    program
}

// The shortest entry padded out to the longest a hole takes, with moves that cancel.
fn longest_entry() -> Vec<u8> {
    [
        b"<>".repeat((MAX_PROGRAM - HELLO_72.len()) / 2),
        HELLO_72.to_vec(),
    ]
    .concat()
}

// Entries that take a few thousand steps and as many as a hole may allow, and the longest entry
// a hole takes. A reveal costs a fixed amount, mostly the storage it writes and the hash it
// checks, and a fixed amount a step. What it costs to run is paid by the golfer who reveals it.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_longest_runs_fit_the_guest_rv32() {
    let rounds = 127;
    let long = burner(rounds);
    let steps = bf::run(&long, HELLO, MAX_STEPS).unwrap();
    assert!(steps > MAX_STEPS - MAX_STEPS / 100, "{steps}");
    let longest = longest_entry();
    assert_eq!(longest.len(), MAX_PROGRAM);

    let course = open(HELLO, MAX_STEPS, TimeSpan::from_secs(60));
    let entries = [
        ("short", HELLO_72.to_vec()),
        ("longest", longest),
        ("slow", long),
    ];
    for (name, entry) in &entries {
        course.commit(&ContractAddress::named(name), entry);
    }
    course.env.advance_block_at(course.play_end);

    let mut measured = Vec::new();
    for (name, entry) in &entries {
        let (card, gas) = course.reveal(&ContractAddress::named(name), entry);
        println!(
            "{name}: {} bytes, {} steps, {gas} gas",
            card.length, card.steps
        );
        assert!(
            gas <= reveal_gas(card.steps),
            "{gas} > {}",
            reveal_gas(card.steps)
        );
        measured.push((card.steps, gas));
    }
    let (short, slow) = (measured[0], measured[2]);
    assert_eq!(slow.0, steps);
    let per_step = (slow.1 - short.1) as f64 / (slow.0 - short.0) as f64;
    println!("a step costs {per_step:.1} gas");
}

// The deepest walk the leaderboard can take: the only card is the highest score there is, the
// longest entry committed in the last tick of the longest play, so at every level the walk reads
// all 64 counts before it finds the one that is not zero. Settling and claiming each walk it.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_deepest_walk_fits_rv32() {
    let course = open(HELLO, 100_000, TimeSpan::from_secs(MAX_TICKS));
    let golfer = ContractAddress::named("last");
    let longest = longest_entry();

    course
        .env
        .advance_block_at(course.play_end - TimeSpan::from_secs(1));
    course.commit(&golfer, &longest);
    course.env.advance_block_at(course.play_end);
    let (card, _) = course.reveal(&golfer, &longest);
    assert_eq!(card.score(), leaderboard::MAX_SCORE);

    course.env.advance_block_at(course.reveal_end);
    let golf = course.golf;
    let (winner, settle) = run(&course.env, &course.sponsor, || {
        gas(|| GolfClient::new(&golf).settle())
    });
    assert_eq!(winner.map(|w| w.golfers), Some(1));
    course.env.advance_block();
    let (share, claim) = run(&course.env, &golfer, || {
        gas(|| GolfClient::new(&golf).claim(&golfer))
    });
    assert_eq!(share, 1_000);
    println!("the deepest walk: settling took {settle} gas, and claiming {claim}");
    assert!(settle <= WALK_GAS && claim <= WALK_GAS);
}
