mod common;
use common::*;
use std::path::PathBuf;

fn register_market(env: &TestEnvironmentHandle) -> ContractHash<PredictionMarketClient> {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    let artifact = load_rv32_contract(
        workspace
            .join(target)
            .join("thruput/prediction_market_orderbook.rv32a"),
    );
    ContractHash::new(env.setup_create_contract(&artifact))
}

#[test]
#[ignore = "run via thruput test -p prediction-market-orderbook"]
fn guest_lifecycle() {
    common::lifecycle();
}

#[test]
#[ignore = "run via thruput test -p prediction-market-orderbook"]
fn guest_contention() {
    contention(TAKERS);
}

#[test]
#[ignore = "run via thruput test -p prediction-market-orderbook"]
fn guest_crossing() {
    crossing();
}
