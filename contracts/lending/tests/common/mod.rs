use lending::oracle::{OracleClient, Quote, now};
pub use lending::{
    Config, LendingClient, Position,
    accounting::{ONE, YEAR},
};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Map, Value};
pub use thruput_sdk::*;

pub const START: u64 = 4_000_000_000;
pub const ADMIN: ContractAddress = ContractAddress::new([1; 32]);
pub const ALICE: ContractAddress = ContractAddress::new([2; 32]);
pub const BOB: ContractAddress = ContractAddress::new([3; 32]);
pub const CAROL: ContractAddress = ContractAddress::new([4; 32]);

#[storage(domain = "lending-test-oracle")]
struct Prices {
    quotes: Map<ContractAddress, Value<Quote>>,
    serial: Value<u128>,
}

#[contract(interface = "Oracle", client = PricesClient)]
impl Prices {
    // Benchmark control only. Force an exclusive shared cash write in the same transaction.
    pub fn record_cash(&mut self, cash: u128) {
        self.serial.set_exclusive(&cash);
    }
    pub fn price(&self, asset: &ContractAddress) -> Quote {
        self.quotes.at(asset).get()
    }
    pub fn publish(&mut self, asset: &ContractAddress, q: Quote) {
        assert_eq!(get_caller(), ADMIN);
        self.quotes.at_mut(asset).set_exclusive(&q);
    }
}

#[derive(Clone, Copy)]
pub struct Setup {
    pub pool: Address<LendingClient>,
    pub tokens: [Address<ERC20Client>; 3],
    pub feed: Address<(OracleClient, PricesClient)>,
}

impl Setup {
    pub fn serialize(&self, cash: u128) {
        PricesClient::at(&self.feed).record_cash(cash);
    }
    pub fn price(&self, i: usize, micros: u64, seconds: u64) {
        let asset = *self.tokens[i];
        PricesClient::at(&self.feed).publish(
            &asset,
            Quote {
                asset,
                micros,
                seconds,
            },
        );
    }
}

pub struct Test {
    pub env: TestEnvironmentHandle,
    pub setup: Setup,
}

fn at(seconds: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(seconds)
}

impl Test {
    pub fn new(guest: bool, slots: u32) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(at(START));
        let token = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let prices = ContractHash::<(OracleClient, PricesClient)>::of_mock(
            &env.register_mock(Prices::__mock),
        );
        let hash = if guest {
            let artifact = load_rv32_contract("../../target/thruput/lending.rv32a");
            ContractHash::new(env.setup_create_contract(&artifact))
        } else {
            ContractHash::of_mock(&env.register_mock(lending::Lending::__mock))
        };
        let r = env.transact(|tx| {
            tx.call(&ADMIN).run(|| {
                let tokens = [1, 2, 3].map(|i| token.deploy(&DeployNonce::new([i; 32].into())));
                for t in tokens {
                    t.client().initialize(&ADMIN);
                }
                let feed = prices.deploy(&DeployNonce::new([4; 32].into()));
                let pool: Address<LendingClient> = hash.deploy(&DeployNonce::new([5; 32].into()));
                let s = Setup { pool, tokens, feed };
                for (i, v) in [1, 10, 20].iter().enumerate() {
                    s.price(i, v * 1_000_000, now());
                }
                pool.client().initialize(Config {
                    base: tokens[0],
                    collateral: [tokens[1], tokens[2]],
                    oracle: feed.narrow::<OracleClient, _>(),
                    max_age: 100,
                    slots,
                });
                (pool, tokens, feed)
            })
        });
        r.assert_success();
        let (pool, tokens, feed) = r.assert_return_as();
        let t = Self {
            env,
            setup: Setup { pool, tokens, feed },
        };
        t.block(START);
        t
    }

    pub fn block(&self, seconds: u64) {
        self.env.advance_block_at(at(seconds));
    }

    pub fn tx(
        &self,
        who: ContractAddress,
        f: impl FnOnce(Setup, LendingClient) + std::panic::UnwindSafe,
    ) -> TransactResult {
        let s = self.setup;
        self.env
            .transact(|tx| tx.call(&who).run(move || f(s, s.pool.client())))
    }

    pub fn fund(&self, users: &[ContractAddress]) {
        for who in users {
            self.tx(ADMIN, |s, _| {
                for token in s.tokens {
                    token.client().mint(who, 1_000_000);
                }
            })
            .assert_success();
            self.tx(*who, |s, _| {
                for token in s.tokens {
                    token.client().adjust_allowance(&s.pool, 1_000_000);
                }
            })
            .assert_success();
        }
        self.block(START);
    }
}
