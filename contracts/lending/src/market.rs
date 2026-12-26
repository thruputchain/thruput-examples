use crate::accounting::{Error, mul_div_floor};
use crate::oracle::{self, OracleClient};
use crate::reserve::{Reserve, ReserveView, RiskAction, positive_delta, stored};
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{
    Array, Balance, CapacityConstraint, Map, Node, Value, deletable::Deletable,
};
use thruput_sdk::*;

pub const ASSETS: usize = 3;
const BORROW_LTV: u128 = 70;
const LIQUIDATION_LTV: u128 = 80;
type Token = Address<ERC20Client>;

#[contract_type]
pub struct Config {
    pub tokens: [Token; ASSETS],
    pub oracle: Address<OracleClient>,
    pub max_age: u64,
    pub slots: u32,
}

#[contract_type]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub shares: [u128; ASSETS],
    pub units: [u128; ASSETS],
}

#[contract_type]
#[derive(Debug, PartialEq, Eq)]
pub struct Health {
    pub collateral: u128,
    pub debt: u128,
    pub borrow_limit: u128,
    pub liquidation_limit: u128,
    pub available: u128,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct PositionChanged<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    pub position: Position,
}

#[contract_type]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    pub paid: u128,
    pub seized_shares: u128,
    pub losses: [u128; ASSETS],
}

#[derive(Event)]
pub struct Liquidated<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    #[topic]
    pub liquidator: &'a ContractAddress,
    pub debt_asset: u32,
    pub collateral_asset: u32,
    pub paid: u128,
    pub seized_shares: u128,
}

#[derive(Event)]
pub struct Redeemed<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    pub asset: u32,
    pub shares: u128,
    pub amount: u128,
}

#[derive(Event)]
pub struct WrittenOff<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    pub asset: u32,
    pub units: u128,
    pub loss: u128,
}

#[storage]
pub struct Lending {
    config: Value<Config>,
    reserves: Array<Node<Reserve>, ASSETS>,
    positions: Map<ContractAddress, Value<Position>>,
    receipts: Map<ContractAddress, Array<Balance, ASSETS>>,
    slots: CapacityConstraint,
}

/// Validate the asset ID and convert it to a portfolio array index.
fn asset_index(asset: u32) -> usize {
    let i = asset as usize;
    ensure(i < ASSETS, Error::InvalidAsset);
    i
}

/// The asset id of position `i` in a per-asset array: the inverse of `asset_index`.
#[expect(clippy::cast_possible_truncation, reason = "`i` is below `ASSETS`")]
fn asset_id(i: usize) -> u32 {
    debug_assert!(i < ASSETS);
    i as u32
}

fn pull(token: &Token, amount: u128) {
    token.client().transfer_from(
        &get_caller(),
        &get_current_address(),
        positive_delta(amount),
    );
}

fn push(token: &Token, amount: u128) {
    if amount > 0 {
        token
            .client()
            .transfer(&get_caller(), positive_delta(amount));
    }
}

impl Lending {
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
            // Two loans in different assets still spend the same borrowing power.
            slot.set_exclusive(&position);
        }
        log_event(&PositionChanged { owner, position });
    }

    fn health_and_prices(&self, cfg: &Config, position: &Position) -> (Health, [u128; ASSETS]) {
        let mut collateral = 0u128;
        let mut debt = 0u128;
        let mut prices = [0; ASSETS];
        for (i, price) in prices.iter_mut().enumerate() {
            if position.shares[i] == 0 && position.units[i] == 0 {
                continue;
            }
            *price = oracle::read(&cfg.oracle, &cfg.tokens[i], cfg.max_age);
            let reserve = self.reserves.at(asset_id(i)).view();
            if position.shares[i] > 0 {
                let value = reserve.price.value(position.shares[i], *price);
                collateral = collateral.checked_add(value).or_throw(Error::Overflow);
            } else {
                let payoff = reserve.index.debt(position.units[i]);
                debt = payoff
                    .checked_mul(*price)
                    .and_then(|v| debt.checked_add(v))
                    .or_throw(Error::Overflow);
            }
        }
        let borrow_limit = mul_div_floor(collateral, BORROW_LTV, 100);
        let health = Health {
            collateral,
            debt,
            borrow_limit,
            liquidation_limit: mul_div_floor(collateral, LIQUIDATION_LTV, 100),
            available: borrow_limit.saturating_sub(debt),
        };
        (health, prices)
    }

    fn check_and_mark_collateral(&mut self, cfg: &Config, position: &Position) {
        if position.units != [0; ASSETS] {
            let (health, _) = self.health_and_prices(cfg, position);
            ensure(
                health.debt <= health.borrow_limit,
                Error::InsufficientCollateral,
            );
            for (i, &shares) in position.shares.iter().enumerate() {
                if shares > 0 {
                    self.reserves
                        .at_mut(asset_id(i))
                        .record_risk(RiskAction::BackLoan);
                }
            }
        }
    }

    fn settle_losses(
        &mut self,
        owner: &ContractAddress,
        position: &mut Position,
    ) -> [u128; ASSETS] {
        let mut losses = [0; ASSETS];
        for (i, shares) in position.shares.iter_mut().enumerate() {
            if *shares > 0 {
                let mut reserve = self.reserves.at_mut(asset_id(i));
                if !reserve.wiped_out() {
                    return losses;
                }
                reserve.redeem(*shares, 0);
                *shares = 0;
            }
        }
        for (i, units) in position.units.iter_mut().enumerate() {
            if *units > 0 {
                let asset = asset_id(i);
                let loss = self.reserves.at_mut(asset).write_off(*units);
                log_event(&WrittenOff {
                    owner,
                    asset,
                    units: *units,
                    loss,
                });
                losses[i] = loss;
                *units = 0;
            }
        }
        losses
    }
}

#[contract(
    throws(Error, ERC20Error),
    emits(PositionChanged, Liquidated, Redeemed, WrittenOff)
)]
impl Lending {
    /// Deploy and initialize together with three distinct, equal-precision tokens.
    pub fn initialize(&mut self, cfg: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            Error::AlreadyInitialized,
        );
        for (i, token) in cfg.tokens.iter().enumerate() {
            ensure(
                *token != Token::default() && !cfg.tokens[..i].contains(token),
                Error::InvalidConfiguration,
            );
        }
        ensure(
            cfg.oracle != Address::default() && cfg.max_age > 0 && cfg.slots > 0,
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

    pub fn reserve(&self, asset: u32) -> ReserveView {
        asset_index(asset);
        self.reserves.at(asset).view()
    }

    /// All values use USD millionths times the common token atom scale.
    pub fn health(&self, owner: &ContractAddress) -> Health {
        self.health_and_prices(&self.config.get(), &self.position(owner))
            .0
    }

    /// Supplied shares earn interest and immediately count as collateral.
    pub fn supply(&mut self, asset: u32, amount: u128, min_shares: u128) -> u128 {
        let i = asset_index(asset);
        let cfg = self.config.get();
        let owner = get_caller();
        let mut position = self.position(&owner);
        ensure(position.units[i] == 0, Error::OppositePosition);
        // A new collateral asset adds a required price to every liquidation check.
        if position.shares[i] == 0 && position.units != [0; ASSETS] {
            oracle::read(&cfg.oracle, &cfg.tokens[i], cfg.max_age);
        }
        let shares = self.reserves.at_mut(asset).supply(amount, min_shares);
        position.shares[i] = position.shares[i]
            .checked_add(shares)
            .or_throw(Error::Overflow);
        self.save(&owner, position);
        pull(&cfg.tokens[i], amount);
        shares
    }

    pub fn withdraw(&mut self, asset: u32, shares: u128, min_amount: u128) -> u128 {
        let i = asset_index(asset);
        let cfg = self.config.get();
        let owner = get_caller();
        let mut position = self.position(&owner);
        position.shares[i] = position.shares[i]
            .checked_sub(shares)
            .or_throw(Error::InvalidAmount);
        let amount = self.reserves.at_mut(asset).redeem(shares, min_amount);
        self.check_and_mark_collateral(&cfg, &position);
        self.save(&owner, position);
        push(&cfg.tokens[i], amount);
        amount
    }

    pub fn borrow(&mut self, asset: u32, amount: u128) {
        let i = asset_index(asset);
        let cfg = self.config.get();
        let owner = get_caller();
        let mut position = self.position(&owner);
        ensure(position.shares[i] == 0, Error::OppositePosition);
        let units = self.reserves.at_mut(asset).borrow(amount);
        position.units[i] = position.units[i]
            .checked_add(units)
            .or_throw(Error::Overflow);
        self.check_and_mark_collateral(&cfg, &position);
        self.save(&owner, position);
        push(&cfg.tokens[i], amount);
    }

    pub fn repay(&mut self, asset: u32, max_amount: u128) -> u128 {
        let i = asset_index(asset);
        let cfg = self.config.get();
        let owner = get_caller();
        let mut position = self.position(&owner);
        let paid = self
            .reserves
            .at_mut(asset)
            .repay(&mut position.units[i], max_amount);
        self.save(&owner, position);
        pull(&cfg.tokens[i], paid);
        paid
    }

    pub fn receipts(&self, owner: &ContractAddress, asset: u32) -> u128 {
        asset_index(asset);
        stored(self.receipts.at(owner).at(asset).get())
    }

    /// Move existing shares. The collateral reserve need not have any cash.
    pub fn liquidate(
        &mut self,
        owner: &ContractAddress,
        debt_asset: u32,
        collateral_asset: u32,
        max_payment: u128,
        min_shares: u128,
    ) -> Settlement {
        let debt = asset_index(debt_asset);
        let collateral = asset_index(collateral_asset);
        let liquidator = get_caller();
        let cfg = self.config.get();
        let mut position = self.position(owner);
        let available = position.shares[collateral];
        ensure(
            *owner != liquidator && position.units[debt] > 0 && available > 0,
            Error::NotLiquidatable,
        );
        let (health, prices) = self.health_and_prices(&cfg, &position);
        ensure(
            health.debt > health.liquidation_limit,
            Error::NotLiquidatable,
        );
        let price = self.reserve(collateral_asset).price;
        let exchange = price.liquidation(prices[collateral], prices[debt]);
        let maximum = max_payment.min(exchange.cost(available));
        let paid = self
            .reserves
            .at_mut(debt_asset)
            .repay(&mut position.units[debt], maximum);
        let seized_shares = exchange.seize(paid, available);
        ensure(seized_shares >= min_shares, Error::Slippage);
        position.shares[collateral] -= seized_shares;
        // Credits to one liquidator merge without writing their portfolio.
        self.receipts
            .at_mut(&liquidator)
            .at_mut(collateral_asset)
            .lazy_increase(positive_delta(seized_shares));
        let losses = if position.shares[collateral] == 0 {
            self.settle_losses(owner, &mut position)
        } else {
            [0; ASSETS]
        };
        self.save(owner, position);
        pull(&cfg.tokens[debt], paid);
        log_event(&Liquidated {
            owner,
            liquidator: &liquidator,
            debt_asset,
            collateral_asset,
            paid,
            seized_shares,
        });
        Settlement {
            paid,
            seized_shares,
            losses,
        }
    }

    /// Redeem liquidation receipts without treating them as collateral.
    pub fn redeem(&mut self, asset: u32, shares: u128, min_amount: u128) -> u128 {
        let i = asset_index(asset);
        let owner = get_caller();
        self.receipts
            .at_mut(&owner)
            .at_mut(asset)
            .try_decrease(positive_delta(shares))
            .or_throw(Error::InsufficientReceipts);
        let amount = self.reserves.at_mut(asset).redeem(shares, min_amount);
        push(&self.config.get().tokens[i], amount);
        log_event(&Redeemed {
            owner: &owner,
            asset,
            shares,
            amount,
        });
        amount
    }

    /// A total loss in another reserve can leave no valuable collateral to seize.
    pub fn write_off(&mut self, owner: &ContractAddress) -> [u128; ASSETS] {
        let mut position = self.position(owner);
        ensure(position.units != [0; ASSETS], Error::NotLiquidatable);
        let losses = self.settle_losses(owner, &mut position);
        ensure(position == Position::default(), Error::NotLiquidatable);
        self.save(owner, position);
        losses
    }
}
