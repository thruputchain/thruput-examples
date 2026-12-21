use super::*;
use thruput_erc20_if::ERC20Error;
use thruput_erc721_if::{CONTRACT_ADDR_ZERO, ERC721Error, TokenId};

pub fn initialization(code: Code) {
    let env = TestEnvironment::new(None);
    let now = END - 1;
    env.advance_block_at(at(now));
    let (collection, token) = funded_contracts(&env, code);
    env.transact(|tx| {
        tx.call(&CREATOR).run(|| {
            let payment = token.deploy(&PAYMENT_NONCE);
            let sale = collection.deploy(&SALE_NONCE);
            let c = LaunchpadClient::at(&sale);
            let public_only = || Config {
                presale: None,
                ..config(payment, 10)
            };
            let mut reversed = config(payment, 10);
            reversed.public.opens_at = PRESALE.opens_at;
            let expired = Config {
                closes_at: now,
                ..public_only()
            };
            for (cfg, items, list) in [
                (expired, editions(9, 1), vec![]),
                (reversed, editions(9, 1), vec![ALICE]),
                (config(payment, 10), editions(9, 1), vec![]),
                (public_only(), editions(9, 1), vec![ALICE]),
                (public_only(), editions(8, 1), vec![]),
            ] {
                assert_eq!(
                    c.try_initialize(cfg, items, VecM(list))
                        .unwrap_err()
                        .try_as(),
                    Some(SaleError::InvalidConfig)
                );
            }
            c.initialize(public_only(), editions(9, 1), VecM(vec![]));
            assert_eq!(c.phase(), Phase::Public(PUBLIC));
            assert_eq!(c.edition_count(), 2);
            assert_eq!(c.edition_remaining(STANDARD), 9);
            assert_eq!(
                c.try_initialize(public_only(), editions(9, 1), VecM(vec![]))
                    .unwrap_err()
                    .try_as(),
                Some(SaleError::AlreadyInitialized)
            );
        })
    })
    .assert_success();
}

pub fn payment_rollback(code: Code) {
    let t = Fixture::new(code, 2, 1, &[]);
    let sale = t.sale;
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |c, nft, token| {
        token.adjust_allowance(&sale, PUBLIC.price);
        // The debit fails after the ERC20 has spent the allowance.
        assert_eq!(
            c.try_mint(GOLD, 0, PUBLIC.price).unwrap_err().try_as(),
            Some(ERC20Error::TooLarge)
        );
        assert_eq!(token.allowance(&BOB, &sale), PUBLIC.price);
        assert_eq!(c.remaining(), 2);
        assert_eq!(c.edition_remaining(GOLD), 1);
        assert_eq!(nft.balance_of(&BOB), 0);
        assert_eq!(token.get_balance_of(&TREASURY), 0);
    })
    .assert_success();
    t.tx(CREATOR, |_, _, token| token.mint(&BOB, PUBLIC.price))
        .assert_success();
    t.block(PUBLIC.opens_at);
    let purchase = t.tx(BOB, |c, _, _| c.mint(GOLD, 0, PUBLIC.price));
    purchase.assert_success();
    assert_eq!(purchase.filter_events::<Purchased>(&sale).len(), 1);
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |c, nft, token| {
        assert_eq!(c.remaining(), 1);
        assert_eq!(nft.balance_of(&BOB), 1);
        assert_eq!(token.get_balance_of(&TREASURY), PUBLIC.price);
        assert_eq!(token.allowance(&BOB, &sale), 0);
    })
    .assert_success();
}

pub fn shared_allowance(code: Code) {
    let supply = 2;
    let t = Fixture::new(code, supply, 1, &[]);
    let sale = t.sale;
    let funds = 2 * PUBLIC.price;
    t.tx(CREATOR, |_, _, token| token.mint(&ALICE, funds))
        .assert_success();
    t.tx(ALICE, |_, _, token| {
        token.adjust_allowance(&sale, PUBLIC.price)
    })
    .assert_success();
    t.block(PUBLIC.opens_at);

    // Both orders fit the snapshot. Only their combined allowance spend conflicts.
    t.tx(ALICE, |c, _, _| c.mint(GOLD, 0, PUBLIC.price))
        .assert_success();
    t.tx(ALICE, |c, _, _| c.mint(STANDARD, 1, PUBLIC.price))
        .assert_commit_failed_nondeterministically();
    t.block(PUBLIC.opens_at);
    t.tx(ALICE, |c, nft, token| {
        assert_eq!(nft.owner_of(&c.token_id(&ALICE, 0)), ALICE);
        assert_eq!(c.token(&c.token_id(&ALICE, 1)), None);
        assert_eq!(nft.balance_of(&ALICE), 1);
        assert_eq!(c.remaining(), 1);
        assert_eq!(c.edition_remaining(GOLD), 0);
        assert_eq!(c.edition_remaining(STANDARD), supply);
        assert_eq!(token.get_balance_of(&ALICE), funds - PUBLIC.price);
        assert_eq!(token.get_balance_of(&TREASURY), PUBLIC.price);
        assert_eq!(token.allowance(&ALICE, &sale), 0);
    })
    .assert_success();
}

pub fn sellout(code: Code) {
    let t = Fixture::new(code, 2, 1, &[ALICE, BOB, CAROL]);
    t.block(PUBLIC.opens_at);
    t.tx(ALICE, |c, _, _| c.mint(GOLD, 0, PUBLIC.price))
        .assert_success();
    t.tx(BOB, |c, _, _| c.mint(GOLD, 0, PUBLIC.price))
        .assert_commit_failed_nondeterministically();
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |c, _, _| {
        assert_eq!(
            c.try_mint(GOLD, 0, PUBLIC.price).unwrap_err().try_as(),
            Some(SaleError::EditionSoldOut)
        );
        assert_eq!(
            c.try_mint(c.edition_count(), 0, PUBLIC.price)
                .unwrap_err()
                .try_as(),
            Some(SaleError::UnknownEdition)
        );
        c.mint(STANDARD, 0, PUBLIC.price);
    })
    .assert_success();
    t.block(PUBLIC.opens_at);
    t.tx(CAROL, |c, _, _| {
        assert_eq!(c.edition_remaining(STANDARD), 1);
        assert_eq!(
            c.try_mint(STANDARD, 0, PUBLIC.price).unwrap_err().try_as(),
            Some(SaleError::SoldOut)
        );
    })
    .assert_success();
}

pub fn concurrent_transfers(code: Code) {
    let t = Fixture::new(code, 10, 1, &[ALICE]);
    t.block(PUBLIC.opens_at);
    let mint = t.tx(ALICE, |c, _, _| {
        (
            c.mint(GOLD, 0, PUBLIC.price),
            c.mint(STANDARD, 1, PUBLIC.price),
        )
    });
    mint.assert_success();
    let (a, b) = mint.assert_return_as::<(TokenId, TokenId)>();
    t.block(PUBLIC.opens_at);
    let send = |id| t.tx(ALICE, |_, nft, _| nft.transfer_from(&ALICE, &BOB, &id));
    send(a).assert_success();
    send(a).assert_commit_failed_nondeterministically();
    send(b).assert_success();
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |_, nft, _| {
        assert_eq!((nft.balance_of(&ALICE), nft.balance_of(&BOB)), (0, 2));
        assert_eq!((nft.owner_of(&a), nft.owner_of(&b)), (BOB, BOB));
    })
    .assert_success();
}

pub fn approvals(code: Code) {
    let t = Fixture::new(code, 10, 1, &[ALICE]);
    t.block(PUBLIC.opens_at);
    let payment = t.payment;
    let mint = t.tx(ALICE, |c, nft, _| {
        let id = c.mint(STANDARD, 0, PUBLIC.price);
        nft.approve(&BOB, &id);
        id
    });
    mint.assert_success();
    let id = mint.assert_return_as::<TokenId>();
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |_, nft, _| {
        // The ERC20 has no ERC721 receiver hook.
        assert_eq!(
            nft.try_safe_transfer_from(&ALICE, &payment, &id, Default::default())
                .unwrap_err()
                .try_as(),
            Some(ERC721Error::InvalidReceiver)
        );
        assert_eq!(nft.owner_of(&id), ALICE);
        assert_eq!(nft.get_approved(&id), BOB);
        nft.transfer_from(&ALICE, &CAROL, &id);
        assert_eq!(nft.get_approved(&id), *CONTRACT_ADDR_ZERO);
    })
    .assert_success();
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |_, nft, _| {
        assert_eq!(
            nft.try_transfer_from(&CAROL, &ALICE, &id)
                .unwrap_err()
                .try_as(),
            Some(ERC721Error::InsufficientApproval)
        );
    })
    .assert_success();
    t.tx(CAROL, |_, nft, _| nft.set_approval_for_all(&BOB, true))
        .assert_success();
    t.block(PUBLIC.opens_at);
    t.tx(BOB, |_, nft, _| {
        nft.transfer_from(&CAROL, &ALICE, &id);
        assert_eq!(nft.owner_of(&id), ALICE);
    })
    .assert_success();
}
