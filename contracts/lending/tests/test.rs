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

use lending::{Error, Settlement};

fn loan(guest: bool) -> Test {
    let t = Test::new(guest, 10);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(10000, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.pledge(0, 1000)).assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(6300)).assert_success();
    t.block(START);
    t
}

fn crash(guest: bool) {
    let t = loan(guest);
    t.tx(ADMIN, |s, _| s.price(1, 7_500_000, START))
        .assert_success();
    // A separate transaction still sees the old price.
    t.tx(CAROL, |_, c| {
        assert_eq!(c.health(&BOB).liquidation_limit, 8000);
        assert_eq!(
            c.try_liquidate(&BOB, 0, 3000, 0).unwrap_err().try_as(),
            Some(Error::Healthy)
        );
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.health(&BOB).liquidation_limit, 6000);
        assert_eq!(
            c.try_liquidate(&BOB, 0, 3000, 421).unwrap_err().try_as(),
            Some(Error::Slippage)
        );
        assert_eq!(
            c.liquidate(&BOB, 0, 3000, 420),
            Settlement {
                paid: 3000,
                seized: 420,
                loss: 0
            }
        );
    })
    .assert_success();
    t.tx(ALICE, |_, c| {
        c.liquidate(&BOB, 0, 3000, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(BOB, |_, c| {
        c.repay(6300);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ADMIN, |s, c| {
        assert_eq!(c.market().debt, 3300);
        assert_eq!(c.market().cash, 6700);
        assert_eq!(c.position(&BOB).pledged, [580, 0]);
        assert_eq!(s.tokens[1].client().get_balance_of(&CAROL), 1_000_420);
        assert_eq!(s.tokens[1].client().get_balance_of(&s.pool), 580);
        assert_eq!(s.tokens[0].client().get_balance_of(&CAROL), 997_000);
        assert_eq!(c.health(&BOB).liquidation_limit, 3480);
    })
    .assert_success();
}

#[test]
fn competing_liquidators_and_repayment() {
    crash(false);
}

#[test]
#[ignore = "requires thruput build -p lending"]
fn guest_crash() {
    crash(true);
}

#[test]
fn exhaustion_reprices_shares_before_redemption() {
    let t = loan(false);
    t.tx(ADMIN, |s, _| s.price(1, 4_200_000, START))
        .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.liquidate(&BOB, 0, u128::MAX, 1000),
            Settlement {
                paid: 4000,
                seized: 1000,
                loss: 2300
            }
        );
    })
    .assert_success();
    t.tx(ALICE, |_, c| {
        c.withdraw(100 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ALICE, |_, c| {
        let m = c.market();
        assert_eq!((m.assets(), m.losses, m.units), (7700, 2300, 0));
        assert_eq!(c.position(&BOB), Position::default());
        assert_eq!(c.withdraw(m.shares, 0), 7700);
    })
    .assert_success();
}

#[test]
fn stale_prices_block_risk_but_allow_exit() {
    let t = loan(false);
    t.block(START + 100);
    t.tx(BOB, |_, c| assert_eq!(c.health(&BOB).borrow_limit, 7000))
        .assert_success();
    t.block(START + 101);
    t.tx(BOB, |_, c| {
        assert_eq!(
            c.try_borrow(1).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        assert_eq!(
            c.try_release(0, 1).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        assert_eq!(
            c.try_liquidate(&BOB, 0, 10, 0).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        c.pledge(1, 1);
        c.repay(u128::MAX);
        c.release(0, 1000);
        c.release(1, 1);
    })
    .assert_success();
}

#[test]
fn base_price_and_collateral_limits_are_enforced() {
    let t = loan(false);
    t.tx(BOB, |_, c| {
        assert_eq!(
            c.try_borrow(701).unwrap_err().try_as(),
            Some(Error::InsufficientCollateral)
        );
        assert_eq!(
            c.try_release(0, 101).unwrap_err().try_as(),
            Some(Error::InsufficientCollateral)
        );
        c.release(0, 100);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.borrow(700))
        .assert_commit_failed_nondeterministically();
    t.tx(ADMIN, |s, _| s.price(0, 2_000_000, START))
        .assert_success();
    t.block(START);
    t.tx(ADMIN, |_, c| {
        let h = c.health(&BOB);
        assert_eq!(
            (h.debt, h.borrow_limit, h.liquidation_limit),
            (6300, 3150, 3600)
        );
    })
    .assert_success();
}

#[path = "workloads/mod.rs"]
mod workloads;
