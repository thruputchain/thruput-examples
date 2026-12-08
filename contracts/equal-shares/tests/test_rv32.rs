//! The round compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what the tally costs at the most the
//! round allows: ten projects, and stake behind every one of the 1,023 ballots. Run it with
//! `thruput test -p equal-shares`, after building `equal-shares` and `erc20`.

use equal_shares::mes::{BALLOTS, MAX_PROJECTS};
use equal_shares::*;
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

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn voter(ballot: usize) -> ContractAddress {
    addr(&format!("voter{ballot}"))
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost.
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
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    round: ContractAddress,
    closes: TimePoint,
}

impl Fixture {
    // A round on the RV32 artifacts, with storage free, ten projects costing `costs`, and a
    // budget of `budget`. A voter for each ballot stakes `stake(ballot)` on it, if that is more
    // than nothing. Ballot 0 approves nothing, and takes no stake.
    fn new(costs: [i128; MAX_PROJECTS], budget: i128, stake: impl Fn(usize) -> i128) -> Self {
        let env = TestEnvironment::no_cost();
        let start = TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000);
        env.advance_block_at(start);
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("equal_shares.rv32a")));

        let (founder, funder) = (addr("founder"), addr("funder"));
        let stakes: Vec<i128> = (0..BALLOTS).map(stake).collect();
        let ((currency, stake_token), _) = run(&env, &founder, || {
            let currency = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&currency).initialize(&founder);
            ERC20Client::new(&currency).mint(&funder, budget);
            let stake_token = deploy_contract(&sha256_static!("stake"), &token_code);
            ERC20Client::new(&stake_token).initialize(&founder);
            (currency, stake_token)
        });
        // In batches: a transaction can only write so much.
        for batch in stakes.chunks(64).enumerate() {
            run(&env, &founder, || {
                let (first, stakes) = batch;
                for (offset, &stake) in stakes.iter().enumerate().filter(|&(_, &s)| s > 0) {
                    let holder = voter(64 * first + offset);
                    ERC20Client::new(&stake_token).mint(&holder, stake);
                }
            });
        }

        let closes = start + TimeSpan::from_secs(86_400);
        let listed: Vec<Project> = costs
            .iter()
            .enumerate()
            .map(|(index, &cost)| Project {
                name: format!("Project {index}").as_str().try_into().unwrap(),
                recipient: addr(&format!("project{index}")),
                cost,
            })
            .collect();
        let listed: Projects = listed.try_into().unwrap();
        let (round, _) = run(&env, &founder, || {
            let round = deploy_contract(&sha256_static!("round"), &code);
            RoundClient::new(&round).initialize(
                Terms {
                    currency: Address::new(currency),
                    stake_token: Address::new(stake_token),
                    closes,
                    item_fee: 0,
                },
                listed.clone(),
            );
            round
        });
        run(&env, &funder, || {
            ERC20Client::new(&currency).adjust_allowance(&round, budget);
            RoundClient::new(&round).fund(budget);
        });
        for (ballot, &stake) in stakes.iter().enumerate().filter(|&(_, &s)| s > 0) {
            run(&env, &voter(ballot), || {
                ERC20Client::new(&stake_token).adjust_allowance(&round, stake);
                RoundClient::new(&round).vote(ballot as u32, stake);
            });
        }
        Self { env, round, closes }
    }

    fn tally(&self) -> (Outcome, Cost) {
        self.env.advance_block_at(self.closes);
        let round = self.round;
        run(&self.env, &addr("teller"), || {
            RoundClient::new(&round).tally()
        })
    }
}

// Tally a round of ten projects costing `costs`, with a budget of `budget` and `stake(ballot)`
// behind each ballot, and check what the tally needs: under the guest's stack, within the budget,
// and within two thirds of `TALLY_GAS`.
fn tally(name: &str, costs: [i128; MAX_PROJECTS], stake: impl Fn(usize) -> i128) -> Outcome {
    let (outcome, cost) = Fixture::new(costs, 100_000, stake).tally();
    println!(
        "tally {name}: bought {} for {} of {}: {cost:?}, TALLY_GAS: {TALLY_GAS}",
        outcome.order.len(),
        outcome.spent,
        outcome.budget
    );
    assert!(cost.stack < STACK, "{name}: {cost:?}");
    assert!(outcome.spent <= outcome.budget);
    assert!(cost.gas * 3 / 2 < TALLY_GAS, "{name}: {cost:?}");
    outcome
}

// The same stake behind every one of the 1,023 ballots, and every project bought.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_tally_with_the_same_stake_on_every_ballot() {
    let outcome = tally("even", [4_000; MAX_PROJECTS], |ballot| {
        (ballot > 0) as i128 * 1_000
    });
    assert_eq!(outcome.order.len(), MAX_PROJECTS);
}

// Varied stakes and costs, so that ballots run out at different times, and each price is found
// deeper among the supporters. Every project is bought.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_tally_with_varied_stakes_and_costs() {
    let costs = [
        9_000, 4_000, 12_000, 7_000, 3_000, 11_000, 6_000, 8_000, 5_000, 10_000,
    ];
    let outcome = tally("uneven", costs, |ballot| {
        (ballot > 0) as i128 * (1 + (ballot as i128 * 7_919) % 1_000)
    });
    assert_eq!(outcome.order.len(), MAX_PROJECTS);
}

// Projects that cost a fifth of the budget each: four are bought, and the method prices every
// remaining project through all its supporters before it finds it out of reach. The costliest.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn a_tally_of_costly_projects() {
    let outcome = tally("scarce", [20_000; MAX_PROJECTS], |ballot| {
        (ballot > 0) as i128 * (1 + (ballot as i128 * 104_729) % 10_000)
    });
    assert_eq!(outcome.order.len(), 4);
}

// What moving a vote costs, and the view that reads every ballot. A client simulates the view,
// rather than sending it in a transaction.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_vote_costs() {
    let round = Fixture::new([4_000; MAX_PROJECTS], 100_000, |ballot| {
        if (1..4).contains(&ballot) { 1_000 } else { 0 }
    });
    let address = round.round;
    let alice = voter(1);
    let (_, moved) = run(&round.env, &alice, || RoundClient::new(&address).vote(2, 0));
    println!("vote, moving a stake: {moved:?}");
    let (approvals, read) = run(&round.env, &alice, || {
        RoundClient::new(&address).approvals()
    });
    println!("approvals, reading every ballot: {read:?}");
    // Ballot 1 had project 0, ballot 2 project 1, and ballot 3 both.
    assert_eq!(Vec::from(approvals)[..2], [1_000, 3_000]);
}
