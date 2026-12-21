mod common;
use common::*;

fn native(env: &TestEnvironmentHandle) -> ContractHash<Collection> {
    ContractHash::of_mock(&nft_launchpad::register_mock_contract(env))
}

#[test]
fn public_only_sale_requires_consistent_inventory_and_terms() {
    initialization(native);
}

#[test]
fn sale_phases_payment_and_ownership() {
    lifecycle(native);
}

#[test]
fn failed_payment_leaves_the_slot_and_inventory_available() {
    payment_rollback(native);
}

#[test]
fn two_slots_compete_for_one_payment_allowance() {
    shared_allowance(native);
}

#[test]
fn one_wallet_can_mint_each_slot_once() {
    wallet_slots(native);
}

#[test]
fn an_excluded_buyer_can_use_the_slot_for_another_edition() {
    sellout(native);
}

#[test]
fn identical_transfers_conflict_but_different_tokens_can_move_together() {
    concurrent_transfers(native);
}

#[test]
fn rejected_safe_transfer_preserves_approval_until_a_successful_transfer() {
    approvals(native);
}

#[test]
fn competing_editions_share_collection_supply() {
    contention(native);
}

#[test]
#[ignore = "larger native workload, run with --ignored"]
fn mint_rush() {
    let supply = 1_000;
    let gold = 50;
    assert_eq!(
        rush(
            native,
            supply,
            gold,
            &orders(1_500, 0),
            MintPath::WalletSlots
        ),
        (supply, 0)
    );
    assert_eq!(
        rush(native, supply, gold, &orders(0, 500), MintPath::WalletSlots),
        (gold, gold)
    );
}
