use crate::accounting::{Error, Index, ONE, SharePrice, mul_div_ceil, mul_div_floor, rate_bps};
use crate::oracle::{self, OracleClient};
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Balance, CapacityConstraint, Map, Value, deletable::Deletable};
use thruput_sdk::*;

type Token = Address<ERC20Client>;
pub type Collateral = [Address<ERC20Client>; COLLATERAL_COUNT];

const COLLATERAL_COUNT: usize = 2;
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
    pub pledged: [u64; COLLATERAL_COUNT],
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Market {
    pub price: SharePrice,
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
        self.price.claim(shares)
    }
}

#[contract_type]
struct Opening {
    pub block: u64,
    pub index: Index,
    pub price: SharePrice,
    pub reserve_shares: u128,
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
    opening: Value<Opening>,
    positions: Map<ContractAddress, Value<Position>>,
    slots: CapacityConstraint,
    cash: CapacityConstraint,
    shares: Balance,
    units: Balance,
    share_pricing: Value<(u64, Pricing)>,
    losses: Balance,
}

fn positive_delta(n: u128) -> i128 {
    ensure(n > 0, Error::InvalidAmount);
    i128::try_from(n).or_throw(Error::Overflow)
}

fn asset(i: u32) -> usize {
    ensure((i as usize) < COLLATERAL_COUNT, Error::InvalidCollateral);
    i as usize
}

fn pull(token: &Token, n: u128) {
    token
        .client()
        .transfer_from(&get_caller(), &get_current_address(), positive_delta(n));
}

fn push(token: &Token, n: u128) {
    token.client().transfer(&get_caller(), positive_delta(n));
}

impl Lending {
    // Equal writes merge. The checkpoint contains no transaction-specific delta.
    fn checkpoint(&mut self) -> Market {
        let market = self.market();
        self.opening.set(&Opening {
            block: get_block_height().as_blocks() as u64,
            index: market.index,
            price: market.price,
            reserve_shares: market.reserve_shares,
        });
        market
    }

    // Equal writes merge across transactions: many trades or many write-offs, never both.
    fn price_shares(&mut self, mode: Pricing) {
        let height = get_block_height().as_blocks() as u64;
        if let Some((block, previous)) = self.share_pricing.try_get().none_if_missing()
            && block == height
        {
            ensure(previous == mode, Error::Repricing);
        }
        self.share_pricing.set(&(height, mode));
    }

    fn save(&mut self, owner: &ContractAddress, position: Position) {
        let mut slot = self.positions.at_mut(owner);
        let new = slot.try_get().none_if_missing().is_none();
        if position == Position::default() {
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
            slot.set_exclusive(&position);
        }
        log_event(&PositionChanged { owner, position });
    }

    fn prices(cfg: &Config, position: &Position) -> (u128, [u128; COLLATERAL_COUNT]) {
        let base = oracle::read(&cfg.oracle, &cfg.base, cfg.max_age);
        let mut quotes = [0; COLLATERAL_COUNT];
        for (i, quote) in quotes.iter_mut().enumerate() {
            if position.pledged[i] > 0 {
                *quote = oracle::read(&cfg.oracle, &cfg.collateral[i], cfg.max_age);
            }
        }
        (base, quotes)
    }

    // Return the maximum whole base atoms, applying the haircut before division.
    fn limit(
        position: &Position,
        base: u128,
        quotes: [u128; COLLATERAL_COUNT],
        percent: u128,
    ) -> u128 {
        let [a, b] = position.pledged.map(u128::from);
        let value = (a * quotes[0])
            .checked_add(b * quotes[1])
            .or_throw(Error::Overflow);
        mul_div_floor(value, percent, 100 * base)
    }

    fn check(cfg: &Config, position: &Position, index: Index) {
        if position.units > 0 {
            let (base, quotes) = Self::prices(cfg, position);
            ensure(
                index.debt(position.units) <= Self::limit(position, base, quotes, BORROW_LTV),
                Error::InsufficientCollateral,
            );
        }
    }

    fn receive(&mut self, cfg: &Config, n: u128) {
        self.cash.consume_capacity(-positive_delta(n));
        pull(&cfg.base, n);
    }

    fn pay(&mut self, cfg: &Config, market: &Market, n: u128) {
        ensure(n <= market.cash, Error::InsufficientCash);
        self.cash.consume_capacity(positive_delta(n));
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
        let block = get_block_height().as_blocks() as u64;
        let now = oracle::now();
        let previous = self.opening.try_get().none_if_missing();
        let index = match &previous {
            Some(opening) => opening.index.accrue(now, cash, units),
            None => Index {
                value: ONE,
                seconds: now,
            },
        };
        let debt = index.book(units);
        // An earlier call in this transaction can change balances, never the quote.
        let (price, reserve_shares) = match previous {
            Some(opening) if opening.block == block => (opening.price, opening.reserve_shares),
            _ => {
                let assets = cash.checked_add(debt).or_throw(Error::Overflow);
                let locked = if supplied == 0 {
                    assets.checked_mul(ONE).or_throw(Error::Overflow)
                } else {
                    previous
                        .or_throw(Error::InvalidConfiguration)
                        .reserve_shares
                };
                (
                    SharePrice::new(
                        assets,
                        supplied.checked_add(locked).or_throw(Error::Overflow),
                    ),
                    locked,
                )
            }
        };
        let shares = supplied
            .checked_add(reserve_shares)
            .or_throw(Error::Overflow);
        Market {
            price,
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
        let market = self.checkpoint();
        let owner = get_caller();
        let mut position = self.position(&owner);
        let shares = market.price.mint(n);
        ensure(shares >= min_shares, Error::Slippage);
        self.shares.increase(positive_delta(shares));
        position.shares = position
            .shares
            .checked_add(shares)
            .or_throw(Error::Overflow);
        self.save(&owner, position);
        self.receive(&cfg, n);
        shares
    }

    /// Redeem shares for base atoms. Deposits are never pledged.
    pub fn withdraw(&mut self, shares: u128, min_amount: u128) -> u128 {
        let cfg = self.config.get();
        self.price_shares(Pricing::Trade);
        let market = self.checkpoint();
        let owner = get_caller();
        let mut position = self.position(&owner);
        position.shares = position
            .shares
            .checked_sub(shares)
            .or_throw(Error::InvalidAmount);
        let n = market.claim(shares);
        ensure(n >= min_amount, Error::Slippage);
        self.shares.decrease(positive_delta(shares));
        self.save(&owner, position);
        self.pay(&cfg, &market, n);
        n
    }

    /// Escrow collateral 0 or 1. Neither earns base interest.
    pub fn pledge(&mut self, i: u32, n: u64) {
        let cfg = self.config.get();
        let i = asset(i);
        let owner = get_caller();
        let mut position = self.position(&owner);
        position.pledged[i] = position.pledged[i].checked_add(n).or_throw(Error::Overflow);
        self.save(&owner, position);
        pull(&cfg.collateral[i], n.into());
    }

    /// Return collateral while maintaining the opening LTV.
    pub fn release(&mut self, i: u32, n: u64) {
        let cfg = self.config.get();
        let i = asset(i);
        let owner = get_caller();
        let mut position = self.position(&owner);
        position.pledged[i] = position.pledged[i]
            .checked_sub(n)
            .or_throw(Error::InvalidAmount);
        Self::check(&cfg, &position, self.market().index);
        self.save(&owner, position);
        push(&cfg.collateral[i], n.into());
    }

    /// Draw base atoms. Check the rounded payoff against the opening LTV.
    pub fn borrow(&mut self, n: u128) {
        let cfg = self.config.get();
        let market = self.checkpoint();
        let owner = get_caller();
        let mut position = self.position(&owner);
        let units = market.index.borrow(n);
        position.units = position.units.checked_add(units).or_throw(Error::Overflow);
        Self::check(&cfg, &position, market.index);
        self.units.increase(positive_delta(units));
        self.save(&owner, position);
        self.pay(&cfg, &market, n);
    }

    /// Pull at most the payoff. Repayment remains available during an oracle outage.
    pub fn repay(&mut self, maximum: u128) -> u128 {
        let cfg = self.config.get();
        let market = self.checkpoint();
        let owner = get_caller();
        let mut position = self.position(&owner);
        let (paid, burned) = market.index.repay(position.units, maximum);
        self.units.decrease(positive_delta(burned));
        position.units -= burned;
        self.save(&owner, position);
        self.receive(&cfg, paid);
        paid
    }

    /// Limits and current payoff in base atoms. Equality is healthy.
    pub fn health(&self, owner: &ContractAddress) -> Health {
        let position = self.position(owner);
        let (base, quotes) = Self::prices(&self.config.get(), &position);
        Health {
            debt: self.market().index.debt(position.units),
            borrow_limit: Self::limit(&position, base, quotes, BORROW_LTV),
            liquidation_limit: Self::limit(&position, base, quotes, LIQUIDATION_LTV),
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
        let market = self.checkpoint();
        let mut position = self.position(owner);
        ensure(position.pledged[i] > 0, Error::InvalidAmount);
        let (base, quotes) = Self::prices(&cfg, &position);
        ensure(
            market.index.debt(position.units)
                > Self::limit(&position, base, quotes, LIQUIDATION_LTV),
            Error::NotLiquidatable,
        );

        // Round the cost of taking the entire lot up, and partial seizures down.
        let available = u128::from(position.pledged[i]);
        let payment_price = base * (100 + LIQUIDATION_BONUS);
        let collateral_price = quotes[i] * 100;
        let cost = mul_div_ceil(available, collateral_price, payment_price);
        let (paid, burned) = market.index.repay(position.units, maximum.min(cost));
        let seized = mul_div_floor(paid, payment_price, collateral_price).min(available) as u64;
        ensure(seized > 0, Error::InvalidAmount);
        ensure(seized >= min_seized, Error::Slippage);
        position.pledged[i] -= seized;
        position.units -= burned;
        self.units.decrease(positive_delta(burned));

        // Exhausting the final collateral removes the uncollectible receivable.
        // The next block's share price already reflects this loss.
        let mut loss = 0;
        if position.pledged == [0; COLLATERAL_COUNT] && position.units > 0 {
            self.price_shares(Pricing::WriteOff);
            loss = market.index.book(position.units);
            self.losses
                .increase(i128::try_from(loss).or_throw(Error::Overflow));
            self.units.decrease(positive_delta(position.units));
            position.units = 0;
        }
        self.save(owner, position);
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
