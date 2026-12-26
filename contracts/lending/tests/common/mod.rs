use lending::oracle::{OracleClient, Quote, now};
pub use lending::{
    ASSETS, Config, Error, LendingClient, Position, Settlement,
    accounting::{ONE, YEAR},
};
use std::time::Instant;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Map, Value, deletable::Deletable};
pub use thruput_sdk::*;

pub const START: u64 = 4_000_000_000;
pub const USDC: u32 = 0;
pub const ETH: u32 = 1;
pub const BTC: u32 = 2;
pub const USD: u128 = 1_000_000;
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
        assert_eq!(get_caller(), ADMIN);
        self.quotes.at_mut(asset).delete_exclusive();
    }

    pub fn publish(&mut self, asset: &ContractAddress, quote: Quote) {
        assert_eq!(get_caller(), ADMIN);
        self.quotes.at_mut(asset).set_exclusive(&quote);
    }
}

#[derive(Clone, Copy)]
pub struct Setup {
    pub pool: Address<LendingClient>,
    pub tokens: [Address<ERC20Client>; ASSETS],
    pub feed: Address<(OracleClient, PricesClient)>,
}

impl Setup {
    pub fn token(&self, asset: u32) -> Address<ERC20Client> {
        self.tokens[asset as usize]
    }

    pub fn price(&self, id: u32, micros: u64, seconds: u64) {
        let asset = *self.token(id);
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
                for (asset, dollars) in [(USDC, 1), (ETH, 10), (BTC, 20)] {
                    s.price(asset, dollars * 1_000_000, now());
                }
                pool.client().initialize(Config {
                    tokens,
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

// Ten atoms per token so the example can pay out exactly 1.5 ETH.
pub fn mutual_loans() {
    let t = Test::new(2);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ADMIN, |s, _| s.price(ETH, 2_000_000_000, START))
        .assert_success();
    t.tx(ALICE, |_, c| {
        c.supply(ETH, 50, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.supply(USDC, 200_000, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.health(&ALICE).available, 70_000 * USD);
        c.borrow(USDC, 60_000);
    })
    .assert_success();
    t.tx(BOB, |_, c| c.borrow(ETH, 50)).assert_success();
    t.tx(ADMIN, |s, _| s.price(ETH, 1_400_000_000, START))
        .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.reserve(ETH).rate_bps, 2000);
        assert_eq!(c.reserve(USDC).rate_bps, 740);
        assert_eq!(c.health(&ALICE).liquidation_limit, 56_000 * USD);
        let fill = c.liquidate(&ALICE, USDC, ETH, 20_000, 15 * ONE);
        assert_eq!((fill.paid, fill.seized_shares), (20_000, 15 * ONE));
        assert_eq!(c.health(&ALICE).debt, 40_000 * USD);
        assert_eq!(c.health(&CAROL).available, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| assert_eq!(c.repay(ETH, 20), 20))
        .assert_success();
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_redeem(ETH, 15 * ONE, 0).unwrap_err().try_as(),
            Some(Error::InsufficientCash)
        );
        assert_eq!(c.receipts(&CAROL, ETH), 15 * ONE);
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_redeem(ETH, 15 * ONE, 16).unwrap_err().try_as(),
            Some(Error::Slippage)
        );
        assert_eq!(c.redeem(ETH, 15 * ONE, 15), 15);
    })
    .assert_success();
    t.tx(CAROL, |_, c| {
        c.redeem(ETH, 15 * ONE, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ADMIN, |s, c| {
        let eth = c.reserve(ETH);
        assert_eq!((eth.cash, eth.debt, eth.shares), (5, 30, 35 * ONE));
        assert_eq!(eth.shares, c.position(&ALICE).shares[ETH as usize]);
        assert_eq!(c.receipts(&CAROL, ETH), 0);
        assert_eq!(s.token(ETH).client().get_balance_of(&CAROL), 1_000_015);
        assert_eq!(s.token(USDC).client().get_balance_of(&CAROL), 980_000);
    })
    .assert_success();
    // Another $600 payment leaves 3.05 ETH. Rounding to 3 ETH would allow
    // a third liquidation even though the debt is below the $3,416 limit.
    t.tx(CAROL, |_, c| {
        c.liquidate(&ALICE, USDC, ETH, 6000, 0);
        let health = c.health(&ALICE);
        assert_eq!(health.collateral, 42_700 * USD);
        assert_eq!(health.debt, 34_000 * USD);
        assert_eq!(health.liquidation_limit, 34_160 * USD);
        assert_eq!(
            c.try_liquidate(&ALICE, USDC, ETH, 34_000, 0)
                .unwrap_err()
                .try_as(),
            Some(Error::NotLiquidatable)
        );
    })
    .assert_success();
}

pub fn cascading_losses() {
    let supplier = users(1)[0];
    let t = Test::new(5);
    t.fund(&[ALICE, BOB, CAROL, ADMIN, supplier]);
    t.tx(ALICE, |_, c| {
        c.supply(USDC, 400, 0);
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.supply(ETH, 100, 0);
    })
    .assert_success();
    t.tx(ADMIN, |_, c| {
        c.supply(BTC, 10, 0);
    })
    .assert_success();
    t.tx(CAROL, |_, c| {
        c.supply(BTC, 4, 0);
        c.supply(USDC, 1, 0);
    })
    .assert_success();
    t.tx(supplier, |_, c| {
        c.supply(BTC, 1, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| {
        c.borrow(USDC, 400);
        c.borrow(BTC, 15);
        assert_eq!(c.health(&BOB).available, 0);
    })
    .assert_success();
    t.tx(ADMIN, |s, c| {
        c.borrow(ETH, 14);
        s.price(ETH, 1_000_000, START);
    })
    .assert_success();
    t.tx(CAROL, |_, c| c.borrow(ETH, 5)).assert_success();
    t.block(START);
    // Borrow first: the BTC shares back the loan, so BTC cannot take a loss.
    t.tx(ADMIN, |_, c| {
        c.borrow(ETH, 1);
        assert_eq!(
            c.try_liquidate(&BOB, USDC, ETH, 400, 0)
                .unwrap_err()
                .try_as(),
            Some(Error::CollateralConflict)
        );
    })
    .assert_success();
    t.tx(CAROL, |_, c| {
        c.liquidate(&BOB, USDC, ETH, 400, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    // Liquidate first: neither a loan nor a withdrawal can rely on the old BTC price.
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.try_write_off(&ADMIN).unwrap_err().try_as(),
            Some(Error::NotLiquidatable)
        );
        let fill = c.liquidate(&BOB, USDC, ETH, 400, 100 * ONE);
        assert_eq!(fill.paid, 96);
        assert_eq!(fill.losses, [304, 0, 15]);
        assert_eq!(
            c.try_borrow(ETH, 1).unwrap_err().try_as(),
            Some(Error::CollateralConflict)
        );
        assert_eq!(
            c.try_withdraw(USDC, ONE, 1).unwrap_err().try_as(),
            Some(Error::CollateralConflict)
        );
        assert_eq!(c.supply(USDC, 1, 0), ONE);
    })
    .assert_success();
    t.tx(ADMIN, |_, c| c.borrow(ETH, 1))
        .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.position(&BOB), Position::default());
        assert_eq!(c.reserve(USDC).losses, 304);
        assert_eq!(
            c.try_supply(BTC, 1, 0).unwrap_err().try_as(),
            Some(Error::NoAssets)
        );
        assert_eq!(c.health(&ADMIN).collateral, 0);
        assert_eq!(c.write_off(&ADMIN), [0, 15, 0]);
    })
    .assert_success();
    // Carol's BTC is worthless. Her ETH receipts cannot back her ETH loan.
    t.tx(BOB, |_, c| {
        let fill = c.liquidate(&CAROL, ETH, USDC, 5, 2 * ONE);
        assert_eq!(fill.paid, 1);
        assert_eq!(fill.losses, [0, 4, 0]);
    })
    .assert_success();
    t.tx(supplier, |s, c| {
        assert_eq!(
            c.try_withdraw(BTC, ONE, 1).unwrap_err().try_as(),
            Some(Error::Slippage)
        );
        assert_eq!(c.withdraw(BTC, ONE, 0), 0);
        assert_eq!(s.token(BTC).client().get_balance_of(&supplier), 999_999);
    })
    .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(c.position(&supplier), Position::default());
        assert_eq!(c.position(&ADMIN), Position::default());
        assert_eq!(c.position(&CAROL), Position::default());
        assert_eq!(c.reserve(BTC).shares, 0);
        assert_eq!(c.redeem(ETH, 100 * ONE, 81), 81);
    })
    .assert_success();
}

pub fn lifecycle() {
    let t = Test::new(10);
    t.fund(&[ALICE, BOB]);
    t.tx(ALICE, |_, c| {
        assert_eq!(c.supply(USDC, 200_000, 0), 200_000 * ONE)
    })
    .assert_success();
    t.tx(BOB, |_, c| {
        c.supply(ETH, 10_000, 0);
        c.supply(BTC, 5_000, 0);
        assert_eq!(c.health(&BOB).available, 140_000 * USD);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| c.borrow(USDC, 100_000)).assert_success();
    t.block(START + u64::try_from(YEAR).unwrap());
    t.tx(BOB, |_, c| {
        let reserve = c.reserve(USDC);
        assert_eq!((reserve.debt, reserve.cash), (111_000, 100_000));
        assert_eq!(c.repay(USDC, 50_000), 50_000);
        assert_eq!(c.repay(USDC, u128::MAX), 61_001);
        assert_eq!(c.withdraw(ETH, 10_000 * ONE, 0), 10_000);
        assert_eq!(c.withdraw(BTC, 5_000 * ONE, 0), 5_000);
    })
    .assert_success();
    t.block(START + u64::try_from(YEAR).unwrap());
    t.tx(ALICE, |s, c| {
        assert_eq!(c.position(&BOB), Position::default());
        assert_eq!(c.withdraw(USDC, 200_000 * ONE, 0), 211_001);
        assert_eq!(s.token(USDC).client().get_balance_of(&ALICE), 1_011_001);
        assert_eq!(c.reserve(USDC).cash, 0);
    })
    .assert_success();
}

pub fn loan() -> Test {
    let t = Test::new(10);
    t.fund(&[ALICE, BOB, CAROL]);
    t.tx(ALICE, |_, c| {
        c.supply(USDC, 10_000, 0);
    })
    .assert_success();
    t.block(START);
    t.tx(BOB, |_, c| {
        c.supply(ETH, 1000, 0);
        c.borrow(USDC, 6300);
    })
    .assert_success();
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
    let later = START + u64::try_from(YEAR).unwrap();
    t.block(later);
    t.tx(BOB, |_, c| assert_eq!(c.repay(USDC, u128::MAX), 7141))
        .assert_success();
    t.block(later);
    check_redeposit(&t, later, 10_841, remainder, first);

    let t = loan();
    t.tx(ADMIN, |s, _| s.price(ETH, 4_200_000, START))
        .assert_success();
    t.block(START);
    t.tx(CAROL, |_, c| {
        assert_eq!(
            c.liquidate(&BOB, USDC, ETH, u128::MAX, 1000 * ONE).losses[USDC as usize],
            2300
        );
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
                assert_eq!(c.withdraw(USDC, shares - remainder, 0), assets - remainder);
            }
            assert_eq!(c.supply(USDC, assets, 0), shares);
        })
        .assert_success();
    }
    t.block(time);
    for owner in [ALICE, CAROL] {
        t.tx(owner, |_, c| {
            assert_eq!(c.withdraw(USDC, shares, assets), assets)
        })
        .assert_success();
    }
}

pub fn crash() {
    let t = loan();
    t.tx(ADMIN, |s, _| {
        s.price(ETH, 7_500_000, START);
        PricesClient::at(&s.feed).remove(&s.token(BTC));
    })
    .assert_success();
    // A separate transaction still sees the old price.
    t.tx(CAROL, |_, c| {
        assert_eq!(c.health(&BOB).liquidation_limit, 8000 * USD);
        assert_eq!(
            c.try_liquidate(&BOB, USDC, ETH, 3000, 0)
                .unwrap_err()
                .try_as(),
            Some(Error::NotLiquidatable)
        );
    })
    .assert_success();
    t.block(START);
    // Bob cannot introduce a missing price to block liquidation.
    t.tx(BOB, |_, c| {
        assert_eq!(
            c.try_supply(BTC, 1, 0).unwrap_err().try_as(),
            Some(Error::InvalidPrice)
        );
    })
    .assert_success();
    t.block(START);
    let fill = t.tx(CAROL, |_, c| {
        assert_eq!(c.health(&BOB).liquidation_limit, 6000 * USD);
        assert_eq!(
            c.try_liquidate(&BOB, USDC, ETH, 3000, 420 * ONE + 1)
                .unwrap_err()
                .try_as(),
            Some(Error::Slippage)
        );
        assert_eq!(
            c.liquidate(&BOB, USDC, ETH, 3000, 420 * ONE),
            Settlement {
                paid: 3000,
                seized_shares: 420 * ONE,
                losses: [0; ASSETS]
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
        c.liquidate(&BOB, USDC, ETH, 3000, 0);
    })
    .assert_commit_failed_nondeterministically();
    t.tx(BOB, |_, c| {
        c.repay(USDC, 6300);
    })
    .assert_commit_failed_nondeterministically();
    t.block(START);
    t.tx(ADMIN, |s, c| {
        assert_eq!(c.reserve(USDC).debt, 3300);
        assert_eq!(c.reserve(USDC).cash, 6700);
        assert_eq!(c.position(&BOB).shares[ETH as usize], 580 * ONE);
        assert_eq!(c.receipts(&CAROL, ETH), 420 * ONE);
        assert_eq!(c.receipts(&ALICE, ETH), 0);
        assert_eq!(s.token(ETH).client().get_balance_of(&CAROL), 1_000_000);
        assert_eq!(s.token(ETH).client().get_balance_of(&s.pool), 1000);
        assert_eq!(s.token(USDC).client().get_balance_of(&CAROL), 997_000);
        assert_eq!(c.health(&BOB).liquidation_limit, 3480 * USD);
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
        c.supply(USDC, total, 0);
        c.supply(BTC, u128::from(n) * 1000, 0);
    })
    .assert_success();
    for &who in &owners {
        t.tx(who, |_, c| {
            c.supply(ETH, 1000, 0);
        })
        .assert_success();
    }
    t.block(START);
    t.tx(ALICE, |_, c| c.borrow(ETH, u128::from(n) * 1000))
        .assert_success();
    for &who in &owners {
        t.tx(who, |_, c| c.borrow(USDC, 6300)).assert_success();
    }
    t.block(START);
    t.tx(ADMIN, |s, _| s.price(ETH, 7_500_000, START))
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
                let fill = s.pool.client().liquidate(who, USDC, ETH, 3000, 420 * ONE);
                assert_eq!(fill.seized_shares, 420 * ONE);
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
        let reserve = c.reserve(USDC);
        assert_eq!(reserve.cash, 3000 * committed);
        assert_eq!(
            s.token(USDC).client().allowance(&CAROL, &s.pool),
            1_000_000 - i128::try_from(reserve.cash).unwrap()
        );
        assert_eq!(reserve.cash + reserve.debt, total);
        assert_eq!(
            s.token(USDC).client().get_balance_of(&s.pool),
            i128::try_from(reserve.cash).unwrap()
        );
        assert_eq!(s.token(ETH).client().get_balance_of(&s.pool), 0);
        assert_eq!(c.reserve(ETH).cash, 0);
        assert_eq!(c.receipts(&CAROL, ETH), 420 * ONE * committed);
        assert_eq!(c.position(&CAROL), Position::default());
        let mut shares = c.receipts(&CAROL, ETH);
        let mut units = 0;
        for owner in &owners {
            let position = c.position(owner);
            shares += position.shares[ETH as usize];
            units += position.units[USDC as usize];
        }
        assert_eq!(shares, c.reserve(ETH).shares);
        assert_eq!(units, reserve.units);
        assert_eq!(
            s.token(USDC).client().get_balance_of(&CAROL),
            1_000_000 - i128::try_from(reserve.cash).unwrap()
        );
    })
    .assert_success();
}
