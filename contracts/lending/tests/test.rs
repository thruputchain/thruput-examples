mod common;
use common::*;

fn lifecycle(guest: bool) {
    let t = Test::new(guest, 10);
    t.fund(&[ALICE, BOB]);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.supply(200_000, 0), 200_000 * ONE)
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.pledge(0, 10_000);
        c.pledge(1, 5_000);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(100_000)).assert_success();
    t.block(START + YEAR as u64);
    t.tx(BOB, |_, c| {
        let m = c.market();
        assert_eq!((m.debt, m.cash, m.assets()), (111_000, 100_000, 211_000));
        assert_eq!(c.repay(50_000), 50_000);
        assert_eq!(c.repay(u128::MAX), 61_001);
        c.release(0, 10_000);
        c.release(1, 5_000);
    })
    .assert_success();
    t.block(START + YEAR as u64);
    t.tx(ALICE, |s, c| {
        assert_eq!(c.position(&BOB), Position::default());
        assert_eq!(c.withdraw(200_000 * ONE, 0), 211_001);
        assert_eq!(s.tokens[0].client().get_balance_of(&ALICE), 1_011_001);
        assert_eq!(c.market().assets(), 0);
    })
    .assert_success();
}

#[test]
fn earn_interest_and_close() {
    lifecycle(false);
}

#[test]
#[ignore = "requires thruput build -p lending"]
fn guest_lifecycle() {
    lifecycle(true);
}

#[test]
fn liquidity_and_position_conflicts_roll_back_transfers() {
    let t = Test::new(false, 3);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(100, 0);
    })
    .assert_success();
    for who in [BOB, CAROL] {
        t.tx(who, |_, c| c.pledge(0, 20)).assert_success();
    }
    t.block(START + 1);
    t.tx(BOB, |_, c| c.borrow(40)).assert_success();
    t.tx(BOB, |_, c| c.borrow(40))
        .assert_commit_failed_nondeterministically();
    t.tx(ALICE, |_, c| {
        c.withdraw(61 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(CAROL, |_, c| c.borrow(60)).assert_success();
    t.block(START + 1);
    t.tx(ADMIN, |s, c| {
        assert_eq!(c.market().cash, 0);
        assert_eq!(c.market().debt, 100);
        assert_eq!(c.position(&ALICE).shares, 100 * ONE);
        assert_eq!(s.tokens[0].client().get_balance_of(&BOB), 1_000_040);
        assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), 0);
    })
    .assert_success();
}

#[test]
fn closing_releases_a_slot_in_the_next_block() {
    let t = Test::new(false, 1);
    t.fund(&[ALICE, BOB]);
    t.tx(ALICE, |_, c| c.pledge(0, 1)).assert_success();
    t.block(START);
    t.tx(ALICE, |_, c| c.release(0, 1)).assert_success();
    t.tx(BOB, |_, c| c.pledge(1, 1))
        .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(BOB, |s, c| {
        assert_eq!(s.tokens[2].client().get_balance_of(&BOB), 1_000_000);
        c.pledge(1, 1);
    })
    .assert_success();
}
