//! The contest compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what a verdict and a close cost at the
//! largest contest the contract allows. Run it with `thruput test -p versus`, after building
//! `versus` and `erc20`.

use erc20::ERC20Client;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;
use versus::*;

const PRIZE: i128 = 1_000_000;

// The guest's stack: 30 KiB of its 64, by default.
const MAX_STACK: u32 = 30 * 1024;

const ENTRIES: u32 = colley::MAX_ENTRIES as u32;

// Judging runs for an hour.
const JUDGING: TimeSpan = TimeSpan::from_secs(3_600);

// Judges, and the verdicts each gives: enough that a verdict reaches nearly every ordered pair of
// the 64 entries.
const JUDGES: u32 = 128;
const VOTES: u32 = 64;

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

fn judge(k: u32) -> ContractAddress {
    addr(&format!("judge-{k}"))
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

// A verdict that depends on nothing but the matchup: each of the three, a third of the time.
fn verdict(m: &Matchup, k: u32) -> Verdict {
    match (m.first * 7 + m.second * 13 + m.step * 5 + k) % 3 {
        0 => Verdict::First,
        1 => Verdict::Second,
        _ => Verdict::Tie,
    }
}

struct Fixture {
    env: TestEnvironmentHandle,
    versus: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // A contest of the most entries, with `JUDGES` judges, open for judging.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("versus.rv32a")));
        let organizer = addr("organizer");

        let (currency, _) = run(&env, &organizer, || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&organizer);
            ERC20Client::new(&token).mint(&organizer, PRIZE);
            token
        });
        env.advance_block();
        let (versus, _) = run(&env, &organizer, || {
            let versus = deploy_contract(&sha256_static!("versus"), &code);
            ERC20Client::new(&currency).adjust_allowance(&versus, PRIZE);
            VersusClient::new(&versus).initialize(Terms {
                currency: Address::new(currency),
                prize: PRIZE,
                weights: [8, 7, 6, 5, 4, 3, 2, 1],
                votes_per_judge: VOTES,
                end: start() + JUDGING,
            });
            for k in 0..ENTRIES {
                VersusClient::new(&versus).add_entry(addr(&format!("entry-{k}")));
            }
            for k in 0..JUDGES {
                VersusClient::new(&versus).add_judge(judge(k));
            }
            VersusClient::new(&versus).seal(SHA256Hash::from([5; 32]));
            versus
        });
        env.advance_block();
        Self {
            env,
            versus,
            currency,
        }
    }

    fn client(&self) -> VersusClient {
        VersusClient::new(&self.versus)
    }

    // Every judge gives their next verdict, all in one block, as `decide` says. Returns the gas
    // of the costliest.
    fn round(&self, decide: impl Fn(&Matchup, u32) -> Verdict) -> u64 {
        let mut costliest = 0;
        for k in 0..JUDGES {
            let judge = judge(k);
            let m = run(&self.env, &judge, || self.client().next_matchup(judge))
                .0
                .unwrap();
            let verdict = decide(&m, k);
            let (_, cost) = run(&self.env, &judge, || self.client().vote(m, verdict));
            costliest = costliest.max(cost.gas);
        }
        self.env.advance_block();
        costliest
    }

    fn standings(&self) -> (Standings, Cost) {
        run(&self.env, &addr("viewer"), || self.client().standings())
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_judging_and_closing_cost() {
    let f = Fixture::new();
    let (empty, reading) = f.standings();
    assert_eq!(empty.steps, 0);
    println!("standings with no verdicts: {reading:?}");

    // Half the verdicts ties, so that the half-points on every pair are even, and every rating
    // stays 1/2: the solver takes no steps. What the standings cost then is reading the table.
    let mut voting = 0;
    for _ in 0..VOTES / 2 {
        voting = voting.max(f.round(|_, _| Verdict::Tie));
    }
    let (even, read) = f.standings();
    assert_eq!(even.steps, 0);
    println!("standings, {} verdicts, all ties: {read:?}", even.verdicts);

    // The other half, mixed. Now the solver has work to do.
    for _ in 0..VOTES / 2 {
        voting = voting.max(f.round(verdict));
    }
    println!("costliest verdict: {voting} gas");

    let (live, solved) = f.standings();
    assert_eq!(live.verdicts, JUDGES * VOTES);
    assert!(live.steps > 0);
    let per_step = (solved.gas - read.gas) / u64::from(live.steps);
    println!(
        "standings, {} verdicts, {} steps: {solved:?}; about {per_step} gas a step",
        live.verdicts, live.steps
    );
    assert!(solved.stack < MAX_STACK);

    // The close: the standings, and a payment for each place.
    f.env.advance_block_at(start() + JUDGING);
    let (closed, closing) = run(&f.env, &addr("closer"), || f.client().close());
    f.env.advance_block();
    assert_eq!(closed, live);
    println!("close: {closing:?}");
    assert!(closing.stack < MAX_STACK);

    // The most a close can cost: reading a table with every cell set, and the solver's every
    // step, with a payment to every entry if all 64 tie. This close paid `MAX_PLACES` entries, so
    // paying all 64 costs `ENTRIES / MAX_PLACES` times as much.
    let payments = closing.gas - solved.gas;
    let all_paid = u64::from(ENTRIES) / MAX_PLACES as u64 * payments;
    let worst = read.gas + u64::from(colley::MAX_STEPS) * per_step + all_paid;
    println!(
        "a close at the solver's {} steps: about {worst}; CLOSE_GAS: {CLOSE_GAS}",
        colley::MAX_STEPS
    );
    assert!(worst < CLOSE_GAS);
    assert!(closing.gas * 2 < CLOSE_GAS);

    let paid: i128 = (0..ENTRIES)
        .map(|k| {
            let entry = addr(&format!("entry-{k}"));
            run(&f.env, &addr("viewer"), || {
                ERC20Client::new(&f.currency).get_balance_of(&entry)
            })
            .0
        })
        .sum();
    assert!(paid <= PRIZE && paid > PRIZE - 100);
}

// The guest's ratings are the host's, to the last bit: the solver is integer arithmetic, so the
// RV32 build computes exactly what the native one does.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_rates_as_the_host_does() {
    let f = Fixture::new();
    for _ in 0..4 {
        f.round(verdict);
    }
    let (guest, _) = f.standings();

    let mut table = colley::Table::new(ENTRIES as usize);
    for i in 0..ENTRIES {
        for j in 0..ENTRIES {
            if i != j {
                let (points, _) = run(&f.env, &addr("viewer"), || f.client().points(i, j));
                if points > 0 {
                    table.add(i as usize, j as usize, points);
                }
            }
        }
    }
    let table = Arc::new(Mutex::new(Some(table)));
    let (host, _) = run(&f.env, &addr("viewer"), || {
        table.lock().unwrap().take().unwrap().ratings().values
    });
    assert_eq!(guest.ratings, host);
}
