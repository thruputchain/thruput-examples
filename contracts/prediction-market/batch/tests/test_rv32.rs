mod common;
use common::*;
use std::path::PathBuf;

fn register_market(env: &TestEnvironmentHandle) -> ContractHash<BatchMarketClient> {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    let artifact = load_rv32_contract(
        workspace
            .join(target)
            .join("thruput/prediction_market_batch.rv32a"),
    );
    ContractHash::new(env.setup_create_contract(&artifact))
}

#[test]
#[ignore = "run via thruput test"]
fn guest_price_priority() {
    price_priority();
}

#[test]
#[ignore = "run via thruput test"]
fn guest_payouts() {
    clearing_without_rationing(Outcome::No);
    contention(1, Outcome::Yes, BUYERS);
    contention(10_000, Outcome::Void, BUYERS.rev());
}

#[test]
#[ignore = "run via thruput test"]
fn guest_races() {
    races();
}
