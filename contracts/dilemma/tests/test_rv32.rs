//! The tournament compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what settling costs at the sizes the
//! terms allow. Run it with `thruput test -p dilemma`, after building `dilemma` and `erc20`.

mod common;

use common::*;
use dilemma::game::{self, MAX_GENERATIONS, MAX_ROUNDS, MAX_SEATS, Machine};
use dilemma::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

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

fn salt(n: usize) -> SHA256Hash {
    SHA256Hash::from([n as u8; 32])
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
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

// What a tournament on the RV32 artifacts came to, and what its calls cost.
struct Played {
    outcome: Outcome,
    // In entry order.
    standings: Vec<Standing>,
    machines: Vec<Machine>,
    // The costliest entry and reveal.
    enter: Cost,
    seal: Cost,
    reveal: Cost,
    settle: Cost,
}

fn costliest(costs: impl IntoIterator<Item = Cost>) -> Cost {
    costs.into_iter().max_by_key(|cost| cost.gas).unwrap()
}

// A tournament on the RV32 artifacts, with storage free, played out with `field`, one entrant
// each, on `rounds`, `noise` and `generations`.
fn tournament(field: &[Machine], rounds: u32, noise: u32, generations: u32) -> Played {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("dilemma.rv32a")));
    let organizer = ContractAddress::named("organizer");
    let names: Vec<String> = (0..field.len()).map(|i| format!("entrant-{i}")).collect();
    let entrants: Vec<ContractAddress> = names.iter().map(|n| ContractAddress::named(n)).collect();

    let holders = entrants.clone();
    let (currency, _) = run(&env, "organizer", move || {
        let token = deploy_contract(&sha256_static!("currency"), &token_code);
        ERC20Client::new(&token).initialize(&organizer);
        for holder in &holders {
            ERC20Client::new(&token).mint(holder, 1_000);
        }
        token
    });
    let terms = Terms {
        currency: Address::new(currency),
        entry_fee: 100,
        item_fee: 0,
        organizer,
        seats: MAX_SEATS as u32,
        rounds,
        noise,
        generations,
        entries_close: start() + TimeSpan::from_secs(1_000),
        reveals_close: start() + TimeSpan::from_secs(2_000),
    };
    let (dilemma, _) = run(&env, "organizer", move || {
        let dilemma = deploy_contract(&sha256_static!("dilemma"), &code);
        DilemmaClient::new(&dilemma).initialize(terms);
        dilemma
    });
    env.advance_block();

    let mut entries = vec![];
    for (i, name) in names.iter().enumerate() {
        let (machine, entrant) = (field[i], entrants[i]);
        run(&env, name, move || {
            ERC20Client::new(&currency).adjust_allowance(&dilemma, 100)
        });
        // A transaction reads the state as its block began: the allowance, from the next.
        env.advance_block();
        let hash = run(&env, "client", move || {
            commitment(&dilemma, &entrant, &machine, &salt(i))
        })
        .0;
        entries.push(run(&env, name, move || DilemmaClient::new(&dilemma).enter(hash)).1);
        env.advance_block();
    }
    env.advance_block_at(terms.entries_close);
    let (sealed, seal) = run(&env, "organizer", move || {
        DilemmaClient::new(&dilemma).seal()
    });
    assert_eq!(sealed as usize, field.len());
    env.advance_block();

    // The machines in entry order, which is the queue's.
    let (order, _) = run(&env, "viewer", move || {
        let client = DilemmaClient::new(&dilemma);
        (0..sealed)
            .map(|k| client.entry(k).unwrap().entrant)
            .collect::<Vec<_>>()
    });
    let position = |entrant: &ContractAddress| entrants.iter().position(|e| e == entrant).unwrap();
    let mut reveals = vec![];
    for (index, entrant) in order.iter().enumerate() {
        let i = position(entrant);
        let machine = field[i];
        reveals.push(
            run(&env, &names[i], move || {
                DilemmaClient::new(&dilemma).reveal(index as u32, machine, salt(i))
            })
            .1,
        );
    }
    env.advance_block_at(terms.reveals_close);
    let (outcome, settle) = run(&env, "settler", move || {
        DilemmaClient::new(&dilemma).settle()
    });
    env.advance_block();
    let (standings, _) = run(&env, "viewer", move || {
        let client = DilemmaClient::new(&dilemma);
        (0..sealed)
            .map(|k| client.standing(k).unwrap())
            .collect::<Vec<_>>()
    });
    Played {
        outcome,
        standings,
        machines: order
            .iter()
            .map(|entrant| field[position(entrant)])
            .collect(),
        enter: costliest(entries),
        seal,
        reveal: costliest(reveals),
        settle,
    }
}

// Sixty-four entries of one machine, Always Cooperate. With noise each match comes out a little
// differently, so all sixty-four survive and their populations drift apart slowly: the ecology
// runs every generation it may.
fn crowd() -> Vec<Machine> {
    vec![always_cooperate(); MAX_SEATS]
}

fn classic_machines() -> Vec<Machine> {
    classics().iter().map(|&(_, machine)| machine).collect()
}

// The guest's results are the host's: the round robin and the ecology, run here natively on the
// seed the guest drew, give the standings the guest wrote.
fn assert_the_host_agrees(played: &Played, rounds: u32, noise: u32, generations: u32) {
    let first_eight = u64::from_be_bytes(played.outcome.seed[..8].try_into().unwrap());
    let n = played.machines.len();
    let results = game::tournament(&played.machines, rounds, noise, first_eight, generations);
    let parts = game::split(played.outcome.pool, &results.shares[..n]);
    for (k, standing) in played.standings.iter().enumerate() {
        assert_eq!(standing.score, results.totals[k]);
        assert_eq!(standing.share, results.shares[k]);
        assert_eq!(standing.paid, parts[k]);
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_tournament_costs() {
    let mut most = 0;
    for (name, field, rounds, noise, generations) in [
        (
            "8 classics, 200 rounds, no noise",
            classic_machines(),
            200,
            0,
            MAX_GENERATIONS,
        ),
        (
            "64 entries, 200 rounds, noise, no ecology",
            crowd(),
            200,
            100,
            0,
        ),
        (
            "64 entries, 200 rounds, noise",
            crowd(),
            200,
            100,
            MAX_GENERATIONS,
        ),
        (
            "64 entries, the most of everything",
            crowd(),
            MAX_ROUNDS,
            100,
            MAX_GENERATIONS,
        ),
    ] {
        let played = tournament(&field, rounds, noise, generations);
        println!(
            "{name}: settle {:?}; enter {:?}, seal {:?}, reveal {:?}",
            played.settle, played.enter, played.seal, played.reveal
        );
        assert_the_host_agrees(&played, rounds, noise, generations);
        for cost in [&played.enter, &played.seal, &played.reveal, &played.settle] {
            assert!(cost.stack < STACK, "{name}: {cost:?}");
        }
        most = most.max(played.settle.gas);
    }
    println!("costliest settlement: {most}, SETTLE_GAS: {SETTLE_GAS}");
    assert!(most * 3 / 2 < SETTLE_GAS);
    // Within what a transaction may use: `max_tx_gas`, 1,000,000,000 by default.
    const { assert!(SETTLE_GAS <= 1_000_000_000) };
}

// The costliest settlement ran every generation: the crowd's ecology was still changing at the
// last.
#[test]
fn the_crowds_ecology_runs_every_generation() {
    let crowd = crowd();
    for seed in [0, 1, 2] {
        let mut scores = [[0; MAX_SEATS]; MAX_SEATS];
        game::round_robin(&crowd, MAX_ROUNDS, 100, seed, &mut scores);
        assert_ne!(
            game::evolve(&scores, MAX_SEATS, MAX_GENERATIONS - 1),
            game::evolve(&scores, MAX_SEATS, MAX_GENERATIONS)
        );
    }
}
