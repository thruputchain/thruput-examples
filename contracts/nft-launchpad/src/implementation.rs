use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_erc721_if::*;
use thruput_sdk::call::CallError;
use thruput_sdk::storage::{Balance, Deletable, Map, Value, Vector};
use thruput_sdk::*;

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    /// Unix seconds, inclusive.
    pub opens_at: u64,
    pub price: i128,
    /// Number of slots available to each buyer, including earlier mints.
    pub wallet_limit: u32,
}

#[contract_type]
pub struct Config {
    pub name: Name,
    pub symbol: Symbol,
    pub supply: u32,
    pub payment: Address<ERC20Client>,
    pub treasury: ContractAddress,
    pub presale: Option<Terms>,
    pub public: Terms,
    /// Unix seconds, exclusive.
    pub closes_at: u64,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Upcoming = 1,
    Presale(Terms) = 2,
    Public(Terms) = 3,
    Closed = 4,
}

impl Config {
    fn phase(&self) -> Phase {
        let now = get_block_timepoint()
            .duration_since(TimePoint::UNIX_EPOCH)
            .as_secs();
        if now >= self.closes_at {
            Phase::Closed
        } else if now >= self.public.opens_at {
            Phase::Public(self.public)
        } else if let Some(terms) = self.presale.filter(|t| now >= t.opens_at) {
            Phase::Presale(terms)
        } else {
            Phase::Upcoming
        }
    }
}

#[contract_type]
pub struct Edition {
    pub name: Name,
    pub uri: TokenUri,
    pub supply: u32,
}

pub type Editions = VecM<Edition, 16>;
pub type Allowlist = VecM<ContractAddress, 128>;

#[contract_type]
#[derive(Debug, PartialEq, Eq)]
pub struct Token {
    pub owner: ContractAddress,
    pub edition: u32,
}

#[contract_exception]
pub enum SaleError {
    AlreadyInitialized = 1,
    InvalidConfig = 2,
    UnknownEdition = 3,
    NotOpen = 4,
    NotAllowlisted = 5,
    PriceAboveMaximum = 6,
    SlotOutOfRange = 7,
    SlotUsed = 8,
    SoldOut = 9,
    EditionSoldOut = 10,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Launched {
    #[topic]
    pub creator: ContractAddress,
    pub treasury: ContractAddress,
    pub supply: u32,
}

#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct Purchased {
    #[topic]
    pub buyer: ContractAddress,
    #[topic]
    pub edition: u32,
    pub token_id: TokenId,
    pub slot: u32,
    pub price: i128,
}

#[storage]
pub struct Launchpad {
    config: Value<Config>,
    allowlist: Map<ContractAddress, Value<bool>>,
    editions: Vector<Value<Edition>>,
    remaining: Balance,
    edition_remaining: Map<u32, Balance>,
    tokens: Map<TokenId, Value<Token>>,
    balances: Map<ContractAddress, Balance>,
    approvals: Map<TokenId, Value<ContractAddress>>,
    operators: Map<ContractAddress, Map<ContractAddress, Value<bool>>>,
}

impl Launchpad {
    fn terms_for(&self, phase: Phase, buyer: &ContractAddress) -> Result<Terms, SaleError> {
        match phase {
            Phase::Upcoming | Phase::Closed => Err(SaleError::NotOpen),
            Phase::Presale(terms) => self
                .allowlist
                .at(buyer)
                .try_get()
                .none_if_missing()
                .map(|_| terms)
                .ok_or(SaleError::NotAllowlisted),
            Phase::Public(terms) => Ok(terms),
        }
    }
}

#[contract(throws(SaleError, ERC20Error), emits(Launched, Purchased))]
impl Launchpad {
    /// Deploy and initialize in the same transaction. Edition IDs start at zero.
    pub fn initialize(&mut self, config: Config, editions: Editions, allowlist: Allowlist) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            SaleError::AlreadyInitialized,
        );
        let collection = get_current_address();
        ensure(
            !config.name.trim().is_empty()
                && !config.symbol.trim().is_empty()
                && config.supply > 0
                && config.payment != Address::default()
                && *config.payment != collection
                && config.treasury != ContractAddress::default()
                && config.treasury != collection
                && config.public.price > 0
                && config.public.wallet_limit > 0
                && config.public.opens_at < config.closes_at
                && config.phase() != Phase::Closed,
            SaleError::InvalidConfig,
        );
        if let Some(presale) = config.presale {
            ensure(
                presale.opens_at < config.public.opens_at
                    && presale.price > 0
                    && (1..=config.public.wallet_limit).contains(&presale.wallet_limit)
                    && !allowlist.is_empty(),
                SaleError::InvalidConfig,
            );
        } else {
            ensure(allowlist.is_empty(), SaleError::InvalidConfig);
        }

        // Only setup appends to the vector. Mints never write its shared length.
        let mut capacity = 0u64;
        for (i, edition) in editions.iter().enumerate() {
            ensure(
                !edition.name.trim().is_empty()
                    && !edition.uri.trim().is_empty()
                    && edition.supply > 0,
                SaleError::InvalidConfig,
            );
            self.editions.push_with(|entry| entry.set(edition));
            self.edition_remaining
                .at_mut(&(i as u32))
                .increase(edition.supply.into());
            capacity += u64::from(edition.supply);
        }
        ensure(
            capacity >= u64::from(config.supply),
            SaleError::InvalidConfig,
        );
        for buyer in allowlist.iter() {
            self.allowlist.at_mut(buyer).set(&true);
        }
        self.remaining.increase(config.supply.into());
        self.config.set_exclusive(&config);
        log_event(&Launched {
            creator: get_caller(),
            treasury: config.treasury,
            supply: config.supply,
        });
    }

    /// The edition is deliberately absent: a slot buys one NFT across all editions.
    pub fn token_id(&self, buyer: &ContractAddress, slot: u32) -> TokenId {
        (get_current_address(), buyer, slot).hash()
    }

    /// An unused slot has no token. A transfer changes only its owner.
    pub fn token(&self, id: &TokenId) -> Option<Token> {
        self.tokens.at(id).try_get().none_if_missing()
    }

    /// Pay the current price directly to the treasury and mint to the caller.
    pub fn mint(&mut self, edition: u32, slot: u32, max_price: i128) -> TokenId {
        let buyer = get_caller();
        let config = self.config.get();
        let terms = self
            .terms_for(config.phase(), &buyer)
            .unwrap_or_else(|e| throw(e));
        ensure(terms.price <= max_price, SaleError::PriceAboveMaximum);
        ensure(slot < terms.wallet_limit, SaleError::SlotOutOfRange);
        ensure(edition < self.editions.len(), SaleError::UnknownEdition);

        let token_id = self.token_id(&buyer, slot);
        let mut token_entry = self.tokens.at_mut(&token_id);
        ensure(
            token_entry.try_get().none_if_missing().is_none(),
            SaleError::SlotUsed,
        );

        // Both decreases must fit at commit, even when each fits the snapshot.
        self.remaining.try_decrease(1).or_throw(SaleError::SoldOut);
        self.edition_remaining
            .at_mut(&edition)
            .try_decrease(1)
            .or_throw(SaleError::EditionSoldOut);

        // Identical requests for one slot must conflict, not merge into one owner record.
        token_entry.set_exclusive(&Token {
            owner: buyer,
            edition,
        });
        self.balances.at_mut(&buyer).lazy_increase(1);
        config
            .payment
            .client()
            .transfer_from(&buyer, &config.treasury, terms.price);
        log_mint_event(&buyer, &token_id);
        log_event(&Purchased {
            buyer,
            edition,
            token_id,
            slot,
            price: terms.price,
        });
        token_id
    }

    pub fn config(&self) -> Config {
        self.config.get()
    }

    pub fn phase(&self) -> Phase {
        self.config.get().phase()
    }

    /// Phase eligibility only. Check the desired slot and inventory separately.
    pub fn eligible(&self, buyer: &ContractAddress) -> bool {
        self.terms_for(self.phase(), buyer).is_ok()
    }

    pub fn remaining(&self) -> u32 {
        self.remaining.get() as u32
    }

    pub fn edition_count(&self) -> u32 {
        self.editions.len()
    }

    pub fn edition(&self, edition: u32) -> Edition {
        ensure(edition < self.editions.len(), SaleError::UnknownEdition);
        self.editions.at(edition).get()
    }

    /// The edition's own limit. The collection can sell out first.
    pub fn edition_remaining(&self, edition: u32) -> u32 {
        ensure(edition < self.editions.len(), SaleError::UnknownEdition);
        self.edition_remaining.at(&edition).get() as u32
    }
}

impl Launchpad {
    fn require_token(&self, id: &TokenId) -> Token {
        self.token(id).or_throw(ERC721Error::NonexistentToken)
    }

    fn approved(&self, id: &TokenId) -> Option<ContractAddress> {
        self.approvals.at(id).try_get().none_if_missing()
    }
}

#[contract]
impl ERC721 for Launchpad {
    fn balance_of(&self, owner: &ContractAddress) -> u64 {
        self.balances.at(owner).get() as u64
    }

    fn owner_of(&self, token_id: &TokenId) -> ContractAddress {
        self.require_token(token_id).owner
    }

    fn transfer_from(&mut self, from: &ContractAddress, to: &ContractAddress, token_id: &TokenId) {
        let mut token = self.require_token(token_id);
        let caller = get_caller();
        ensure(
            caller == token.owner
                || self.is_approved_for_all(&token.owner, &caller)
                || self.approved(token_id) == Some(caller),
            ERC721Error::InsufficientApproval,
        );
        ensure(*from == token.owner, ERC721Error::IncorrectOwner);

        // Ownership changes, but the original buyer's slot stays spent.
        token.owner = *to;
        self.tokens.at_mut(token_id).set_exclusive(&token);
        self.approvals.at_mut(token_id).delete_exclusive();
        self.balances.at_mut(from).lazy_decrease(1);
        self.balances.at_mut(to).lazy_increase(1);
        log_transfer_event(from, to, token_id);
    }

    fn safe_transfer_from(
        &mut self,
        from: &ContractAddress,
        to: &ContractAddress,
        token_id: &TokenId,
        data: TransferData,
    ) {
        self.transfer_from(from, to, token_id);
        match ERC721ReceiverClient::new(to).try_on_erc721_received(
            &get_caller(),
            from,
            token_id,
            data,
        ) {
            Ok(()) => {}
            Err(CallError::Invalid) => throw(ERC721Error::InvalidReceiver),
            Err(e) if e.try_as() == Some(LibraryExn::UnknownMethod) => {
                throw(ERC721Error::InvalidReceiver)
            }
            Err(e) => e.re_throw(),
        }
    }

    fn approve(&mut self, to: &ContractAddress, token_id: &TokenId) {
        let owner = self.owner_of(token_id);
        let caller = get_caller();
        ensure(
            caller == owner || self.is_approved_for_all(&owner, &caller),
            ERC721Error::InvalidApprover,
        );
        let mut entry = self.approvals.at_mut(token_id);
        if to == CONTRACT_ADDR_ZERO {
            entry.delete_exclusive();
        } else {
            entry.set_exclusive(to);
        }
        log_approval_event(&owner, to, token_id);
    }

    fn get_approved(&self, token_id: &TokenId) -> ContractAddress {
        self.require_token(token_id);
        self.approved(token_id).unwrap_or(*CONTRACT_ADDR_ZERO)
    }

    fn set_approval_for_all(&mut self, operator: &ContractAddress, approved: bool) {
        let owner = get_caller();
        let mut operators = self.operators.at_mut(&owner);
        let mut entry = operators.at_mut(operator);
        if approved {
            entry.set_exclusive(&true);
        } else {
            entry.delete_exclusive();
        }
        log_approval_for_all_event(&owner, operator, approved);
    }

    fn is_approved_for_all(&self, owner: &ContractAddress, operator: &ContractAddress) -> bool {
        self.operators
            .at(owner)
            .at(operator)
            .try_get()
            .none_if_missing()
            .unwrap_or(false)
    }
}

#[contract]
impl ERC721Metadata for Launchpad {
    fn name(&self) -> Name {
        self.config.get().name
    }

    fn symbol(&self) -> Symbol {
        self.config.get().symbol
    }

    fn token_uri(&self, token_id: &TokenId) -> TokenUri {
        self.editions
            .at(self.require_token(token_id).edition)
            .get()
            .uri
    }

    fn token_metadata(&self, token_id: &TokenId) -> TokenMetadata {
        TokenMetadata::Uri(self.token_uri(token_id))
    }
}

thruput_erc165_if::impl_erc165!();
