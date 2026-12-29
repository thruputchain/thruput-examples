use crate::curve::{self, BPS, Boundaries, RATE_BITS, State};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Array, Balance, Deletable, Map, NNInt, Value};
use thruput_sdk::*;

/// The longest an order may run, in intervals. It also bounds the walk: no catch-up crosses more
/// than this many boundaries where orders end, however long the pool sat idle.
pub const MAX_INTERVALS: u32 = 64;

/// The highest fee a pool may charge, in basis points.
pub const MAX_FEE_BPS: u32 = 100;

/// Shares the first deposit locks in the pool forever, as UniswapV2 does, so that its reserves
/// never reach zero and no share is ever worth so much that a deposit rounds to nothing.
pub const LOCKED_SHARES: i128 = 1_000;

/// The rules a pool runs on. Fixed when it starts.
#[contract_type(mint = false)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The two tokens it trades. An order or a swap names one by its index, 0 or 1.
    pub tokens: [Address<ERC20Client>; 2],
    /// Seconds between boundaries, the only times at which orders end. At least 1.
    pub interval: u32,
    /// What a swap pays on what it puts in, and an order on each sliver it sells, in basis
    /// points, at most [`MAX_FEE_BPS`]. A swap's fee stays in the reserves; an order's is paid
    /// to the shares.
    pub fee_bps: u32,
    /// The least an order may sell, at least 1.
    pub min_order: i128,
}

/// A long order: it sells one token for the other, a sliver every second, until it ends.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    /// The token it sells, 0 or 1. It is paid in the other.
    pub side: u32,
    /// What it sells a second, times 2^[`RATE_BITS`].
    pub rate: u128,
    /// The boundary it ends at, in seconds since the Unix epoch.
    pub end: u64,
    /// What a unit of its side's rate had earned when it last withdrew, or was placed.
    pub earned: U256,
    /// What its rate never sells, which it gets back when it ends or is cancelled.
    pub leftover: i128,
}

/// What an order has to collect.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payout {
    /// What it has earned and not yet collected, in the token it buys.
    pub proceeds: i128,
    /// What it has not sold, in the token it sells: what cancelling it now would return, or, once
    /// it has ended, its leftover.
    pub unsold: i128,
    /// Whether it has ended: collecting now closes it.
    pub ended: bool,
}

/// How a pool stands.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pool {
    /// The reserves of each token.
    pub reserves: [i128; 2],
    /// What the orders on each side sell a second, together, times 2^[`RATE_BITS`].
    pub rates: [u128; 2],
    /// All the shares in the pool, the locked ones included, and those waiting to be redeemed.
    pub shares: i128,
}

/// What a batch of redemptions was paid: the shares redeemed together, and what they took out of
/// each reserve. Each redeemer's part is in proportion to their shares.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub shares: i128,
    pub amounts: [i128; 2],
}

// How far the long orders have been filled: to second `time`. What a unit of each side's rate,
// and a share, have earned since the pool began. And the batch that redemptions now join.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Clock {
    time: u64,
    earned: [U256; 2],
    fees_per_share: [U256; 2],
    batch: u64,
}

// The pool brought to this block's time, with the batch of redemptions it paid on the way, if any.
struct Forward {
    state: State,
    paid: Option<Batch>,
}

/// Why a call to the pool was refused.
#[contract_exception]
pub enum DripError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a pool can run on: see [`Terms`].
    InvalidTerms = 3,
    /// A side is 0 or 1.
    InvalidSide = 4,
    /// An amount is not positive, or an order sells less than the terms' `min_order`.
    TooSmall = 5,
    /// An order runs for 1 to [`MAX_INTERVALS`] intervals.
    InvalidDuration = 6,
    /// The caller already has an order with this id.
    OrderExists = 7,
    /// The caller has no order with this id.
    NoOrder = 8,
    /// The pool has no liquidity yet.
    EmptyPool = 9,
    /// A swap or a deposit would give less than the caller's minimum.
    Slippage = 10,
    /// An amount does not fit.
    Overflow = 11,
    /// The caller redeemed nothing in this batch, or has claimed it.
    NothingToClaim = 12,
    /// The batch has not been paid yet: it will be by the first call in a later second.
    NotSettled = 13,
}

#[derive(Event, Clone, Debug)]
pub struct FeesCollected {
    #[topic]
    pub provider: ContractAddress,
    pub amounts: [i128; 2],
}

#[derive(Event, Clone, Debug)]
pub struct Placed {
    #[topic]
    pub owner: ContractAddress,
    pub id: u64,
    pub side: u32,
    pub amount: i128,
    pub rate: u128,
    pub end: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Collected {
    #[topic]
    pub owner: ContractAddress,
    pub id: u64,
    pub proceeds: i128,
    pub refund: i128,
    /// Whether the order is closed: it ended, or was cancelled.
    pub closed: bool,
}

#[derive(Event, Clone, Debug)]
pub struct Swapped {
    #[topic]
    pub trader: ContractAddress,
    pub side_in: u32,
    pub amount_in: i128,
    pub amount_out: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Deposited {
    #[topic]
    pub provider: ContractAddress,
    pub amounts: [i128; 2],
    pub shares: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Redeemed {
    #[topic]
    pub provider: ContractAddress,
    pub shares: i128,
    pub batch: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub provider: ContractAddress,
    pub batch: u64,
    pub amounts: [i128; 2],
}

/// A time-weighted AMM: a constant-product pool whose long orders sell a sliver every second, all
/// filled in closed form whenever anyone next touches the pool. See the [crate docs](crate).
#[thruput_sdk::storage]
pub struct Drip {
    terms: Value<Terms>,
    // The pool's reserves. Every transaction in a block sets them to the same caught-up value,
    // and then adds its own changes: the runtime merges adds onto an equal set.
    reserves: Array<NNInt, 2>,
    // The orders' rates on each side, set and added to the same way.
    rates: Array<NNInt, 2>,
    clock: Value<Clock>,
    // For each boundary, the rates of the orders that end at it. Only added to and taken from.
    ending: Map<u64, Array<Balance, 2>>,
    // For each boundary that orders ended at, what a unit of each side's rate had earned by then.
    marks: Map<u64, Value<[U256; 2]>>,
    orders: Map<ContractAddress, Map<u64, Value<Order>>>,
    shares: Map<ContractAddress, Balance>,
    // For each provider, what a share had been paid in fees when they last collected.
    fee_marks: Map<ContractAddress, Value<[U256; 2]>>,
    // All the shares, set and added to like the reserves.
    total_shares: NNInt,
    // Shares redeemed since the last batch was paid, set and added to like the reserves.
    leaving: NNInt,
    // For each provider and batch, the shares they redeemed in it and have not claimed.
    redemptions: Map<ContractAddress, Map<u64, Balance>>,
    // What each batch paid.
    batches: Map<u64, Value<Batch>>,
    // Written with an exclusive lock by the first deposit, so that two cannot share a block.
    founded: Value<bool>,
    // The block of the last swap, written with an exclusive lock: one swap a block.
    last_swap: Value<u64>,
}

// The boundaries as a catch-up that is kept sees them: marks are written.
struct Recording<'a> {
    ending: &'a Map<u64, Array<Balance, 2>>,
    marks: &'a mut Map<u64, Value<[U256; 2]>>,
}

impl Boundaries for Recording<'_> {
    fn ending(&self, boundary: u64) -> [u128; 2] {
        rates_ending(self.ending, boundary)
    }

    fn mark(&mut self, boundary: u64, earned: [U256; 2]) {
        self.marks.at_mut(&boundary).set(&earned);
    }
}

// The boundaries as a view sees them: nothing is written, but the mark at `wanted`, if any, is kept.
struct Looking<'a> {
    ending: &'a Map<u64, Array<Balance, 2>>,
    wanted: Option<u64>,
    found: Option<[U256; 2]>,
}

impl Boundaries for Looking<'_> {
    fn ending(&self, boundary: u64) -> [u128; 2] {
        rates_ending(self.ending, boundary)
    }

    fn mark(&mut self, boundary: u64, earned: [U256; 2]) {
        if Some(boundary) == self.wanted {
            self.found = Some(earned);
        }
    }
}

fn rates_ending(ending: &Map<u64, Array<Balance, 2>>, boundary: u64) -> [u128; 2] {
    let at = ending.at(&boundary);
    [0, 1].map(|side| to_unsigned(at.at(slot(side)).get()))
}

// This block's time, in whole seconds since the Unix epoch. Every transaction in a block sees the
// same.
fn now() -> u64 {
    get_block_timepoint().as_unix_nanos() / 1_000_000_000
}

// This block's height. Heights are never negative.
fn height() -> u64 {
    get_block_height().as_blocks().unsigned_abs()
}

fn other(side: usize) -> usize {
    1 - side
}

// A side's index, 0 or 1; throws on anything else.
fn side_index(side: u32) -> usize {
    ensure(side < 2, DripError::InvalidSide);
    usize::from(side == 1)
}

fn to_amount(n: u128) -> i128 {
    i128::try_from(n).ok().or_throw(DripError::Overflow)
}

fn wide_to_amount(n: U256) -> i128 {
    to_amount(u128::try_from(n).ok().or_throw(DripError::Overflow))
}

// Where a side's entry sits in a two-entry storage array.
fn slot(side: usize) -> u32 {
    u32::from(side == 1)
}

// Amounts, reserves and shares are never negative.
fn to_unsigned(n: i128) -> u128 {
    n.unsigned_abs()
}

// What a rate sells over `seconds` seconds, in whole units: rounded `rounding`.
fn sells(rate: u128, seconds: u64, rounding: Rounding) -> i128 {
    wide_to_amount(U256::mul_div_rounding(
        U256::from(rate),
        U256::from_u64(seconds),
        U256::ONE << RATE_BITS,
        rounding,
    ))
}

// `amount · numerator / denominator`, rounded `rounding`, for amounts and reserves.
fn scale(amount: i128, numerator: i128, denominator: i128, rounding: Rounding) -> i128 {
    wide_to_amount(U256::mul_div_rounding(
        U256::from(to_unsigned(amount)),
        U256::from(to_unsigned(numerator)),
        U256::from(to_unsigned(denominator)),
        rounding,
    ))
}

// What a swap of `amount_in` of token `side` gets from a pool in `state`, less a fee of `fee_bps`:
// UniswapV2's constant-product formula.
fn swap_output(state: &State, side: usize, amount_in: i128, fee_bps: u32) -> i128 {
    let with_fee = U256::from(to_unsigned(amount_in)) * U256::from_u32(BPS - fee_bps);
    wide_to_amount(U256::mul_div(
        with_fee,
        U256::from(state.reserves[other(side)]),
        U256::from(state.reserves[side]) * U256::from_u32(BPS) + with_fee,
    ))
}

// `state` brought to second `now`, writing nothing: its orders filled, and the `leaving` shares,
// redeemed in earlier blocks, paid their part of the reserves as they then stand. This block's
// swap, if any, has not happened yet, and the last block's has. `boundaries` sees each boundary the
// walk crosses.
fn forward(
    mut state: State,
    leaving: i128,
    now: u64,
    terms: &Terms,
    boundaries: &mut dyn Boundaries,
) -> Forward {
    if state.time >= now {
        return Forward { state, paid: None };
    }
    curve::advance(
        &mut state,
        now,
        u64::from(terms.interval),
        terms.fee_bps,
        boundaries,
    );
    let paid = (leaving > 0).then(|| {
        let total = to_amount(state.shares);
        let amounts = [0, 1].map(|side| {
            scale(
                leaving,
                to_amount(state.reserves[side]),
                total,
                Rounding::Floor,
            )
        });
        for (reserve, amount) in state.reserves.iter_mut().zip(amounts) {
            *reserve -= to_unsigned(amount);
        }
        state.shares -= to_unsigned(leaving);
        Batch {
            shares: leaving,
            amounts,
        }
    });
    Forward { state, paid }
}

impl Drip {
    fn require_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(DripError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let unset = Address::default();
        let here = Address::from(get_current_address());
        let [first, second] = &terms.tokens;
        first != second
            && terms
                .tokens
                .iter()
                .all(|token| *token != unset && *token != here)
            && terms.interval >= 1
            && terms.fee_bps <= MAX_FEE_BPS
            && terms.min_order >= 1
    }

    // The pool as last written: as of the clock's second.
    fn stored_state(&self) -> State {
        let clock = self.clock.get();
        State {
            time: clock.time,
            reserves: [0, 1].map(|side| to_unsigned(self.reserves.at(slot(side)).get())),
            rates: [0, 1].map(|side| to_unsigned(self.rates.at(slot(side)).get())),
            earned: clock.earned,
            shares: to_unsigned(self.total_shares.get()),
            fees_per_share: clock.fees_per_share,
        }
    }

    // Bring the pool to this block's time, and record it. Every transaction in a block computes the
    // same state from the same snapshot, so they all write the same values, and do not conflict;
    // whatever they then add merges on top. A second call in one transaction, or a call in a block
    // in the same second as the last, finds the pool caught up, and changes nothing.
    fn catch_up(&mut self, terms: &Terms) -> State {
        let stored = self.stored_state();
        let now = now();
        if stored.time >= now {
            return stored;
        }
        let leaving = self.leaving.get();
        let mut recording = Recording {
            ending: &self.ending,
            marks: &mut self.marks,
        };
        let Forward { state, paid } = forward(stored, leaving, now, terms, &mut recording);

        let mut batch = self.clock.get().batch;
        if let Some(paid) = paid {
            self.batches.at_mut(&batch).set(&paid);
            self.leaving.set(0);
            batch += 1;
        }
        self.clock.set(&Clock {
            time: state.time,
            earned: state.earned,
            fees_per_share: state.fees_per_share,
            batch,
        });
        for side in 0..2 {
            self.reserves
                .at_mut(slot(side))
                .set(to_amount(state.reserves[side]));
            self.rates
                .at_mut(slot(side))
                .set(to_amount(state.rates[side]));
        }
        self.total_shares.set(to_amount(state.shares));
        state
    }

    // Pay `provider` the fees their shares have earned since they last collected, as of `state`.
    fn collect_fees_of(
        &mut self,
        terms: &Terms,
        provider: ContractAddress,
        state: &State,
    ) -> [i128; 2] {
        let shares = to_unsigned(self.shares.at(&provider).get());
        let mark = self
            .fee_marks
            .at(&provider)
            .try_get()
            .none_if_missing()
            .unwrap_or(state.fees_per_share);
        // Exclusive: two collections in a block would each pay from the same mark.
        self.fee_marks
            .at_mut(&provider)
            .set_exclusive(&state.fees_per_share);
        let amounts = [0, 1].map(|side| {
            to_amount(curve::earnings(
                shares,
                mark[side],
                state.fees_per_share[side],
            ))
        });
        for (token, &amount) in terms.tokens.iter().zip(&amounts) {
            if amount > 0 {
                token.client().transfer(&provider, amount);
            }
        }
        if amounts != [0, 0] {
            log_event(&FeesCollected { provider, amounts });
        }
        amounts
    }

    // The pool as of this block's time, without writing anything, the mark at boundary `wanted` if
    // the walk crossed it, and the batch of redemptions it would pay.
    fn look(&self, terms: &Terms, wanted: Option<u64>) -> (Forward, Option<[U256; 2]>) {
        let mut looking = Looking {
            ending: &self.ending,
            wanted,
            found: None,
        };
        let brought = forward(
            self.stored_state(),
            self.leaving.get(),
            now(),
            terms,
            &mut looking,
        );
        (brought, looking.found)
    }

    fn require_liquidity(state: &State) {
        ensure(!state.reserves.contains(&0), DripError::EmptyPool);
    }

    fn require_order(&self, owner: &ContractAddress, id: u64) -> Order {
        self.orders
            .at(owner)
            .at(&id)
            .try_get()
            .none_if_missing()
            .or_throw(DripError::NoOrder)
    }

    // What `order` has to collect, given the pool caught up to `state`, and the mark at its end if
    // the pool has passed it.
    fn payout_of(order: &Order, state: &State, mark: Option<[U256; 2]>) -> Payout {
        let side = side_index(order.side);
        let ended = state.time >= order.end;
        let earned_by_now = if ended {
            // An order adds its rate to its boundary's, so the walk marks the boundary it ends at.
            mark.expect("an ended order's boundary is marked")[side]
        } else {
            state.earned[side]
        };
        let unsold = if ended {
            0
        } else {
            sells(order.rate, order.end - state.time, Rounding::Floor)
        };
        Payout {
            proceeds: to_amount(curve::earnings(order.rate, order.earned, earned_by_now)),
            unsold: unsold + order.leftover,
            ended,
        }
    }

    // Pay `owner` what `payout` says for their order `id` on `side`, and either keep the order as
    // `next` or, if there is none, close it and return what it did not sell.
    fn collect(
        &mut self,
        terms: &Terms,
        owner: ContractAddress,
        id: u64,
        side: usize,
        next: Option<Order>,
        payout: &Payout,
    ) {
        let closed = next.is_none();
        let mut owned = self.orders.at_mut(&owner);
        let mut record = owned.at_mut(&id);
        // Exclusive: two collections of one order in a block would each pay from the same record.
        match next {
            Some(order) => record.set_exclusive(&order),
            None => record.delete_exclusive(),
        }
        if payout.proceeds > 0 {
            terms.tokens[other(side)]
                .client()
                .transfer(&owner, payout.proceeds);
        }
        let refund = if closed { payout.unsold } else { 0 };
        if refund > 0 {
            terms.tokens[side].client().transfer(&owner, refund);
        }
        log_event(&Collected {
            owner,
            id,
            proceeds: payout.proceeds,
            refund,
            closed,
        });
    }
}

#[contract(
    throws(DripError, thruput_erc20_if::ERC20Error),
    emits(
        Placed,
        Collected,
        Swapped,
        Deposited,
        Redeemed,
        Claimed,
        FeesCollected
    )
)]
impl Drip {
    /// Start a pool on `terms`, empty, in the transaction that deploys the contract.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            DripError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), DripError::InvalidTerms);
        self.terms.set_exclusive(&terms);
        self.clock.set_exclusive(&Clock {
            time: now(),
            earned: [U256::ZERO; 2],
            fees_per_share: [U256::ZERO; 2],
            batch: 0,
        });
        for side in 0..2 {
            self.reserves.at_mut(slot(side)).set(0);
            self.rates.at_mut(slot(side)).set(0);
        }
        self.total_shares.set(0);
        self.leaving.set(0);
    }

    /// Sell `amount` of token `side` for the other, a sliver every second, until the boundary
    /// `intervals` boundaries from now. The caller grants the pool an allowance first. The pool's
    /// fee comes out of each sliver as it sells; whatever the rate cannot sell in whole units is
    /// returned at the end. `id` names the order among the caller's.
    pub fn place(&mut self, id: u64, side: u32, amount: i128, intervals: u32) -> Order {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        let index = side_index(side);
        Self::require_liquidity(&state);
        ensure(amount >= terms.min_order, DripError::TooSmall);
        ensure(
            (1..=MAX_INTERVALS).contains(&intervals),
            DripError::InvalidDuration,
        );
        let owner = get_caller();
        ensure(
            self.orders
                .at(&owner)
                .at(&id)
                .try_get()
                .none_if_missing()
                .is_none(),
            DripError::OrderExists,
        );

        let interval = u64::from(terms.interval);
        let now = state.time;
        let end = (now / interval + u64::from(intervals)) * interval;
        let seconds = end - now;
        let rate = u128::try_from(U256::mul_div(
            U256::from(to_unsigned(amount)),
            U256::ONE << RATE_BITS,
            U256::from_u64(seconds),
        ))
        .ok()
        .or_throw(DripError::Overflow);
        ensure(rate > 0, DripError::TooSmall);
        let leftover = amount - sells(rate, seconds, Rounding::Ceil);

        let token = &terms.tokens[index];
        token
            .client()
            .transfer_from(&owner, &get_current_address(), amount);
        self.rates.at_mut(slot(index)).inc(to_amount(rate));
        self.ending
            .at_mut(&end)
            .at_mut(slot(index))
            .increase(to_amount(rate));
        let order = Order {
            side,
            rate,
            end,
            earned: state.earned[index],
            leftover,
        };
        // Exclusive: two orders with one id in a block would each find it free.
        self.orders.at_mut(&owner).at_mut(&id).set_exclusive(&order);
        log_event(&Placed {
            owner,
            id,
            side,
            amount,
            rate,
            end,
        });
        order
    }

    /// Collect what order `id` has earned. Once it has ended, this also returns its leftover and
    /// closes it.
    pub fn withdraw(&mut self, id: u64) -> Payout {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        let owner = get_caller();
        let order = self.require_order(&owner, id);
        let mark = self.marks.at(&order.end).try_get().none_if_missing();
        let payout = Self::payout_of(&order, &state, mark);
        let side = side_index(order.side);
        let next = (!payout.ended).then(|| Order {
            earned: state.earned[side],
            ..order
        });
        self.collect(&terms, owner, id, side, next, &payout);
        payout
    }

    /// Stop order `id`, collect what it has earned, and get back what it has not sold.
    pub fn cancel(&mut self, id: u64) -> Payout {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        let owner = get_caller();
        let order = self.require_order(&owner, id);
        let mark = self.marks.at(&order.end).try_get().none_if_missing();
        let payout = Self::payout_of(&order, &state, mark);
        let side = side_index(order.side);
        if !payout.ended {
            let rate = to_amount(order.rate);
            self.rates.at_mut(slot(side)).inc(-rate);
            self.ending
                .at_mut(&order.end)
                .at_mut(slot(side))
                .decrease(rate);
        }
        self.collect(&terms, owner, id, side, None, &payout);
        payout
    }

    /// Swap `amount_in` of token `side_in` for at least `min_out` of the other, at once. The
    /// caller grants the pool an allowance first.
    ///
    /// A swap prices against the reserves as this block found them, so a second swap in the same
    /// block would price against reserves that are no longer there. So a swap takes the block: one
    /// swap a block. One is all arbitrage needs to bring the pool back to the market's price.
    /// Orders, deposits and redemptions share the block with it.
    pub fn swap(&mut self, side_in: u32, amount_in: i128, min_out: i128) -> i128 {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        let side = side_index(side_in);
        Self::require_liquidity(&state);
        ensure(amount_in > 0, DripError::TooSmall);

        let amount_out = swap_output(&state, side, amount_in, terms.fee_bps);
        ensure(amount_out > 0 && amount_out >= min_out, DripError::Slippage);

        // Exclusive: a second swap in the block would price against the same reserves.
        self.last_swap.set_exclusive(&height());
        let trader = get_caller();
        terms.tokens[side]
            .client()
            .transfer_from(&trader, &get_current_address(), amount_in);
        terms.tokens[other(side)]
            .client()
            .transfer(&trader, amount_out);
        self.reserves.at_mut(slot(side)).inc(amount_in);
        self.reserves.at_mut(slot(other(side))).inc(-amount_out);
        log_event(&Swapped {
            trader,
            side_in,
            amount_in,
            amount_out,
        });
        amount_out
    }

    /// Deposit up to `max_amounts` of each token, in the pool's proportions, for at least `min_shares`
    /// shares. The caller grants the pool allowances first. The first deposit sets the price, and
    /// locks [`LOCKED_SHARES`] of its shares in the pool. Returns what was deposited, and the
    /// shares.
    ///
    /// Deposits share a block with each other, and with a swap: a deposit at the price the block
    /// started with, beside a swap priced against the smaller pool, only grows `x·y`.
    pub fn deposit(&mut self, max_amounts: [i128; 2], min_shares: i128) -> ([i128; 2], i128) {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        ensure(
            max_amounts.iter().all(|&amount| amount > 0),
            DripError::TooSmall,
        );
        let total = self.total_shares.get();
        let provider = get_caller();
        // Fees the provider's shares have earned so far are theirs; the new shares earn from here.
        self.collect_fees_of(&terms, provider, &state);

        let (amounts, shares) = if total == 0 {
            let root =
                U256::widening_mul_u128(to_unsigned(max_amounts[0]), to_unsigned(max_amounts[1]))
                    .integer_sqrt();
            let shares = wide_to_amount(root) - LOCKED_SHARES;
            ensure(shares > 0, DripError::TooSmall);
            // Exclusive: two first deposits in a block would each set a price.
            self.founded.set_exclusive(&true);
            self.shares
                .at_mut(&get_current_address())
                .increase(LOCKED_SHARES);
            self.total_shares.inc(LOCKED_SHARES);
            (max_amounts, shares)
        } else {
            let reserves = state.reserves.map(to_amount);
            let shares = scale(max_amounts[0], total, reserves[0], Rounding::Floor).min(scale(
                max_amounts[1],
                total,
                reserves[1],
                Rounding::Floor,
            ));
            ensure(shares > 0, DripError::TooSmall);
            let amounts = reserves.map(|reserve| scale(shares, reserve, total, Rounding::Ceil));
            (amounts, shares)
        };
        ensure(shares >= min_shares, DripError::Slippage);

        for (side, &amount) in amounts.iter().enumerate() {
            terms.tokens[side]
                .client()
                .transfer_from(&provider, &get_current_address(), amount);
            self.reserves.at_mut(slot(side)).inc(amount);
        }
        self.shares.at_mut(&provider).increase(shares);
        self.total_shares.inc(shares);
        log_event(&Deposited {
            provider,
            amounts,
            shares,
        });
        (amounts, shares)
    }

    /// Redeem `shares`: they leave the pool with the next batch, paid by the first call in a later
    /// second, at the reserves as they then stand. Returns the batch, to [`claim`](Self::claim)
    /// once it is paid.
    ///
    /// A redemption that took its part of the reserves the block started with, beside a swap
    /// priced against them, would leave the swap a better price than the smaller pool gives, at
    /// the cost of those who stay. Paid in the next block instead, those who leave take their part
    /// of the swap too, and redemptions share a block with swaps and with each other.
    pub fn redeem(&mut self, shares: i128) -> u64 {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        ensure(shares > 0, DripError::TooSmall);
        let provider = get_caller();
        self.collect_fees_of(&terms, provider, &state);
        let batch = self.clock.get().batch;
        self.shares.at_mut(&provider).decrease(shares);
        self.leaving.inc(shares);
        self.redemptions
            .at_mut(&provider)
            .at_mut(&batch)
            .increase(shares);
        log_event(&Redeemed {
            provider,
            shares,
            batch,
        });
        batch
    }

    /// Claim what the caller's redemption in `batch` was paid. Returns the amounts.
    pub fn claim(&mut self, batch: u64) -> [i128; 2] {
        let terms = self.require_terms();
        self.catch_up(&terms);
        let provider = get_caller();
        let shares = self.redemptions.at(&provider).at(&batch).get();
        ensure(shares > 0, DripError::NothingToClaim);
        let paid = self
            .batches
            .at(&batch)
            .try_get()
            .none_if_missing()
            .or_throw(DripError::NotSettled);
        let amounts = paid
            .amounts
            .map(|amount| scale(amount, shares, paid.shares, Rounding::Floor));
        // Two claims in one block each take the whole redemption out; the runtime lets only one
        // commit.
        self.redemptions
            .at_mut(&provider)
            .at_mut(&batch)
            .decrease(shares);
        for (side, &amount) in amounts.iter().enumerate() {
            if amount > 0 {
                terms.tokens[side].client().transfer(&provider, amount);
            }
        }
        log_event(&Claimed {
            provider,
            batch,
            amounts,
        });
        amounts
    }

    /// Collect the fees the caller's shares have earned from orders since they last collected.
    /// Deposits and redemptions collect them too.
    pub fn collect_fees(&mut self) -> [i128; 2] {
        let terms = self.require_terms();
        let state = self.catch_up(&terms);
        self.collect_fees_of(&terms, get_caller(), &state)
    }

    /// Fill the long orders up to this block's time, and pay the batch of redemptions waiting.
    /// Anyone may call it; every other call does it too.
    pub fn poke(&mut self) {
        let terms = self.require_terms();
        self.catch_up(&terms);
    }

    pub fn terms(&self) -> Terms {
        self.require_terms()
    }

    /// The pool as of this block, its long orders filled up to its time.
    pub fn pool(&self) -> Pool {
        let terms = self.require_terms();
        let (Forward { state, .. }, _) = self.look(&terms, None);
        Pool {
            reserves: state.reserves.map(to_amount),
            rates: state.rates,
            shares: to_amount(state.shares),
        }
    }

    /// `owner`'s order `id`, if they have one.
    pub fn order(&self, owner: ContractAddress, id: u64) -> Option<Order> {
        self.orders.at(&owner).at(&id).try_get().none_if_missing()
    }

    /// What `owner`'s order `id` has to collect as of this block.
    pub fn payout(&self, owner: ContractAddress, id: u64) -> Payout {
        let terms = self.require_terms();
        let order = self.require_order(&owner, id);
        let (Forward { state, .. }, found) = self.look(&terms, Some(order.end));
        let mark = found.or_else(|| self.marks.at(&order.end).try_get().none_if_missing());
        Self::payout_of(&order, &state, mark)
    }

    /// What swapping `amount_in` of token `side_in` would give in this block.
    pub fn quote(&self, side_in: u32, amount_in: i128) -> i128 {
        let terms = self.require_terms();
        let side = side_index(side_in);
        ensure(amount_in > 0, DripError::TooSmall);
        let (Forward { state, .. }, _) = self.look(&terms, None);
        Self::require_liquidity(&state);
        swap_output(&state, side, amount_in, terms.fee_bps)
    }

    /// `owner`'s shares.
    pub fn shares_of(&self, owner: ContractAddress) -> i128 {
        self.shares.at(&owner).get()
    }

    /// The fees `owner`'s shares have earned as of this block, and not collected.
    pub fn fees_of(&self, owner: ContractAddress) -> [i128; 2] {
        let terms = self.require_terms();
        let (Forward { state, .. }, _) = self.look(&terms, None);
        let shares = to_unsigned(self.shares.at(&owner).get());
        let mark = self
            .fee_marks
            .at(&owner)
            .try_get()
            .none_if_missing()
            .unwrap_or(state.fees_per_share);
        [0, 1].map(|side| {
            to_amount(curve::earnings(
                shares,
                mark[side],
                state.fees_per_share[side],
            ))
        })
    }

    /// What `owner`'s redemption in `batch` is paid, once it has been or would be by the next call:
    /// `None` before.
    pub fn redemption(&self, owner: ContractAddress, batch: u64) -> Option<[i128; 2]> {
        let terms = self.require_terms();
        let shares = self.redemptions.at(&owner).at(&batch).get();
        let paid = match self.batches.at(&batch).try_get().none_if_missing() {
            Some(paid) => paid,
            None if batch == self.clock.get().batch => self.look(&terms, None).0.paid?,
            None => return None,
        };
        (shares > 0).then(|| {
            paid.amounts
                .map(|amount| scale(amount, shares, paid.shares, Rounding::Floor))
        })
    }
}
