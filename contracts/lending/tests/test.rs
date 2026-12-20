mod common;
use common::*;

fn lending_hash(env: &TestEnvironmentHandle) -> ContractHash<LendingClient> {
    ContractHash::of_mock(&env.register_mock(lending::Lending::__mock))
}

#[test]
fn last_redemption_cannot_reset_concurrent_deposit_prices() {
    last_redemption();
}

#[test]
fn earn_interest_and_close() {
    lifecycle();
}

#[test]
fn liquidity_and_position_conflicts_roll_back_transfers() {
    let t = Test::new(3);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |s, c| {
        c.supply(100, 0);
        // The token balance covers 40 + 61. Only market capacity rules it out.
        s.tokens[0].client().transfer(&s.pool, 1);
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
        assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), 1);
    })
    .assert_success();
}

#[test]
fn closing_releases_a_slot_in_the_next_block() {
    let t = Test::new(1);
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

#[test]
fn competing_liquidators_and_repayment() {
    crash();
}

#[test]
fn exhaustion_reprices_shares_before_redemption() {
    let t = loan();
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
    let t = loan();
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
    let t = loan();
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

const TRADERS: usize = 8;

// Fixed time keeps one atom worth ONE shares, so the ledger needs only addition.
fn mixed(order: impl Iterator<Item = usize> + Clone) {
    let t = Test::new(TRADERS as u32);
    let owners = users(TRADERS as u8);
    t.fund(&owners);
    for &owner in &owners {
        t.tx(owner, |_, c| {
            c.supply(2000, 0);
            c.pledge(0, 1000);
        })
        .assert_success();
    }
    t.block(START);
    for &owner in &owners {
        t.tx(owner, |_, c| c.borrow(1000)).assert_success();
    }
    t.block(START);
    let mut seed = 12345u32;
    let mut deposits = [2000u128; TRADERS];
    let mut debt = [1000u128; TRADERS];
    for round in 0..16 {
        let amounts: [u128; TRADERS] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            u128::from(1 + seed % 100)
        });
        for i in order.clone() {
            let n = amounts[i];
            let op = (i + round) % 4;
            t.tx(owners[i], |_, c| match op {
                0 => assert_eq!(c.supply(n, 0), n * ONE),
                1 => assert_eq!(c.withdraw(n * ONE, 0), n),
                2 => c.borrow(n),
                _ => assert_eq!(c.repay(n), n),
            })
            .assert_success();
            match op {
                0 => deposits[i] += n,
                1 => deposits[i] -= n,
                2 => debt[i] += n,
                _ => debt[i] -= n,
            }
        }
        t.block(START);
        t.tx(ADMIN, |s, c| {
            let m = c.market();
            assert_eq!(m.assets(), deposits.iter().sum::<u128>());
            assert_eq!(m.debt, debt.iter().sum::<u128>());
            assert_eq!(m.shares, m.assets() * ONE);
            assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), m.cash as i128);
            for (i, who) in owners.iter().enumerate() {
                let p = c.position(who);
                assert_eq!((p.shares, p.units), (deposits[i] * ONE, debt[i] * ONE));
                assert_eq!(
                    s.tokens[0].client().get_balance_of(who),
                    (1_000_000 + debt[i] - deposits[i]) as i128
                );
            }
        })
        .assert_success();
    }
}

#[test]
fn mixed_blocks_match_the_same_ledger_in_both_orders() {
    mixed(0..TRADERS);
    mixed((0..TRADERS).rev());
}

#[test]
fn independent_liquidations_share_one_liquidator() {
    storm(8);
}

#[test]
fn concurrent_final_redemptions_leave_dust_for_the_pool() {
    let t = Test::new(3);
    t.fund(&[ALICE, BOB, CAROL]);
    for who in [ALICE, BOB] {
        t.tx(who, |_, c| {
            c.supply(5, 0);
        })
        .assert_success();
    }
    t.tx(CAROL, |_, c| c.pledge(0, 10)).assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| c.borrow(5)).assert_success();
    let later = START + YEAR as u64;
    t.block(later);
    t.tx(CAROL, |_, c| assert_eq!(c.repay(10), 6))
        .assert_success();
    t.block(later);
    for who in [ALICE, BOB] {
        t.tx(who, |_, c| assert_eq!(c.withdraw(5 * ONE, 5), 5))
            .assert_success();
    }
    t.block(later);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.market().reserve_shares, ONE);
        assert_eq!(c.supply(10, 0), 10 * ONE);
    })
    .assert_success();
    t.block(later);
    t.tx(CAROL, |_, c| assert_eq!(c.withdraw(10 * ONE, 0), 10))
        .assert_success();
}

#[test]
fn missing_wrong_zero_and_future_quotes_fail_closed() {
    let t = loan();
    for case in 0..5 {
        t.tx(ADMIN, |s, _| {
            let asset = *s.tokens[1];
            let publisher = PricesClient::at(&s.feed);
            match case {
                0 => publisher.remove(&asset),
                1 => publisher.publish(
                    &asset,
                    lending::oracle::Quote {
                        asset: *s.tokens[0],
                        micros: 10_000_000,
                        seconds: START,
                    },
                ),
                2 => s.price(1, 0, START),
                3 => s.price(1, 10_000_000, START + 1),
                _ => s.price(1, 10_000_000, 0),
            }
        })
        .assert_success();
        t.block(START);
        t.tx(BOB, |_, c| {
            assert_eq!(
                c.try_borrow(1).unwrap_err().try_as(),
                Some(Error::InvalidPrice)
            );
            assert_eq!(c.position(&BOB).units, 6300 * ONE);
        })
        .assert_success();
    }
}

#[test]
fn repayment_cannot_finance_another_transaction_until_next_block() {
    let t = loan();
    t.tx(CAROL, |_, c| c.pledge(0, 1000)).assert_success();
    t.block(START);
    t.tx(BOB, |_, c| assert_eq!(c.repay(2000), 2000))
        .assert_success();
    t.tx(BOB, |_, c| {
        c.repay(2000);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(ALICE, |_, c| {
        c.withdraw(3000 * ONE, 0);
    })
    .assert_success();
    t.tx(CAROL, |_, c| c.borrow(1000))
        .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!((c.market().cash, c.market().debt), (2700, 4300));
        c.borrow(1000);
    })
    .assert_success();
}

#[test]
fn failed_transfer_cannot_mint_shares_and_donations_do_not_inflate_them() {
    let t = loan();
    t.tx(CAROL, |s, _| s.tokens[0].client().delete_allowance(&s.pool))
        .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_supply(100, 0).unwrap_err().try_as(),
            Some(thruput_erc20_if::ERC20Error::TooLarge)
        );
    })
    .assert_success();
    t.tx(ALICE, |s, _| s.tokens[0].client().transfer(&s.pool, 1000))
        .assert_success();
    t.block(START);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.position(&CAROL), Position::default());
        assert_eq!((c.market().shares, c.market().cash), (10000 * ONE, 3700));
        assert_eq!(c.supply(100, 0), 100 * ONE);
    })
    .assert_success();
}

#[test]
fn reject_reset_overflow_empty_and_duplicate_withdrawal() {
    let t = loan();
    t.tx(ALICE, |_, c| {
        assert_eq!(
            c.try_initialize(c.config()).unwrap_err().try_as(),
            Some(Error::AlreadyInitialized)
        );
        assert_eq!(
            c.try_supply(u128::MAX, 0).unwrap_err().try_as(),
            Some(Error::Overflow)
        );
        assert_eq!(
            c.try_supply(0, 0).unwrap_err().try_as(),
            Some(Error::InvalidAmount)
        );
        assert_eq!(
            c.try_pledge(2, 1).unwrap_err().try_as(),
            Some(Error::InvalidCollateral)
        );
        assert_eq!(
            c.try_withdraw(4000 * ONE, 0).unwrap_err().try_as(),
            Some(Error::InsufficientCash)
        );
        assert_eq!(
            c.try_withdraw(ONE, 2).unwrap_err().try_as(),
            Some(Error::Slippage)
        );
        c.withdraw(10 * ONE, 0);
    })
    .assert_success();
    t.tx(ALICE, |_, c| {
        c.withdraw(10 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ADMIN, |_, c| {
        assert_eq!((c.market().cash, c.market().shares), (3690, 9990 * ONE))
    })
    .assert_success();
}

#[test]
fn concurrent_changes_checkpoint_once_then_reprice_the_next_interval() {
    let t = Test::new(4);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(200_000, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.pledge(0, 100_000)).assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(100_000)).assert_success();
    let year = YEAR as u64;
    t.block(START + year);
    // One year at 11%. Two suppliers use exactly the same accrued price.
    for who in [ALICE, CAROL] {
        t.tx(who, |_, c| assert_eq!(c.supply(21100, 0), 20000 * ONE))
            .assert_success();
    }
    t.block(START + year);
    let rate = 989;
    t.tx(ADMIN, |_, c| {
        let m = c.market();
        assert_eq!(
            (m.rate_bps, m.assets(), m.shares),
            (rate, 253200, 240000 * ONE)
        );
    })
    .assert_success();
    t.block(START + 2 * year);
    t.tx(ADMIN, |_, c| {
        let m = c.market();
        assert_eq!(m.debt, 111000 * (10000 + rate) / 10000);
        assert_eq!(m.cash, 142200);
        assert_eq!(m.claim(c.position(&CAROL).shares), m.assets() / 12);
    })
    .assert_success();
}
