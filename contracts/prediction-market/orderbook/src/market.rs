use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// Collateral atoms per complete set. One winning share pays this many atoms.
pub const PAR: u32 = 100;

/// The binary question, capped at 256 UTF-8 bytes to keep the market configuration small.
pub type Question = heapless::String<256>;

#[contract_type]
pub struct Config {
    pub question: Question,
    pub collateral: Address<ERC20Client>,
    pub resolver: ContractAddress,
    pub close: i64,
    pub deadline: i64,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Yes = 1,
    No = 2,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Yes => Self::No,
            Self::No => Self::Yes,
        }
    }
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Yes = 1,
    No = 2,
    Void = 3,
}

/// The maker can pay less than the bid price, but never more.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bid {
    pub maker: ContractAddress,
    pub side: Side,
    pub price: u32,
}

#[contract_exception]
pub enum Error {
    AlreadyInitialized = 1,
    InvalidConfig = 2,
    InvalidPrice = 3,
    InvalidSize = 4,
    Closed = 5,
    NotClosed = 6,
    Unauthorized = 7,
    AlreadyResolved = 8,
    Unresolved = 9,
    InsufficientBid = 10,
    InsufficientShares = 11,
    SelfTrade = 12,
    NotCrossed = 13,
    NothingToRedeem = 14,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct BidChanged<'a> {
    #[topic]
    pub maker: &'a ContractAddress,
    pub side: Side,
    pub price: u32,
    pub delta: i128,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Trade<'a> {
    #[topic]
    pub buyer: &'a ContractAddress,
    #[topic]
    pub counterparty: &'a ContractAddress,
    pub side: Side,
    pub price: u32,
    pub quantity: i128,
    /// True when the counterparty receives the opposite side of a new set.
    pub issued: bool,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub outcome: Outcome,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Redeemed<'a> {
    #[topic]
    pub owner: &'a ContractAddress,
    pub yes: i128,
    pub no: i128,
    pub payout: i128,
}

#[storage]
pub struct PredictionMarket {
    config: Value<Config>,
    result: Value<Outcome>,
    bids: Map<Bid, Balance>,
    depth: Map<(Side, u32), Balance>,
    shares: Map<(ContractAddress, Side), Balance>,
}

enum Fill {
    IssuePair,
    ResellShares,
}

fn ensure_positive(quantity: i128) {
    ensure(quantity > 0, Error::InvalidSize);
}

fn cost(price: u32, quantity: i128) -> i128 {
    quantity
        .checked_mul(price.into())
        .or_throw(Error::InvalidSize)
}

fn height() -> i64 {
    get_block_height().as_blocks()
}

impl PredictionMarket {
    fn collateral_while_open(&self) -> Address<ERC20Client> {
        let cfg = self.config();
        ensure(height() < cfg.close, Error::Closed);
        cfg.collateral
    }

    fn adjust_bid(&mut self, bid: Bid, delta: i128) {
        ensure((1..PAR).contains(&bid.price), Error::InvalidPrice);
        let mut remaining = self.bids.at_mut(&bid);
        let mut level = self.depth.at_mut(&(bid.side, bid.price));
        // Record differences, never write back a snapshot of the remaining size.
        // A fill and a cancel spend the same capacity, even in different calls.
        if delta > 0 {
            remaining.lazy_increase(delta);
            level.lazy_increase(delta);
        } else {
            remaining
                .try_decrease(-delta)
                .or_throw(Error::InsufficientBid);
            level.decrease(-delta);
        }
        log_event(&BidChanged {
            maker: &bid.maker,
            side: bid.side,
            price: bid.price,
            delta,
        });
    }

    fn credit(&mut self, owner: ContractAddress, side: Side, quantity: i128) {
        self.shares.at_mut(&(owner, side)).lazy_increase(quantity);
    }

    fn burn(&mut self, owner: ContractAddress, side: Side, quantity: i128) {
        self.shares
            .at_mut(&(owner, side))
            .try_decrease(quantity)
            .or_throw(Error::InsufficientShares);
    }

    fn fill(&mut self, bid: Bid, other: ContractAddress, price: u32, quantity: i128, kind: Fill) {
        ensure(bid.maker != other, Error::SelfTrade);
        self.adjust_bid(bid, -quantity);
        self.credit(bid.maker, bid.side, quantity);
        match kind {
            Fill::IssuePair => self.credit(other, bid.side.opposite(), quantity),
            Fill::ResellShares => self.burn(other, bid.side, quantity),
        }
        log_event(&Trade {
            buyer: &bid.maker,
            counterparty: &other,
            side: bid.side,
            price,
            quantity,
            issued: matches!(kind, Fill::IssuePair),
        });
    }
}

#[contract(
    throws(Error, ERC20Error),
    emits(BidChanged, Trade, Resolved, Redeemed)
)]
impl PredictionMarket {
    /// Deploy and initialize in one transaction. All deadlines are block heights.
    pub fn initialize(&mut self, cfg: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            Error::AlreadyInitialized,
        );
        ensure(
            !cfg.question.trim().is_empty()
                && cfg.collateral != Address::default()
                && cfg.resolver != ContractAddress::default()
                && height() < cfg.close
                && cfg.close < cfg.deadline,
            Error::InvalidConfig,
        );
        self.config.set_exclusive(&cfg);
    }

    pub fn config(&self) -> Config {
        self.config.get()
    }

    pub fn remaining(&self, bid: Bid) -> i128 {
        self.bids.at(&bid).get()
    }

    pub fn depth(&self, side: Side, price: u32) -> i128 {
        self.depth.at(&(side, price)).get()
    }

    pub fn shares(&self, owner: &ContractAddress, side: Side) -> i128 {
        self.shares.at(&(*owner, side)).get()
    }

    /// Add to the caller's standing bid. Escrow the entire limit cost now.
    pub fn post(&mut self, side: Side, price: u32, quantity: i128) {
        let token = self.collateral_while_open();
        ensure_positive(quantity);
        let maker = get_caller();
        self.adjust_bid(Bid { maker, side, price }, quantity);
        token
            .client()
            .transfer_from(&maker, &get_current_address(), cost(price, quantity));
    }

    /// Unfilled collateral belongs to the maker, even after resolution.
    pub fn cancel(&mut self, side: Side, price: u32, quantity: i128) {
        ensure_positive(quantity);
        let maker = get_caller();
        self.adjust_bid(Bid { maker, side, price }, -quantity);
        self.config()
            .collateral
            .client()
            .transfer(&maker, cost(price, quantity));
    }

    /// Buy the opposite side. A 62 Yes bid is a 38 No ask.
    pub fn buy(&mut self, bid: Bid, quantity: i128) {
        let token = self.collateral_while_open();
        ensure_positive(quantity);
        let taker = get_caller();
        self.fill(bid, taker, bid.price, quantity, Fill::IssuePair);
        token.client().transfer_from(
            &taker,
            &get_current_address(),
            cost(PAR - bid.price, quantity),
        );
    }

    /// Sell existing inventory into a bid without issuing additional shares.
    pub fn sell(&mut self, bid: Bid, quantity: i128) {
        let token = self.collateral_while_open();
        ensure_positive(quantity);
        let taker = get_caller();
        self.fill(bid, taker, bid.price, quantity, Fill::ResellShares);
        token.client().transfer(&taker, cost(bid.price, quantity));
    }

    /// Anyone can match two crossing bids. Split improvement evenly, with
    /// the odd atom going to No. There is no matching fee.
    pub fn cross(&mut self, yes: Bid, no: Bid, quantity: i128) {
        let token = self.collateral_while_open().client();
        ensure_positive(quantity);
        ensure(
            yes.side == Side::Yes && no.side == Side::No,
            Error::NotCrossed,
        );
        ensure(
            (1..PAR).contains(&yes.price) && (1..PAR).contains(&no.price),
            Error::InvalidPrice,
        );
        ensure(yes.price + no.price >= PAR, Error::NotCrossed);
        self.adjust_bid(no, -quantity);
        let surplus = yes.price + no.price - PAR;
        let yes_refund = surplus / 2;
        let no_refund = surplus - yes_refund;
        self.fill(
            yes,
            no.maker,
            yes.price - yes_refund,
            quantity,
            Fill::IssuePair,
        );
        if yes_refund > 0 {
            token.transfer(&yes.maker, cost(yes_refund, quantity));
        }
        if no_refund > 0 {
            token.transfer(&no.maker, cost(no_refund, quantity));
        }
    }

    pub fn split(&mut self, quantity: i128) {
        let token = self.collateral_while_open();
        ensure_positive(quantity);
        let owner = get_caller();
        token
            .client()
            .transfer_from(&owner, &get_current_address(), cost(PAR, quantity));
        self.credit(owner, Side::Yes, quantity);
        self.credit(owner, Side::No, quantity);
    }

    /// A pair is worth par even while waiting for the resolver.
    pub fn merge(&mut self, quantity: i128) {
        ensure_positive(quantity);
        let owner = get_caller();
        self.burn(owner, Side::Yes, quantity);
        self.burn(owner, Side::No, quantity);
        self.config()
            .collateral
            .client()
            .transfer(&owner, cost(PAR, quantity));
    }

    /// A silent resolver cannot lock funds indefinitely. No timeout transaction
    /// is needed, and the two resolution windows have no block in common.
    pub fn outcome(&self) -> Option<Outcome> {
        self.result
            .try_get()
            .none_if_missing()
            .or_else(|| (height() >= self.config().deadline).then_some(Outcome::Void))
    }

    pub fn resolve(&mut self, outcome: Outcome) {
        let cfg = self.config();
        ensure(get_caller() == cfg.resolver, Error::Unauthorized);
        ensure(height() >= cfg.close, Error::NotClosed);
        ensure(self.outcome().is_none(), Error::AlreadyResolved);
        self.result.set_exclusive(&outcome);
        log_event(&Resolved { outcome });
    }

    /// Burn both balances. A void market pays 50 per share on either side.
    pub fn redeem(&mut self) -> i128 {
        let outcome = self.outcome().or_throw(Error::Unresolved);
        let owner = get_caller();
        let yes = self.shares(&owner, Side::Yes);
        let no = self.shares(&owner, Side::No);
        ensure(yes > 0 || no > 0, Error::NothingToRedeem);
        self.burn(owner, Side::Yes, yes);
        self.burn(owner, Side::No, no);
        let payout = match outcome {
            Outcome::Yes => cost(PAR, yes),
            Outcome::No => cost(PAR, no),
            Outcome::Void => cost(PAR / 2, yes.checked_add(no).or_throw(Error::InvalidSize)),
        };
        if payout > 0 {
            self.config().collateral.client().transfer(&owner, payout);
        }
        log_event(&Redeemed {
            owner: &owner,
            yes,
            no,
            payout,
        });
        payout
    }
}
