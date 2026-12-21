use crate::engine::{self, Book, Clearing, PAR, Settlement, Side};
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Balance, Deletable, Map, Node, Value};
use thruput_sdk::*;
use unique_ids::UniqueIds;

pub type OrderId = SHA256Hash;
/// Leave room for the other `config()` fields under the default 1,024-byte return limit.
pub type Question = heapless::String<768>;

#[contract_type]
pub struct Config {
    pub question: Question,
    pub collateral: Address<ERC20Client>,
    pub resolver: ContractAddress,
    pub window_len: i64,
    pub close: i64,
    pub deadline: i64,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Yes = 1,
    No = 2,
    Void = 3,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub owner: ContractAddress,
    pub batch: i64,
    pub side: Side,
    pub limit: u32,
    pub quantity: i128,
}

#[contract_exception]
pub enum Error {
    AlreadyInitialized = 1,
    InvalidConfig = 2,
    InvalidPrice = 3,
    InvalidSize = 4,
    WrongBatch = 5,
    EmptyBatch = 6,
    AlreadyCleared = 7,
    NotCleared = 8,
    UnknownOrder = 9,
    Unauthorized = 10,
    NotClosed = 11,
    AlreadyResolved = 12,
    Unresolved = 13,
    NothingToRedeem = 14,
}

#[derive(Event)]
pub struct Submitted {
    #[topic]
    pub id: OrderId,
    pub order: Order,
}

#[derive(Event)]
pub struct Cancelled {
    #[topic]
    pub id: OrderId,
    pub refund: i128,
}

#[derive(Event)]
pub struct Cleared {
    #[topic]
    pub batch: i64,
    pub clearing: Clearing,
}

#[derive(Event)]
pub struct Settled {
    #[topic]
    pub id: OrderId,
    pub owner: ContractAddress,
    pub settlement: Settlement,
}

#[derive(Event)]
pub struct Resolved {
    pub outcome: Outcome,
}

#[derive(Event)]
pub struct Redeemed {
    #[topic]
    pub owner: ContractAddress,
    pub outcome: Outcome,
    pub payout: i128,
}

#[storage]
pub struct BatchMarket {
    config: Value<Config>,
    start: Value<i64>,
    result: Value<Outcome>,
    ids: Node<UniqueIds>,
    orders: Map<OrderId, Value<Order>>,
    depth: Map<(i64, Side, u32), Balance>,
    clearings: Map<i64, Value<Clearing>>,
    claims: Map<(ContractAddress, Outcome), Balance>,
}

fn height() -> i64 {
    get_block_height().as_blocks()
}

impl BatchMarket {
    fn take_order(&mut self, id: &OrderId) -> Order {
        let order = self.order(id).or_throw(Error::UnknownOrder);
        self.orders.at_mut(id).delete_exclusive();
        order
    }

    // At close this advances past the last batch, even for a short final window.
    fn batch_index(&self, cfg: &Config) -> i64 {
        let start = self.start();
        if height() >= cfg.close {
            (cfg.close - 1 - start) / cfg.window_len + 1
        } else {
            (height() - start) / cfg.window_len
        }
    }

    fn collateral_while_open(&self, batch: i64) -> Address<ERC20Client> {
        let cfg = self.config();
        ensure(
            height() < cfg.close && batch == self.batch_index(&cfg),
            Error::WrongBatch,
        );
        cfg.collateral
    }
}

#[contract(
    throws(Error, ERC20Error),
    emits(Submitted, Cancelled, Cleared, Settled, Resolved, Redeemed)
)]
impl BatchMarket {
    pub fn initialize(&mut self, cfg: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            Error::AlreadyInitialized,
        );
        ensure(
            !cfg.question.trim().is_empty()
                && cfg.collateral != Address::default()
                && cfg.resolver != ContractAddress::default()
                && cfg.window_len > 0
                && height() < cfg.close
                && cfg.close < cfg.deadline,
            Error::InvalidConfig,
        );
        self.start.set_exclusive(&height());
        self.config.set_exclusive(&cfg);
    }

    pub fn config(&self) -> Config {
        self.config.get()
    }

    pub fn start(&self) -> i64 {
        self.start.get()
    }

    pub fn current_batch(&self) -> Option<i64> {
        let cfg = self.config();
        (height() < cfg.close).then(|| self.batch_index(&cfg))
    }

    pub fn order(&self, id: &OrderId) -> Option<Order> {
        self.orders.at(id).try_get().none_if_missing()
    }

    pub fn depth(&self, batch: i64, side: Side, limit: u32) -> i128 {
        self.depth.at(&(batch, side, limit)).get()
    }

    pub fn clearing(&self, batch: i64) -> Option<Clearing> {
        self.clearings.at(&batch).try_get().none_if_missing()
    }

    /// Atoms payable on this outcome, excluding refunds already paid.
    pub fn claim(&self, owner: &ContractAddress, outcome: Outcome) -> i128 {
        self.claims.at(&(*owner, outcome)).get()
    }

    pub fn submit(
        &mut self,
        expected_batch: i64,
        side: Side,
        limit: u32,
        quantity: i128,
    ) -> OrderId {
        let token = self.collateral_while_open(expected_batch);
        ensure((1..PAR).contains(&limit), Error::InvalidPrice);
        ensure(quantity > 0, Error::InvalidSize);
        let escrow = quantity
            .checked_mul(limit.into())
            .or_throw(Error::InvalidSize);
        let owner = get_caller();
        token
            .client()
            .transfer_from(&owner, &get_current_address(), escrow);
        let order = Order {
            owner,
            batch: expected_batch,
            side,
            limit,
            quantity,
        };
        // Include the order so distinct bids stay separate even when the
        // test executor gives two transactions the same hash.
        let id = (self.ids.next_id(), order).hash();
        self.orders.at_mut(&id).set_exclusive(&order);
        self.depth
            .at_mut(&(expected_batch, side, limit))
            .lazy_increase(quantity);
        log_event(&Submitted { id, order });
        id
    }

    pub fn cancel(&mut self, id: &OrderId) {
        let order = self.take_order(id);
        ensure(order.owner == get_caller(), Error::Unauthorized);
        let token = self.collateral_while_open(order.batch);
        self.depth
            .at_mut(&(order.batch, order.side, order.limit))
            .decrease(order.quantity);
        let refund = order.quantity * i128::from(order.limit);
        token.client().transfer(&order.owner, refund);
        log_event(&Cancelled { id: *id, refund });
    }

    /// Read only the frozen histogram, regardless of the number of orders.
    pub fn clear(&mut self, batch: i64) -> Clearing {
        ensure(
            (0..self.batch_index(&self.config())).contains(&batch),
            Error::WrongBatch,
        );
        ensure(self.clearing(batch).is_none(), Error::AlreadyCleared);
        let mut yes: Book = [0; PAR as usize + 1];
        let mut no = yes;
        for tick in 1..PAR {
            yes[tick as usize] = self.depth(batch, Side::Yes, tick);
            no[tick as usize] = self.depth(batch, Side::No, tick);
        }
        let clearing = engine::clear(&mut yes, &mut no);
        ensure(yes[1] > 0 || no[1] > 0, Error::EmptyBatch);
        self.clearings.at_mut(&batch).set_exclusive(&clearing);
        log_event(&Cleared { batch, clearing });
        clearing
    }

    /// The caller supplies only the ID. All proceeds go to the recorded owner.
    pub fn settle(&mut self, id: &OrderId) -> Settlement {
        let order = self.take_order(id);
        let clearing = self.clearing(order.batch).or_throw(Error::NotCleared);
        let settlement = clearing.settle(order.side, order.limit, order.quantity);
        let owner = order.owner;
        let win = match order.side {
            Side::Yes => Outcome::Yes,
            Side::No => Outcome::No,
        };
        for (outcome, amount) in [(win, settlement.win), (Outcome::Void, settlement.void)] {
            if amount > 0 {
                self.claims.at_mut(&(owner, outcome)).lazy_increase(amount);
            }
        }
        if settlement.refund > 0 {
            self.config()
                .collateral
                .client()
                .transfer(&owner, settlement.refund);
        }
        log_event(&Settled {
            id: *id,
            owner,
            settlement,
        });
        settlement
    }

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

    pub fn redeem(&mut self) -> i128 {
        let outcome = self.outcome().or_throw(Error::Unresolved);
        let owner = get_caller();
        let mut payout = 0;
        let mut redeemed = false;
        for result in [Outcome::Yes, Outcome::No, Outcome::Void] {
            let mut claim = self.claims.at_mut(&(owner, result));
            let amount = claim.get();
            if amount > 0 {
                claim.decrease(amount);
                redeemed = true;
                if outcome == result {
                    payout = amount;
                }
            }
        }
        ensure(redeemed, Error::NothingToRedeem);
        if payout > 0 {
            self.config().collateral.client().transfer(&owner, payout);
        }
        log_event(&Redeemed {
            owner,
            outcome,
            payout,
        });
        payout
    }
}
