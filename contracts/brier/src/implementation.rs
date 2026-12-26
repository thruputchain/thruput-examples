use crate::score::{self, MAX_OUTCOMES, Sums};
use core::ops::Range;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Array, Balance, Deletable, Map, Value};
use thruput_sdk::*;

/// The most entries a pool takes.
pub const MAX_ENTRIES: u32 = 1 << 20;

/// The most one entry may wager. With [`MAX_ENTRIES`], it keeps every sum the pool keeps below
/// `2^123`, so no reveal can overflow one.
pub const MAX_WAGER: i128 = 1 << 76;

/// Tags the hash that seals a forecast.
pub const COMMIT_DOMAIN: &[u8] = b"thruput-examples/brier/commit";

/// A question, and the terms forecasts on it are taken on. Fixed when the pool starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token wagers are paid in.
    pub currency: Address<ERC20Client>,

    /// The SHA-256 of the question and how it resolves, published off the chain, so that a
    /// forecaster can check what they are forecasting.
    pub question: SHA256Hash,

    /// How many outcomes the question has: 2 to [`MAX_OUTCOMES`].
    pub outcomes: u32,

    /// Who says which outcome happened.
    pub resolver: ContractAddress,

    /// How many entries the pool takes, at most [`MAX_ENTRIES`]. The creator funds their storage.
    pub entries: u32,

    /// The least an entry may wager, at least 1.
    pub min_wager: i128,

    /// What an entry pays the creator, whatever happens to its forecast.
    pub fee: i128,

    /// When committing ends and revealing starts.
    pub commit_end: TimePoint,

    /// When revealing ends and the resolver may resolve.
    pub reveal_end: TimePoint,

    /// When the resolver's time runs out. A pool not resolved by then is void, and every wager
    /// comes back.
    pub resolve_end: TimePoint,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Pool {
    pub creator: ContractAddress,
    pub terms: Terms,
}

/// An entry: its forecaster, and a number the forecaster picks, so that one forecaster can hold
/// several.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct EntryId {
    pub forecaster: ContractAddress,
    pub number: u32,
}

/// A forecast: the chance it gives each outcome, in basis points that add up to
/// [`PRECISION`](score::PRECISION).
pub type Chances = VecM<u32, MAX_OUTCOMES>;

/// A sealed forecast, the wager on it, and the forecast once revealed.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Entry {
    /// The [`commitment`] to the forecast.
    pub commitment: SHA256Hash,
    pub wager: i128,
    /// The forecast, once revealed.
    pub chances: Option<Chances>,
}

/// What the pool has taken so far.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Totals {
    /// Entries taken.
    pub entries: u32,
    /// What the entries wagered.
    pub committed: i128,
    /// What the revealed entries wagered.
    pub revealed: i128,
}

#[contract_exception]
pub enum BrierError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a pool can run on: see `initialize`.
    InvalidTerms = 3,
    /// Committing has ended.
    CommittingClosed = 4,
    /// This is not the time to reveal: committing has not ended, or revealing has.
    NotRevealing = 5,
    /// This is not the time to resolve: revealing has not ended, or the resolver's time has.
    NotResolving = 6,
    /// Every entry the pool takes is taken.
    PoolFull = 7,
    /// The forecaster already holds an entry of this number.
    EntryTaken = 8,
    /// There is no such entry, or it has been claimed.
    NoSuchEntry = 9,
    /// The wager is below the pool's least, or above [`MAX_WAGER`].
    BadWager = 10,
    /// The forecast does not give each of the question's outcomes a chance, adding up to
    /// [`PRECISION`](score::PRECISION).
    InvalidForecast = 11,
    /// The forecast and salt do not hash to the entry's commitment.
    WrongReveal = 12,
    AlreadyRevealed = 13,
    /// Only the resolver resolves.
    NotResolver = 14,
    /// The question has no such outcome.
    NoSuchOutcome = 15,
    AlreadyResolved = 16,
    /// The pool is neither resolved nor void yet.
    NotSettled = 17,
}

#[derive(Event, Clone, Debug)]
pub struct Committed {
    #[topic]
    pub forecaster: ContractAddress,
    #[topic]
    pub number: u32,
    pub wager: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub forecaster: ContractAddress,
    #[topic]
    pub number: u32,
    pub chances: Chances,
}

#[derive(Event, Clone, Debug)]
pub struct Resolved {
    pub outcome: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub forecaster: ContractAddress,
    #[topic]
    pub number: u32,
    pub payout: i128,
}

/// The commitment that seals the forecast `chances` in entry `id` of the pool at `pool`: the
/// SHA-256 of [`COMMIT_DOMAIN`], the pool, the forecaster, the entry's number, each chance and a
/// random salt, integers big-endian. Naming the forecaster stops a copy being revealed as another's.
pub fn commitment(
    pool: &ContractAddress,
    id: &EntryId,
    chances: &[u32],
    salt: &SHA256Hash,
) -> SHA256Hash {
    let mut hasher = Hasher::new();
    hasher.update(&COMMIT_DOMAIN);
    hasher.update(pool);
    hasher.update(&id.forecaster);
    hasher.update(&id.number.to_be_bytes());
    for chance in chances {
        hasher.update(&chance.to_be_bytes());
    }
    hasher.update(salt);
    hasher.finish()
}

/// A forecasting pool: sealed forecasts on one question, each paid by how much it beat the crowd.
/// The creator funds storage up front: at most fourteen items, and one an entry.
#[thruput_sdk::storage]
pub struct Brier {
    pool: Value<Pool>,
    // An entry is keyed by its forecaster, so committing, revealing and claiming write only the
    // forecaster's own.
    entries: Map<EntryId, Value<Entry>>,
    // Commits only subtract, and the runtime keeps it at or above zero across every commit in a
    // block.
    open_entries: Balance,
    // The rest only add, so a crowd commits or reveals in one block.
    committed: Balance,
    revealed: Balance,
    chance_sums: Array<Balance, { MAX_OUTCOMES as usize }>,
    square_sum: Balance,
    outcome: Value<u32>,
}

/// Where a pool stands once its forecasts are in.
enum Settlement {
    /// Neither resolved nor void yet.
    Pending,
    Resolved(u32),
    /// The resolver's time ran out: every wager comes back.
    Void,
}

impl Brier {
    fn require_pool(&self) -> Pool {
        self.pool
            .try_get()
            .none_if_missing()
            .or_throw(BrierError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && (2..=MAX_OUTCOMES).contains(&terms.outcomes)
            && terms.resolver != ContractAddress::default()
            && (1..=MAX_ENTRIES).contains(&terms.entries)
            && (1..=MAX_WAGER).contains(&terms.min_wager)
            && (0..=MAX_WAGER).contains(&terms.fee)
            && get_block_timepoint() < terms.commit_end
            && terms.commit_end < terms.reveal_end
            && terms.reveal_end < terms.resolve_end
    }

    fn stored_entry(&self, id: &EntryId) -> Option<Entry> {
        self.entries.at(id).try_get().none_if_missing()
    }

    fn settlement(&self, terms: &Terms) -> Settlement {
        match self.outcome.try_get().none_if_missing() {
            Some(outcome) => Settlement::Resolved(outcome),
            None if get_block_timepoint() >= terms.resolve_end => Settlement::Void,
            None => Settlement::Pending,
        }
    }

    // The sums, with every wager not yet revealed counted as forfeited. Of the chance sums, only
    // those of `outcomes` are read: a payout needs one.
    fn sums(&self, outcomes: Range<u32>) -> Sums {
        let wagers = self.revealed.get() as u128;
        let mut sums = Sums {
            wagers,
            squares: self.square_sum.get() as u128,
            forfeited: self.committed.get() as u128 - wagers,
            ..Sums::default()
        };
        for outcome in outcomes {
            sums.chances[outcome as usize] = self.chance_sums.at(outcome).get() as u128;
        }
        sums
    }

    // What `entry` is paid if `outcome` happens, on the sums so far.
    fn payout(entry: &Entry, outcome: u32, sums: &Sums) -> i128 {
        if sums.wagers == 0 {
            // Nothing was revealed, so there is nothing to score against: every wager comes back.
            return entry.wager;
        }
        match &entry.chances {
            Some(chances) => {
                score::payout(entry.wager as u128, chances, outcome as usize, sums) as i128
            }
            None => 0,
        }
    }
}

#[contract(
    throws(BrierError, thruput_erc20_if::ERC20Error),
    emits(Committed, Revealed, Resolved, Claimed)
)]
impl Brier {
    /// Start a pool, created by the caller, in the transaction that deploys the contract.
    /// Committing ends after this block, then revealing, then resolving, in that order.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.pool.try_get().none_if_missing().is_none(),
            BrierError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), BrierError::InvalidTerms);
        self.open_entries.increase(i128::from(terms.entries));
        self.pool.set_exclusive(&Pool {
            creator: get_caller(),
            terms,
        });
    }

    /// Take entry `number` of the caller's, sealing a forecast in it with `commitment`, and wager
    /// `wager` on it. The wager and the fee come from the caller, on an allowance.
    pub fn commit(&mut self, number: u32, commitment: SHA256Hash, wager: i128) -> EntryId {
        let Pool { creator, terms } = self.require_pool();
        ensure(
            get_block_timepoint() < terms.commit_end,
            BrierError::CommittingClosed,
        );
        ensure(
            (terms.min_wager..=MAX_WAGER).contains(&wager),
            BrierError::BadWager,
        );
        let id = EntryId {
            forecaster: get_caller(),
            number,
        };
        ensure(self.stored_entry(&id).is_none(), BrierError::EntryTaken);
        ensure(self.open_entries.get() > 0, BrierError::PoolFull);

        // Commits in one block each subtract from the count at the block's start, and the runtime
        // admits no more of them than it holds, so the last entry goes to one commit.
        self.open_entries.decrease(1);
        let currency = terms.currency.client();
        currency.transfer_from(&id.forecaster, &get_current_address(), wager);
        if terms.fee > 0 {
            currency.transfer_from(&id.forecaster, &creator, terms.fee);
        }

        // Exclusive: a commit sent twice in one block writes equal entries, which would merge and
        // take the wager twice.
        self.entries.at_mut(&id).set_exclusive(&Entry {
            commitment,
            wager,
            chances: None,
        });
        self.committed.increase(wager);
        log_event(&Committed {
            forecaster: id.forecaster,
            number,
            wager,
        });
        id
    }

    /// Reveal the forecast sealed in entry `id`. Anyone who knows the salt may reveal it.
    pub fn reveal(&mut self, id: EntryId, chances: Chances, salt: SHA256Hash) {
        let Pool { terms, .. } = self.require_pool();
        let now = get_block_timepoint();
        ensure(
            terms.commit_end <= now && now < terms.reveal_end,
            BrierError::NotRevealing,
        );
        let entry = self.stored_entry(&id).or_throw(BrierError::NoSuchEntry);
        ensure(entry.chances.is_none(), BrierError::AlreadyRevealed);
        ensure(
            score::is_valid(&chances, terms.outcomes),
            BrierError::InvalidForecast,
        );
        let expected = commitment(&get_current_address(), &id, &chances, &salt);
        ensure(expected == entry.commitment, BrierError::WrongReveal);

        let wager = entry.wager;
        self.revealed.increase(wager);
        for (outcome, &chance) in (0..).zip(chances.iter()) {
            self.chance_sums
                .at_mut(outcome)
                .increase(wager * i128::from(chance));
        }
        self.square_sum
            .increase(wager * score::sum_of_squares(&chances) as i128);

        // Exclusive: two reveals of one entry in a block write equal entries, which would merge,
        // and add the forecast to the sums twice.
        let revealed_entry = Entry {
            chances: Some(chances),
            ..entry
        };
        self.entries.at_mut(&id).set_exclusive(&revealed_entry);
        log_event(&Revealed {
            forecaster: id.forecaster,
            number: id.number,
            chances: revealed_entry.chances.unwrap(),
        });
    }

    /// Say which outcome happened. Only the resolver may, once, after revealing ends and before
    /// its time runs out.
    pub fn resolve(&mut self, outcome: u32) {
        let Pool { terms, .. } = self.require_pool();
        ensure(get_caller() == terms.resolver, BrierError::NotResolver);
        let now = get_block_timepoint();
        ensure(
            terms.reveal_end <= now && now < terms.resolve_end,
            BrierError::NotResolving,
        );
        ensure(outcome < terms.outcomes, BrierError::NoSuchOutcome);
        ensure(
            self.outcome.try_get().none_if_missing().is_none(),
            BrierError::AlreadyResolved,
        );
        // Not exclusive: two resolutions of one outcome in a block write the same value and pay
        // nobody, and two of different outcomes conflict.
        self.outcome.set(&outcome);
        log_event(&Resolved { outcome });
    }

    /// Pay entry `id` what it is owed, once the pool is resolved or void, and return the payout.
    /// Anyone may call it; the payout goes to the forecaster.
    pub fn claim(&mut self, id: EntryId) -> i128 {
        let Pool { terms, .. } = self.require_pool();
        let entry = self.stored_entry(&id).or_throw(BrierError::NoSuchEntry);
        let payout = match self.settlement(&terms) {
            Settlement::Pending => throw(BrierError::NotSettled),
            Settlement::Resolved(outcome) => {
                Self::payout(&entry, outcome, &self.sums(outcome..outcome + 1))
            }
            Settlement::Void => entry.wager,
        };

        // Exclusive: two claims in one block would both delete the entry, and deletes merge.
        self.entries.at_mut(&id).delete_exclusive();
        if payout > 0 {
            terms.currency.client().transfer(&id.forecaster, payout);
        }
        log_event(&Claimed {
            forecaster: id.forecaster,
            number: id.number,
            payout,
        });
        payout
    }

    pub fn pool(&self) -> Pool {
        self.require_pool()
    }

    /// Entry `id`, until it is claimed.
    pub fn entry(&self, id: EntryId) -> Option<Entry> {
        self.stored_entry(&id)
    }

    pub fn totals(&self) -> Totals {
        let Pool { terms, .. } = self.require_pool();
        Totals {
            entries: terms.entries - self.open_entries.get() as u32,
            committed: self.committed.get(),
            revealed: self.revealed.get(),
        }
    }

    /// The crowd's forecast: the chances revealed so far, averaged by wager and rounded down.
    /// `None` until a forecast is revealed.
    pub fn crowd(&self) -> Option<Chances> {
        let Pool { terms, .. } = self.require_pool();
        self.sums(0..terms.outcomes).crowd(terms.outcomes).map(VecM)
    }

    /// The outcome the resolver gave, once it has.
    pub fn outcome(&self) -> Option<u32> {
        self.outcome.try_get().none_if_missing()
    }

    /// Whether the pool is void: the resolver's time ran out before it resolved.
    pub fn is_void(&self) -> bool {
        let Pool { terms, .. } = self.require_pool();
        matches!(self.settlement(&terms), Settlement::Void)
    }

    /// What entry `id` would be paid if `outcome` happened, on the forecasts revealed so far:
    /// wagers not revealed yet count as forfeited.
    pub fn quote(&self, id: EntryId, outcome: u32) -> i128 {
        let Pool { terms, .. } = self.require_pool();
        ensure(outcome < terms.outcomes, BrierError::NoSuchOutcome);
        let entry = self.stored_entry(&id).or_throw(BrierError::NoSuchEntry);
        Self::payout(&entry, outcome, &self.sums(outcome..outcome + 1))
    }
}
