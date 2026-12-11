use crate::mes::{self, BALLOTS, MAX_PROJECTS};
use alloc::vec;
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, Deletable, Map, Value};
use thruput_sdk::*;

/// Gas to give `tally`: about one and a half times what the costliest tally takes in the RV32
/// guest, 49 million with stake behind all 1,023 ballots of ten projects. Most of that, 40 million,
/// is reading the ballots' counters; the method itself takes 6 to 10 million. See
/// `tests/test_rv32.rs`.
pub const TALLY_GAS: u64 = 75_000_000;

/// The most bytes an item a caller pays for can hold: a vote, with a ballot of all ten projects
/// and the largest stake. A funder's contribution and the stake behind a ballot are counters.
pub const MAX_ITEM_BYTES: u32 = 21;

/// The item fee that pays for the largest item a caller stores, at the network's prices: one data
/// item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// A project's name.
pub type Name = heapless::String<48>;

/// The projects a round can fund, in the order ballots number them.
pub type Projects = VecM<Project, { MAX_PROJECTS as u32 }>;

/// The projects bought, in the order the tally bought them, by index.
pub type Order = VecM<u32, { MAX_PROJECTS as u32 }>;

/// Something a round can fund.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Project {
    pub name: Name,
    /// Who is paid the cost if the project is bought.
    pub recipient: ContractAddress,
    /// What the project costs, in the currency. Bought, it is paid exactly this.
    pub cost: i128,
}

/// How a round runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token the budget is in.
    pub currency: Address<ERC20Client>,

    /// The token voters stake. It may be the currency. Neither is the native token, which pays
    /// for the round's storage.
    pub stake_token: Address<ERC20Client>,

    /// When funding and voting close, and the tally may run.
    pub closes: TimePoint,

    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A voter's ballot and the stake behind it.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Vote {
    /// The projects approved, as bits: bit `j` for project `j`.
    pub ballot: u32,
    pub stake: i128,
}

/// What the tally decided.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Outcome {
    /// The projects bought, as a ballot is written.
    pub funded: u32,
    /// The projects bought, in the order the tally bought them.
    pub order: Order,
    /// The budget when the round closed.
    pub budget: i128,
    /// What the projects bought cost. The rest goes back to the funders.
    pub spent: i128,
    /// The stake that voted.
    pub stake: i128,
}

#[contract_exception]
pub enum EqualSharesError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a round can run on: see `initialize`.
    InvalidTerms = 3,
    /// One to ten projects, each named, with a cost and a recipient other than the round.
    InvalidProjects = 4,
    /// Funding and voting are over.
    Closed = 5,
    /// Funding and voting are still open.
    StillOpen = 6,
    AlreadyTallied = 7,
    NotTallied = 8,
    /// A ballot approves at least one of the round's projects, and no other.
    InvalidBallot = 9,
    /// An amount must not be negative, and a contribution or a first vote must be more than
    /// nothing.
    InvalidAmount = 10,
    /// The caller has no vote to take back.
    NoVote = 11,
    /// The caller funded nothing, or had their refund already.
    NothingToRefund = 12,
    /// Stakes can be withdrawn before the round closes, or once it is tallied.
    Counting = 13,
}

#[derive(Event, Clone, Debug)]
pub struct Funded {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// A voter's vote now stands at `ballot`, with `stake` behind it.
#[derive(Event, Clone, Debug)]
pub struct Voted {
    #[topic]
    pub voter: ContractAddress,
    pub ballot: u32,
    pub stake: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Withdrawn {
    #[topic]
    pub voter: ContractAddress,
    pub stake: i128,
}

/// The tally bought a project, and paid its recipient its cost.
#[derive(Event, Clone, Debug)]
pub struct Bought {
    #[topic]
    pub project: u32,
    #[topic]
    pub recipient: ContractAddress,
    pub cost: i128,
    /// Where it came in the order the tally bought projects, from zero.
    pub place: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Tallied {
    pub funded: u32,
    pub budget: i128,
    pub spent: i128,
    pub stake: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Refunded {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// A grants round: funders pool a budget, voters stake on the projects they approve, and the
/// tally buys projects by the Method of Equal Shares. See [`mes`].
///
/// Each voter controls a share of the budget in proportion to their stake, so a majority spends
/// the majority's share and no more. What no group of supporters could afford goes back to the
/// funders, in proportion to what they put in.
#[thruput_sdk::storage]
pub struct Round {
    terms: Value<Terms>,
    projects: Array<Value<Project>, MAX_PROJECTS>,
    project_count: Value<u32>,

    // The stake behind each ballot, which is the set of projects it approves. Votes add to these
    // and additions merge, so any number of votes land in one block, the same ballot or not. The
    // tally reads one counter per ballot, however many voted.
    ballots: Array<Balance, BALLOTS>,
    votes: Map<ContractAddress, Value<Vote>>,

    // The budget, and what each funder put into it. Contributions add, and additions merge.
    budget: Balance,
    contributions: Map<ContractAddress, Balance>,

    outcome: Value<Outcome>,
}

impl Round {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(EqualSharesError::NotInitialized)
    }

    fn valid_terms(terms: &Terms) -> bool {
        let usable = |token: ContractAddress| {
            token != ContractAddress::default()
                && token != get_current_address()
                && token != ADDRESS_NATIVE_TOKEN
        };
        usable(*terms.currency)
            && usable(*terms.stake_token)
            && terms.closes > get_block_timepoint()
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(2).is_some()
    }

    fn valid_project(project: &Project) -> bool {
        !project.name.trim().is_empty()
            && project.cost > 0
            && project.recipient != ContractAddress::default()
            && project.recipient != get_current_address()
    }

    fn open(&self) -> Terms {
        let terms = self.load();
        ensure(
            get_block_timepoint() < terms.closes,
            EqualSharesError::Closed,
        );
        terms
    }

    // Every ballot this round can take: the sets of its projects.
    fn ballot_count(&self) -> usize {
        1 << self.project_count.get()
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: i128) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = terms.item_fee * items;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                payer,
                &get_current_address(),
                fee,
            );
        }
    }
}

#[contract(
    throws(EqualSharesError, thruput_erc20_if::ERC20Error),
    emits(Funded, Voted, Withdrawn, Bought, Tallied, Refunded)
)]
impl Round {
    /// Start the round. Call it in the transaction that deploys the contract.
    ///
    /// The currency and the stake token are tokens other than this contract and the native
    /// token, the round closes after this block, and the item fee is not negative. There are one
    /// to [`MAX_PROJECTS`] projects, each named, costing more than nothing, and paying a recipient
    /// other than the round. A ballot numbers them in this order.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its own
    /// items before deploying it: its terms, its projects, the budget and the outcome.
    pub fn initialize(&mut self, terms: Terms, projects: Projects) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            EqualSharesError::AlreadyInitialized,
        );
        ensure(Self::valid_terms(&terms), EqualSharesError::InvalidTerms);
        ensure(
            !projects.is_empty() && projects.iter().all(Self::valid_project),
            EqualSharesError::InvalidProjects,
        );
        self.terms.set_exclusive(&terms);
        for (index, project) in projects.iter().enumerate() {
            self.projects.at_mut(index as u32).set(project);
        }
        self.project_count.set(&(projects.len() as u32));
    }

    /// Add `amount` of the currency to the budget, on an allowance, while the round is open.
    ///
    /// The caller pays the item fee for their contribution when they first fund, in native tokens
    /// on an allowance. A contribution is not taken back, but what the tally does not spend is
    /// refunded: see [`refund`](Self::refund).
    pub fn fund(&mut self, amount: i128) {
        let terms = self.open();
        ensure(amount > 0, EqualSharesError::InvalidAmount);
        let funder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&funder, &get_current_address(), amount);
        self.budget.lazy_increase(amount);
        let mut contribution = self.contributions.at_mut(&funder);
        let first = contribution.get() == 0;
        contribution.lazy_increase(amount);
        if first {
            Self::charge(&terms, &funder, 1);
        }
        log_event(&Funded { funder, amount });
    }

    /// Vote for `ballot`, the set of projects the caller approves, as bits, staking `stake` more
    /// of the stake token on an allowance. Returns the caller's vote.
    ///
    /// All the caller's stake stands behind their latest ballot: voting again moves it there, and
    /// may add to it. The stake is locked until the round is tallied, or withdrawn while it is
    /// open. The caller pays the item fee for their vote when they first vote, and for the
    /// ballot's stake when they move to another ballot.
    pub fn vote(&mut self, ballot: u32, stake: i128) -> Vote {
        let terms = self.open();
        ensure(
            ballot != 0 && (ballot as usize) < self.ballot_count(),
            EqualSharesError::InvalidBallot,
        );
        ensure(stake >= 0, EqualSharesError::InvalidAmount);
        let voter = get_caller();

        let before = self.vote_of(voter);
        let mut items = 0;
        let moved = match before {
            Some(before) if before.ballot == ballot => 0,
            Some(before) => {
                self.ballots
                    .at_mut(before.ballot)
                    .lazy_decrease(before.stake);
                items += 1;
                before.stake
            }
            None => {
                ensure(stake > 0, EqualSharesError::InvalidAmount);
                items += 2;
                0
            }
        };
        self.ballots.at_mut(ballot).lazy_increase(moved + stake);

        if stake > 0 {
            terms
                .stake_token
                .client()
                .transfer_from(&voter, &get_current_address(), stake);
        }
        let vote = Vote {
            ballot,
            stake: before.map_or(0, |before| before.stake) + stake,
        };
        // Exclusive. Two votes by one voter in one block both move the stake the block started
        // with, and two alike write the same vote, which a plain write lets both land.
        self.votes.at_mut(&voter).set_exclusive(&vote);
        Self::charge(&terms, &voter, items);
        log_event(&Voted {
            voter,
            ballot,
            stake: vote.stake,
        });
        vote
    }

    /// Take back the caller's stake, and with it their vote: before the round closes, or once it
    /// is tallied. Returns the stake.
    pub fn withdraw(&mut self) -> i128 {
        let terms = self.load();
        let open = get_block_timepoint() < terms.closes;
        ensure(open || self.outcome().is_some(), EqualSharesError::Counting);
        let voter = get_caller();
        let vote = self.vote_of(voter).or_throw(EqualSharesError::NoVote);

        if open {
            self.ballots.at_mut(vote.ballot).lazy_decrease(vote.stake);
        }
        // Exclusive. Two withdrawals by one voter in one block both find the stake, and both
        // delete the same vote, which a plain delete lets both do: the second would be paid out
        // of other voters' stakes.
        self.votes.at_mut(&voter).delete_exclusive();
        terms.stake_token.client().transfer(&voter, vote.stake);
        log_event(&Withdrawn {
            voter,
            stake: vote.stake,
        });
        vote.stake
    }

    /// Buy projects by the Method of Equal Shares, with the budget and the stakes as the round
    /// closed, and pay each one bought its cost. Anyone may call it, once, after the round closes.
    /// Give it [`TALLY_GAS`].
    pub fn tally(&mut self) -> Outcome {
        let terms = self.load();
        ensure(
            get_block_timepoint() >= terms.closes,
            EqualSharesError::StillOpen,
        );
        ensure(self.outcome().is_none(), EqualSharesError::AlreadyTallied);

        let projects = self.projects();
        let costs: Vec<u128> = projects
            .iter()
            .map(|project| project.cost as u128)
            .collect();
        let mut stakes = vec![0u128; self.ballot_count()];
        let mut stake: i128 = 0;
        for (ballot, slot) in stakes.iter_mut().enumerate() {
            let behind = self.ballots.at(ballot as u32).get();
            *slot = behind as u128;
            stake = stake.saturating_add(behind);
        }
        let budget = self.budget.get();
        let selection = mes::equal_shares(budget as u128, &costs, &stakes);

        let mut order = Vec::with_capacity(selection.count);
        for (place, &index) in selection.order().iter().enumerate() {
            let project = &projects[usize::from(index)];
            terms
                .currency
                .client()
                .transfer(&project.recipient, project.cost);
            log_event(&Bought {
                project: index.into(),
                recipient: project.recipient,
                cost: project.cost,
                place: place as u32,
            });
            order.push(u32::from(index));
        }

        let outcome = Outcome {
            funded: selection.funded,
            order: order.try_into().expect("at most every project"),
            budget,
            spent: selection.spent as i128,
            stake,
        };
        // Exclusive, so that of two tallies in one block, one lands.
        self.outcome.set_exclusive(&outcome);
        log_event(&Tallied {
            funded: outcome.funded,
            budget,
            spent: outcome.spent,
            stake,
        });
        outcome
    }

    /// Pay the caller their part of what the tally did not spend: the unspent budget times their
    /// contribution over the budget, rounded down. Returns the amount.
    pub fn refund(&mut self) -> i128 {
        let terms = self.load();
        let outcome = self.outcome().or_throw(EqualSharesError::NotTallied);
        let funder = get_caller();
        let mut contribution = self.contributions.at_mut(&funder);
        let given = contribution.get();
        ensure(given > 0, EqualSharesError::NothingToRefund);
        // Of two refunds to one funder in one block, both decrease from what the block started
        // with, and only one fits.
        contribution.decrease(given);

        let amount = mul_div_i128(outcome.budget - outcome.spent, given, outcome.budget);
        if amount > 0 {
            terms.currency.client().transfer(&funder, amount);
        }
        log_event(&Refunded { funder, amount });
        amount
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    pub fn projects(&self) -> Projects {
        let projects: Vec<Project> = (0..self.project_count.get())
            .map(|index| self.projects.at(index).get())
            .collect();
        projects.try_into().expect("at most MAX_PROJECTS")
    }

    /// The budget so far, as of this block's start.
    pub fn budget(&self) -> i128 {
        self.budget.get()
    }

    /// What `funder` has put in, less any refund.
    pub fn contribution(&self, funder: ContractAddress) -> i128 {
        self.contributions.at(&funder).get()
    }

    /// The stake behind `ballot`, as of this block's start.
    pub fn stake_behind(&self, ballot: u32) -> i128 {
        if (ballot as usize) < self.ballot_count() {
            self.ballots.at(ballot).get()
        } else {
            0
        }
    }

    /// The stake approving each project, as of this block's start. Reads every ballot.
    pub fn approvals(&self) -> VecM<i128, { MAX_PROJECTS as u32 }> {
        let count = self.project_count.get() as usize;
        let mut approvals = [0i128; MAX_PROJECTS];
        for ballot in 1..self.ballot_count() {
            let stake = self.ballots.at(ballot as u32).get();
            for (project, approval) in approvals[..count].iter_mut().enumerate() {
                if ballot & (1 << project) != 0 {
                    *approval = approval.saturating_add(stake);
                }
            }
        }
        approvals[..count]
            .to_vec()
            .try_into()
            .expect("at most MAX_PROJECTS")
    }

    pub fn vote_of(&self, voter: ContractAddress) -> Option<Vote> {
        self.votes.at(&voter).try_get().none_if_missing()
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome.try_get().none_if_missing()
    }
}
