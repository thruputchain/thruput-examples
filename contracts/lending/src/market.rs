use crate::accounting::{Error, Index, ONE, down, rate_bps};
use crate::oracle::{self, OracleClient};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Balance, CapacityConstraint, Map, Value, deletable::Deletable};
use thruput_sdk::*;

type Token = Address<ERC20Client>;
pub type Collateral = [Address<ERC20Client>; 2];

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
    pub shares: u128,
    pub units: u128,
    pub rate_bps: u128,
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

#[storage]
pub struct Lending {
    config: Value<Config>,
    index: Value<Index>,
    positions: Map<ContractAddress, Value<Position>>,
    slots: CapacityConstraint,
    cash: CapacityConstraint,
    shares: Balance,
    units: Balance,
}

fn amount(n: u128) -> i128 {
    ensure(n > 0, Error::InvalidAmount);
    i128::try_from(n).or_throw(Error::Overflow)
}

fn asset(i: u32) -> usize {
    ensure(i < 2, Error::InvalidConfiguration);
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
                index.debt(p.units) <= Self::limit(p, base, quotes, 70),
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

#[contract(throws=Error)]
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
        let shares = self.shares.get() as u128;
        let units = self.units.get() as u128;
        let index = self.index.get().accrue(oracle::now(), cash, units);
        let debt = index.book(units);
        Market {
            index,
            cash,
            shares,
            units,
            debt,
            rate_bps: rate_bps(cash, debt),
        }
    }

    /// Deposit base atoms, minting a proportional claim on cash and loans.
    pub fn supply(&mut self, n: u128, min_shares: u128) -> u128 {
        let cfg = self.config.get();
        let m = self.checkpoint();
        let owner = get_caller();
        let mut p = self.position(&owner);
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

    pub fn pledge(&mut self, i: u32, n: u64) {
        let cfg = self.config.get();
        let i = asset(i);
        let owner = get_caller();
        let mut p = self.position(&owner);
        p.pledged[i] = p.pledged[i].checked_add(n).or_throw(Error::Overflow);
        self.save(&owner, p);
        pull(&cfg.collateral[i], n.into());
    }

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
}
