mod common;
use common::*;

fn lending_hash(env: &TestEnvironmentHandle) -> ContractHash<LendingClient> {
    let artifact = load_rv32_contract("../../target/thruput/lending.rv32a");
    ContractHash::new(env.setup_create_contract(&artifact))
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_mutual_loans() {
    mutual_loans();
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_cascading_losses() {
    cascading_losses();
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_last_redemption() {
    last_redemption();
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_lifecycle() {
    lifecycle();
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_crash() {
    crash();
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_storm() {
    storm(64);
}
