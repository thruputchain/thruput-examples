use crate::growth::{self, MAX_HALF_LIVES, MAX_STAKE};
use crate::threshold::{BPS, threshold};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Balance, CapacityConstraint, Map, Value};
use thruput_sdk::*;

/// The shortest half-life the terms may set.
pub const MIN_HALF_LIFE: TimeSpan = TimeSpan::from_secs(60);

/// The longest half-life the terms may set.
pub const MAX_HALF_LIFE: TimeSpan = TimeSpan::from_days(365);

/// The rules a treasury runs on. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// What supporters stake on proposals. Neither token is the treasury itself.
    pub stake_token: Address<ERC20Client>,

    /// What the treasury holds and pays out. Anyone funds it by sending it this token. Not the
    /// stake token, so that stakes are never paid out.
    pub funds_token: Address<ERC20Client>,

    /// How long conviction takes to close half the gap to the stake behind a proposal, from
    /// [`MIN_HALF_LIFE`] to [`MAX_HALF_LIFE`].
    pub half_life: TimeSpan,

    /// How long a proposal stays open: at most [`MAX_HALF_LIVES`] half-lives.
    pub lifetime: TimeSpan,

    /// The most of the treasury one proposal may ask for, in basis points: `β`. A proposal for
    /// that much or more can never pass.
    pub max_share_bps: u32,

    /// The share of the effective supply a small proposal needs as conviction, in basis points:
    /// `m`.
    pub min_support_bps: u32,

    /// The least the effective supply counts as, in the stake token, from 1 to [`MAX_STAKE`], so
    /// that a few supporters cannot pass proposals while nobody else stakes.
    pub min_effective_supply: i128,

    /// What a proposal pays the treasury, in the funds token: at most [`MAX_STAKE`].
    pub proposal_fee: i128,
}

/// A proposal: its proposer, and a number the proposer picks, so that proposers never contend
/// for a counter.
// `Debug` on the guest too, since the events that carry it derive it.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProposalId {
    pub proposer: ContractAddress,
    pub number: u32,
}

/// What a proposal asks for. Fixed when it is made.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Proposal {
    /// Who is paid if it passes.
    pub beneficiary: ContractAddress,
    /// What they are paid, in the funds token.
    pub amount: i128,
    /// The SHA-256 of the proposal's text, published off the chain.
    pub about: SHA256Hash,
    /// When it was made: its clock starts here.
    pub created: TimePoint,
}

/// Where a proposal is in its life.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Status {
    /// Taking stakes, and passes once its conviction reaches its threshold.
    Open = 0,
    /// Its lifetime ran out before it passed.
    Expired = 1,
    /// It passed, and was paid.
    Executed = 2,
    /// Its proposer withdrew it.
    Cancelled = 3,
}

/// Where a proposal stands now.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Standing {
    /// Where it is in its life.
    pub status: Status,
    /// What is staked on it.
    pub stake: i128,
    /// Its conviction now, or when it expired.
    pub conviction: i128,
    /// The conviction it needs now. `None` if no stake could reach it: it asks for too much of
    /// the treasury.
    pub threshold: Option<i128>,
    /// When its lifetime runs out.
    pub expires: TimePoint,
}

/// Why a call to the treasury was refused.
#[contract_exception]
pub enum ConvictionError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a treasury can run on: see `Terms`.
    InvalidTerms = 3,
    /// An amount is not positive.
    BadAmount = 4,
    /// The proposer already made a proposal of this number.
    ProposalTaken = 5,
    NoSuchProposal = 6,
    /// The proposal is executed, cancelled or expired.
    NotOpen = 7,
    /// The proposal is open: a stake on it is returned only to its supporter.
    StillOpen = 8,
    /// The proposal asks for the most of the treasury one may, or more.
    Unreachable = 9,
    /// The proposal's conviction is below its threshold.
    NotEnoughConviction = 10,
    /// Only a proposal's proposer cancels it.
    NotProposer = 11,
    /// The stake would take the proposal over [`MAX_STAKE`].
    ProposalFull = 12,
    /// The supporter has staked less than that on the proposal, or nothing.
    NotEnoughStaked = 13,
    /// The treasury paid a proposal in this block already.
    PaidThisBlock = 14,
}

#[derive(Event, Clone, Debug)]
pub struct Proposed {
    #[topic]
    pub proposer: ContractAddress,
    #[topic]
    pub number: u32,
    pub beneficiary: ContractAddress,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Staked {
    #[topic]
    pub supporter: ContractAddress,
    pub proposal: ProposalId,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Withdrawn {
    #[topic]
    pub supporter: ContractAddress,
    pub proposal: ProposalId,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Executed {
    #[topic]
    pub beneficiary: ContractAddress,
    pub proposal: ProposalId,
    pub amount: i128,
    pub conviction: i128,
    pub threshold: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Cancelled {
    #[topic]
    pub proposer: ContractAddress,
    pub proposal: ProposalId,
}

/// A treasury that pays a proposal once the conviction behind it, stake that grows and fades with
/// time, is enough for what it asks.
#[thruput_sdk::storage]
pub struct Conviction {
    terms: Value<Terms>,
    proposals: Map<ProposalId, Value<Proposal>>,
    // Executed or cancelled, once the proposal is; absent while it is open or expired.
    closed: Map<ProposalId, Value<Status>>,
    // What each proposal may still take: `MAX_STAKE` less its stake. The runtime keeps it at or
    // above zero across every stake in a block, so no proposal holds more than the sums can carry.
    room: Map<ProposalId, CapacityConstraint>,
    // What each proposal's stakes earn by the time it closes. See `growth`.
    earnings: Map<ProposalId, Balance>,
    stakes: Map<ProposalId, Map<ContractAddress, Balance>>,
    // The stake held on every proposal: the effective supply, above the terms' floor.
    total_staked: Balance,
    // The block of the last payout, written exclusively, so that a block pays one proposal.
    last_payout: Value<BlockHeight>,
}

impl Conviction {
    fn require_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(ConvictionError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let (stake, funds) = (terms.stake_token, terms.funds_token);
        let unset = ContractAddress::default();
        let here = get_current_address();
        stake != unset
            && funds != unset
            && stake != here
            && funds != here
            && stake != funds
            && (MIN_HALF_LIFE..=MAX_HALF_LIFE).contains(&terms.half_life)
            && terms.lifetime > TimeSpan::ZERO
            && terms.lifetime <= terms.half_life * u64::from(MAX_HALF_LIVES)
            && (1..=BPS).contains(&terms.max_share_bps)
            && (1..=BPS).contains(&terms.min_support_bps)
            && (1..=MAX_STAKE).contains(&terms.min_effective_supply)
            && (0..=MAX_STAKE).contains(&terms.proposal_fee)
    }

    fn require_proposal(&self, id: &ProposalId) -> Proposal {
        self.proposals
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(ConvictionError::NoSuchProposal)
    }

    fn status(
        &self,
        id: &ProposalId,
        proposal: &Proposal,
        terms: &Terms,
        now: TimePoint,
    ) -> Status {
        match self.closed.at(id).try_get().none_if_missing() {
            Some(closed) => closed,
            None if now < proposal.created + terms.lifetime => Status::Open,
            None => Status::Expired,
        }
    }

    fn total_stake_on(&self, id: &ProposalId) -> i128 {
        MAX_STAKE - self.room.at(id).get_remaining_capacity()
    }

    // The proposal's clock reading at `now`. The clock stops when the proposal expires, so that
    // the conviction it expired with stays as it was while its stakes go home.
    fn reading_at(proposal: &Proposal, terms: &Terms, now: TimePoint) -> i128 {
        let elapsed = now - proposal.created;
        growth::clock(elapsed.min(terms.lifetime), terms.half_life)
    }

    fn conviction_of(&self, id: &ProposalId, stake: i128, reading: i128) -> i128 {
        growth::conviction(stake, self.earnings.at(id).get(), reading)
    }

    fn effective_supply_for(&self, terms: &Terms) -> i128 {
        self.total_staked.get().max(terms.min_effective_supply)
    }

    fn threshold_of(&self, proposal: &Proposal, terms: &Terms) -> Option<i128> {
        let funds = terms
            .funds_token
            .client()
            .get_balance_of(&get_current_address());
        threshold(
            proposal.amount,
            funds,
            self.effective_supply_for(terms),
            terms.max_share_bps,
            terms.min_support_bps,
        )
    }

    // Return `amount` of what `supporter` staked on proposal `id` to them, and take it out of both
    // sums, so that the proposal's conviction fades from here.
    fn unstake(
        &mut self,
        terms: &Terms,
        id: &ProposalId,
        proposal: &Proposal,
        supporter: &ContractAddress,
        amount: i128,
    ) {
        // Withdrawals in one block each subtract from the stake at the block's start, and the
        // runtime admits no more of them than it holds. Each takes out of the earnings no more than
        // its stake put in, since the clock never runs backward, so neither sum goes below zero.
        self.stakes
            .at_mut(id)
            .at_mut(supporter)
            .try_decrease(amount)
            .or_throw(ConvictionError::NotEnoughStaked);
        self.total_staked.decrease(amount);
        self.room.at_mut(id).consume_capacity(-amount);
        let reading = Self::reading_at(proposal, terms, get_block_timepoint());
        self.earnings
            .at_mut(id)
            .decrease(growth::earnings_to_end(amount, reading));

        terms.stake_token.client().transfer(supporter, amount);
        log_event(&Withdrawn {
            supporter: *supporter,
            proposal: *id,
            amount,
        });
    }
}

#[contract(
    throws(ConvictionError, thruput_erc20_if::ERC20Error),
    emits(Proposed, Staked, Withdrawn, Executed, Cancelled)
)]
impl Conviction {
    /// Start a treasury on `terms`, in the transaction that deploys the contract.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            ConvictionError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), ConvictionError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Propose paying `amount` of the funds token to `beneficiary`, as the caller's proposal
    /// `number`. `about` is the SHA-256 of the proposal's text. The fee comes from the caller, on
    /// an allowance, and goes to the treasury.
    pub fn propose(
        &mut self,
        number: u32,
        beneficiary: ContractAddress,
        amount: i128,
        about: SHA256Hash,
    ) -> ProposalId {
        let terms = self.require_terms();
        ensure(amount > 0, ConvictionError::BadAmount);
        let id = ProposalId {
            proposer: get_caller(),
            number,
        };
        ensure(
            self.proposals.at(&id).try_get().none_if_missing().is_none(),
            ConvictionError::ProposalTaken,
        );

        if terms.proposal_fee > 0 {
            terms.funds_token.client().transfer_from(
                &id.proposer,
                &get_current_address(),
                terms.proposal_fee,
            );
        }
        // Exclusive: a proposal sent twice in one block writes equal values, which would merge,
        // and pay the fee and open the room twice.
        self.proposals.at_mut(&id).set_exclusive(&Proposal {
            beneficiary,
            amount,
            about,
            created: get_block_timepoint(),
        });
        self.room.at_mut(&id).set_capacity(MAX_STAKE);
        log_event(&Proposed {
            proposer: id.proposer,
            number,
            beneficiary,
            amount,
        });
        id
    }

    /// Stake `amount` of the stake token on proposal `id`, from the caller, on an allowance. It
    /// counts from the next block: conviction at this block's timepoint is unchanged.
    pub fn stake(&mut self, id: ProposalId, amount: i128) {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        let now = get_block_timepoint();
        ensure(
            self.status(&id, &proposal, &terms, now) == Status::Open,
            ConvictionError::NotOpen,
        );
        ensure(amount > 0, ConvictionError::BadAmount);
        ensure(
            amount <= self.room.at(&id).get_remaining_capacity(),
            ConvictionError::ProposalFull,
        );
        self.room.at_mut(&id).consume_capacity(amount);
        let supporter = get_caller();
        terms
            .stake_token
            .client()
            .transfer_from(&supporter, &get_current_address(), amount);

        // The rest only add, so a crowd stakes on one proposal in one block.
        let reading = Self::reading_at(&proposal, &terms, now);
        self.earnings
            .at_mut(&id)
            .increase(growth::earnings_to_end(amount, reading));
        self.stakes.at_mut(&id).at_mut(&supporter).increase(amount);
        self.total_staked.increase(amount);
        log_event(&Staked {
            supporter,
            proposal: id,
            amount,
        });
    }

    /// Withdraw `amount` of what the caller staked on proposal `id`, at any time. Its conviction
    /// fades from here rather than falling at once.
    pub fn withdraw(&mut self, id: ProposalId, amount: i128) {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        ensure(amount > 0, ConvictionError::BadAmount);
        self.unstake(&terms, &id, &proposal, &get_caller(), amount);
    }

    /// Return everything `supporter` staked on proposal `id` to them, once it is executed,
    /// cancelled or expired. Anyone may call it: a stake left on a closed proposal still counts
    /// in the effective supply, and raises every threshold.
    pub fn release(&mut self, id: ProposalId, supporter: ContractAddress) -> i128 {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        ensure(
            self.status(&id, &proposal, &terms, get_block_timepoint()) != Status::Open,
            ConvictionError::StillOpen,
        );
        let amount = self.stakes.at(&id).at(&supporter).get();
        ensure(amount > 0, ConvictionError::NotEnoughStaked);
        self.unstake(&terms, &id, &proposal, &supporter, amount);
        amount
    }

    /// Pay proposal `id`, if its conviction has reached its threshold. Anyone may call it; the
    /// payment goes to the beneficiary. A block pays at most one proposal.
    pub fn execute(&mut self, id: ProposalId) -> i128 {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        let now = get_block_timepoint();
        ensure(
            self.status(&id, &proposal, &terms, now) == Status::Open,
            ConvictionError::NotOpen,
        );
        let needed = self
            .threshold_of(&proposal, &terms)
            .or_throw(ConvictionError::Unreachable);
        let reading = Self::reading_at(&proposal, &terms, now);
        let conviction = self.conviction_of(&id, self.total_stake_on(&id), reading);
        ensure(conviction >= needed, ConvictionError::NotEnoughConviction);
        // The lock below holds against other transactions; this, against a second call in this one.
        let height = get_block_height();
        ensure(
            self.last_payout.try_get().none_if_missing() != Some(height),
            ConvictionError::PaidThisBlock,
        );

        // Not exclusive: an execution and a cancellation in one block write different values,
        // which conflict, and two executions already conflict below.
        self.closed.at_mut(&id).set(&Status::Executed);
        // Exclusive: two payouts in one block would each be judged on the funds at its start.
        self.last_payout.set_exclusive(&height);
        terms
            .funds_token
            .client()
            .transfer(&proposal.beneficiary, proposal.amount);
        log_event(&Executed {
            beneficiary: proposal.beneficiary,
            proposal: id,
            amount: proposal.amount,
            conviction,
            threshold: needed,
        });
        proposal.amount
    }

    /// Withdraw proposal `id`. Only its proposer may, while it is open. Supporters then take their
    /// stakes back with `withdraw`, or anyone with `release`.
    pub fn cancel(&mut self, id: ProposalId) {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        ensure(get_caller() == id.proposer, ConvictionError::NotProposer);
        ensure(
            self.status(&id, &proposal, &terms, get_block_timepoint()) == Status::Open,
            ConvictionError::NotOpen,
        );
        // Not exclusive: two cancellations in one block write the same value and change nothing.
        self.closed.at_mut(&id).set(&Status::Cancelled);
        log_event(&Cancelled {
            proposer: id.proposer,
            proposal: id,
        });
    }

    pub fn terms(&self) -> Terms {
        self.require_terms()
    }

    pub fn proposal(&self, id: ProposalId) -> Option<Proposal> {
        self.proposals.at(&id).try_get().none_if_missing()
    }

    /// Where proposal `id` stands now.
    pub fn standing(&self, id: ProposalId) -> Standing {
        let terms = self.require_terms();
        let proposal = self.require_proposal(&id);
        let now = get_block_timepoint();
        let stake = self.total_stake_on(&id);
        Standing {
            status: self.status(&id, &proposal, &terms, now),
            stake,
            conviction: self.conviction_of(&id, stake, Self::reading_at(&proposal, &terms, now)),
            threshold: self.threshold_of(&proposal, &terms),
            expires: proposal.created + terms.lifetime,
        }
    }

    /// What `supporter` has staked on proposal `id`.
    pub fn stake_of(&self, id: ProposalId, supporter: ContractAddress) -> i128 {
        self.stakes.at(&id).at(&supporter).get()
    }

    /// The effective supply thresholds are measured against: the stake held on every proposal,
    /// or the terms' floor, whichever is more.
    pub fn effective_supply(&self) -> i128 {
        let terms = self.require_terms();
        self.effective_supply_for(&terms)
    }
}
