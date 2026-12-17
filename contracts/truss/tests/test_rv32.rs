//! The contest compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what entries cost at the largest sizes
//! the contract allows. Run it with `thruput test -p truss`, after building `truss` and `erc20`.

mod common;

use common::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;
use truss::design::Design;
use truss::field::Field;
use truss::site::Site;
use truss::*;

const PRIZE: i128 = 1_000;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

fn salt() -> SHA256Hash {
    SHA256Hash::from([7; 32])
}

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and the gas it took.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, u64) {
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
    env.advance_block();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

struct Fixture {
    env: TestEnvironmentHandle,
    currency: ContractAddress,
    code: SHA256Hash,
}

impl Fixture {
    // The RV32 artifacts, with storage free, and a currency the founder holds.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("truss.rv32a")));
        let founder = ContractAddress::named("founder");
        let (currency, _) = run(&env, "founder", || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&founder);
            ERC20Client::new(&token).mint(&founder, 100 * PRIZE);
            token
        });
        Self {
            env,
            currency,
            code,
        }
    }

    // A contest on `site`, deployed with `nonce`, and what starting it cost.
    fn contest(&self, nonce: &SHA256Hash, site: Site) -> (ContractAddress, u64) {
        let (code, currency) = (self.code, self.currency);
        let nonce = *nonce;
        let (truss, _) = run(&self.env, "founder", move || {
            let truss = deploy_contract(&nonce, &code);
            ERC20Client::new(&currency).adjust_allowance(&truss, PRIZE);
            truss
        });
        let terms = Terms {
            currency: Address::new(currency),
            prize: PRIZE,
            design_share: WHOLE / 2,
            closes: start() + TimeSpan::from_secs(1_000),
            item_fee: 0,
        };
        let ((), started) = run(&self.env, "founder", move || {
            TrussClient::new(&truss).initialize(site.clone(), terms)
        });
        (truss, started)
    }

    // Commit to an entry as "contestant", then submit it, and return what it proved and the gas
    // submitting it took.
    fn design(&self, truss: ContractAddress, design: Design) -> (Ratio, u64) {
        let digest = design_digest_of(&design);
        self.commit(truss, digest);
        run(&self.env, "contestant", move || {
            TrussClient::new(&truss).submit_design(design.clone(), salt())
        })
    }

    fn bound(&self, truss: ContractAddress, field: Field) -> (Ratio, u64) {
        let digest = field_digest_of(&field);
        self.commit(truss, digest);
        run(&self.env, "contestant", move || {
            TrussClient::new(&truss).submit_bound(field.clone(), salt())
        })
    }

    fn commit(&self, truss: ContractAddress, digest: SHA256Hash) {
        let contestant = ContractAddress::named("contestant");
        let hash = commitment_of(&truss, &contestant, &salt(), &digest);
        run(&self.env, "contestant", move || {
            TrussClient::new(&truss).commit(hash)
        });
    }
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_design_costs() {
    let f = Fixture::new();
    let (bracket, started) = f.contest(&sha256_static!("bracket"), bracket());
    println!("start a contest: {started:?}");
    let (volume, small) = f.design(bracket, two_bars());
    println!("submit two bars: {small:?}");
    assert_eq!(volume, Ratio { num: 15, den: 1 });

    // The most joints and bars there can be.
    let (row, _) = f.contest(&sha256_static!("row"), long_row());
    let (volume, largest) = f.design(row, long_tie());
    println!("submit {} bars: {largest:?}", long_tie().bars.len());
    assert_eq!(volume, Ratio { num: 255, den: 1 });

    println!("costliest: {largest}, SUBMIT_DESIGN_GAS: {SUBMIT_DESIGN_GAS}");
    assert!(largest * 3 / 2 < SUBMIT_DESIGN_GAS);
}

// The largest grid, where checking a field takes half a million pairs: the shear proves the
// two bars at 45 degrees the lightest, in the guest.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_a_bound_costs() {
    let f = Fixture::new();
    let site = big_bracket();
    let (truss, _) = f.contest(&sha256_static!("big"), site.clone());
    let (volume, designed) = f.design(truss, big_two_bars());
    println!("submit two bars on 32 by 32: {designed:?}");
    let (bound, proved) = f.bound(truss, shear(&site));
    println!(
        "submit the shear on 32 by 32, {} pairs: {proved:?}",
        1024 * 1023 / 2
    );
    assert_eq!(volume, Ratio { num: 900, den: 1 });
    assert_eq!(bound, volume);
    let (proven, _) = run(&f.env, "viewer", move || TrussClient::new(&truss).proven());
    assert!(proven);

    println!("costliest: {proved}, SUBMIT_BOUND_GAS: {SUBMIT_BOUND_GAS}");
    assert!(proved * 3 / 2 < SUBMIT_BOUND_GAS);

    // A field that would not take the record is refused before its pairs, for little.
    let mut copy = shear(&site);
    copy.moves[2] = 1_000_000;
    let digest = field_digest_of(&copy);
    f.commit(truss, digest);
    let (refused, _) = run(&f.env, "contestant", move || {
        let before = stats::gas_remaining();
        let e = TrussClient::new(&truss)
            .try_submit_bound(copy.clone(), salt())
            .unwrap_err();
        assert_eq!(e.try_as::<TrussError>(), Some(TrussError::NotARecord));
        before - stats::gas_remaining()
    });
    println!("refuse a field that is no record, on 32 by 32: {refused}");
    assert!(refused * 20 < proved);
}
