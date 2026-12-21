mod common;
use common::*;

fn register_market(env: &TestEnvironmentHandle) -> ContractHash<PredictionMarketClient> {
    ContractHash::of_mock(&prediction_market_orderbook::register_mock_contract(env))
}

#[test]
fn lifecycle() {
    common::lifecycle();
}

#[test]
fn concurrent_fills() {
    contention(TAKERS);
    contention(TAKERS.rev());
}

#[test]
fn crossing_bids_refund_price_improvement() {
    crossing();
}

#[test]
fn cancel_and_fill_compete_for_the_same_bid() {
    for cancel_first in [false, true] {
        let t = Test::new(&[ALICE, BOB]);
        let market = t.market;
        t.tx(ALICE, |m, _| m.post(Yes, 62, 5)).assert_success();
        t.env.advance_block();
        let cancel = || t.tx(ALICE, |m, _| m.cancel(Yes, 62, 3));
        let buy = || t.tx(BOB, |m, _| m.buy(BID, 4));
        if cancel_first {
            cancel().assert_success();
            buy().assert_commit_failed_nondeterministically();
        } else {
            buy().assert_success();
            cancel().assert_commit_failed_nondeterministically();
        }
        t.env.advance_block();
        t.tx(ADMIN, |m, token| {
            let (left, filled) = if cancel_first { (2, 0) } else { (1, 4) };
            assert_eq!(m.remaining(BID), left);
            assert_eq!(m.depth(Yes, 62), left);
            assert_eq!(m.shares(&ALICE, Yes), filled);
            assert_eq!(m.shares(&BOB, No), filled);
            assert_eq!(token.get_balance_of(&market), left * 62 + filled * 100);
            assert_eq!(token.get_balance_of(&ALICE), INITIAL - (left + filled) * 62);
            assert_eq!(token.get_balance_of(&BOB), INITIAL - filled * 38);
        })
        .assert_success();
    }
}

#[test]
fn a_silent_resolver_voids_at_the_deadline() {
    let t = Test::new(&[ALICE, BOB]);
    t.tx(ALICE, |m, _| m.post(Yes, 62, 1)).assert_success();
    t.env.advance_block();
    t.tx(BOB, |m, _| m.buy(BID, 1)).assert_success();
    t.close();
    t.env.advance_block();
    t.tx(BOB, |m, _| {
        assert_eq!(
            m.try_redeem().unwrap_err().try_as(),
            Some(Error::Unresolved)
        );
    })
    .assert_success();
    t.env.advance_block();
    t.tx(ADMIN, |m, _| {
        assert_eq!(m.outcome(), Some(Outcome::Void));
        assert_eq!(
            m.try_resolve(Outcome::Yes).unwrap_err().try_as(),
            Some(Error::AlreadyResolved)
        );
    })
    .assert_success();
    for owner in [ALICE, BOB] {
        t.tx(owner, |m, _| assert_eq!(m.redeem(), 50))
            .assert_success();
    }
}

#[test]
fn resolution_and_redemption_are_single_use() {
    let t = Test::new(&[ALICE, BOB]);
    t.tx(ALICE, |m, _| m.split(5)).assert_success();
    t.tx(BOB, |m, _| m.post(No, 35, 2)).assert_success();
    t.env.advance_block();
    t.tx(ALICE, |m, _| {
        m.merge(3);
        m.sell(
            Bid {
                maker: BOB,
                side: No,
                price: 35,
            },
            2,
        );
    })
    .assert_success();
    t.tx(ADMIN, |m, _| {
        assert_eq!(
            m.try_resolve(Outcome::Yes).unwrap_err().try_as(),
            Some(Error::NotClosed)
        );
    })
    .assert_success();
    t.close();
    t.tx(BOB, |m, _| {
        assert_eq!(
            m.try_resolve(Outcome::No).unwrap_err().try_as(),
            Some(Error::Unauthorized)
        );
    })
    .assert_success();
    let resolve = || t.tx(ADMIN, |m, _| m.resolve(Outcome::Yes));
    resolve().assert_success();
    // An exclusive write rejects even an identical result in the same block.
    resolve().assert_commit_failed_nondeterministically();
    t.env.advance_block();
    t.env.advance_block();
    let redeem = || {
        t.tx(ALICE, |m, _| {
            assert_eq!(m.outcome(), Some(Outcome::Yes));
            assert_eq!(m.redeem(), 200);
        })
    };
    redeem().assert_success();
    redeem().assert_commit_failed_nondeterministically();
    t.env.advance_block();
    let market = t.market;
    t.tx(ALICE, |m, token| {
        assert_eq!(
            m.try_redeem().unwrap_err().try_as(),
            Some(Error::NothingToRedeem)
        );
        assert_eq!(token.get_balance_of(&ALICE), INITIAL + 70);
        assert_eq!(token.get_balance_of(&market), 0);
    })
    .assert_success();
}

#[test]
fn failed_calls_leave_the_book_and_escrow_intact() {
    let t = Test::new(&[ALICE, BOB]);
    let market = t.market;
    t.tx(ALICE, |m, _| {
        assert_eq!(
            m.try_initialize(m.config()).unwrap_err().try_as(),
            Some(Error::AlreadyInitialized)
        );
        for price in [0, 100, u32::MAX] {
            assert_eq!(
                m.try_post(Yes, price, 1).unwrap_err().try_as(),
                Some(Error::InvalidPrice)
            );
        }
        for quantity in [0, -1, i128::MIN, i128::MAX] {
            assert_eq!(
                m.try_post(Yes, 62, quantity).unwrap_err().try_as(),
                Some(Error::InvalidSize)
            );
        }
        m.post(Yes, 62, 5);
    })
    .assert_success();
    t.tx(BOB, |m, _| {
        assert_eq!(
            m.try_buy(BID, 1).unwrap_err().try_as(),
            Some(Error::InsufficientBid)
        );
        m.post(No, 37, 5);
    })
    .assert_success();
    t.env.advance_block();
    let no = Bid {
        maker: BOB,
        side: No,
        price: 37,
    };
    t.tx(BOB, |m, _| {
        assert_eq!(
            m.try_cross(BID, no, 1).unwrap_err().try_as(),
            Some(Error::NotCrossed)
        );
        assert_eq!(
            m.try_sell(BID, 1).unwrap_err().try_as(),
            Some(Error::InsufficientShares)
        );
        assert_eq!(
            m.try_cancel(Yes, 62, 1).unwrap_err().try_as(),
            Some(Error::InsufficientBid)
        );
        assert_eq!(
            m.try_buy(no, 1).unwrap_err().try_as(),
            Some(Error::SelfTrade)
        );
        assert_eq!(
            m.try_buy(BID, 6).unwrap_err().try_as(),
            Some(Error::InsufficientBid)
        );
    })
    .assert_success();
    // Carol has no allowance. Even though the market updated the book and
    // credited both share balances before calling ERC20, the failure rolls back.
    t.tx(CAROL, |m, _| {
        assert_eq!(
            m.try_buy(BID, 2).unwrap_err().try_as(),
            Some(thruput_erc20_if::ERC20Error::TooLarge)
        );
    })
    .assert_success();
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        for bid in [BID, no] {
            assert_eq!(m.remaining(bid), 5);
            assert_eq!(m.depth(bid.side, bid.price), 5);
            assert_eq!(m.shares(&bid.maker, bid.side), 0);
        }
        assert_eq!(m.shares(&CAROL, No), 0);
        assert_eq!(token.get_balance_of(&market), 495);
    })
    .assert_success();
}

#[test]
fn one_level_can_mix_posts_cancels_resales_and_new_pairs() {
    let t = Test::new(&[ALICE, BOB, CAROL]);
    let market = t.market;
    let bob = Bid { maker: BOB, ..BID };
    t.tx(ALICE, |m, _| m.post(Yes, 62, 8)).assert_success();
    t.tx(BOB, |m, _| m.post(Yes, 62, 5)).assert_success();
    t.tx(CAROL, |m, _| m.split(3)).assert_success();
    t.env.advance_block();

    // These five calls share the level. None needs to write its new absolute size.
    t.tx(CAROL, |m, _| m.sell(BID, 3)).assert_success();
    t.tx(BOB, |m, _| m.buy(BID, 3)).assert_success();
    t.tx(ALICE, |m, _| m.cancel(Yes, 62, 2)).assert_success();
    t.tx(CAROL, |m, _| m.buy(bob, 2)).assert_success();
    t.tx(BOB, |m, _| m.post(Yes, 62, 1)).assert_success();
    t.env.advance_block();

    t.tx(ADMIN, |m, token| {
        assert_eq!(m.remaining(BID), 0);
        assert_eq!(m.remaining(bob), 4);
        assert_eq!(m.depth(Yes, 62), 4);
        let total = |side| {
            [ALICE, BOB, CAROL]
                .map(|who| m.shares(&who, side))
                .into_iter()
                .sum::<i128>()
        };
        assert_eq!(total(Yes), 8);
        assert_eq!(total(No), 8);
        assert_eq!(token.get_balance_of(&market), 8 * 100 + 4 * 62);
    })
    .assert_success();
    t.close();
    t.tx(ADMIN, |m, _| m.resolve(Outcome::Void))
        .assert_success();
    t.env.advance_block();
    t.tx(BOB, |m, _| m.cancel(Yes, 62, 4)).assert_success();
    for (who, expected) in [(ALICE, 300), (BOB, 250), (CAROL, 250)] {
        t.tx(who, |m, _| assert_eq!(m.redeem(), expected))
            .assert_success();
    }
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.depth(Yes, 62), 0);
        assert_eq!(token.get_balance_of(&market), 0);
    })
    .assert_success();
}
