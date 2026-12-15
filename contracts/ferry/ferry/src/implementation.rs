use ferry_relay::bitcoin;
use ferry_relay::{RelayClient, RelayError, TxProof};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, Value};
use thruput_sdk::xdr::BytesM;
use thruput_sdk::*;

/// The longest output script an offer may name: a P2WSH or P2TR address's 34 bytes.
pub const MAX_SCRIPT_BYTES: u32 = 34;

/// The longest payment a settlement takes, serialized without witnesses: enough for one with two
/// outputs and 97 segwit inputs, whose signatures are in the witnesses, or 27 legacy ones.
pub const MAX_TX_BYTES: u32 = 4096;

/// Every bitcoin there will be, in satoshis: Core's `MAX_MONEY`.
pub const MAX_PRICE: u64 = 21_000_000 * 100_000_000;

/// The most confirmations an offer may ask for: a week of blocks.
pub const MAX_CONFIRMATIONS: u32 = 1008;

/// The longest a hold may last.
pub const MAX_WINDOW: TimeSpan = TimeSpan::from_days(7);

pub type Script = BytesM<MAX_SCRIPT_BYTES>;
pub type RawTx = BytesM<MAX_TX_BYTES>;

/// An offer's id: see [`offer_id`].
pub type OfferId = SHA256Hash;

/// The most bytes an item the ferry stores can hold: an offer with a 34-byte script and the largest
/// numbers the ferry takes, since an integer is stored in as few bytes as it needs. A status and a
/// spent payment's entry take less. `tests/test.rs` pins the size.
pub const MAX_ITEM_BYTES: u32 = 156;

/// The item fee that pays for the largest item the ferry stores, at the network's prices: one data
/// item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How a ferry runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The Bitcoin light client that proves payments.
    pub relay: Address<RelayClient>,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// Tokens for sale, for bitcoin.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Offer {
    pub seller: ContractAddress,
    pub token: Address<ERC20Client>,
    /// The tokens for sale, which the ferry holds until they are sold or withdrawn.
    pub amount: i128,
    /// What the buyer pays, in satoshis.
    pub price: u64,
    /// The output script the payment goes to: the seller's Bitcoin address, as a scriptPubKey.
    pub script: Script,
    /// How deep the payment must be in the relay's best chain: its block and those on top.
    pub confirmations: u32,
    /// Native tokens a buyer puts down to hold the offer. The seller keeps them if the buyer has
    /// not settled when the hold runs out and somebody else takes the offer.
    pub deposit: i128,
    /// How long a hold lasts: time to pay on Bitcoin and wait for the confirmations.
    pub window: TimeSpan,
}

/// A buyer's claim on an offer, while they pay.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Hold {
    pub buyer: ContractAddress,
    /// The first time the hold no longer keeps others from the offer.
    pub until: TimePoint,
}

/// Who bought an offer, and with which Bitcoin transaction.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Sale {
    pub buyer: ContractAddress,
    pub txid: SHA256Hash,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Status {
    Open = 0,
    Held(Hold) = 1,
    Sold(Sale) = 2,
    Withdrawn = 3,
}

#[contract_exception]
pub enum FerryError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a ferry can run on: see `initialize`.
    InvalidTerms = 3,
    /// The offer is not one the ferry takes: see `list`.
    InvalidOffer = 4,
    /// The seller listed an offer with this nonce already.
    AlreadyListed = 5,
    NoSuchOffer = 6,
    /// The offer is sold or withdrawn.
    Closed = 7,
    /// A buyer's hold on the offer has not run out.
    StillHeld = 8,
    NotSeller = 9,
    /// The payment is not one transaction serialized without witnesses, or is 64 bytes long.
    MalformedPayment = 10,
    /// The payment settled an offer already.
    AlreadySpent = 11,
    /// The payment has no output that carries the buyer's tag for this offer.
    Untagged = 12,
    /// The payment's outputs to the offer's script add up to less than its price.
    Underpaid = 13,
    /// The payment is not as deep in the relay's best chain as the offer asks.
    TooShallow = 14,
}

#[derive(Event, Clone, Debug)]
pub struct Listed {
    #[topic]
    pub offer: OfferId,
    #[topic]
    pub seller: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Held {
    #[topic]
    pub offer: OfferId,
    #[topic]
    pub buyer: ContractAddress,
    pub until: TimePoint,
    /// What the payment's `OP_RETURN` output must carry: see [`tag`].
    pub tag: SHA256Hash,
}

/// A hold ran out, somebody else took the offer, and the seller kept the deposit.
#[derive(Event, Clone, Debug)]
pub struct Forfeited {
    #[topic]
    pub offer: OfferId,
    #[topic]
    pub buyer: ContractAddress,
    pub deposit: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Settled {
    #[topic]
    pub offer: OfferId,
    #[topic]
    pub buyer: ContractAddress,
    pub txid: SHA256Hash,
}

#[derive(Event, Clone, Debug)]
pub struct Withdrawn {
    #[topic]
    pub offer: OfferId,
}

/// Tags an offer's id.
pub const OFFER_DOMAIN: &[u8] = b"thruput-examples/ferry/offer";

/// Tags what a payment carries for one buyer of one offer.
pub const TAG_DOMAIN: &[u8] = b"thruput-examples/ferry/tag";

/// The longest domain [`domain_hash`] takes.
const MAX_DOMAIN_BYTES: usize = 64;

/// How many 32-byte fields [`domain_hash`] hashes after its domain.
const FIELDS: usize = 3;

/// The SHA-256 of `domain`, then each of `fields`, 32 bytes each.
fn domain_hash(domain: &[u8], fields: [&[u8]; FIELDS]) -> SHA256Hash {
    let mut bytes = [0u8; MAX_DOMAIN_BYTES + FIELDS * 32];
    bytes[..domain.len()].copy_from_slice(domain);
    for (i, field) in fields.iter().enumerate() {
        let at = domain.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    sha256(&bytes[..domain.len() + FIELDS * 32])
}

/// An offer's id: the SHA-256 of [`OFFER_DOMAIN`], the ferry's address, the seller's address and
/// the nonce the seller chose, 32 bytes each. Ids do not come from a counter, which every listing
/// in a block would write.
pub fn offer_id(ferry: &ContractAddress, seller: &ContractAddress, nonce: &SHA256Hash) -> OfferId {
    domain_hash(OFFER_DOMAIN, [ferry.as_ref(), seller.as_ref(), &**nonce])
}

/// What a payment for `offer` by `buyer` carries: the SHA-256 of [`TAG_DOMAIN`], the ferry's
/// address, the offer's id and the buyer's address, 32 bytes each.
///
/// The payment carries it in an `OP_RETURN` output, [`tag_script`]. So the payment says which
/// offer it is for and who gets the tokens: nobody can settle another offer with it, or take the
/// tokens by being first to show it.
pub fn tag(ferry: &ContractAddress, offer: &OfferId, buyer: &ContractAddress) -> SHA256Hash {
    domain_hash(TAG_DOMAIN, [ferry.as_ref(), &**offer, buyer.as_ref()])
}

/// The output script that carries `tag`: `OP_RETURN`, then a push of its 32 bytes.
pub fn tag_script(tag: &SHA256Hash) -> [u8; 34] {
    let mut script = [0u8; 34];
    script[0] = 0x6a; // OP_RETURN
    script[1] = 0x20; // push the next 32 bytes
    script[2..].copy_from_slice(&**tag);
    script
}

/// A market that sells tokens for bitcoin, with no bridge, custodian or oracle between the two
/// chains.
///
/// A seller lists tokens, which the ferry holds, at a price in satoshis to their Bitcoin address.
/// A buyer holds the offer for a while, with a deposit, and pays on Bitcoin in a transaction that
/// also carries a tag naming the offer and the buyer. Once the payment is as deep in the relay's
/// best chain as the seller asked, anyone may show it, with its Merkle branch, and the ferry gives
/// the buyer the tokens and the deposit back.
///
/// The relay is a Bitcoin light client: see `ferry-relay`. Whoever wants a payment proved has a
/// reason to submit the headers on top of it.
#[thruput_sdk::storage]
pub struct Ferry {
    terms: Value<Terms>,
    offers: Map<OfferId, Value<Offer>>,
    statuses: Map<OfferId, Value<Status>>,
    // Each payment that settled an offer, and the offer.
    spent: Map<SHA256Hash, Value<OfferId>>,
}

impl Ferry {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(FerryError::NotInitialized)
    }

    fn offer_of(&self, id: &OfferId) -> Offer {
        self.offers
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(FerryError::NoSuchOffer)
    }

    fn status_of(&self, id: &OfferId) -> Status {
        self.statuses
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(FerryError::NoSuchOffer)
    }

    fn valid(offer: &Offer) -> bool {
        let token = offer.token;
        token != ContractAddress::default()
            && token != get_current_address()
            && offer.amount > 0
            && (1..=MAX_PRICE).contains(&offer.price)
            && !offer.script.is_empty()
            && (1..=MAX_CONFIRMATIONS).contains(&offer.confirmations)
            && offer.deposit > 0
            && offer.window > TimeSpan::from_secs(0)
            && offer.window <= MAX_WINDOW
    }

    fn native() -> ERC20Client {
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
    }

    // Take the item fee for `items` items from the caller, in native tokens, on an allowance.
    fn charge(terms: &Terms, items: i128) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = terms.item_fee * items;
        if fee > 0 {
            Self::native().transfer_from(&get_caller(), &get_current_address(), fee);
        }
    }

    // A hold that somebody other than its buyer finds on the offer. While it lasts, it keeps them
    // out, which `StillHeld` refuses; once it has run out, it is returned, for `forfeit`.
    fn lapsed(hold: Hold) -> Hold {
        ensure(get_block_timepoint() >= hold.until, FerryError::StillHeld);
        hold
    }

    // Pay a hold's deposit, which the ferry holds, to the seller.
    fn forfeit(id: &OfferId, offer: &Offer, hold: &Hold) {
        Self::native().transfer(&offer.seller, offer.deposit);
        log_event(&Forfeited {
            offer: *id,
            buyer: hold.buyer,
            deposit: offer.deposit,
        });
    }
}

#[contract(
    throws(FerryError, RelayError, thruput_erc20_if::ERC20Error),
    emits(Listed, Held, Forfeited, Settled, Withdrawn)
)]
impl Ferry {
    /// Start the ferry. Call it in the transaction that deploys the contract.
    ///
    /// The relay is another contract, and the item fee is not negative. On a network that prices
    /// storage, send the contract's address the native tokens for its terms before deploying it.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            FerryError::AlreadyInitialized,
        );
        let relay = terms.relay;
        ensure(
            relay != ContractAddress::default()
                && relay != get_current_address()
                && terms.item_fee >= 0
                && terms.item_fee.checked_mul(2).is_some(),
            FerryError::InvalidTerms,
        );
        self.terms.set_exclusive(&terms);
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    pub fn offer(&self, id: OfferId) -> Offer {
        self.offer_of(&id)
    }

    pub fn status(&self, id: OfferId) -> Status {
        self.status_of(&id)
    }

    /// The offer that payment `txid` settled, if it settled one.
    pub fn spent(&self, txid: SHA256Hash) -> Option<OfferId> {
        self.spent.at(&txid).try_get().none_if_missing()
    }

    /// List `offer`, as its seller, under the id [`offer_id`] gives `nonce`, and hand the ferry
    /// its tokens, on an allowance. Returns the id.
    ///
    /// The price is at least a satoshi and at most every bitcoin there will be; the script is one
    /// to 34 bytes; the confirmations are 1 to [`MAX_CONFIRMATIONS`]; the deposit is more than
    /// nothing; and the window is more than nothing and at most [`MAX_WINDOW`]. The seller pays
    /// the item fee for the offer and its status.
    pub fn list(&mut self, nonce: SHA256Hash, offer: Offer) -> OfferId {
        let terms = self.load();
        let seller = get_caller();
        ensure(offer.seller == seller, FerryError::NotSeller);
        ensure(Self::valid(&offer), FerryError::InvalidOffer);
        let id = offer_id(&get_current_address(), &seller, &nonce);
        let mut entry = self.offers.at_mut(&id);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            FerryError::AlreadyListed,
        );
        entry.set_exclusive(&offer);
        self.statuses.at_mut(&id).set_exclusive(&Status::Open);
        Self::charge(&terms, 2);
        offer
            .token
            .client()
            .transfer_from(&seller, &get_current_address(), offer.amount);
        log_event(&Listed { offer: id, seller });
        id
    }

    /// Hold offer `id` for the caller until its window has passed, with its deposit in native
    /// tokens, on an allowance. Returns the tag the payment must carry: see [`tag`].
    ///
    /// An offer another buyer holds can be held once their hold runs out; their deposit goes to
    /// the seller.
    pub fn hold(&mut self, id: OfferId) -> SHA256Hash {
        self.load();
        let offer = self.offer_of(&id);
        let buyer = get_caller();
        let lapsed = match self.status_of(&id) {
            Status::Open => None,
            Status::Held(hold) => Some(Self::lapsed(hold)),
            Status::Sold(_) | Status::Withdrawn => throw(FerryError::Closed),
        };
        let until = get_block_timepoint() + offer.window;
        // Exclusive, so that of two holds on one offer in one block, which both found it open,
        // one lands.
        self.statuses
            .at_mut(&id)
            .set_exclusive(&Status::Held(Hold { buyer, until }));
        Self::native().transfer_from(&buyer, &get_current_address(), offer.deposit);
        if let Some(hold) = lapsed {
            Self::forfeit(&id, &offer, &hold);
        }
        let tag = tag(&get_current_address(), &id, &buyer);
        log_event(&Held {
            offer: id,
            buyer,
            until,
            tag,
        });
        tag
    }

    /// Settle offer `id` for `buyer` with `payment`, a Bitcoin transaction serialized without
    /// witnesses, which `proof` places in a block of the relay's best chain. Anyone may call it;
    /// the tokens go to `buyer`.
    ///
    /// The payment must carry the buyer's [`tag`] for the offer in an output, pay the offer's
    /// script at least its price, settle no other offer, and be at least the offer's
    /// confirmations deep. A buyer who holds the offer gets the deposit back, even after the hold
    /// runs out, until somebody else takes the offer. A buyer who paid without holding it may
    /// settle while nobody else's hold lasts.
    ///
    /// The caller pays the item fee for the record of the spent payment.
    pub fn settle(&mut self, id: OfferId, buyer: ContractAddress, payment: RawTx, proof: TxProof) {
        let terms = self.load();
        let offer = self.offer_of(&id);
        let (refund, lapsed) = match self.status_of(&id) {
            Status::Open => (0, None),
            Status::Held(hold) if hold.buyer == buyer => (offer.deposit, None),
            Status::Held(hold) => (0, Some(Self::lapsed(hold))),
            Status::Sold(_) | Status::Withdrawn => throw(FerryError::Closed),
        };

        let outputs = bitcoin::outputs(&payment).or_throw(FerryError::MalformedPayment);
        let txid = bitcoin::hash256(&payment);
        let mut spent = self.spent.at_mut(&txid);
        ensure(
            spent.try_get().none_if_missing().is_none(),
            FerryError::AlreadySpent,
        );
        let marker = tag_script(&tag(&get_current_address(), &id, &buyer));
        let mut paid = 0u64;
        let mut tagged = false;
        for output in outputs {
            if output.script == &offer.script[..] {
                paid = paid.saturating_add(output.value);
            }
            tagged |= output.script == marker;
        }
        ensure(tagged, FerryError::Untagged);
        ensure(paid >= offer.price, FerryError::Underpaid);
        let depth = terms.relay.client().verify_tx(txid, proof);
        ensure(depth >= offer.confirmations, FerryError::TooShallow);

        // Exclusive, so that of two settlements with one payment, or of one offer, in one block,
        // one lands.
        spent.set_exclusive(&id);
        self.statuses
            .at_mut(&id)
            .set_exclusive(&Status::Sold(Sale { buyer, txid }));
        Self::charge(&terms, 1);
        offer.token.client().transfer(&buyer, offer.amount);
        if refund > 0 {
            Self::native().transfer(&buyer, refund);
        }
        if let Some(hold) = lapsed {
            Self::forfeit(&id, &offer, &hold);
        }
        log_event(&Settled {
            offer: id,
            buyer,
            txid,
        });
    }

    /// Withdraw offer `id`, as its seller, and take its tokens back. A hold that has not run out
    /// keeps it; the deposit of one that has goes to the seller.
    pub fn withdraw(&mut self, id: OfferId) {
        self.load();
        let offer = self.offer_of(&id);
        ensure(get_caller() == offer.seller, FerryError::NotSeller);
        let lapsed = match self.status_of(&id) {
            Status::Open => None,
            Status::Held(hold) => Some(Self::lapsed(hold)),
            Status::Sold(_) | Status::Withdrawn => throw(FerryError::Closed),
        };
        self.statuses.at_mut(&id).set_exclusive(&Status::Withdrawn);
        offer.token.client().transfer(&offer.seller, offer.amount);
        if let Some(hold) = lapsed {
            Self::forfeit(&id, &offer, &hold);
        }
        log_event(&Withdrawn { offer: id });
    }
}
