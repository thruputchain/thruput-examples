//! Sortition and the beacon compiled to RV32 and run by the mock executor: the same path as on
//! chain. It measures a full enrollment batch, and a lookup of a seat, which hashes 180 times.
//! Run it with `thruput test -p sortition`, after `thruput build -p beacon` and
//! `thruput build -p sortition`.

use beacon::{BeaconClient, Evaluation, Schedule, vdf};
use sortition::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// Run `f` as `who` in a block of its own, require it to succeed, and return what it returned and
// the gas it used.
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

fn at(secs: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000 + secs)
}

#[test]
#[ignore = "requires RV32 builds — run via `thruput test`"]
fn drawing_costs() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(at(0));
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let beacon_code = env.setup_create_contract(&load_rv32_contract(artifact("beacon.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("sortition.rv32a")));
    let schedule = Schedule {
        origin: at(0),
        period: TimeSpan::from_secs(100),
        commit_span: TimeSpan::from_secs(60),
        reveal_span: TimeSpan::from_secs(30),
        delay: 64,
    };
    let ((beacon, sortition), _) = run(&env, "founder", || {
        let beacon = deploy_contract(&sha256_static!("beacon"), &beacon_code);
        let sortition = deploy_contract(&sha256_static!("sortition"), &code);
        BeaconClient::new(&beacon).initialize(beacon::Terms {
            schedule,
            item_fee: 0,
        });
        SortitionClient::new(&sortition).initialize(Terms {
            beacon: Address::new(beacon),
            item_fee: 0,
        });
        (beacon, sortition)
    });
    let client = SortitionClient::new(&sortition);
    let beacon_client = BeaconClient::new(&beacon);

    let (id, created) = run(&env, "organizer", || {
        client.create(SHA256Hash::from([1; 32]), 0, 12)
    });
    let pool: Vec<ContractAddress> = (0..MAX_BATCH)
        .map(|i| ContractAddress::named(&format!("member-{i}")))
        .collect();
    let candidates: Candidates = pool.clone().try_into().unwrap();
    let (_, enrolled) = run(&env, "organizer", || client.enroll(id, candidates.clone()));

    let organizer = ContractAddress::named("organizer");
    let secret = SHA256Hash::from([2; 32]);
    run(&env, "organizer", || {
        beacon_client.commit(0, beacon::commitment(&beacon, 0, &organizer, &secret))
    });
    env.advance_block_at(at(60));
    run(&env, "organizer", || beacon_client.reveal(0, secret));
    env.advance_block_at(at(90));
    let (seed, _) = run(&env, "prover", || beacon_client.seed(0).unwrap());
    let (y, pi) = vdf::prove(&seed, schedule.delay);
    let evaluation = Evaluation {
        y: vdf::to_bytes(&y),
        pi: vdf::to_bytes(&pi),
    };
    run(&env, "prover", || beacon_client.finalize(0, evaluation));

    let (seated, checked) = run(&env, "viewer", || {
        pool.iter().filter(|m| client.seated(id, **m)).count()
    });
    assert_eq!(seated, 12);
    let (_, looked_up) = run(&env, "viewer", || client.seat(id, 0));
    println!(
        "create: {created} gas\nenroll {MAX_BATCH}: {enrolled} gas\nseated, for all {MAX_BATCH}: \
         {checked} gas\nseat: {looked_up} gas"
    );
    // A lookup is 180 hashes, whatever the pool: well under a million gas.
    assert!(looked_up < 1_000_000);
    assert!(checked < u64::from(MAX_BATCH) * 1_000_000);
}
