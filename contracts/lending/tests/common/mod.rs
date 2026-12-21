use lending::oracle::{OracleClient, Quote, now};
pub use lending::{
    Config, Error, LendingClient, Position, Settlement,
    accounting::{ONE, YEAR},
};
use std::time::Instant;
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
    payment: Value<u128>,
}

#[contract(interface = "Oracle", client = PricesClient)]
impl Prices {
    // Contention control: even identical payments conflict on this shared cell.
    pub fn record_payment_exclusive(&mut self, paid: u128) {
        self.payment.set_exclusive(&paid);
    }
    pub fn price(&self, asset: &ContractAddress) -> Option<Quote> {
        self.quotes.at(asset).try_get().none_if_missing()
    }
    pub fn remove(&mut self, asset: &ContractAddress) {
        use thruput_sdk::storage::deletable::Deletable;
        assert_eq!(get_caller(), ADMIN);
        self.quotes.at_mut(asset).delete_exclusive();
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
    pub fn new(slots: u32) -> Self {
        let env = TestEnvironment::new(None);
        env.advance_block_at(at(START));
        let token = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let prices = ContractHash::<(OracleClient, PricesClient)>::of_mock(
            &env.register_mock(Prices::__mock),
        );
        let hash = super::lending_hash(&env);
        // Storage belongs to the contract that writes it. Fund the predicted
        // addresses before deployment, as in the swap examples.
        let funding = 1_000_000_000;
        env.setup_grant_storage_tokens(&ADMIN, funding);
        let targets = env.transact(|tx| {
            tx.call(&ADMIN).run(|| {
                let nonce = |i| DeployNonce::new([i; 32].into());
                [
                    *token.deploy_address(&nonce(1)),
                    *token.deploy_address(&nonce(2)),
                    *token.deploy_address(&nonce(3)),
                    *prices.deploy_address(&nonce(4)),
                    *hash.deploy_address(&nonce(5)),
                ]
            })
        });
        targets.assert_success();
        for addr in targets.assert_return_as::<[ContractAddress; 5]>() {
            env.setup_grant_storage_tokens(&addr, funding);
        }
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

pub fn users(n: u8) -> Vec<ContractAddress> {
    (0..n).map(|i| ContractAddress::new([10 + i; 32])).collect()
}

pub fn lifecycle() {
    let t = Test::new(10);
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

pub fn loan() -> Test {
    let t = Test::new(10);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(10_000, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.pledge(0, 1000)).assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(6300)).assert_success();
    t.block(START);
    t
}

pub fn last_redemption() {
    for remainder in [1, 0] {
        for first in [ALICE, CAROL] {
            redeposit_after_interest_and_loss(remainder, first);
        }
    }
}

fn redeposit_after_interest_and_loss(remainder: u128, first: ContractAddress) {
    let t = loan();
    let later = START + YEAR as u64;
    t.block(later);
    t.tx(BOB, |_, c| assert_eq!(c.repay(u128::MAX), 7141))
        .assert_success();
    t.block(later);
    check_redeposit(&t, later, 10_841, remainder, first);

    let t = loan();
    t.tx(ADMIN, |s, _| s.price(1, 4_200_000, START))
        .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.liquidate(&BOB, 0, u128::MAX, 1000).loss, 2300);
    })
    .assert_success();
    t.block(START);
    check_redeposit(&t, START, 7700, remainder, first);
}

fn check_redeposit(t: &Test, time: u64, assets: u128, remainder: u128, first: ContractAddress) {
    let shares = 10_000 * ONE;
    let second = if first == ALICE { CAROL } else { ALICE };
    for owner in [first, second] {
        t.tx(owner, |_, c| {
            if owner == ALICE {
                assert_eq!(c.withdraw(shares - remainder, 0), assets - remainder);
            }
            assert_eq!(c.supply(assets, 0), shares);
        })
        .assert_success();
    }
    t.block(time);
    for owner in [ALICE, CAROL] {
        t.tx(owner, |_, c| assert_eq!(c.withdraw(shares, assets), assets))
            .assert_success();
    }
}

pub fn crash() {
    let t = loan();
    t.tx(ADMIN, |s, _| s.price(1, 7_500_000, START))
        .assert_success();
    // A separate transaction still sees the old price.
    t.tx(CAROL, |_, c| {
        assert_eq!(c.health(&BOB).liquidation_limit, 8000);
        assert_eq!(
            c.try_liquidate(&BOB, 0, 3000, 0).unwrap_err().try_as(),
            Some(Error::NotLiquidatable)
        );
    })
    .assert_success();
    t.block(START);
    let fill = t.tx(CAROL, |_, c| {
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
    });
    fill.assert_success();
    assert_eq!(
        fill.filter_events::<lending::Liquidated>(&t.setup.pool)
            .len(),
        1
    );
    assert_eq!(
        fill.filter_events::<lending::PositionChanged>(&t.setup.pool)
            .len(),
        1
    );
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

#[derive(Debug, PartialEq)]
enum Writes {
    ExtraExclusive,
    MarketOnly,
}

pub fn storm(n: u8) {
    liquidations(n, Writes::ExtraExclusive);
    liquidations(n, Writes::MarketOnly);
}

fn liquidations(n: u8, writes: Writes) {
    let t = Test::new(u32::from(n) + 1);
    let owners = users(n);
    t.fund(&owners);
    t.fund(&[ALICE, CAROL]);
    let total = u128::from(n) * 6300;
    t.tx(ALICE, |_, c| {
        c.supply(total, 0);
    })
    .assert_success();
    for &who in &owners {
        t.tx(who, |_, c| c.pledge(0, 1000)).assert_success();
    }
    t.block(START);
    for &who in &owners {
        t.tx(who, |_, c| c.borrow(6300)).assert_success();
    }
    t.block(START);
    t.tx(ADMIN, |s, _| s.price(1, 7_500_000, START))
        .assert_success();
    t.block(START);
    let start = Instant::now();
    let mut committed = 0u128;
    let mut gas = 0u64;
    let mut peak = 0;
    for who in &owners {
        let s = t.setup;
        let r = t.env.transact(|tx| {
            tx.call(&CAROL).run(|| {
                let before = stats::gas_remaining();
                let fill = s.pool.client().liquidate(who, 0, 3000, 420);
                assert_eq!(fill.seized, 420);
                let used = before - stats::gas_remaining();
                if writes == Writes::ExtraExclusive {
                    PricesClient::at(&s.feed).record_payment_exclusive(fill.paid);
                }
                used
            })
        });
        gas += r.assert_return_as::<u64>();
        for record in r.rv32_stack_usage_records() {
            peak = peak.max(record.bytes_used().unwrap_or(0));
        }
        if r.is_success() {
            committed += 1;
        } else {
            r.assert_commit_failed_nondeterministically();
        }
    }
    println!(
        "writes={writes:?} committed={committed}/{n} elapsed={:?} gas_per_attempt={} peak_stack={peak}",
        start.elapsed(),
        gas / u64::from(n)
    );
    let expected = match writes {
        Writes::ExtraExclusive => 1,
        Writes::MarketOnly => n.into(),
    };
    assert_eq!(committed, expected);
    t.block(START);
    t.tx(ADMIN, |s, c| {
        let m = c.market();
        assert_eq!(m.cash, 3000 * committed);
        assert_eq!(m.assets(), total);
        assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), m.cash as i128);
        assert_eq!(
            s.tokens[1].client().get_balance_of(&CAROL),
            1_000_000 + 420 * committed as i128
        );
    })
    .assert_success();
}
