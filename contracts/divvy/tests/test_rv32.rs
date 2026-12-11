//! The divvy compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what settling and claiming cost at the
//! sizes the contract allows. Run it with `thruput test -p divvy`, after building `divvy` and
//! `erc20`.

use divvy::market;
use divvy::*;
use std::path::PathBuf;
use std::sync::Mutex;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

const POT: i128 = 1_000_000_000;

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

fn member(i: usize) -> ContractAddress {
    ContractAddress::named(&format!("member-{i}"))
}

fn salt(i: usize) -> SHA256Hash {
    SHA256Hash::from([i as u8; 32])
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
    let out = Mutex::new(None);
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
    env.advance_block();
    let (value, gas) = out.into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    divvy: ContractAddress,
    terms: Terms,
}

impl Fixture {
    // A divvy on the RV32 artifacts, with storage free: `members` members with `shares(i)` shares
    // each, and `tokens` tokens of `POT` each in the pot.
    fn new(members: usize, tokens: usize, shares: impl Fn(usize) -> u32) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("divvy.rv32a")));
        let founder = ContractAddress::named("founder");

        let (divvy, _) = run(&env, &founder, || {
            deploy_contract(&sha256_static!("divvy"), &code)
        });
        let mut addresses = Vec::new();
        for t in 0..tokens {
            let (token, _) = run(&env, &founder, || {
                let nonce = crypto::sha256(&[t as u8]);
                let token = deploy_contract(&nonce, &token_code);
                ERC20Client::new(&token).initialize(&founder);
                ERC20Client::new(&token).mint(&divvy, POT);
                token
            });
            addresses.push(token);
        }

        let terms = Terms {
            members: VecM(
                (0..members)
                    .map(|i| Member {
                        address: member(i),
                        shares: shares(i),
                    })
                    .collect(),
            ),
            tokens: VecM(addresses.iter().map(|t| Address::new(*t)).collect()),
            reports_close: start() + TimeSpan::from_secs(100),
            reveals_close: start() + TimeSpan::from_secs(200),
        };
        run(&env, &founder, || {
            DivvyClient::new(&divvy).initialize(terms.clone())
        });
        Self { env, divvy, terms }
    }

    fn client(&self) -> DivvyClient {
        DivvyClient::new(&self.divvy)
    }

    // Each member commits to `report(i)`, and reveals it once reports close. Returns what the
    // costliest commit and reveal cost, in gas.
    fn report(&self, members: usize, report: impl Fn(usize) -> Vec<u32>) -> (u64, u64) {
        let divvy = self.divvy;
        let mut commit = 0;
        for i in 0..members {
            let values = VecM(report(i));
            let (_, cost) = run(&self.env, &member(i), || {
                let hash = commitment(&divvy, &member(i), &salt(i), &values);
                self.client().commit(hash)
            });
            commit = commit.max(cost.gas);
        }
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(100));
        let mut reveal = 0;
        for i in 0..members {
            let values = VecM(report(i));
            let (_, cost) = run(&self.env, &member(i), || {
                self.client().reveal(values.clone(), salt(i))
            });
            reveal = reveal.max(cost.gas);
        }
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(200));
        (commit, reveal)
    }

    fn settle(&self) -> (Outcome, Cost) {
        run(&self.env, &ContractAddress::named("anyone"), || {
            self.client().settle()
        })
    }

    fn claim(&self, i: usize) -> (Amounts, Cost) {
        run(&self.env, &member(i), || self.client().claim())
    }

    fn fractions(&self, i: usize) -> Vec<u64> {
        let (account, _) = run(&self.env, &member(i), || self.client().account(member(i)));
        account.unwrap().fractions.to_vec()
    }
}

// A dense report: every member values every token, differently.
fn dense(i: usize) -> Vec<u32> {
    (0..MAX_TOKENS)
        .map(|t| 1 + ((i * 7919 + t * 104_729) % 1_000_000) as u32)
        .collect()
}

fn equal(_: usize) -> u32 {
    1
}

fn unequal(i: usize) -> u32 {
    1 + (i as u32 * 37) % 100
}

// The costliest settlement has every member report, and value every token, so that no bid is zero
// and the market runs all its rounds. Settling costs the same whatever the reports' numbers, since
// a 128-bit division has a flat price.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_settling_costs() {
    let mut costliest = 0;
    for (name, shares) in [("equal", equal as fn(usize) -> u32), ("unequal", unequal)] {
        let divvy = Fixture::new(MAX_MEMBERS, MAX_TOKENS, shares);
        divvy.report(MAX_MEMBERS, dense);
        let (outcome, cost) = divvy.settle();
        println!("settle 32 members, 8 tokens, {name} shares: {outcome:?} {cost:?}");
        assert_eq!(outcome.buyers, MAX_MEMBERS as u32);
        assert_eq!(outcome.rounds, market::ROUNDS);
        assert!(cost.stack < STACK, "{cost:?}");
        costliest = costliest.max(cost.gas);
    }

    // Reports that agree: the market stops after two rounds.
    let divvy = Fixture::new(MAX_MEMBERS, MAX_TOKENS, unequal);
    divvy.report(MAX_MEMBERS, |_| dense(0));
    let (outcome, cost) = divvy.settle();
    println!("settle 32 members who agree: {outcome:?} {cost:?}");
    assert_eq!(outcome.rounds, 2);

    println!("costliest settle: {costliest}, SETTLE_GAS: {SETTLE_GAS}");
    assert!(costliest * 3 / 2 < SETTLE_GAS);
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_reporting_and_claiming_cost() {
    let divvy = Fixture::new(MAX_MEMBERS, MAX_TOKENS, equal);
    let (commit, reveal) = divvy.report(MAX_MEMBERS, dense);
    println!("commit: {commit}, reveal 8 values: {reveal}");
    divvy.settle();
    let (paid, cost) = divvy.claim(0);
    println!("claim 8 tokens: {paid:?} {cost:?}");
    assert!(paid.iter().any(|amount| *amount > 0));
    assert!(cost.stack < STACK, "{cost:?}");
    let (paid, cost) = divvy.claim(0);
    println!("claim again, with nothing owed: {cost:?}");
    assert!(paid.iter().all(|amount| *amount == 0));
}

// The guest splits the pot exactly as the native build does: the same 128-bit arithmetic, to the
// unit, through the runtime's division.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_splits_as_the_host_does() {
    let divvy = Fixture::new(MAX_MEMBERS, MAX_TOKENS, unequal);
    divvy.report(MAX_MEMBERS, dense);
    let (outcome, _) = divvy.settle();

    let terms = divvy.terms.clone();
    let (expected, _) = run(&divvy.env, &ContractAddress::named("viewer"), || {
        let mut market = market::Market::new(MAX_TOKENS);
        for (i, member) in terms.members.iter().enumerate() {
            market.add(member.shares, &dense(i).try_into().unwrap());
        }
        let rounds = market.clear();
        let fractions: Vec<Vec<u64>> = (0..MAX_MEMBERS)
            .map(|i| (0..MAX_TOKENS).map(|t| market.fraction(i, t)).collect())
            .collect();
        (rounds, market.worst_envy_ppm(), fractions)
    });
    assert_eq!(outcome.rounds, expected.0);
    assert_eq!(outcome.worst_envy_ppm, expected.1);
    for (i, fractions) in expected.2.iter().enumerate() {
        assert_eq!(&divvy.fractions(i), fractions, "member {i}");
    }
}
