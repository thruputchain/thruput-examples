use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;
use tripwire::TripwireClient;

/// What a vault holds, and what guards it. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Config {
    /// The token the vault holds.
    pub token: Address<ERC20Client>,
    /// A tripwire covering this vault's code. Once it trips, the vault takes no more deposits;
    /// redemptions go on, so everyone can leave. A copy of the vault that a harness sets up has
    /// none.
    pub guard: Option<Address<TripwireClient>>,
}

#[contract_exception]
pub enum VaultError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The guard is not a tripwire whose system includes this vault's code.
    InvalidGuard = 3,
    /// An amount must be more than nothing.
    InvalidAmount = 4,
    /// The guard has tripped: the vault takes no more deposits.
    Frozen = 5,
    /// The vault cannot price shares: it holds nothing against them.
    Insolvent = 6,
}

#[derive(Event, Clone, Debug)]
pub struct Deposited {
    #[topic]
    pub owner: ContractAddress,
    pub amount: i128,
    pub shares: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Redeemed {
    #[topic]
    pub owner: ContractAddress,
    pub shares: i128,
    pub amount: i128,
}

/// A vault of a token. A deposit buys shares, and redeeming shares pays out their part of what the
/// vault holds.
///
/// It has a bug, of the kind that cost Hundred Finance about $7 million in 2023 and Sonne Finance
/// about $20 million in 2024: it prices a share by what it holds, and anyone can send it tokens.
/// The first depositor buys one share, sends the vault a large amount, and the next deposit buys
/// no shares at all. See `tripwire-donation`.
#[thruput_sdk::storage]
pub struct Vault {
    config: Value<Config>,
    // Each owner's shares, and all of them. Deposits add, and additions merge, so deposits from
    // many owners land in one block.
    shares: Map<ContractAddress, Balance>,
    total: Balance,
}

impl Vault {
    fn load(&self) -> Config {
        self.config
            .try_get()
            .none_if_missing()
            .or_throw(VaultError::NotInitialized)
    }

    // What the vault holds, as its price of a share counts it.
    fn assets(config: &Config) -> i128 {
        // The bug: the token's balance counts what anyone sent the vault, not only deposits.
        config.token.client().get_balance_of(&get_current_address())
    }
}

#[contract(
    throws(VaultError, thruput_erc20_if::ERC20Error),
    emits(Deposited, Redeemed)
)]
impl Vault {
    /// Set the vault's token and guard. Call it in the transaction that deploys the contract.
    ///
    /// A guard must be a tripwire whose system includes this vault's code: then an exploit of
    /// this vault, run against a copy of it, trips the guard.
    pub fn initialize(&mut self, config: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            VaultError::AlreadyInitialized,
        );
        if let Some(guard) = config.guard {
            ensure(
                guard.client().system().contains(&get_contract_hash()),
                VaultError::InvalidGuard,
            );
        }
        self.config.set_exclusive(&config);
    }

    /// Deposit `amount` of the token, on an allowance, for shares. Returns how many.
    pub fn deposit(&mut self, amount: i128) -> i128 {
        let config = self.load();
        if let Some(guard) = config.guard {
            ensure(!guard.client().tripped(), VaultError::Frozen);
        }
        ensure(amount > 0, VaultError::InvalidAmount);
        let total = self.total.get();
        let shares = if total == 0 {
            amount
        } else {
            checked_mul_div_i128(amount, total, Self::assets(&config))
                .or_throw(VaultError::Insolvent)
        };
        let owner = get_caller();
        config
            .token
            .client()
            .transfer_from(&owner, &get_current_address(), amount);
        self.shares.at_mut(&owner).lazy_increase(shares);
        self.total.lazy_increase(shares);
        log_event(&Deposited {
            owner,
            amount,
            shares,
        });
        shares
    }

    /// Redeem `shares` of the caller's for their part of what the vault holds. Returns the amount.
    /// It works whether the guard has tripped or not.
    pub fn redeem(&mut self, shares: i128) -> i128 {
        let config = self.load();
        ensure(shares > 0, VaultError::InvalidAmount);
        let owner = get_caller();
        let (assets, total) = (Self::assets(&config), self.total.get());
        // This throws unless the owner has the shares, so `total` is at least `shares` below.
        self.shares.at_mut(&owner).decrease(shares);
        self.total.decrease(shares);
        let amount = mul_div_i128(shares, assets, total);
        config.token.client().transfer(&owner, amount);
        log_event(&Redeemed {
            owner,
            shares,
            amount,
        });
        amount
    }

    pub fn config(&self) -> Config {
        self.load()
    }

    pub fn shares_of(&self, owner: ContractAddress) -> i128 {
        self.shares.at(&owner).get()
    }

    pub fn total_shares(&self) -> i128 {
        self.total.get()
    }

    /// Whether the guard has tripped, and the vault takes no more deposits.
    pub fn frozen(&self) -> bool {
        self.load()
            .guard
            .is_some_and(|guard| guard.client().tripped())
    }
}
