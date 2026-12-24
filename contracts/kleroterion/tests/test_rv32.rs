//! The court compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what each step of a dispute costs, and
//! checks proofs from the off-chain prover in the guest. Run it with `thruput test -p kleroterion`,
//! after building `kleroterion` and `erc20`.

mod common;

use common::*;
use kleroterion::vrf::BASEPOINT;
use kleroterion::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

const PRICE: i128 = 10_000;
const PHASE: TimeSpan = TimeSpan::from_hours(1);
const JURORS: usize = 30;
// Half the pool, so that a round nearly always draws the quorum whatever the court's address.
const PANEL: u32 = 15;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug, Clone, Copy)]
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
        tx.call(&addr(who)).run(|| {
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
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    court: ContractAddress,
    // What starting the court, and the costliest join, cost.
    started: Cost,
    joined: Cost,
}

impl Fixture {
    // A court on the RV32 artifacts, with storage free, and `JURORS` jurors in its pool.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("kleroterion.rv32a")));
        let people: Vec<String> = ["buyer", "seller"]
            .into_iter()
            .map(String::from)
            .chain((0..JURORS).map(|i| format!("juror-{i}")))
            .collect();
        let minter = addr("minter");
        let holders: Vec<ContractAddress> = people.iter().map(|name| addr(name)).collect();
        let (currency, _) = run(&env, "minter", || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&minter);
            for holder in &holders {
                ERC20Client::new(&token).mint(holder, 100 * PRICE);
            }
            token
        });
        let (court, _) = run(&env, "founder", || {
            deploy_contract(&sha256_static!("court"), &code)
        });
        let ((), started) = run(&env, "founder", || {
            KleroterionClient::new(&court).initialize(Terms {
                currency: Address::new(currency),
                bond: 1_000,
                stake: 100,
                fee: 700,
                panel: PANEL,
                quorum: 4,
                phase: PHASE,
                item_fee: 0,
            })
        });
        for name in &people {
            run(&env, name, || {
                ERC20Client::new(&currency).adjust_allowance(&court, 100 * PRICE)
            });
        }
        let mut joined = Cost { gas: 0, stack: 0 };
        for i in 0..JURORS {
            let name = format!("juror-{i}");
            let secret = Secret::new(&name);
            let proof = secret.prove(&addr(&name), &BASEPOINT);
            let ((), cost) = run(&env, &name, || {
                KleroterionClient::new(&court).join(secret.key, proof)
            });
            assert!(cost.stack < STACK, "join: {cost:?}");
            if cost.gas > joined.gas {
                joined = cost;
            }
        }
        Self {
            env,
            court,
            started,
            joined,
        }
    }

    fn client(&self) -> KleroterionClient {
        KleroterionClient::new(&self.court)
    }

    fn skip(&self, span: TimeSpan) {
        let (now, _) = run(&self.env, "viewer", get_block_timepoint);
        self.env.advance_block_at(now + span);
    }

    // Open a deal with `salt`, have the seller dispute it and the buyer answer, and both reveal
    // their shares. Returns the deal, and what opening, disputing, answering and the buyer's
    // reveal cost.
    fn dispute(&self, salt: &str) -> (DealId, [Cost; 4]) {
        let court = self.court;
        let (id, open) = run(&self.env, "buyer", || {
            self.client().open(
                addr("seller"),
                PRICE,
                salt_from("agreement"),
                salt_from(salt),
            )
        });
        let commitment = |party| {
            run(&self.env, "viewer", move || {
                seed_commitment(&court, &id, party, &seed_salt(party))
            })
            .0
        };
        let seller = commitment(Party::Seller);
        let buyer = commitment(Party::Buyer);
        let ((), disputed) = run(&self.env, "seller", || {
            self.client().open_dispute(id, seller)
        });
        let ((), answered) = run(&self.env, "buyer", || self.client().answer(id, buyer));
        let ((), revealed) = run(&self.env, "buyer", || {
            self.client().reveal_seed(id, seed_salt(Party::Buyer))
        });
        run(&self.env, "seller", || {
            self.client().reveal_seed(id, seed_salt(Party::Seller))
        });
        (id, [open, disputed, answered, revealed])
    }

    // Draw deal `id`'s next round, and return it, the tries its base took to hash, and its cost.
    fn draw(&self, id: DealId) -> (u32, u32, Cost) {
        let (round, cost) = run(&self.env, "drawer", || self.client().draw(id));
        let court = self.court;
        let seed = run(&self.env, "viewer", move || {
            round_seed(
                &court,
                &id,
                &seed_salt(Party::Buyer),
                &seed_salt(Party::Seller),
                round,
            )
        })
        .0;
        assert!(cost.stack < STACK, "draw: {cost:?}");
        (round, hash_to_point_off_chain(&seed).1, cost)
    }

    fn round(&self, id: DealId, round: u32) -> Round {
        run(&self.env, "viewer", || self.client().round(id, round))
            .0
            .unwrap()
    }
}

#[test]
#[ignore = "requires RV32 build: run via `thruput test`"]
fn what_a_dispute_costs() {
    let f = Fixture::new();
    println!("start: {:?}", f.started);
    println!("join, the costliest of {JURORS}: {:?}", f.joined);

    let (id, [open, disputed, answered, revealed]) = f.dispute("deal");
    println!("open a deal: {open:?}");
    println!("dispute it: {disputed:?}");
    println!("answer: {answered:?}");
    println!("reveal a share of the seed: {revealed:?}");
    let (round, tries, drawn) = f.draw(id);
    println!("draw, hashing the base in {tries} tries: {drawn:?}");

    // Each drawn juror votes for the seller, with a proof from the off-chain prover that the guest
    // checks.
    let drawn_round = f.round(id, round);
    let court = f.court;
    let jury: Vec<String> = (0..JURORS)
        .map(|i| format!("juror-{i}"))
        .filter(|name| Secret::new(name).is_drawn(&drawn_round.base, drawn_round.threshold))
        .collect();
    assert!(jury.len() >= 4, "{} drawn", jury.len());
    let mut costliest = Cost { gas: 0, stack: 0 };
    for name in &jury {
        let secret = Secret::new(name);
        let proof = secret.prove(&addr(name), &drawn_round.base);
        let salt = ballot_salt(name, round);
        let key = secret.key;
        let ((), cost) = run(&f.env, name, || {
            let commitment = ballot_commitment(&court, &id, round, &key, Party::Seller, &salt);
            f.client().vote(id, key, proof, commitment)
        });
        assert!(cost.stack < STACK, "vote: {cost:?}");
        if cost.gas > costliest.gas {
            costliest = cost;
        }
    }
    println!("vote, the costliest of {}: {costliest:?}", jury.len());
    assert!(costliest.gas * 3 / 2 < VOTE_GAS);
    let voted = costliest.gas;

    f.skip(PHASE);
    let mut costliest = Cost { gas: 0, stack: 0 };
    for name in &jury {
        let key = Secret::new(name).key;
        let ((), cost) = run(&f.env, "viewer", || {
            f.client()
                .reveal(id, key, Party::Seller, ballot_salt(name, round))
        });
        if cost.gas > costliest.gas {
            costliest = cost;
        }
    }
    println!("reveal a vote, the costliest: {costliest:?}");

    f.skip(PHASE);
    let (verdict, settled) = run(&f.env, "viewer", || f.client().settle(id));
    assert_eq!(verdict.winner, Some(Party::Seller));
    println!("settle by a jury: {settled:?}");
    let key = Secret::new(&jury[0]).key;
    let (_, collected) = run(&f.env, "viewer", || f.client().collect(id, key));
    println!("collect a share: {collected:?}");
    println!("vote: {voted}, VOTE_GAS: {VOTE_GAS}");
}

// Drawing hashes the round's base, one try at a time, until a try is a point; each try is a host
// call. Most draws take a few. This draws thirty rounds, finds what a try costs, and checks that
// `DRAW_GAS` covers a draw that takes all 256.
#[test]
#[ignore = "requires RV32 build: run via `thruput test`"]
fn what_drawing_costs() {
    let f = Fixture::new();
    // Each draw's round, tries and gas.
    let mut draws: Vec<(u32, u32, u64)> = Vec::new();
    for i in 0..10 {
        let (id, _) = f.dispute(&format!("deal-{i}"));
        for round in 0..MAX_ROUNDS {
            if round > 0 {
                f.skip(PHASE * 2);
            }
            let (drawn, tries, cost) = f.draw(id);
            assert_eq!(drawn, round);
            draws.push((round, tries, cost.gas));
        }
        // With no votes, the last round leaves the escrow split. Settling reads every round's
        // count, for what their unrevealed ballots lost.
        f.skip(PHASE * 2);
        let (verdict, cost) = run(&f.env, "viewer", || f.client().settle(id));
        assert_eq!(verdict.winner, None);
        if i == 0 {
            println!("settle a split after {MAX_ROUNDS} rounds: {cost:?}");
        }
    }
    draws.sort_by_key(|&(round, tries, _)| (round > 0, tries));
    for (round, tries, gas) in &draws {
        println!("draw round {round} in {tries} tries: {gas}");
    }

    // A try costs the same in every round, to within a few gas, since a later round's draw reads
    // the last one's count whatever its tries. Take the most it costs between any two draws of
    // the same kind, and what each draw would have cost had it taken all 256.
    let per_try = draws
        .iter()
        .flat_map(|a| draws.iter().map(move |b| (a, b)))
        .filter(|(a, b)| (a.0 > 0) == (b.0 > 0) && b.1 > a.1)
        .map(|(a, b)| (b.2 - a.2).div_ceil(u64::from(b.1 - a.1)))
        .max()
        .unwrap();
    let all_tries = draws
        .iter()
        .map(|&(_, tries, gas)| gas + per_try * u64::from(256 - tries))
        .max()
        .unwrap();
    let rest = all_tries - per_try * 256;
    println!("a try: {per_try}; besides the tries, up to {rest}");
    println!("a draw of 256 tries: {all_tries}; DRAW_GAS: {DRAW_GAS}");
    assert!(all_tries < DRAW_GAS);
}
