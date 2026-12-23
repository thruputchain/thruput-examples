use crate::command::{self, Command, Email};
use crate::dkim::{self, Fault};
use crate::rsa::{self, PublicKey};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Balance, Deletable, Map, Value};
use thruput_sdk::*;

/// The most bytes a letter may have: its header fields. A provider's signature with a 2048-bit
/// key is about 700, and the fields it signs a few hundred more.
pub const MAX_LETTER_BYTES: u32 = 4096;

/// How far past the block's time a letter's signature time may be: mail servers' clocks and the
/// chain's do not agree to the second.
pub const CLOCK_SKEW: TimeSpan = TimeSpan::from_mins(15);

/// Gas to give `deliver`: about twice the costliest delivery measured in the RV32 guest, 5.1
/// million for the largest letter the contract reads, with a 2048-bit key. A typical letter with
/// such a key takes 4.7 million, and with a 1024-bit key 1.4 million. Nearly all of it is the 30
/// Montgomery products of the RSA check. See `tests/test_rv32.rs`.
pub const DELIVER_GAS: u64 = 10_500_000;

/// The most bytes an item a caller pays for can hold: a delivered letter's mark, the time it was
/// delivered, which takes up to 9 bytes, since an integer is stored in as few bytes as it needs.
/// A mailbox is a balance, which costs one item and no bytes.
pub const MAX_ITEM_BYTES: u32 = 9;

/// The item fee that pays for the largest item a caller makes the letterbox store, at the
/// network's prices: one data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

pub type Letter = BytesM<MAX_LETTER_BYTES>;
pub type Domain = heapless::String<253>;
pub type Selector = heapless::String<63>;
pub type Modulus = BytesM<{ rsa::MAX_BYTES as u32 }>;

/// A mailbox's id: the SHA-256 of [`MAILBOX_DOMAIN`] and its address.
pub type MailboxId = SHA256Hash;
/// A key's id: see [`key_id`].
pub type KeyId = SHA256Hash;
/// A letter's id: see [`letter_id`].
pub type LetterId = SHA256Hash;

pub const MAILBOX_DOMAIN: &[u8] = b"thruput-examples/letterbox/mailbox";
pub const KEY_DOMAIN: &[u8] = b"thruput-examples/letterbox/key";
pub const LETTER_DOMAIN: &[u8] = b"thruput-examples/letterbox/letter";

/// The mailbox of `email`, which must be lowercase, as [`Email`] values are.
pub fn mailbox_id(email: &str) -> MailboxId {
    hash(&[MAILBOX_DOMAIN, email.as_bytes()])
}

/// The id of a domain's DKIM key: the SHA-256 of [`KEY_DOMAIN`], the domain's length as a byte,
/// the domain and the selector, both lowercase.
pub fn key_id(domain: &[u8], selector: &[u8]) -> KeyId {
    hash(&[KEY_DOMAIN, &[domain.len() as u8], domain, selector])
}

/// A letter's id: the SHA-256 of [`LETTER_DOMAIN`], its sender's mailbox and its `Message-ID`.
/// A provider names each message it sends once, so a second signature on one message, with
/// another key, makes the same id, and delivers nothing.
pub fn letter_id(mailbox: &MailboxId, message_id: &[u8]) -> LetterId {
    hash(&[LETTER_DOMAIN, &**mailbox, message_id])
}

fn hash(parts: &[&[u8]]) -> SHA256Hash {
    sha256(&parts.concat())
}

/// How a letterbox runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token mailboxes hold. Not the native token, which pays for storage.
    pub currency: Address<ERC20Client>,
    /// Who proposes and revokes domains' keys. The chain cannot read DNS, so somebody must say
    /// what each domain publishes there.
    pub registrar: ContractAddress,
    /// The address letters are sent to, lowercase. A letter to any other address delivers
    /// nothing, so a reply that quotes a command, or one meant for another letterbox, does not
    /// carry it out.
    pub inbox: Email,
    /// How long a proposed key waits before it signs for anything. A registrar who proposes a
    /// false key for a domain gives its mailboxes this long to move their money out.
    pub key_delay: TimeSpan,
    /// How old a letter's signature may be when it is delivered.
    pub max_age: TimeSpan,
    /// The currency a letter's sender pays whoever delivers it.
    pub postage: i128,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A domain's DKIM key, as the registrar proposed it.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Key {
    /// The RSA modulus, big-endian, from the key the domain publishes in DNS. The exponent is
    /// 65537.
    pub modulus: Modulus,
    /// The first time a letter signed with it delivers.
    pub active_from: TimePoint,
}

/// What a delivered letter did.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Delivery {
    pub letter: LetterId,
    pub from: Email,
    pub command: Command,
}

#[contract_exception]
pub enum LetterboxError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a letterbox can run on: see `initialize`.
    InvalidTerms = 3,
    /// Only the registrar proposes and revokes keys.
    NotRegistrar = 4,
    /// The domain or selector is not a name, or the modulus is not an RSA modulus of 1024 to
    /// 2048 bits.
    InvalidKey = 5,
    InvalidAddress = 6,
    InvalidAmount = 7,
    /// The letter's header fields are not lines `Name: value` that end in CRLF, or there are more
    /// than `dkim::MAX_FIELDS`.
    Malformed = 8,
    /// The letter has no DKIM signature.
    NotSigned = 9,
    /// The signature's tags do not parse, one appears twice, or there are too many: see
    /// `dkim::MAX_TAGS` and `dkim::MAX_SIGNED`.
    BadTags = 10,
    /// The signature lacks one of the tags `v`, `a`, `b`, `bh`, `c`, `d`, `h`, `s` and `t`.
    MissingTag = 11,
    /// The signature is not version 1 and `rsa-sha256`, with relaxed header canonicalization.
    Unsupported = 12,
    /// `b=` is not base64, or `t=` or `x=` is not a number of seconds.
    BadEncoding = 13,
    /// `From`, `To`, `Subject` or `Message-ID` is missing, appears twice, or is not signed.
    Unsigned = 14,
    /// No key is registered for the signature's domain and selector.
    UnknownKey = 15,
    /// The key's delay has not passed.
    KeyNotActive = 16,
    /// The signature is not the key's.
    BadSignature = 17,
    /// The signature is older than the terms' `max_age`.
    Stale = 18,
    /// The signature's time is later than the block's, by more than [`CLOCK_SKEW`].
    FromTheFuture = 19,
    /// The signature's `x=` has passed.
    Expired = 20,
    /// The signing domain is not the domain of the `From` address.
    Misaligned = 21,
    /// The letter is not addressed to the terms' inbox.
    WrongInbox = 22,
    /// The subject is not a command.
    BadCommand = 23,
    /// The letter was delivered already.
    AlreadyDelivered = 24,
    /// The sender's mailbox does not hold the amount and the postage.
    Overdrawn = 25,
}

fn refused(fault: Fault) -> LetterboxError {
    match fault {
        Fault::Malformed => LetterboxError::Malformed,
        Fault::NotSigned => LetterboxError::NotSigned,
        Fault::BadTags => LetterboxError::BadTags,
        Fault::MissingTag => LetterboxError::MissingTag,
        Fault::Unsupported => LetterboxError::Unsupported,
        Fault::BadEncoding => LetterboxError::BadEncoding,
        Fault::Unsigned => LetterboxError::Unsigned,
    }
}

#[derive(Event, Clone, Debug)]
pub struct Deposited {
    #[topic]
    pub mailbox: MailboxId,
    #[topic]
    pub depositor: ContractAddress,
    pub amount: i128,
}

#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Delivered {
    #[topic]
    pub letter: LetterId,
    #[topic]
    pub mailbox: MailboxId,
    pub relayer: ContractAddress,
    pub command: Command,
}

#[derive(Event, Clone, Debug)]
pub struct KeyProposed {
    #[topic]
    pub key: KeyId,
    pub domain: Domain,
    pub selector: Selector,
    pub active_from: TimePoint,
}

#[derive(Event, Clone, Debug)]
pub struct KeyRevoked {
    #[topic]
    pub key: KeyId,
}

/// Mailboxes of tokens, one for each email address, that their owners spend by sending email.
///
/// Anyone deposits tokens to an email address. Its owner spends them with a letter: an email to
/// the letterbox's inbox whose subject is a command, `send 25 to bob@example.org` or
/// `withdraw 25 to <address>`. Anyone delivers the letter, with its header fields, and is paid the
/// postage. The contract checks the DKIM signature the sender's mail provider put on it, with
/// the key the provider publishes for its domain, so the letter is the owner's word.
#[thruput_sdk::storage]
pub struct Letterbox {
    terms: Value<Terms>,
    keys: Map<KeyId, Value<Key>>,
    // Deposits and sends add, and additions merge, so any number land in one block.
    mailboxes: Map<MailboxId, Balance>,
    // When each letter was delivered.
    delivered: Map<LetterId, Value<TimePoint>>,
}

impl Letterbox {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(LetterboxError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.registrar != ContractAddress::default()
            && command::email(terms.inbox.as_bytes()).as_ref() == Some(&terms.inbox)
            && terms.max_age > TimeSpan::ZERO
            && terms.postage >= 0
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(2).is_some()
    }

    fn registrar_only(terms: &Terms) {
        ensure(
            get_caller() == terms.registrar,
            LetterboxError::NotRegistrar,
        );
    }

    // The key's id, if `domain` and `selector` are lowercase names.
    fn checked_key_id(domain: &Domain, selector: &Selector) -> KeyId {
        let lowercase = |s: &str| !s.bytes().any(|c| c.is_ascii_uppercase());
        let selector_ok = selector.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        });
        ensure(
            command::is_domain(domain.as_bytes())
                && selector_ok
                && lowercase(domain)
                && lowercase(selector),
            LetterboxError::InvalidKey,
        );
        key_id(domain.as_bytes(), selector.as_bytes())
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

    // Check everything about a letter but its signature, which costs the most gas, and return
    // its sender's address, its command, the key that signs it, and its id.
    fn read(&self, terms: &Terms, letter: &dkim::Letter) -> (Email, Command, PublicKey, LetterId) {
        let now = get_block_timepoint();
        let at = |secs: u64| TimePoint::UNIX_EPOCH + TimeSpan::from_secs(secs);
        let signed_at = at(letter.signed_at);
        ensure(
            signed_at <= now.saturating_add(CLOCK_SKEW),
            LetterboxError::FromTheFuture,
        );
        ensure(
            now.duration_since(signed_at) <= terms.max_age,
            LetterboxError::Stale,
        );
        ensure(
            letter.expires_at.is_none_or(|x| now <= at(x)),
            LetterboxError::Expired,
        );

        let from = command::mailbox(&letter.from).or_throw(LetterboxError::InvalidAddress);
        let from_domain = from.split('@').nth(1).unwrap_or_default();
        ensure(
            from_domain.as_bytes() == letter.domain,
            LetterboxError::Misaligned,
        );
        ensure(
            command::mailbox(&letter.to).as_ref() == Some(&terms.inbox),
            LetterboxError::WrongInbox,
        );
        let command = command::parse(&letter.subject).or_throw(LetterboxError::BadCommand);

        let id = letter_id(&mailbox_id(&from), &letter.message_id);
        ensure(
            self.delivered.at(&id).try_get().none_if_missing().is_none(),
            LetterboxError::AlreadyDelivered,
        );

        let key = self
            .keys
            .at(&key_id(&letter.domain, &letter.selector))
            .try_get()
            .none_if_missing()
            .or_throw(LetterboxError::UnknownKey);
        ensure(now >= key.active_from, LetterboxError::KeyNotActive);
        let key = PublicKey::new(&key.modulus).expect("checked when proposed");
        (from, command, key, id)
    }
}

#[contract(
    throws(LetterboxError, thruput_erc20_if::ERC20Error),
    emits(Deposited, Delivered, KeyProposed, KeyRevoked)
)]
impl Letterbox {
    /// Start the letterbox. Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract and the native token, the registrar is
    /// an address, the inbox is a lowercase email address, the maximum age is more than zero, and
    /// the postage and the item fee are not negative. On a network that prices storage, send the
    /// contract's address the native tokens for its terms and keys before deploying it: callers
    /// pay for their mailboxes and letters.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            LetterboxError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), LetterboxError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// Propose `modulus` as the key `domain` publishes under `selector`, at
    /// `<selector>._domainkey.<domain>`. It signs for nothing until the terms' key delay has
    /// passed. A key already there is replaced at once. Only the registrar may call it.
    pub fn propose_key(&mut self, domain: Domain, selector: Selector, modulus: Modulus) -> KeyId {
        let terms = self.load();
        Self::registrar_only(&terms);
        let id = Self::checked_key_id(&domain, &selector);
        ensure(
            PublicKey::new(&modulus).is_some(),
            LetterboxError::InvalidKey,
        );
        let active_from = get_block_timepoint().saturating_add(terms.key_delay);
        self.keys.at_mut(&id).set_exclusive(&Key {
            modulus,
            active_from,
        });
        log_event(&KeyProposed {
            key: id,
            domain,
            selector,
            active_from,
        });
        id
    }

    /// Remove the key `domain` publishes under `selector`, at once: for a key the domain has
    /// retired, or published the private half of. Only the registrar may call it.
    pub fn revoke_key(&mut self, domain: Domain, selector: Selector) {
        let terms = self.load();
        Self::registrar_only(&terms);
        let id = Self::checked_key_id(&domain, &selector);
        self.keys.at_mut(&id).delete_exclusive();
        log_event(&KeyRevoked { key: id });
    }

    pub fn key(&self, domain: Domain, selector: Selector) -> Option<Key> {
        let id = key_id(domain.as_bytes(), selector.as_bytes());
        self.keys.at(&id).try_get().none_if_missing()
    }

    /// Put `amount` of the currency, on an allowance, in the mailbox of the address `to`. The
    /// caller pays the item fee for the mailbox, in native tokens, on an allowance.
    pub fn deposit(&mut self, to: Email, amount: i128) {
        let terms = self.load();
        let to = command::email(to.as_bytes()).or_throw(LetterboxError::InvalidAddress);
        ensure(amount > 0, LetterboxError::InvalidAmount);
        let depositor = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&depositor, &get_current_address(), amount);
        let mailbox = mailbox_id(&to);
        self.mailboxes.at_mut(&mailbox).lazy_increase(amount);
        Self::charge(&terms, &depositor, 1);
        log_event(&Deposited {
            mailbox,
            depositor,
            amount,
        });
    }

    /// What the mailbox of the address `email` holds.
    pub fn balance(&self, email: Email) -> i128 {
        let email = command::email(email.as_bytes()).or_throw(LetterboxError::InvalidAddress);
        self.mailboxes.at(&mailbox_id(&email)).get()
    }

    /// When the letter `id` was delivered, if it was.
    pub fn delivered(&self, id: LetterId) -> Option<TimePoint> {
        self.delivered.at(&id).try_get().none_if_missing()
    }

    /// Deliver `letter`: the header fields of an email to the inbox, signed by its sender's
    /// provider, whose subject is a command. Carries the command out from the sender's mailbox,
    /// and pays the caller the postage from it too.
    ///
    /// The caller pays the item fee for the letter's mark, and for the mailbox a `send` pays
    /// into, in native tokens on an allowance. Give it [`DELIVER_GAS`].
    pub fn deliver(&mut self, letter: Letter) -> Delivery {
        let terms = self.load();
        let read = dkim::read(&letter).unwrap_or_else(|fault| throw(refused(fault)));
        let (from, command, key, id) = self.read(&terms, &read);
        let digest = sha256(&read.signed);
        ensure(
            key.verify(&digest, &read.signature),
            LetterboxError::BadSignature,
        );

        // Exclusive, so that of two deliveries of one letter in one block, which both found it
        // undelivered, one lands.
        self.delivered
            .at_mut(&id)
            .set_exclusive(&get_block_timepoint());
        let mailbox = mailbox_id(&from);
        let total = command
            .amount()
            .checked_add(terms.postage)
            .or_throw(LetterboxError::InvalidAmount);
        // Checked against the balance the block began with. Several letters from one mailbox
        // land in one block when it holds enough for them all.
        self.mailboxes
            .at_mut(&mailbox)
            .try_decrease(total)
            .unwrap_or_else(|_| throw(LetterboxError::Overdrawn));

        let relayer = get_caller();
        let items = match &command {
            Command::Send(send) => {
                self.mailboxes
                    .at_mut(&mailbox_id(&send.to))
                    .lazy_increase(send.amount);
                2
            }
            Command::Withdraw(withdraw) => {
                terms
                    .currency
                    .client()
                    .transfer(&withdraw.to, withdraw.amount);
                1
            }
        };
        if terms.postage > 0 {
            terms.currency.client().transfer(&relayer, terms.postage);
        }
        Self::charge(&terms, &relayer, items);
        log_event(&Delivered {
            letter: id,
            mailbox,
            relayer,
            command: command.clone(),
        });
        Delivery {
            letter: id,
            from,
            command,
        }
    }
}
