mod common;
use common::*;
use std::path::PathBuf;

fn guest(env: &TestEnvironmentHandle) -> ContractHash<Collection> {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    let artifact = load_rv32_contract(workspace.join(target).join("thruput/nft_launchpad.rv32a"));
    ContractHash::new(env.setup_create_contract(&artifact))
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_sale() {
    lifecycle(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_slots() {
    wallet_slots(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_contention() {
    contention(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_initialization() {
    initialization(guest);
}

// Decode the largest edition list and allowlist together in guest memory.
#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_full_collection() {
    let env = TestEnvironment::new(None);
    let (collection, token) = funded_contracts(&env, guest);
    let name = "N".repeat(thruput_erc721_if::Name::new().capacity());
    let uri = "U".repeat(thruput_erc721_if::TokenUri::new().capacity());
    let items = (0..Editions::MAX_LEN)
        .map(|_| Edition {
            name: name.as_str().try_into().unwrap(),
            uri: uri.as_str().try_into().unwrap(),
            supply: 1,
        })
        .collect();
    let list = (0..Allowlist::MAX_LEN)
        .map(|i| ContractAddress::named(&format!("member-{i}")))
        .collect();
    env.transact(|tx| {
        tx.call(&CREATOR).run(|| {
            let payment = token.deploy(&PAYMENT_NONCE);
            let sale = collection.deploy(&SALE_NONCE);
            let c = LaunchpadClient::at(&sale);
            let count = Editions::MAX_LEN as u32;
            let mut cfg = config(payment, count);
            cfg.name = name.as_str().try_into().unwrap();
            cfg.symbol = "S"
                .repeat(cfg.symbol.capacity())
                .as_str()
                .try_into()
                .unwrap();
            c.initialize(cfg, VecM(items), VecM(list));
            assert_eq!(c.edition_remaining(count - 1), 1);
        })
    })
    .assert_success();
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_payment_rollback() {
    payment_rollback(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_shared_allowance() {
    shared_allowance(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_sellout() {
    sellout(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_transfers() {
    concurrent_transfers(guest);
}

#[test]
#[ignore = "run via thruput test -p nft-launchpad"]
fn guest_approvals() {
    approvals(guest);
}
