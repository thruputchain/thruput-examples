mod fixture;
pub use fixture::*;

pub const ALICE: ContractAddress = ContractAddress::new([2; 32]);
pub const BOB: ContractAddress = ContractAddress::new([3; 32]);
pub const CAROL: ContractAddress = ContractAddress::new([4; 32]);

pub const BUYERS: std::ops::RangeInclusive<u8> = 10..=74;

pub fn contention(scale: i128, outcome: Outcome, order: impl Iterator<Item = u8>) {
    let buyers: Vec<_> = order.map(|i| ContractAddress::new([i; 32])).collect();
    let t = Test::new(&[&[ALICE][..], &buyers].concat());
    let alice = t.submit(ALICE, Yes, 62, 64 * scale);
    let ids: Vec<_> = buyers
        .iter()
        .map(|&buyer| t.submit(buyer, No, 38, scale))
        .collect();
    t.close();
    t.tx(ADMIN, |m, _| {
        let clearing = m.clear(0);
        assert_eq!((clearing.yes_price, clearing.pairs), (Some(62), 64 * scale));
        m.resolve(outcome);
    })
    .assert_success();
    t.env.advance_block();
    let (refund, win, void) = match scale {
        1 => (0, 99, 49),
        10_000 => (5846, 984615, 492307),
        _ => unreachable!(),
    };
    for id in ids.iter().rev() {
        t.tx(CAROL, |m, _| {
            let fill = m.settle(id);
            assert_eq!((fill.numerator, fill.denominator), (64 * scale, 65 * scale));
            assert_eq!((fill.refund, fill.win, fill.void), (refund, win, void));
        })
        .assert_success();
    }
    t.tx(CAROL, |m, _| assert_eq!(m.settle(&alice).win, 6400 * scale))
        .assert_success();
    t.env.advance_block();
    let market = t.market;
    let paid = match outcome {
        Outcome::Yes => 0,
        Outcome::No => win,
        Outcome::Void => void,
    };
    for &buyer in &buyers {
        t.tx(buyer, |m, token| {
            assert_eq!(token.allowance(&buyer, &market), INITIAL - 38 * scale);
            assert_eq!(token.get_balance_of(&buyer), INITIAL - 38 * scale + refund);
            assert_eq!(m.redeem(), paid);
        })
        .assert_success();
    }
    let alice_paid = match outcome {
        Outcome::Yes => 6400 * scale,
        Outcome::No => 0,
        Outcome::Void => 3200 * scale,
    };
    t.tx(ALICE, |m, _| assert_eq!(m.redeem(), alice_paid))
        .assert_success();
    t.env.advance_block();
    t.tx(ADMIN, |_, token| {
        let left = token.get_balance_of(&market);
        assert_eq!(left, 6438 * scale - 65 * (refund + paid) - alice_paid);
        assert!((0..65).contains(&left));
    })
    .assert_success();
}

pub fn price_priority() {
    let dave = ContractAddress::new([5; 32]);
    let t = Test::new(&[ALICE, BOB, CAROL, dave]);
    let better = t.submit(ALICE, Yes, 70, 1);
    let large = t.submit(BOB, Yes, 62, 4);
    let small = t.submit(CAROL, Yes, 62, 2);
    let opposite = t.submit(dave, No, 38, 3);
    t.close();
    t.tx(ADMIN, |market, _| {
        let clearing = market.clear(0);
        assert_eq!((clearing.yes_price, clearing.pairs), (Some(62), 3));
    })
    .assert_success();
    t.env.advance_block();

    // Alice pays 62, leaving two units for the six requested at 62.
    for (id, ratio, refund) in [
        (better, (1, 1), 8),
        (large, (2, 6), 165),
        (small, (2, 6), 82),
        (opposite, (1, 1), 0),
    ] {
        t.tx(ADMIN, |market, _| {
            let fill = market.settle(&id);
            assert_eq!((fill.numerator, fill.denominator), ratio);
            assert_eq!(fill.refund, refund);
        })
        .assert_success();
    }
    t.env.advance_block();
    t.tx(ADMIN, |market, _| {
        for (owner, yes, no, void) in [
            (ALICE, 100, 0, 50),
            (BOB, 133, 0, 67),
            (CAROL, 67, 0, 34),
            (dave, 0, 300, 150),
        ] {
            assert_eq!(market.claim(&owner, Outcome::Yes), yes);
            assert_eq!(market.claim(&owner, Outcome::No), no);
            assert_eq!(market.claim(&owner, Outcome::Void), void);
        }
    })
    .assert_success();
}

pub fn clearing_without_rationing(outcome: Outcome) {
    let users: Vec<_> = (10..16).map(|i| ContractAddress::new([i; 32])).collect();
    let t = Test::new(&users);
    // Side, limit, quantity, expected fill, expected refund.
    let orders = [
        (Yes, 70, 100, 100, 500),
        (Yes, 65, 200, 200, 0),
        (Yes, 60, 300, 0, 18000),
        (No, 40, 150, 150, 750),
        (No, 35, 150, 150, 0),
        (No, 30, 200, 0, 6000),
    ];
    let ids: Vec<_> = users
        .iter()
        .zip(orders)
        .map(|(&u, (s, p, q, _, _))| t.submit(u, s, p, q))
        .collect();
    t.close();
    let market = t.market;
    t.tx(ADMIN, |m, token| {
        assert_eq!(token.get_balance_of(&market), 55250);
        let clearing = m.clear(0);
        assert_eq!(
            (clearing.yes_price, clearing.pairs, clearing.boundary),
            (Some(65), 300, None)
        );
    })
    .assert_success();
    t.env.advance_block();
    for (id, (_, _, _, filled, refund)) in ids.iter().zip(orders) {
        t.tx(BOB, |m, _| {
            let fill = m.settle(id);
            assert_eq!((fill.win, fill.refund), (100 * filled, refund));
        })
        .assert_success();
    }
    t.tx(ADMIN, |m, _| m.resolve(outcome)).assert_success();
    t.env.advance_block();
    for (&u, (side, _, _, filled, _)) in users.iter().zip(orders) {
        if filled > 0 {
            let rate = match (outcome, side) {
                (Outcome::Void, _) => 50,
                (Outcome::Yes, Yes) | (Outcome::No, No) => 100,
                _ => 0,
            };
            t.tx(u, |m, token| {
                assert_eq!(token.get_balance_of(&market), 30000);
                assert_eq!(m.redeem(), rate * filled);
            })
            .assert_success();
        }
    }
    t.env.advance_block();
    t.tx(ADMIN, |_, token| {
        assert_eq!(token.get_balance_of(&market), 0)
    })
    .assert_success();
}

pub fn races() {
    let t = Test::new(&[ALICE, BOB]);
    let cancelled = t.submit(BOB, No, 50, 2);
    let pair = t.tx(ALICE, |m, _| {
        [m.submit(0, Yes, 50, 1), m.submit(0, Yes, 50, 1)]
    });
    pair.assert_success();
    let [a, b] = pair.assert_return_as::<[OrderId; 2]>();
    assert_ne!(a, b);
    // The executor gives every transaction the same hash. A collision must not share escrow.
    t.tx(ALICE, |m, _| m.submit(0, Yes, 50, 1))
        .assert_commit_failed_nondeterministically();
    t.submit(BOB, No, 51, 2);
    t.env.advance_block();
    let cancel = || t.tx(BOB, |m, _| m.cancel(&cancelled));
    cancel().assert_success();
    cancel().assert_commit_failed_nondeterministically();
    t.close();
    let resolve = || t.tx(ADMIN, |m, _| m.resolve(Outcome::Yes));
    resolve().assert_success();
    resolve().assert_commit_failed_nondeterministically();
    t.env.advance_block();
    let clear = || t.tx(CAROL, |m, _| m.clear(0));
    clear().assert_success();
    clear().assert_commit_failed_nondeterministically();
    t.env.advance_block();
    let settle = || t.tx(BOB, |m, _| m.settle(&a));
    settle().assert_success();
    settle().assert_commit_failed_nondeterministically();
    t.env.advance_block();
    let redeem = || t.tx(ALICE, |m, _| assert_eq!(m.redeem(), 100));
    redeem().assert_success();
    redeem().assert_commit_failed_nondeterministically();
    t.tx(BOB, |m, _| m.settle(&b)).assert_success();
    t.env.advance_block();
    redeem().assert_success();
}
