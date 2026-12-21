mod common;
use common::*;
use prediction_market_batch::Error;

fn register_market(env: &TestEnvironmentHandle) -> ContractHash<BatchMarketClient> {
    ContractHash::of_mock(&prediction_market_batch::register_mock_contract(env))
}

#[test]
fn better_bids_fill_before_the_marginal_level() {
    price_priority();
}

#[test]
fn payouts() {
    for outcome in [Outcome::Yes, Outcome::No, Outcome::Void] {
        clearing_without_rationing(outcome);
        contention(1, outcome, BUYERS);
        contention(10_000, outcome, BUYERS.rev());
    }
}

#[test]
fn single_consumption() {
    races();
}

#[test]
fn winners_can_redeem_before_the_last_refund() {
    let t = Test::new(&[ALICE, BOB, CAROL]);
    let market = t.market;
    let a = t.submit(ALICE, Yes, 62, 2);
    let b = t.submit(BOB, No, 38, 1);
    let c = t.submit(CAROL, No, 38, 2);
    t.close();
    let check = |remaining| {
        t.tx(ADMIN, |_, token| {
            assert_eq!(token.get_balance_of(&market), remaining)
        })
        .assert_success();
    };
    check(238);
    t.tx(ADMIN, |m, _| {
        m.clear(0);
        m.resolve(Outcome::Yes);
    })
    .assert_success();
    t.env.advance_block();
    t.tx(CAROL, |m, _| m.settle(&a)).assert_success();
    t.env.advance_block();
    t.tx(ALICE, |m, _| {
        assert_eq!(m.claim(&ALICE, Outcome::Yes), 200);
        assert_eq!(m.redeem(), 200);
    })
    .assert_success();
    t.env.advance_block();
    // Two refunds (12 and 25) and one atom left by rounding.
    check(38);
    t.tx(ALICE, |m, _| assert_eq!(m.settle(&c).refund, 25))
        .assert_success();
    t.env.advance_block();
    check(13);
    t.tx(CAROL, |m, _| assert_eq!(m.settle(&b).refund, 12))
        .assert_success();
    t.env.advance_block();
    check(1);
}

#[test]
fn window_boundaries_and_timeout() {
    let t = Test::new(&[ALICE, BOB]);
    let id = t.submit(ALICE, Yes, 62, 9999);
    t.env.advance_block();
    t.tx(BOB, |m, _| {
        assert_eq!(
            m.try_cancel(&id).unwrap_err().try_as(),
            Some(Error::Unauthorized)
        );
        assert_eq!(
            m.try_settle(&id).unwrap_err().try_as(),
            Some(Error::NotCleared)
        );
        assert_eq!(
            m.try_clear(0).unwrap_err().try_as(),
            Some(Error::WrongWindow)
        );
    })
    .assert_success();
    t.env.advance_block();
    t.env.advance_block();
    t.tx(ALICE, |m, _| {
        assert_eq!(m.current_batch(), Some(1));
        assert_eq!(
            m.try_submit(0, No, 38, 1).unwrap_err().try_as(),
            Some(Error::WrongWindow)
        );
        assert_eq!(
            m.try_cancel(&id).unwrap_err().try_as(),
            Some(Error::WrongWindow)
        );
        assert_eq!(m.clear(0).yes_price, None);
    })
    .assert_success();
    let bid = t.tx(BOB, |m, _| m.submit(1, Yes, 62, 9999));
    bid.assert_success();
    let bid: OrderId = bid.assert_return_as();
    t.tx(BOB, |m, _| m.submit(1, No, 38, 9999)).assert_success();
    t.env.advance_block();
    t.tx(BOB, |m, _| assert_eq!(m.settle(&id).refund, 619938))
        .assert_success();
    t.close();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.current_batch(), None);
        assert_eq!(m.outcome(), None);
        assert_eq!(token.get_balance_of(&ALICE), INITIAL);
        assert_eq!(m.clear(1).pairs, 9999);
    })
    .assert_success();
    t.env.advance_block();
    t.env.advance_block();
    t.tx(ADMIN, |m, _| {
        assert_eq!(m.outcome(), Some(Outcome::Void));
        assert_eq!(
            m.try_resolve(Outcome::Yes).unwrap_err().try_as(),
            Some(Error::AlreadyResolved)
        );
        assert_eq!(m.settle(&bid).win, 999900);
    })
    .assert_success();
    t.env.advance_block();
    t.tx(BOB, |m, _| assert_eq!(m.redeem(), 499950))
        .assert_success();
}

#[test]
fn failed_orders_and_cancellation_leave_no_demand() {
    let t = Test::new(&[ALICE]);
    let market = t.market;
    t.tx(ALICE, |m, _| {
        assert_eq!(
            m.try_submit(0, Yes, 0, 1).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        assert_eq!(
            m.try_submit(0, Yes, 100, 1).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
        for q in [0, -1, i128::MAX] {
            assert_eq!(
                m.try_submit(0, Yes, 50, q).unwrap_err().try_as(),
                Some(Error::InvalidSize)
            );
        }
        assert_eq!(
            m.try_submit(0, Yes, 50, INITIAL).unwrap_err().try_as(),
            Some(thruput_erc20_if::ERC20Error::TooLarge)
        );
    })
    .assert_success();
    let id = t.submit(ALICE, Yes, 50, 2);
    t.env.advance_block();
    t.tx(ALICE, |m, _| m.cancel(&id)).assert_success();
    t.close();
    t.tx(ALICE, |m, token| {
        assert_eq!(
            m.try_clear(0).unwrap_err().try_as(),
            Some(Error::EmptyBatch)
        );
        assert_eq!(m.order(&id), None);
        assert_eq!(m.depth(0, Yes, 50), 0);
        assert_eq!(token.get_balance_of(&ALICE), INITIAL);
        assert_eq!(token.allowance(&ALICE, &market), INITIAL - 100);
    })
    .assert_success();
}
