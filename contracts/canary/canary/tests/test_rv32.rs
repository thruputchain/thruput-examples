//! The canary compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what opening and claiming cost at the
//! sizes the contract allows. Run it with `thruput test -p canary`, after building `canary` and
//! `token`.

mod common;

use canary::curve::{Curve, Point};
use canary::*;
use common::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;
use thruput_token_if::TokenClient;

const BOUNTY: i128 = 1_000;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

fn salt() -> SHA256Hash {
    SHA256Hash::from([7; 32])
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
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    canary: ContractAddress,
    // What starting the canary cost: hashing its Ristretto255 point.
    started: Cost,
}

impl Fixture {
    // A canary on the RV32 artifacts, with storage free, and a currency the funder holds.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("token.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("canary.rv32a")));
        let funder = ContractAddress::named("funder");
        let (currency, _) = run(&env, "funder", || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            token::ExampleInitClient::new(&token).initialize(&funder);
            token::TokenMintClient::new(&token).mint(&funder, 100 * BOUNTY);
            token
        });
        let (canary, _) = run(&env, "founder", || {
            deploy_contract(&sha256_static!("canary"), &code)
        });
        let ((), started) = run(&env, "founder", || {
            CanaryClient::new(&canary).initialize(Terms {
                currency: Address::new(currency),
                item_fee: 0,
            })
        });
        run(&env, "funder", || {
            TokenClient::new(&currency).adjust_allowance(&canary, 100 * BOUNTY)
        });
        Self {
            env,
            canary,
            started,
        }
    }

    fn client(&self) -> CanaryClient {
        CanaryClient::new(&self.canary)
    }

    fn open(&self, curve: Curve) -> (RungId, Cost) {
        run(&self.env, "opener", || self.client().open(curve))
    }

    fn rung(&self, id: RungId) -> Rung {
        run(&self.env, "viewer", || self.client().rung(id))
            .0
            .unwrap()
    }

    // Commit to `log` for rung `id` as "solver", and claim with it in the next block.
    fn claim(&self, id: RungId, log: U256) -> (i128, Cost) {
        let solver = ContractAddress::named("solver");
        let canary = self.canary;
        run(&self.env, "solver", || {
            self.client()
                .commit(commitment(&canary, &id, &solver, &salt(), log))
        });
        run(&self.env, "solver", || self.client().claim(id, log, salt()))
    }

    // What a claim with a wrong `log` costs before it is refused: the whole multiplication. The
    // gas is the claim's own; the stack, the deepest the transaction reached.
    fn refused_claim(&self, id: RungId, log: U256) -> Cost {
        let solver = ContractAddress::named("solver");
        let canary = self.canary;
        run(&self.env, "solver", || {
            self.client()
                .commit(commitment(&canary, &id, &solver, &salt(), log))
        });
        let (gas, cost) = run(&self.env, "solver", || {
            let before = stats::gas_remaining();
            let refused = self.client().try_claim(id, log, salt()).unwrap_err();
            assert_eq!(refused.try_as::<CanaryError>(), Some(CanaryError::WrongLog));
            before - stats::gas_remaining()
        });
        Cost {
            gas,
            stack: cost.stack,
        }
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_opening_a_rung_costs() {
    let canary = Fixture::new();
    println!("start, with the Ristretto255 rung: {:?}", canary.started);
    assert!(canary.started.gas < OPEN_GAS);

    let mut costliest = 0;
    for (name, curve) in [
        ("32-bit", ladder_32()),
        ("64-bit", ladder_64()),
        ("128-bit", ladder_128()),
        ("256-bit", ladder_256()),
        ("secp256k1", secp256k1()),
        ("P-256", p256()),
    ] {
        let (id, cost) = canary.open(curve);
        println!("open {name}: {cost:?}");
        assert_eq!(id, run(&canary.env, "viewer", || curve.id()).0);
        assert!(cost.stack < STACK, "{name}: {cost:?}");
        costliest = costliest.max(cost.gas);
    }
    println!("costliest open: {costliest}, OPEN_GAS: {OPEN_GAS}");
    assert!(costliest * 3 / 2 < OPEN_GAS);
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_claiming_a_rung_costs() {
    let canary = Fixture::new();

    // A 32-bit rung, solved here, with a bounty to pay out.
    let curve = ladder_32();
    let (id, _) = canary.open(curve);
    run(&canary.env, "funder", || canary.client().fund(id, BOUNTY));
    let Puzzle::Curve(puzzle) = canary.rung(id).puzzle else {
        panic!("a curve's rung");
    };
    let log = U256::from(Small::of(&curve).log(Small::point(&puzzle.point)));
    let (paid, cost) = canary.claim(id, log);
    println!("claim 32-bit, paying out: {cost:?}");
    assert_eq!(paid, BOUNTY);
    assert!(cost.stack < STACK);
    let mut costliest = cost.gas;

    // A claim's cost is mostly the multiplication, which a wrong logarithm costs as much as a
    // right one. The longest have 256 bits, and the most ones.
    let all_ones = |bits: u32| (U256::ONE << bits) - U256::ONE;
    for (name, curve) in [("secp256k1", secp256k1()), ("P-256", p256())] {
        let (id, _) = canary.open(curve);
        for log in [curve.n - U256::ONE, all_ones(255)] {
            let cost = canary.refused_claim(id, log);
            println!("claim {name} with {log:?}: {cost:?}");
            assert!(cost.stack < STACK, "{name}: {cost:?}");
            costliest = costliest.max(cost.gas);
        }
    }
    let ristretto = run(&canary.env, "viewer", ristretto255_rung).0;
    let cost = canary.refused_claim(ristretto, ristretto::ORDER - U256::ONE);
    println!("claim Ristretto255: {cost:?}");
    assert!(cost.stack < STACK, "Ristretto255: {cost:?}");
    costliest = costliest.max(cost.gas);

    println!("costliest claim: {costliest}, CLAIM_GAS: {CLAIM_GAS}");
    assert!(costliest * 3 / 2 < CLAIM_GAS);
}

// The puzzle points the guest hashes are the ones the native build does: the two agree on every
// byte of the arithmetic.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_hashes_the_points_the_host_does() {
    let canary = Fixture::new();
    for curve in [ladder_64(), p256()] {
        let (id, _) = canary.open(curve);
        let Puzzle::Curve(puzzle) = canary.rung(id).puzzle else {
            panic!("a curve's rung");
        };
        let address = canary.canary;
        let seed = run(&canary.env, "viewer", || puzzle_seed(&address, &id)).0;
        let (native, _) = run(&canary.env, "viewer", || curve.hash_to_point(&seed));
        assert_eq!(native, Some(puzzle.point));
        let point: Point = puzzle.point;
        assert!(run(&canary.env, "viewer", || curve.contains(&point)).0);
    }
}
