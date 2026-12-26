mod common;
use common::*;

fn lending_hash(env: &TestEnvironmentHandle) -> ContractHash<LendingClient> {
    ContractHash::of_mock(&env.register_mock(lending::Lending::__mock))
}

#[test]
fn redeem_after_liquidity_returns() {
    mutual_loans();
}

#[test]
fn losses_follow_the_borrowed_assets() {
    cascading_losses();
}

#[test]
fn two_assets_spend_one_borrow_limit() {
    for (first, second) in [(USDC, BTC), (BTC, USDC)] {
        let t = Test::new(2);
        t.fund(&[ALICE, BOB]);
        t.tx(ALICE, |_, c| {
            c.supply(USDC, 400, 0);
            c.supply(BTC, 20, 0);
        })
        .assert_success();
        t.tx(BOB, |_, c| {
            c.supply(ETH, 100, 0);
        })
        .assert_success();
        t.block(START);
        let amount = |asset| if asset == USDC { 400 } else { 20 };
        t.tx(BOB, |_, c| c.borrow(first, amount(first)))
            .assert_success();
        t.tx(BOB, |_, c| c.borrow(second, amount(second)))
            .assert_commit_failed_nondeterministically();
        t.block(START);
        t.tx(BOB, |_, c| {
            assert_eq!(c.health(&BOB).available, 300 * USD);
            assert_eq!(
                c.try_borrow(second, amount(second)).unwrap_err().try_as(),
                Some(Error::InsufficientCollateral)
            );
            assert_eq!(
                c.try_borrow(ETH, 1).unwrap_err().try_as(),
                Some(Error::OppositePosition)
            );
        })
        .assert_success();
    }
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
        c.supply(USDC, 100, 0);
        // The token balance covers 40 + 61. Only market capacity rules it out.
        s.token(USDC).client().transfer(&s.pool, 1);
    })
    .assert_success();
    for who in [BOB, CAROL] {
        t.tx(who, |_, c| {
            c.supply(ETH, 20, 0);
        })
        .assert_success();
    }
    t.block(START + 1);
    t.tx(BOB, |_, c| c.borrow(USDC, 40)).assert_success();
    t.tx(BOB, |_, c| c.borrow(USDC, 40))
        .assert_commit_failed_nondeterministically();
    t.tx(ALICE, |_, c| {
        c.withdraw(USDC, 61 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(CAROL, |_, c| c.borrow(USDC, 60)).assert_success();
    t.block(START + 1);
    t.tx(ADMIN, |s, c| {
        assert_eq!(c.reserve(USDC).cash, 0);
        assert_eq!(c.reserve(USDC).debt, 100);
        assert_eq!(c.position(&ALICE).shares[USDC as usize], 100 * ONE);
        assert_eq!(s.token(USDC).client().get_balance_of(&BOB), 1_000_040);
        assert_eq!(s.token(USDC).client().get_balance_of(&s.pool), 1);
    })
    .assert_success();
}

#[test]
fn closing_releases_a_slot_in_the_next_block() {
    let t = Test::new(1);
    t.fund(&[ALICE, BOB]);
    t.tx(ALICE, |_, c| {
        c.supply(ETH, 1, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(ALICE, |_, c| {
        c.withdraw(ETH, ONE, 1);
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.supply(BTC, 1, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(BOB, |s, c| {
        assert_eq!(s.token(BTC).client().get_balance_of(&BOB), 1_000_000);
        c.supply(BTC, 1, 0);
    })
    .assert_success();
}

#[test]
fn competing_liquidators_and_repayment() {
    crash();
}

#[test]
fn a_fractional_claim_survives_until_the_last_fill() {
    let t = loan();
    t.tx(BOB, |_, c| {
        c.supply(BTC, 1, 0);
    })
    .assert_success();
    t.tx(ADMIN, |s, _| {
        s.price(ETH, 4_200_000, START);
        s.price(BTC, 2_100_000, START);
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        let half = c.liquidate(&BOB, USDC, BTC, 1, 0);
        assert_eq!(half.seized_shares, ONE / 2);
        assert_eq!(
            c.try_redeem(BTC, ONE / 2, 0).unwrap_err().try_as(),
            Some(Error::InvalidAmount)
        );
        let eth = c.liquidate(&BOB, USDC, ETH, 4000, 0);
        assert_eq!(eth.losses, [0; ASSETS]);
        assert_eq!(c.health(&BOB).collateral, 1_050_000);
        assert_eq!(
            c.try_write_off(&BOB).unwrap_err().try_as(),
            Some(Error::NotLiquidatable)
        );
        let last = c.liquidate(&BOB, USDC, BTC, 10, ONE / 2);
        assert_eq!((last.paid, last.losses), (1, [2298, 0, 0]));
        assert_eq!(c.receipts(&CAROL, BTC), ONE);
        assert_eq!(c.position(&BOB), Position::default());
    })
    .assert_success();
}

#[test]
fn trades_share_the_opening_price_in_a_loss_block() {
    for first in [ALICE, CAROL] {
        trade_and_liquidate(first);
    }
}

fn trade_and_liquidate(first: ContractAddress) {
    let t = loan();
    t.fund(&[ADMIN]);
    t.tx(ADMIN, |s, _| s.price(ETH, 4_200_000, START))
        .assert_success();
    t.block(START);
    // A one-atom deposit must not block the write-off.
    t.tx(ADMIN, |_, c| assert_eq!(c.supply(USDC, 1, 0), ONE))
        .assert_success();
    let second = if first == ALICE { CAROL } else { ALICE };
    for who in [first, second] {
        t.tx(who, |_, c| {
            if who == ALICE {
                assert_eq!(c.withdraw(USDC, 101 * ONE, 0), 101);
            } else {
                let fill = c.liquidate(&BOB, USDC, ETH, u128::MAX, 1000 * ONE);
                assert_eq!((fill.paid, fill.losses), (4000, [2300, 0, 0]));
            }
        })
        .assert_success();
    }
    t.block(START);
    t.tx(ALICE, |_, c| {
        let reserve = c.reserve(USDC);
        assert_eq!(
            (reserve.cash, reserve.losses, reserve.units),
            (7600, 2300, 0)
        );
        assert_eq!(reserve.shares, 9900 * ONE);
        assert_eq!(c.position(&BOB), Position::default());
        assert_eq!(c.withdraw(USDC, 9899 * ONE, 0), 7599);
        assert_eq!(c.position(&ADMIN).shares[USDC as usize], ONE);
    })
    .assert_success();
}

#[test]
fn stale_prices_block_risk_but_allow_exit() {
    let t = loan();
    t.block(START + 100);
    t.tx(BOB, |_, c| {
        assert_eq!(c.health(&BOB).borrow_limit, 7000 * USD)
    })
    .assert_success();
    t.block(START + 101);
    t.tx(BOB, |_, c| {
        assert_eq!(
            c.try_borrow(USDC, 1).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        assert_eq!(
            c.try_withdraw(ETH, ONE, 0).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        assert_eq!(
            c.try_supply(USDC, 10, 0).unwrap_err().try_as(),
            Some(Error::OppositePosition)
        );
        assert_eq!(
            c.try_supply(BTC, 1, 0).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        c.supply(ETH, 1, 0);
        c.repay(USDC, u128::MAX);
        c.supply(BTC, 1, 0);
        c.withdraw(ETH, 1001 * ONE, 0);
        c.withdraw(BTC, ONE, 0);
    })
    .assert_success();
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_liquidate(&BOB, USDC, ETH, 10, 0)
                .unwrap_err()
                .try_as(),
            Some(Error::InvalidPrice)
        )
    })
    .assert_success();
}

#[test]
fn debt_price_and_collateral_limits_are_enforced() {
    let t = loan();
    t.tx(BOB, |_, c| {
        assert_eq!(
            c.try_borrow(USDC, 701).unwrap_err().try_as(),
            Some(Error::InsufficientCollateral)
        );
        assert_eq!(
            c.try_withdraw(ETH, 101 * ONE, 0).unwrap_err().try_as(),
            Some(Error::InsufficientCollateral)
        );
        c.withdraw(ETH, 100 * ONE, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.borrow(USDC, 700))
        .assert_commit_failed_nondeterministically();
    t.tx(ADMIN, |s, _| s.price(USDC, 2_000_000, START))
        .assert_success();
    t.block(START);
    t.tx(ADMIN, |_, c| {
        let h = c.health(&BOB);
        assert_eq!(
            (h.debt, h.borrow_limit, h.liquidation_limit),
            (12_600 * USD, 6300 * USD, 7200 * USD)
        );
    })
    .assert_success();
}

const TRADERS: usize = 8;

// Fixed time keeps one atom worth ONE shares, so the ledger needs only addition.
fn mixed(order: impl Iterator<Item = usize> + Clone) {
    let t = Test::new(u32::try_from(TRADERS).unwrap());
    let owners = users(u8::try_from(TRADERS).unwrap());
    t.fund(&owners);
    t.tx(ADMIN, |s, _| s.price(ETH, 1_000_000, START))
        .assert_success();
    let mut deposits = [10_000u128; TRADERS];
    let mut debt = [1000u128; TRADERS];
    // Neighbours supply opposite assets and borrow from each other.
    let supplied = |i: usize| if i.is_multiple_of(2) { USDC } else { ETH };
    let borrowed = |i: usize| supplied(i + 1);
    for (i, &owner) in owners.iter().enumerate() {
        t.tx(owner, |_, c| {
            c.supply(supplied(i), deposits[i], 0);
        })
        .assert_success();
    }
    t.block(START);
    for (i, &owner) in owners.iter().enumerate() {
        t.tx(owner, |_, c| c.borrow(borrowed(i), debt[i]))
            .assert_success();
    }
    t.block(START);
    let mut seed = 12345u32;
    for round in 0..16 {
        let amounts: [u128; TRADERS] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            u128::from(1 + seed % 100)
        });
        for i in order.clone() {
            let n = amounts[i];
            let op = (i + round) % 4;
            t.tx(owners[i], |_, c| match op {
                0 => assert_eq!(c.supply(supplied(i), n, 0), n * ONE),
                1 => assert_eq!(c.withdraw(supplied(i), n * ONE, 0), n),
                2 => c.borrow(borrowed(i), n),
                _ => assert_eq!(c.repay(borrowed(i), n), n),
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
            let mut assets = [0; ASSETS];
            let mut loans = [0; ASSETS];
            for (i, who) in owners.iter().enumerate() {
                let p = c.position(who);
                let deposit = supplied(i) as usize;
                let loan = borrowed(i) as usize;
                assets[deposit] += deposits[i];
                loans[loan] += debt[i];
                assert_eq!(p.shares[deposit], deposits[i] * ONE);
                assert_eq!(p.units[loan], debt[i] * ONE);
                assert_eq!(
                    s.tokens[deposit].client().get_balance_of(who),
                    i128::try_from(1_000_000 - deposits[i]).unwrap()
                );
                assert_eq!(
                    s.tokens[loan].client().get_balance_of(who),
                    i128::try_from(1_000_000 + debt[i]).unwrap()
                );
            }
            for (i, token) in s.tokens.iter().enumerate() {
                let reserve = c.reserve(u32::try_from(i).unwrap());
                assert_eq!(reserve.cash + reserve.debt, assets[i]);
                assert_eq!(reserve.debt, loans[i]);
                assert_eq!(reserve.units, loans[i] * ONE);
                assert_eq!(reserve.shares, assets[i] * ONE);
                assert_eq!(
                    token.client().get_balance_of(&s.pool),
                    i128::try_from(reserve.cash).unwrap()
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
            c.supply(USDC, 5, 0);
        })
        .assert_success();
    }
    t.tx(CAROL, |_, c| {
        c.supply(ETH, 10, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| c.borrow(USDC, 5)).assert_success();
    let later = START + u64::try_from(YEAR).unwrap();
    t.block(later);
    t.tx(CAROL, |_, c| assert_eq!(c.repay(USDC, 10), 6))
        .assert_success();
    t.block(later);
    for who in [ALICE, BOB] {
        t.tx(who, |_, c| assert_eq!(c.withdraw(USDC, 5 * ONE, 5), 5))
            .assert_success();
    }
    t.block(later);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.reserve(USDC).locked_shares, ONE);
        assert_eq!(c.supply(USDC, 10, 0), 10 * ONE);
    })
    .assert_success();
    t.block(later);
    t.tx(CAROL, |_, c| assert_eq!(c.withdraw(USDC, 10 * ONE, 0), 10))
        .assert_success();
}

#[test]
fn missing_wrong_zero_and_future_quotes_fail_closed() {
    let t = loan();
    for case in 0..5 {
        t.tx(ADMIN, |s, _| {
            let asset = *s.token(ETH);
            let publisher = PricesClient::at(&s.feed);
            match case {
                0 => publisher.remove(&asset),
                1 => publisher.publish(
                    &asset,
                    lending::oracle::Quote {
                        asset: *s.token(USDC),
                        micros: 10_000_000,
                        seconds: START,
                    },
                ),
                2 => s.price(ETH, 0, START),
                3 => s.price(ETH, 10_000_000, START + 1),
                _ => s.price(ETH, 10_000_000, 0),
            }
        })
        .assert_success();
        t.block(START);
        t.tx(BOB, |_, c| {
            assert_eq!(
                c.try_borrow(USDC, 1).unwrap_err().try_as(),
                Some(Error::InvalidPrice)
            );
            assert_eq!(c.position(&BOB).units[USDC as usize], 6300 * ONE);
        })
        .assert_success();
    }
}

#[test]
fn repayment_cannot_finance_another_transaction_until_next_block() {
    let t = loan();
    t.tx(CAROL, |_, c| {
        c.supply(ETH, 1000, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| assert_eq!(c.repay(USDC, 2000), 2000))
        .assert_success();
    t.tx(BOB, |_, c| {
        c.repay(USDC, 2000);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(ALICE, |_, c| {
        c.withdraw(USDC, 3000 * ONE, 0);
    })
    .assert_success();
    t.tx(CAROL, |_, c| c.borrow(USDC, 1000))
        .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!((c.reserve(USDC).cash, c.reserve(USDC).debt), (2700, 4300));
        c.borrow(USDC, 1000);
    })
    .assert_success();
}

#[test]
fn failed_transfer_cannot_mint_shares_and_donations_do_not_inflate_them() {
    let t = loan();
    t.tx(CAROL, |s, _| {
        s.token(USDC).client().delete_allowance(&s.pool)
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_supply(USDC, 100, 0).unwrap_err().try_as(),
            Some(thruput_erc20_if::ERC20Error::TooLarge)
        );
    })
    .assert_success();
    t.tx(ALICE, |s, _| s.token(USDC).client().transfer(&s.pool, 1000))
        .assert_success();
    t.block(START);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.position(&CAROL), Position::default());
        assert_eq!(
            (c.reserve(USDC).shares, c.reserve(USDC).cash),
            (10_000 * ONE, 3700)
        );
        assert_eq!(c.supply(USDC, 100, 0), 100 * ONE);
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
            c.try_supply(USDC, u128::MAX, 0).unwrap_err().try_as(),
            Some(Error::Overflow)
        );
        assert_eq!(
            c.try_supply(USDC, 0, 0).unwrap_err().try_as(),
            Some(Error::InvalidAmount)
        );
        assert_eq!(
            c.try_supply(u32::try_from(ASSETS).unwrap(), 1, 0)
                .unwrap_err()
                .try_as(),
            Some(Error::InvalidAsset)
        );
        assert_eq!(
            c.try_withdraw(USDC, 4000 * ONE, 0).unwrap_err().try_as(),
            Some(Error::InsufficientCash)
        );
        assert_eq!(
            c.try_withdraw(USDC, ONE, 2).unwrap_err().try_as(),
            Some(Error::Slippage)
        );
        c.withdraw(USDC, 10 * ONE, 0);
    })
    .assert_success();
    t.tx(ALICE, |_, c| {
        c.withdraw(USDC, 10 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ADMIN, |_, c| {
        assert_eq!(
            (c.reserve(USDC).cash, c.reserve(USDC).shares),
            (3690, 9990 * ONE)
        )
    })
    .assert_success();
}

#[test]
fn concurrent_changes_checkpoint_once_then_reprice_the_next_interval() {
    let t = Test::new(4);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(USDC, 200_000, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.supply(ETH, 100_000, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(USDC, 100_000)).assert_success();
    let year = u64::try_from(YEAR).unwrap();
    t.block(START + year);
    // One year at 11%. Two suppliers use exactly the same accrued price.
    for who in [ALICE, CAROL] {
        t.tx(who, |_, c| {
            assert_eq!(c.supply(USDC, 21_100, 0), 20_000 * ONE)
        })
        .assert_success();
    }
    t.block(START + year);
    let rate = 989;
    t.tx(ADMIN, |_, c| {
        let reserve = c.reserve(USDC);
        assert_eq!(
            (
                reserve.rate_bps,
                reserve.cash + reserve.debt,
                reserve.shares
            ),
            (rate, 253200, 240000 * ONE)
        );
    })
    .assert_success();
    t.block(START + 2 * year);
    t.tx(ADMIN, |_, c| {
        let reserve = c.reserve(USDC);
        assert_eq!(reserve.debt, 111_000 * (10_000 + rate) / 10_000);
        assert_eq!(reserve.cash, 142_200);
        assert_eq!(
            reserve
                .price
                .claim(c.position(&CAROL).shares[USDC as usize]),
            (reserve.cash + reserve.debt) / 12
        );
    })
    .assert_success();
}
