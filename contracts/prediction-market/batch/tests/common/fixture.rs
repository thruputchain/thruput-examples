pub use prediction_market_batch::{
    BatchMarketClient, Config, OrderId, Outcome, Side,
    Side::{No, Yes},
};
use thruput_erc20_if::ERC20Client;
pub use thruput_sdk::*;

pub const ADMIN: ContractAddress = ContractAddress::new([1; 32]);
pub const INITIAL: i128 = 100_000_000;

pub struct Test {
    pub env: TestEnvironmentHandle,
    pub market: Address<BatchMarketClient>,
    pub token: Address<ERC20Client>,
}

impl Test {
    pub fn new(users: &[ContractAddress]) -> Self {
        let env = TestEnvironment::new(None);
        let token_hash = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let market_hash = crate::register_market(&env);
        let token_nonce = DeployNonce::new([1; 32].into());
        let market_nonce = DeployNonce::new([2; 32].into());
        env.setup_grant_storage_tokens(&ADMIN, 1_000_000_000);
        let addresses = env.transact(|tx| {
            tx.call(&ADMIN).run(|| {
                [
                    *token_hash.deploy_address(&token_nonce),
                    *market_hash.deploy_address(&market_nonce),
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
                let market = market_hash.deploy(&market_nonce);
                let close = get_block_height().as_blocks() + 8;
                market.client().initialize(Config {
                    question: "Will the home team win in regulation?".try_into().unwrap(),
                    collateral: token,
                    resolver: ADMIN,
                    window_len: 5,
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

    pub fn tx<R: WriteXDR>(
        &self,
        who: ContractAddress,
        f: impl FnOnce(BatchMarketClient, ERC20Client) -> R + std::panic::UnwindSafe,
    ) -> TransactResult {
        let (market, token) = (self.market, self.token);
        self.env.transact(|tx| {
            tx.call(&who)
                .run(move || f(market.client(), token.client()))
        })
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

    pub fn submit(
        &self,
        owner: ContractAddress,
        side: Side,
        limit: u32,
        quantity: i128,
    ) -> OrderId {
        let tx = self.tx(owner, |m, _| m.submit(0, side, limit, quantity));
        tx.assert_success();
        tx.assert_return_as()
    }
}
