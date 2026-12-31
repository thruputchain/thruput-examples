use crate::share::{self, MAX_SEGMENTS, Outcome, index};
use alloc::vec::Vec;
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Map, Value, Vector, deletable::Deletable};
use thruput_sdk::*;

#[contract_exception]
pub enum TrunkError {
    /// `initialize` was called on a line that is already planned.
    AlreadyInitialized = 1,
    /// The line has not been initialized.
    NotInitialized = 2,
    /// `initialize` was given a close that has already passed.
    InvalidTerms = 3,
    /// The caller is not the builder.
    NotBuilder = 4,
    /// The plan already has `MAX_SEGMENTS` segments.
    PlanFull = 5,
    /// The new segment continues one that is not in the plan.
    InvalidSegment = 6,
    /// The plan's costs would add up to more than a `u64` holds.
    PlanTooCostly = 7,
    /// The segment asked about is not in the plan.
    NoSuchSegment = 8,
    /// The caller is not the house at the end of the segment.
    NotTheHouse = 9,
    /// Bidding has closed.
    BiddingClosed = 10,
    /// Bidding has not closed yet.
    BiddingOpen = 11,
    /// The line has already been settled.
    AlreadySettled = 12,
    /// The line has not been settled yet.
    NotSettled = 13,
    /// The segment has no bid to claim: none was made, or it has been claimed.
    NothingToClaim = 14,
}

/// A line's terms, fixed when it is planned.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    /// The token bids are escrowed and paid in.
    pub token: Address<ERC20Client>,
    /// Who plans and lays the line, and is paid for it.
    pub builder: ContractAddress,
    /// When bidding closes.
    pub close: TimePoint,
}

/// One segment of the line: a stretch of cable, pipe or road.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    /// The segment this one continues from, or `None` if it starts at the source.
    pub from: Option<u32>,
    /// What laying it costs.
    pub cost: u64,
    /// The house at its far end, if there is one.
    pub house: Option<ContractAddress>,
}

/// A house's bid changed.
#[derive(Event)]
pub struct BidChanged<'a> {
    #[topic]
    pub house: &'a ContractAddress,
    pub segment: u32,
    /// The bid now escrowed. Zero means the house has withdrawn.
    pub amount: u64,
}

/// The line was settled: the outcome's totals. Every settlement in the settling block logs one.
#[derive(Event)]
pub struct Settled {
    /// What the segments built cost.
    pub cost: u128,
    /// What the connected houses pay in all.
    pub revenue: u128,
}

/// A house's bid was paid out.
#[derive(Event)]
pub struct Claimed<'a> {
    #[topic]
    pub house: &'a ContractAddress,
    pub segment: u32,
    /// What the house paid the builder: its price if the line reaches it, or nothing.
    pub paid: u64,
    /// What the house got back: the rest of its bid.
    pub refunded: u64,
}

/// A line that the houses along it pay for together.
///
/// The builder plans a tree of segments and the house at the end of each. Until bidding closes,
/// each house escrows a bid: the most it will pay to be connected. Then anyone settles, running
/// the mechanism in [`share`]: the line reaches the largest set of houses that can each pay an
/// equal part of every segment they use, and each pays exactly that. Anyone can then claim for a
/// house: its price goes to the builder and the rest of its bid back to the house.
///
/// What may share a block:
///
/// - Houses never conflict with each other. Each bid is its own stored value, and the escrow
///   they pay into is the token's merging balance. A whole street can bid in one block.
/// - Claims never conflict with each other either, for the same reasons.
/// - A house's own bid is written exclusively: its bids, and the claim for it, go one a block.
/// - Settlement moves no money and writes the same outcome whoever runs it, so settlements in one
///   block merge.
#[storage]
pub struct Trunk {
    /// The line's token, builder and close.
    terms: Value<Terms>,
    /// The plan, in the order the builder laid it out. Each segment continues an earlier one.
    segments: Vector<Value<Segment>>,
    /// What the plan's segments cost in all. Kept within a `u64`, so no price can overflow one.
    planned_cost: Value<u64>,
    /// The bid each house has escrowed, keyed by the segment it is at.
    bids: Map<u32, Value<u64>>,
    /// Who the line reaches and what each pays, once settled.
    outcome: Value<Outcome>,
}

#[contract(throws(TrunkError, ERC20Error), emits(BidChanged, Settled, Claimed))]
impl Trunk {
    /// Plan a line. Callable once. The builder then lays out its segments with `extend`.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            TrunkError::AlreadyInitialized,
        );
        ensure(
            get_block_timepoint() < terms.close,
            TrunkError::InvalidTerms,
        );
        self.terms.set_exclusive(&terms);
    }

    /// Add `segment` to the plan. Only the builder may, and only while bidding is open. Returns the
    /// new segment's index.
    ///
    /// A new segment can only continue one already planned, so no house's way to the source ever
    /// changes. Extending the plan therefore never raises a price: a new house only shares the
    /// segments it uses, and splits them more ways.
    pub fn extend(&mut self, segment: Segment) -> u32 {
        let terms = self.open_terms();
        ensure(get_caller() == terms.builder, TrunkError::NotBuilder);
        let next_index = self.segments.len();
        ensure(next_index < MAX_SEGMENTS, TrunkError::PlanFull);
        if let Some(from) = segment.from {
            ensure(from < next_index, TrunkError::InvalidSegment);
        }
        let planned_cost = self.planned_cost.try_get().none_if_missing().unwrap_or(0);
        let planned_cost = planned_cost
            .checked_add(segment.cost)
            .or_throw(TrunkError::PlanTooCostly);
        self.planned_cost.set(&planned_cost);
        self.segments.push_with(|slot| slot.set(&segment));
        next_index
    }

    /// Bid `amount` for the house at the end of `segment`: the most it will pay to be connected.
    /// Only that house may, and only while bidding is open. A new bid replaces the last; zero
    /// withdraws.
    ///
    /// The bid is escrowed: raising it takes the difference on an allowance the caller grants this
    /// contract, and lowering it pays the difference back.
    pub fn bid(&mut self, segment: u32, amount: u64) {
        let terms = self.open_terms();
        let house = get_caller();
        ensure(
            self.segment(segment).house == Some(house),
            TrunkError::NotTheHouse,
        );
        let held = self.bid_of(segment);
        if amount == held {
            return;
        }

        let token = terms.token.client();
        if amount > held {
            token.transfer_from(&house, &get_current_address(), i128::from(amount - held));
        } else {
            token.transfer(&house, i128::from(held - amount));
        }
        // Exclusive: two identical bids in one block would write the same value, which merges,
        // and both would take the difference.
        let mut slot = self.bids.at_mut(&segment);
        if amount == 0 {
            slot.delete_exclusive();
        } else {
            slot.set_exclusive(&amount);
        }
        log_event(&BidChanged {
            house: &house,
            segment,
            amount,
        });
    }

    /// Decide who the line reaches and what each pays, once bidding has closed. Anyone may.
    ///
    /// No money moves here: each house's price is paid when it is claimed for. So settlements in
    /// one block write the same outcome, and merge.
    pub fn settle(&mut self) -> Outcome {
        let terms = self.terms_or_throw();
        ensure(
            get_block_timepoint() >= terms.close,
            TrunkError::BiddingOpen,
        );
        ensure(self.outcome().is_none(), TrunkError::AlreadySettled);
        // Bidding has closed, so what bidding closing now would decide is final.
        let outcome = self.preview();
        self.outcome.set(&outcome);
        log_event(&Settled {
            cost: outcome.cost,
            revenue: outcome.revenue,
        });
        outcome
    }

    /// Pay out the bid of the house at the end of `segment`, once the line is settled: the builder
    /// its price, if the line reaches it, and the house the rest. Anyone may, for any house: the
    /// builder is owed, and so is the house. Returns what the house paid.
    pub fn claim(&mut self, segment: u32) -> u64 {
        let terms = self.terms_or_throw();
        let outcome = self.outcome().or_throw(TrunkError::NotSettled);
        let held = self.bid_of(segment);
        ensure(held > 0, TrunkError::NothingToClaim);
        let house = self
            .segment(segment)
            .house
            .expect("only the house at a segment bids for it");
        // A connected house's price is at most its bid.
        let price = outcome.prices.0[index(segment)].unwrap_or(0);
        let refund = held - price;

        // Exclusive: two claims in one block would both delete the bid, deletes merge, and both
        // would pay out.
        self.bids.at_mut(&segment).delete_exclusive();
        let token = terms.token.client();
        if price > 0 {
            token.transfer(&terms.builder, i128::from(price));
        }
        if refund > 0 {
            token.transfer(&house, i128::from(refund));
        }
        log_event(&Claimed {
            house: &house,
            segment,
            paid: price,
            refunded: refund,
        });
        price
    }

    /// The line's terms.
    pub fn terms(&self) -> Terms {
        self.terms_or_throw()
    }

    /// How many segments the plan has.
    pub fn segment_count(&self) -> u32 {
        self.segments.len()
    }

    /// The segment at index `segment`, as the builder laid it out.
    pub fn segment(&self, segment: u32) -> Segment {
        self.ensure_planned(segment);
        self.segments.at(segment).get()
    }

    /// The bid escrowed for the house at the end of `segment`, or zero if there is none.
    pub fn bid_of(&self, segment: u32) -> u64 {
        self.bids
            .at(&segment)
            .try_get()
            .none_if_missing()
            .unwrap_or(0)
    }

    /// What the house at the end of `segment` would pay if it and every house bidding now were
    /// connected. Each neighbour who joins lowers it.
    pub fn quote(&self, segment: u32) -> u64 {
        self.ensure_planned(segment);
        let (plan, bids) = self.plan_and_bids();
        let mut connected: Vec<bool> = bids.iter().map(Option::is_some).collect();
        let at = index(segment);
        connected[at] = true;
        share::prices(&plan, &connected)[at]
    }

    /// The outcome if bidding closed now.
    pub fn preview(&self) -> Outcome {
        let (plan, bids) = self.plan_and_bids();
        share::connect(&plan, &bids)
    }

    /// The outcome, once settled.
    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome.try_get().none_if_missing()
    }
}

impl Trunk {
    // The line's terms, or `NotInitialized` if it has none.
    fn terms_or_throw(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(TrunkError::NotInitialized)
    }

    // The line's terms, or `BiddingClosed` if bidding is over.
    fn open_terms(&self) -> Terms {
        let terms = self.terms_or_throw();
        ensure(
            get_block_timepoint() < terms.close,
            TrunkError::BiddingClosed,
        );
        terms
    }

    // `NoSuchSegment` unless `segment` is in the plan.
    fn ensure_planned(&self, segment: u32) {
        ensure(segment < self.segments.len(), TrunkError::NoSuchSegment);
    }

    // Every segment of the plan, and the bid at the end of each.
    fn plan_and_bids(&self) -> (Vec<Segment>, Vec<Option<u64>>) {
        let count = self.segments.len();
        let plan = (0..count).map(|i| self.segments.at(i).get()).collect();
        let bids = (0..count)
            .map(|i| self.bids.at(&i).try_get().none_if_missing())
            .collect();
        (plan, bids)
    }
}
