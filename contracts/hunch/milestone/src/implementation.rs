use hunch::{FLAG_BYTES, HunchClient, HunchError};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, NNInt, Value};
use thruput_sdk::*;

/// The most bytes a stored [`Grant`] takes.
pub const GRANT_BYTES: u32 = 96;

/// Native tokens held until a survey's verdict: paid to `recipient` if the verdict is `met`, and
/// back to `funder` otherwise.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Grant {
    pub funder: ContractAddress,
    pub recipient: ContractAddress,
    pub amount: i128,
    /// The survey that decides, on the Hunch contract this one was started with.
    pub survey: u64,
    /// The survey's option that means the milestone was met.
    pub met: u32,
}

#[contract_exception]
pub enum MilestoneError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The amount is not positive or too large, or `met` is not one of the survey's options.
    InvalidGrant = 3,
    /// The survey has closed: its verdict is known.
    TooLate = 4,
    NoSuchGrant = 5,
    AlreadySettled = 6,
}

#[derive(Event, Clone, Debug)]
pub struct GrantCreated {
    #[topic]
    pub id: u64,
    #[topic]
    pub survey: u64,
    pub recipient: ContractAddress,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Settled {
    #[topic]
    pub id: u64,
    /// Who was paid: the recipient if the milestone was met, the funder if not.
    pub paid: ContractAddress,
    pub met: bool,
}

/// Grants that a panel releases: each holds native tokens until a Hunch survey closes, and pays
/// its recipient only if the survey's verdict is that the milestone was met. A tie, a survey
/// nobody answered, or any other verdict returns the grant to its funder.
///
/// Every grant asks the Hunch contract fixed when this one starts. A funder cannot name a "survey"
/// contract of their own that answers whatever they like.
#[thruput_sdk::storage]
pub struct Milestone {
    hunch: Value<Address<HunchClient>>,
    // Creation is deliberately serialized, as in Voting.
    grant_count: NNInt,
    grants: Map<u64, Value<Grant>>,
    settled: Map<u64, Value<bool>>,
}

impl Milestone {
    fn hunch(&self) -> HunchClient {
        self.hunch
            .try_get()
            .none_if_missing()
            .or_throw(MilestoneError::NotInitialized)
            .client()
    }

    fn load(&self, id: u64) -> Grant {
        self.grants
            .at(&id)
            .try_get()
            .none_if_missing()
            .or_throw(MilestoneError::NoSuchGrant)
    }
}

#[contract(
    throws(MilestoneError, HunchError, thruput_erc20_if::ERC20Error),
    emits(GrantCreated, Settled)
)]
impl Milestone {
    /// Start the contract, bound to the Hunch contract at `hunch`. Call it in the transaction that
    /// deploys the contract.
    pub fn initialize(&mut self, hunch: Address<HunchClient>) {
        ensure(
            self.hunch.try_get().none_if_missing().is_none(),
            MilestoneError::AlreadyInitialized,
        );
        self.hunch.set_exclusive(&hunch);
        // The counter is the contract's own item: written here, so the deployer pays for it, and
        // grants pay only for what each adds.
        self.grant_count.set(0);
    }

    /// Hold `amount` native tokens for `recipient` until `survey` closes, and return the grant's
    /// id. `met` is the option that releases it. The caller pays the amount, and for what the
    /// grant stores at the Hunch contract's prices, in native tokens, on an allowance.
    pub fn create(
        &mut self,
        recipient: ContractAddress,
        survey: u64,
        met: u32,
        amount: i128,
    ) -> u64 {
        let hunch = self.hunch();
        let terms = hunch.survey(survey).terms;
        ensure(
            0 < amount && (met as usize) < terms.options.len(),
            MilestoneError::InvalidGrant,
        );
        // The grant, and what it stores at the Hunch contract's prices: the grant and its settled
        // flag.
        let prices = hunch.prices();
        let due = amount
            .checked_add(prices.item_cost(GRANT_BYTES) + prices.item_cost(FLAG_BYTES))
            .or_throw(MilestoneError::InvalidGrant);
        ensure(
            get_block_timepoint() < terms.closes_at,
            MilestoneError::TooLate,
        );

        let id = self.count();
        self.grant_count.set(i128::from(id) + 1);
        let grant = Grant {
            funder: get_caller(),
            recipient,
            amount,
            survey,
            met,
        };
        self.grants.at_mut(&id).set_exclusive(&grant);

        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
            &grant.funder,
            &get_current_address(),
            due,
        );
        log_event(&GrantCreated {
            id,
            survey,
            recipient,
            amount,
        });
        id
    }

    /// Once the grant's survey has closed, pay the grant out: to the recipient if the verdict is
    /// the grant's `met` option, and back to the funder otherwise. Anyone may settle.
    pub fn settle(&mut self, id: u64) -> ContractAddress {
        let grant = self.load(id);
        let mut flag = self.settled.at_mut(&id);
        ensure(
            flag.try_get().none_if_missing().is_none(),
            MilestoneError::AlreadySettled,
        );
        // Exclusive, so that of two settlements in one block, one lands.
        flag.set_exclusive(&true);

        // Throws `HunchError::NotClosed` until the survey closes.
        let met = self.hunch().verdict(grant.survey) == Some(grant.met);
        let paid = if met { grant.recipient } else { grant.funder };
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&paid, grant.amount);
        log_event(&Settled { id, paid, met });
        paid
    }

    /// How many grants there are. Their ids run from zero.
    pub fn count(&self) -> u64 {
        self.grant_count.try_get().none_if_missing().unwrap_or(0) as u64
    }

    pub fn grant(&self, id: u64) -> Grant {
        self.load(id)
    }

    pub fn is_settled(&self, id: u64) -> bool {
        self.settled.at(&id).try_get().none_if_missing().is_some()
    }
}
