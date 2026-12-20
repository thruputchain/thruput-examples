use crate::accounting::{Error, Index, ONE, down, rate_bps, up};
use crate::oracle::{self, OracleClient};
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Balance, CapacityConstraint, Map, Value, deletable::Deletable};
use thruput_sdk::*;

type Token = Address<ERC20Client>;
pub type Collateral = [Address<ERC20Client>; 2];

const BORROW_LTV: u128 = 70;
const LIQUIDATION_LTV: u128 = 80;
const LIQUIDATION_BONUS: u128 = 5;

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pricing {
    Trade = 0,
    WriteOff = 1,
}

#[contract_type]
pub struct Config {
    pub base: Token,
    pub collateral: Collateral,
    pub oracle: Address<OracleClient>,
    pub max_age: u64,
    pub slots: u32,
}

#[contract_type]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub shares: u128,
    pub units: u128,
    pub pledged: [u64; 2],
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Market {
    pub index: Index,
    pub cash: u128,
    pub debt: u128,
    /// Total shares, including the unowned rounding reserve.
    pub shares: u128,
    pub reserve_shares: u128,
    pub units: u128,
    pub rate_bps: u128,
    pub losses: u128,
}

impl Market {
    pub fn assets(&self) -> u128 {
        self.cash.checked_add(self.debt).or_throw(Error::Overflow)
    }
    pub fn claim(&self, shares: u128) -> u128 {
        if shares == 0 {
            0
        } else {
            down(shares, self.assets(), self.shares)
        }
    }
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Health {
    pub debt: u128,
    pub borrow_limit: u128,
    pub liquidation_limit: u128,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settlement {
    pub paid: u128,
    pub seized: u64,
    pub loss: u128,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct PositionChanged<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    pub position: Position,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Liquidated<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    #[topic]
    pub liquidator: &'a ContractAddress,
    pub collateral: u32,
    pub settlement: Settlement,
}

#[storage]
pub struct Lending {
    config: Value<Config>,
    index: Value<Index>,
    positions: Map<ContractAddress, Value<Position>>,
    slots: CapacityConstraint,
    cash: CapacityConstraint,
    shares: Balance,
    reserve_shares: Value<u128>,
    units: Balance,
    share_pricing: Value<(u64, Pricing)>,
    losses: Balance,
}

fn amount(n: u128) -> i128 {
    ensure(n > 0, Error::InvalidAmount);
    i128::try_from(n).or_throw(Error::Overflow)
}

fn asset(i: u32) -> usize {
    ensure(i < 2, Error::InvalidCollateral);
    i as usize
}

fn pull(token: &Token, n: u128) {
    token
        .client()
        .transfer_from(&get_caller(), &get_current_address(), amount(n));
}

fn push(token: &Token, n: u128) {
    token.client().transfer(&get_caller(), amount(n));
}

impl Lending {
    // Equal writes merge. The checkpoint contains no transaction-specific delta.
    fn checkpoint(&mut self) -> Market {
        let m = self.market();
        self.index.set(&m.index);
        m
    }

    // Equal writes merge across transactions: many trades or many write-offs, never both.
    fn price_shares(&mut self, mode: Pricing) {
        let height = get_block_height().as_blocks() as u64;
        if let Some((block, previous)) = self.share_pricing.try_get().none_if_missing()
            && block == height
        {
            ensure(previous == mode, Error::Repricing);
            // Only our own earlier calls are visible here. After the last redemption,
            // reopening now would reset the price while concurrent suppliers use the old one.
            if mode == Pricing::Trade {
                ensure(self.shares.get() > 0, Error::Repricing);
            }
        }
        self.share_pricing.set(&(height, mode));
    }

    fn save(&mut self, owner: &ContractAddress, p: Position) {
        let mut slot = self.positions.at_mut(owner);
        let new = slot.try_get().none_if_missing().is_none();
        if p == Position::default() {
            if !new {
                slot.delete_exclusive();
                self.slots.consume_capacity(-1);
            }
        } else {
            if new {
                self.slots.consume_capacity(1);
            }
            // Even identical borrows must conflict. A shared write here would
            // record one debt while paying out twice.
            slot.set_exclusive(&p);
        }
        log_event(&PositionChanged { owner, position: p });
    }

    fn prices(cfg: &Config, p: &Position) -> (u128, [u128; 2]) {
        let base = oracle::read(&cfg.oracle, &cfg.base, cfg.max_age);
        let mut quotes = [0; 2];
        for (i, quote) in quotes.iter_mut().enumerate() {
            if p.pledged[i] > 0 {
                *quote = oracle::read(&cfg.oracle, &cfg.collateral[i], cfg.max_age);
            }
        }
        (base, quotes)
    }

    // Return the maximum whole base atoms, applying the haircut before division.
    fn limit(p: &Position, base: u128, quotes: [u128; 2], percent: u128) -> u128 {
        let [a, b] = p.pledged.map(u128::from);
        let value = (a * quotes[0])
            .checked_add(b * quotes[1])
            .or_throw(Error::Overflow);
        down(value, percent, 100 * base)
    }

    fn check(cfg: &Config, p: &Position, index: Index) {
        if p.units > 0 {
            let (base, quotes) = Self::prices(cfg, p);
            ensure(
                index.debt(p.units) <= Self::limit(p, base, quotes, BORROW_LTV),
                Error::InsufficientCollateral,
            );
        }
    }

    fn receive(&mut self, cfg: &Config, n: u128) {
        self.cash.consume_capacity(-amount(n));
        pull(&cfg.base, n);
    }

    fn pay(&mut self, cfg: &Config, m: &Market, n: u128) {
        ensure(n <= m.cash, Error::InsufficientCash);
        self.cash.consume_capacity(amount(n));
        push(&cfg.base, n);
    }
}

#[contract(throws(Error, ERC20Error), emits(PositionChanged, Liquidated))]
impl Lending {
    /// Deploy and initialize atomically. The three tokens have equal precision.
    pub fn initialize(&mut self, cfg: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            Error::AlreadyInitialized,
        );
        let [a, b] = cfg.collateral;
        ensure(
            cfg.base != Token::default()
                && a != Token::default()
                && b != Token::default()
                && a != b
                && a != cfg.base
                && b != cfg.base
                && cfg.oracle != Address::default()
                && cfg.max_age > 0
                && cfg.slots > 0,
            Error::InvalidConfiguration,
        );
        self.config.set_exclusive(&cfg);
        self.slots.set_capacity(cfg.slots.into());
        self.index.set(&Index {
            value: ONE,
            seconds: oracle::now(),
        });
    }

    pub fn config(&self) -> Config {
        self.config.get()
    }

    pub fn position(&self, owner: &ContractAddress) -> Position {
        self.positions
            .at(owner)
            .try_get()
            .none_if_missing()
            .unwrap_or_default()
    }

    pub fn market(&self) -> Market {
        let cash = self.cash.get_remaining_capacity() as u128;
        let supplied = self.shares.get() as u128;
        let units = self.units.get() as u128;
        let index = self.index.get().accrue(oracle::now(), cash, units);
        let debt = index.book(units);
        // Concurrent final redemptions each round down. When nobody owns
        // shares, assign any remainder to the pool before pricing new deposits.
        let reserve_shares = if supplied == 0 {
            cash.checked_add(debt)
                .and_then(|n| n.checked_mul(ONE))
                .or_throw(Error::Overflow)
        } else {
            self.reserve_shares.get()
        };
        let shares = supplied
            .checked_add(reserve_shares)
            .or_throw(Error::Overflow);
        Market {
            reserve_shares,
            index,
            cash,
            shares,
            units,
            debt,
            rate_bps: rate_bps(cash, debt),
            losses: self.losses.get() as u128,
        }
    }

    /// Deposit base atoms, minting a proportional claim on cash and loans.
    pub fn supply(&mut self, n: u128, min_shares: u128) -> u128 {
        let cfg = self.config.get();
        self.price_shares(Pricing::Trade);
        let m = self.checkpoint();
        let owner = get_caller();
        let mut p = self.position(&owner);
        if m.shares == m.reserve_shares {
            self.reserve_shares.set(&m.reserve_shares);
        }
        let shares = if m.shares == 0 {
            n.checked_mul(ONE).or_throw(Error::Overflow)
        } else {
            down(n, m.shares, m.assets())
        };
        ensure(shares >= min_shares, Error::Slippage);
        self.shares.increase(amount(shares));
        p.shares = p.shares.checked_add(shares).or_throw(Error::Overflow);
        self.save(&owner, p);
        self.receive(&cfg, n);
        shares
    }

    /// Redeem shares for base atoms. Deposits are never pledged.
    pub fn withdraw(&mut self, shares: u128, min_amount: u128) -> u128 {
        let cfg = self.config.get();
        self.price_shares(Pricing::Trade);
        let m = self.checkpoint();
        let owner = get_caller();
        let mut p = self.position(&owner);
        p.shares = p.shares.checked_sub(shares).or_throw(Error::InvalidAmount);
        let n = m.claim(shares);
        ensure(n >= min_amount, Error::Slippage);
        self.shares.decrease(amount(shares));
        self.save(&owner, p);
        self.pay(&cfg, &m, n);
        n
    }

    /// Escrow collateral 0 or 1. Neither earns base interest.
    pub fn pledge(&mut self, i: u32, n: u64) {
        let cfg = self.config.get();
        let i = asset(i);
        let owner = get_caller();
        let mut p = self.position(&owner);
        p.pledged[i] = p.pledged[i].checked_add(n).or_throw(Error::Overflow);
        self.save(&owner, p);
        pull(&cfg.collateral[i], n.into());
    }

    /// Return collateral while maintaining the opening LTV.
    pub fn release(&mut self, i: u32, n: u64) {
        let cfg = self.config.get();
        let i = asset(i);
        let owner = get_caller();
        let mut p = self.position(&owner);
        p.pledged[i] = p.pledged[i].checked_sub(n).or_throw(Error::InvalidAmount);
        Self::check(&cfg, &p, self.market().index);
        self.save(&owner, p);
        push(&cfg.collateral[i], n.into());
    }

    /// Draw base atoms. Check the rounded payoff against the opening LTV.
    pub fn borrow(&mut self, n: u128) {
        let cfg = self.config.get();
        let m = self.checkpoint();
        let owner = get_caller();
        let mut p = self.position(&owner);
        let units = m.index.borrow(n);
        p.units = p.units.checked_add(units).or_throw(Error::Overflow);
        Self::check(&cfg, &p, m.index);
        self.units.increase(amount(units));
        self.save(&owner, p);
        self.pay(&cfg, &m, n);
    }

    /// Pull at most the payoff. Repayment remains available during an oracle outage.
    pub fn repay(&mut self, maximum: u128) -> u128 {
        let cfg = self.config.get();
        let m = self.checkpoint();
        let owner = get_caller();
        let mut p = self.position(&owner);
        let (paid, burned) = m.index.repay(p.units, maximum);
        self.units.decrease(amount(burned));
        p.units -= burned;
        self.save(&owner, p);
        self.receive(&cfg, paid);
        paid
    }

    /// Limits and current payoff in base atoms. Equality is healthy.
    pub fn health(&self, owner: &ContractAddress) -> Health {
        let p = self.position(owner);
        let (base, quotes) = Self::prices(&self.config.get(), &p);
        Health {
            debt: self.market().index.debt(p.units),
            borrow_limit: Self::limit(&p, base, quotes, BORROW_LTV),
            liquidation_limit: Self::limit(&p, base, quotes, LIQUIDATION_LTV),
        }
    }

    /// Pay at most maximum base atoms and take collateral i with a 5% bonus.
    pub fn liquidate(
        &mut self,
        owner: &ContractAddress,
        i: u32,
        maximum: u128,
        min_seized: u64,
    ) -> Settlement {
        let cfg = self.config.get();
        let i = asset(i);
        let m = self.checkpoint();
        let mut p = self.position(owner);
        ensure(p.pledged[i] > 0, Error::InvalidAmount);
        let (base, quotes) = Self::prices(&cfg, &p);
        ensure(
            m.index.debt(p.units) > Self::limit(&p, base, quotes, LIQUIDATION_LTV),
            Error::Healthy,
        );

        // Round the cost of taking the entire lot up, and partial seizures down.
        let available = u128::from(p.pledged[i]);
        let payment_price = base * (100 + LIQUIDATION_BONUS);
        let collateral_price = quotes[i] * 100;
        let cost = up(available, collateral_price, payment_price);
        let (paid, burned) = m.index.repay(p.units, maximum.min(cost));
        let seized = down(paid, payment_price, collateral_price).min(available) as u64;
        ensure(seized > 0, Error::InvalidAmount);
        ensure(seized >= min_seized, Error::Slippage);
        p.pledged[i] -= seized;
        p.units -= burned;
        self.units.decrease(amount(burned));

        // Exhausting the final collateral removes the uncollectible receivable.
        // The next block's share price already reflects this loss.
        let mut loss = 0;
        if p.pledged == [0, 0] && p.units > 0 {
            self.price_shares(Pricing::WriteOff);
            loss = m.index.book(p.units);
            self.losses
                .increase(i128::try_from(loss).or_throw(Error::Overflow));
            self.units.decrease(amount(p.units));
            p.units = 0;
        }
        self.save(owner, p);
        self.receive(&cfg, paid);
        push(&cfg.collateral[i], seized.into());
        let settlement = Settlement { paid, seized, loss };
        log_event(&Liquidated {
            owner,
            liquidator: &get_caller(),
            collateral: i as u32,
            settlement,
        });
        settlement
    }
}
