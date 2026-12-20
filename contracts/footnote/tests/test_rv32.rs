//! The board compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what a rating and a close cost on the
//! largest board the contract allows. Run it with `thruput test -p footnote`, after building
//! `footnote` and `erc20`.

use erc20::ERC20Client;
use footnote::bridging::{self, Helpfulness, MAX_NOTES, Ratings, Status};
use footnote::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

const REWARD: i128 = 1_000;

// The guest's stack: 30 KiB of its 64, by default.
const MAX_STACK: u32 = 30 * 1024;

// The largest board: every member rates every note but their own.
const MEMBERS: u32 = MAX_MEMBERS;
const MAX_NOTES_U32: u32 = MAX_NOTES as u32;

// Writing and rating run for an hour.
const OPEN_FOR: TimeSpan = TimeSpan::from_secs(3_600);

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn member(k: u32) -> ContractAddress {
    addr(&format!("member-{k}"))
}

// Note `n`'s author: the first 64 members write one each.
fn author(n: u32) -> u32 {
    n
}

// What member `k` thinks of note `n`. Members below half are one side, the rest the other. A
// quarter of the notes each side likes, an eighth both like, an eighth neither does, and the
// remaining quarter the sides split on at random. One rating in seven is "somewhat".
fn opinion(k: u32, n: u32) -> Helpfulness {
    use Helpfulness::{Helpful, NotHelpful, SomewhatHelpful};
    if (k * 3 + n * 5).is_multiple_of(7) {
        return SomewhatHelpful;
    }
    let side_a = k < MEMBERS / 2;
    let likes = match n * 8 / MAX_NOTES_U32 {
        0 | 1 => side_a,
        2 | 3 => !side_a,
        4 => true,
        5 => false,
        _ => (k * 31 + n * 17) % 5 < 2,
    };
    if likes { Helpful } else { NotHelpful }
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug, Clone, Copy)]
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
    let f = std::panic::AssertUnwindSafe(f);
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

struct Fixture {
    env: TestEnvironmentHandle,
    footnote: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // The largest board, with every note written, and nothing rated yet.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("footnote.rv32a")));
        let organizer = addr("organizer");
        let funds = REWARD * i128::from(MAX_NOTES_U32);

        let (currency, _) = run(&env, &organizer, || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&organizer);
            ERC20Client::new(&token).mint(&organizer, funds);
            token
        });
        env.advance_block();
        let (footnote, _) = run(&env, &organizer, || {
            let footnote = deploy_contract(&sha256_static!("footnote"), &code);
            ERC20Client::new(&currency).adjust_allowance(&footnote, funds);
            FootnoteClient::new(&footnote).initialize(Terms {
                currency: Address::new(currency),
                reward: REWARD,
                max_notes: MAX_NOTES_U32,
                notes_per_member: 1,
                end: start() + OPEN_FOR,
            });
            for k in 0..MEMBERS {
                FootnoteClient::new(&footnote).add_member(member(k));
            }
            footnote
        });
        env.advance_block();

        let f = Self {
            env,
            footnote,
            currency,
        };
        for n in 0..MAX_NOTES_U32 {
            let note = run(&f.env, &member(author(n)), || {
                f.client().write(
                    "https://example.com".try_into().unwrap(),
                    "A note".try_into().unwrap(),
                )
            })
            .0;
            assert_eq!(note, n);
            f.env.advance_block();
        }
        f
    }

    fn client(&self) -> FootnoteClient {
        FootnoteClient::new(&self.footnote)
    }

    // Every member rates every note but their own, a transaction each, all in one block. Returns
    // the gas of the costliest.
    fn rate_everything(&self) -> u64 {
        let mut costliest = 0;
        for k in 0..MEMBERS {
            let (_, cost) = run(&self.env, &member(k), || {
                for n in (0..MAX_NOTES_U32).filter(|&n| author(n) != k) {
                    self.client().rate(n, opinion(k, n));
                }
            });
            costliest = costliest.max(cost.gas);
        }
        self.env.advance_block();
        costliest
    }

    fn standings(&self) -> (Vec<Score>, Cost) {
        let (scores, cost) = run(&self.env, &addr("viewer"), || self.client().standings());
        (scores.0, cost)
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_rating_and_closing_cost() {
    let f = Fixture::new();
    let (_, reading) = f.standings();
    println!("standings, nothing rated: {reading:?}");

    // One rating.
    let (_, one) = run(&f.env, &member(MAX_NOTES_U32), || {
        f.client().rate(0, Helpfulness::Helpful)
    });
    println!("one rating: {one:?}");
    f.env.advance_block();

    let rating_all = f.rate_everything();
    println!("a member rating 63 notes in one transaction: {rating_all} gas");

    let (live, fitted) = f.standings();
    let ratings: u32 = live.iter().map(|s| s.ratings).sum();
    assert_eq!(ratings, MEMBERS * MAX_NOTES_U32 - MAX_NOTES_U32);
    println!("standings, {ratings} ratings: {fitted:?}");
    assert!(fitted.stack < MAX_STACK);
    let count = |status| live.iter().filter(|s| s.status == status).count();
    println!(
        "{} helpful, {} not helpful, {} need more ratings",
        count(Status::Helpful),
        count(Status::NotHelpful),
        count(Status::NeedsMoreRatings)
    );

    // The close: the standings, a score written for every note, and a payment for each helpful
    // one. The costliest close would pay all 64 notes: the payments here, scaled up.
    f.env.advance_block_at(start() + OPEN_FOR);
    let (closed, closing) = run(&f.env, &addr("closer"), || f.client().close());
    f.env.advance_block();
    assert_eq!(closed.0, live);
    println!("close: {closing:?}");
    assert!(closing.stack < MAX_STACK);
    let helpful = count(Status::Helpful).max(1) as u64;
    let worst =
        closing.gas + (closing.gas - fitted.gas) / helpful * (u64::from(MAX_NOTES_U32) - helpful);
    println!("a close paying every note: about {worst}; CLOSE_GAS: {CLOSE_GAS}");
    assert!(worst < CLOSE_GAS);

    let paid: i128 = (0..MAX_NOTES_U32)
        .map(|n| {
            let payee = member(author(n));
            run(&f.env, &addr("viewer"), || {
                ERC20Client::new(&f.currency).get_balance_of(&payee)
            })
            .0
        })
        .sum();
    assert_eq!(paid, REWARD * count(Status::Helpful) as i128);
}

// The guest's scores are the host's, to the last bit: the fit is integer arithmetic, so the RV32
// build computes exactly what the native one does.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_scores_as_the_host_does() {
    let f = Fixture::new();
    f.rate_everything();
    let (guest, _) = f.standings();

    let mut table = Ratings::new(MAX_NOTES);
    for k in 0..MEMBERS {
        let row = (0..MAX_NOTES_U32)
            .filter(|&n| author(n) != k)
            .fold(0, |row, n| {
                bridging::with_rating(row, n as usize, opinion(k, n))
            });
        table.add_rater(row);
    }
    let fit = table.fit();
    let host: Vec<_> = (0..MAX_NOTES)
        .map(|n| (fit.notes[n].intercept, fit.notes[n].factor, fit.status(n)))
        .collect();
    let guest: Vec<_> = guest
        .iter()
        .map(|s| (s.intercept, s.factor, s.status))
        .collect();
    assert_eq!(guest, host);
}
