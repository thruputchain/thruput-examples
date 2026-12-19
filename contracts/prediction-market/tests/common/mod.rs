pub use prediction_market::{
    Bid, Config, Error, Outcome, PredictionMarketClient,
    Side::{No, Yes},
};
use thruput_erc20_if::ERC20Client;
pub use thruput_sdk::*;

pub const ADMIN: ContractAddress = ContractAddress::new([1; 32]);
pub const ALICE: ContractAddress = ContractAddress::new([2; 32]);
pub const BOB: ContractAddress = ContractAddress::new([3; 32]);
pub const CAROL: ContractAddress = ContractAddress::new([4; 32]);
pub const INITIAL: i128 = 10_000;
pub const BID: Bid = Bid {
    maker: ALICE,
    side: Yes,
    price: 62,
};

pub struct Test {
    pub env: TestEnvironmentHandle,
    pub market: Address<PredictionMarketClient>,
    pub token: Address<ERC20Client>,
}

impl Test {
    pub fn new(guest: bool, users: &[ContractAddress]) -> Self {
        let env = TestEnvironment::new(None);
        let token_hash = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let hash: ContractHash<PredictionMarketClient> = if guest {
            let artifact = load_rv32_contract("../../target/thruput/prediction_market.rv32a");
            ContractHash::new(env.setup_create_contract(&artifact))
        } else {
            ContractHash::of_mock(&prediction_market::register_mock_contract(&env))
        };
        let token_nonce = DeployNonce::new([1; 32].into());
        let market_nonce = DeployNonce::new([2; 32].into());
        env.setup_grant_storage_tokens(&ADMIN, 1_000_000_000);
        let addresses = env.transact(|tx| {
            tx.call(&ADMIN).run(|| {
                [
                    *token_hash.deploy_address(&token_nonce),
                    *hash.deploy_address(&market_nonce),
                ]
            })
        });
        addresses.assert_success();
        for addr in addresses.assert_return_as::<[ContractAddress; 2]>() {
            env.setup_grant_storage_tokens(&addr, 1_000_000_000);
        }
        let init = env.transact(|tx| {
            tx.call(&ADMIN).run(|| {
                let token = token_hash.deploy(&token_nonce);
                token.client().initialize(&ADMIN);
                let market = hash.deploy(&market_nonce);
                let close = get_block_height().as_blocks() + 8;
                market.client().initialize(Config {
                    question: "Will the home team win in regulation?".try_into().unwrap(),
                    collateral: token,
                    resolver: ADMIN,
                    close,
                    deadline: close + 2,
                });
                (market, token)
            })
        });
        init.assert_success();
        let (market, token) = init.assert_return_as();
        let t = Self { env, market, token };
        t.env.advance_block();
        for user in users {
            t.tx(ADMIN, |_, token| token.mint(user, INITIAL))
                .assert_success();
            t.tx(*user, |_, token| token.adjust_allowance(&market, INITIAL))
                .assert_success();
        }
        t.env.advance_block();
        t
    }

    pub fn tx(
        &self,
        who: ContractAddress,
        f: impl FnOnce(PredictionMarketClient, ERC20Client) + std::panic::UnwindSafe,
    ) -> TransactResult {
        let (m, t) = (self.market, self.token);
        self.env
            .transact(|tx| tx.call(&who).run(move || f(m.client(), t.client())))
    }

    pub fn close(&self) {
        let market = self.market;
        let blocks = self.env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| market.client().config().close - get_block_height().as_blocks())
        });
        blocks.assert_success();
        let left = blocks.assert_return_as::<i64>();
        assert!(left >= 0);
        for _ in 0..left {
            self.env.advance_block();
        }
    }
}

pub fn lifecycle(guest: bool) {
    let t = Test::new(guest, &[ALICE, BOB, CAROL]);
    let market = t.market;
    t.tx(ALICE, |m, _| m.post(Yes, 62, 10)).assert_success();
    t.env.advance_block();

    let trade = t.tx(BOB, |m, _| m.buy(BID, 6));
    trade.assert_success();
    let events = trade.filter_events::<prediction_market::Trade>(&market);
    assert_eq!(events.len(), 1);
    t.tx(CAROL, |m, _| m.post(No, 41, 3)).assert_success();
    t.env.advance_block();

    // Bob sells three of his six No shares. No additional pairs are issued.
    let bid = Bid {
        maker: CAROL,
        side: No,
        price: 41,
    };
    t.tx(BOB, |m, _| m.sell(bid, 3)).assert_success();
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.shares(&ALICE, Yes), 6);
        assert_eq!(m.shares(&BOB, No), 3);
        assert_eq!(m.shares(&CAROL, No), 3);
        assert_eq!(m.remaining(BID), 4);
        assert_eq!(m.depth(No, 41), 0);
        assert_eq!(token.get_balance_of(&market), 600 + 4 * 62);
        assert_eq!(token.get_balance_of(&BOB), INITIAL - 6 * 38 + 3 * 41);
    })
    .assert_success();

    t.close();
    t.tx(ADMIN, |m, _| {
        assert_eq!(
            m.try_post(Yes, 50, 1).unwrap_err().try_as(),
            Some(Error::Closed)
        );
        m.resolve(Outcome::No);
    })
    .assert_success();
    t.env.advance_block();
    t.tx(ALICE, |m, _| {
        m.cancel(Yes, 62, 4);
        assert_eq!(m.redeem(), 0);
    })
    .assert_success();
    for who in [BOB, CAROL] {
        t.tx(who, |m, _| assert_eq!(m.redeem(), 300))
            .assert_success();
    }
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.depth(Yes, 62), 0);
        assert_eq!(token.get_balance_of(&market), 0);
        assert_eq!(token.get_balance_of(&ALICE), INITIAL - 372);
        assert_eq!(token.get_balance_of(&BOB), INITIAL + 195);
        assert_eq!(token.get_balance_of(&CAROL), INITIAL + 177);
    })
    .assert_success();
}

/// All 65 transactions see 64 available. Check the losing transfer as well
/// as the balances that merged. Reverse the order to change who misses out.
pub fn contention(guest: bool, reverse: bool) {
    let mut users: Vec<_> = (10..=74).map(|i| ContractAddress::new([i; 32])).collect();
    if reverse {
        users.reverse();
    }
    let t = Test::new(guest, &[&[ALICE][..], &users].concat());
    let market = t.market;
    t.tx(ALICE, |m, _| m.post(Yes, 62, 64)).assert_success();
    t.env.advance_block();
    for (i, &who) in users.iter().enumerate() {
        let fill = t.tx(who, |m, _| m.buy(BID, 1));
        if i < 64 {
            fill.assert_success();
        } else {
            fill.assert_commit_failed_nondeterministically();
        }
    }
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.shares(&ALICE, Yes), 64);
        assert_eq!(m.remaining(BID), 0);
        assert_eq!(m.depth(Yes, 62), 0);
        assert_eq!(token.get_balance_of(&market), 6400);
    })
    .assert_success();
    for (i, &who) in users.iter().enumerate() {
        t.tx(who, |m, token| {
            let filled = i128::from(i < 64);
            assert_eq!(m.shares(&who, No), filled);
            assert_eq!(token.get_balance_of(&who), INITIAL - filled * 38);
            assert_eq!(token.allowance(&who, &market), INITIAL - filled * 38);
        })
        .assert_success();
    }
    println!("guest={guest} reverse={reverse} committed=64/65 collateral=6400");
}

pub fn crossing(guest: bool) {
    let t = Test::new(guest, &[ALICE, BOB]);
    let market = t.market;
    let no = Bid {
        maker: BOB,
        side: No,
        price: 43,
    };
    t.tx(ALICE, |m, _| m.post(Yes, 62, 5)).assert_success();
    t.tx(BOB, |m, _| m.post(No, 43, 4)).assert_success();
    t.env.advance_block();
    // No privileged matcher. Both fills use the very same two bids.
    for q in [1, 3] {
        t.tx(CAROL, |m, _| m.cross(BID, no, q)).assert_success();
    }
    t.env.advance_block();
    t.tx(ADMIN, |m, token| {
        assert_eq!(m.remaining(BID), 1);
        assert_eq!(m.remaining(no), 0);
        assert_eq!(m.shares(&ALICE, Yes), 4);
        assert_eq!(m.shares(&BOB, No), 4);
        assert_eq!(token.get_balance_of(&ALICE), INITIAL - 62 - 4 * 60);
        assert_eq!(token.get_balance_of(&BOB), INITIAL - 4 * 40);
        assert_eq!(token.get_balance_of(&CAROL), 0);
        assert_eq!(token.get_balance_of(&market), 462);
    })
    .assert_success();
}
