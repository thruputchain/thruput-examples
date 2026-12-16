extern crate alloc;

use crate::ring::{self, Point, Scalar};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Balance, Map, NNInt, Value};
use thruput_sdk::*;

/// The most members a roll can hold, and so the largest ring. An approval carries a scalar for
/// every key in its ring, and checking it costs two host calls a key: see [`APPROVE_GAS`].
pub const MAX_MEMBERS: u32 = 256;

/// Keys a page of the roll holds. A page is one item of 1,024 bytes, the most an item may hold,
/// so a ring of 256 is read in 8 reads instead of 256.
pub const PAGE_KEYS: u32 = 32;

/// What a page holds past the roll's size: no key, since no key is all zeros.
pub const EMPTY_KEY: Point = [0; 32];

/// The bytes a page of the roll holds.
pub const PAGE_BYTES: u32 = size_of::<Point>() as u32 * PAGE_KEYS;

/// Gas to give `approve`: about twice what an approval with a ring of [`MAX_MEMBERS`] takes in
/// the RV32 guest, 30 million. Nearly all of it is the 512 host calls. See `tests/test_rv32.rs`.
pub const APPROVE_GAS: u64 = 60_000_000;

/// Gas to give `enroll`: about twice what enrolling [`MAX_MEMBERS`] keys in one call takes in the
/// RV32 guest, 12 million: nearly all of it checking that each is a point.
pub const ENROLL_GAS: u64 = 25_000_000;

/// The most bytes a motion's record holds: its proposal, proposer, ring size, base point and
/// whether it has paid. Its integers are stored in as few bytes as they need, so this is the
/// largest, with every amount at its maximum. Pinned by `the_items_fit_their_sizes`.
pub const MOTION_BYTES: u32 = 177;

/// The bytes a tag's record holds: a flag.
pub const TAG_BYTES: u32 = 1;

/// The bytes a counter holds: none. An integer item, such as a motion's count of approvals or its
/// escrow, costs only the base price.
pub const COUNTER_BYTES: u32 = 0;

/// What a motion's id is bound to, before its fields.
pub const MOTION_DOMAIN: &[u8] = b"thruput-examples/chorus/motion";

/// The bytes of [`motion_preimage`]: the domain, three addresses, two amounts, a time and a
/// memo.
pub const MOTION_PREIMAGE_BYTES: usize = MOTION_DOMAIN.len() + 3 * 32 + 2 * 16 + 8 + 32;

/// What a motion's base point is hashed from, before its id.
pub const BASE_DOMAIN: &[u8] = b"thruput-examples/chorus/base";

/// A motion's id: see [`motion_preimage`].
pub type MotionId = SHA256Hash;

/// The network's storage prices, as the chorus charges them: an item of `n` bytes costs
/// `base + per_byte * n` native tokens.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct ItemFee {
    /// `baseDataItemCost`, in the RPC's storage costs.
    pub base: i128,
    /// `bytestringCostPerByte`, in the RPC's storage costs.
    pub per_byte: i128,
}

impl ItemFee {
    /// What storing an item of `bytes` bytes costs. A counter, which holds [`COUNTER_BYTES`], costs
    /// `base`.
    pub fn cost(&self, bytes: u32) -> i128 {
        self.base + self.per_byte * i128::from(bytes)
    }
}

/// How a chorus runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// Who enrolls the members, and seals the roll.
    pub organizer: ContractAddress,

    /// The token the treasury holds, and pays motions and tips in. Not the native token, which
    /// pays for the chorus's storage.
    pub currency: Address<ERC20Client>,

    /// How many approvals a motion needs to pay.
    pub quorum: u32,

    /// What a call pays, in native tokens, for each item it stores, and does not get back.
    pub item_fee: ItemFee,
}

/// The roll: how many members it holds, and whether the organizer can add more. A view; the
/// chorus stores the two apart.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Roll {
    pub size: u32,
    pub sealed: bool,
}

/// [`PAGE_KEYS`] members' keys, in the order they were enrolled. The keys past the roll's size,
/// on its last page, are [`EMPTY_KEY`].
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Page {
    pub keys: [Point; PAGE_KEYS as usize],
}

/// A payment from the treasury, for the members to approve.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Proposal {
    /// Who the payment goes to.
    pub to: ContractAddress,

    /// How much of the currency it pays.
    pub amount: i128,

    /// What each approval pays whoever sends it, from the proposer's escrow. See
    /// [`Chorus::propose`].
    pub tip: i128,

    /// When approvals stop.
    pub closes: TimePoint,

    /// A hash of what the payment is for, which members read off chain.
    pub memo: SHA256Hash,
}

/// A proposal, as the chorus holds it.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Motion {
    pub proposal: Proposal,
    pub proposer: ContractAddress,

    /// The ring: the roll's first `ring` members, the roll as it was when the motion was
    /// proposed.
    pub ring: u32,

    /// The motion's base point, `H`, hashed from its id: see [`ring`].
    pub base: Point,

    /// Whether the motion has paid.
    pub paid: bool,
}

/// An approval of a motion, by one of its ring's members, who it does not say: see [`ring`].
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Approval {
    /// `T = x·H`: the same for every approval its member makes of this motion.
    pub tag: Point,

    /// `c[0]`.
    pub first_challenge: Scalar,

    /// `s[i]`, one for each key in the ring.
    pub responses: Vec<Scalar>,
}

#[contract_exception]
pub enum ChorusError {
    /// The chorus has not been started: see [`Chorus::initialize`].
    NotInitialized = 1,
    /// The chorus has been started already.
    AlreadyInitialized = 2,
    /// The terms are not ones a chorus can run on: see [`Chorus::initialize`].
    InvalidTerms = 3,
    /// Only the organizer may do this.
    NotOrganizer = 4,
    /// The roll is sealed: nobody joins it any more.
    Sealed = 5,
    /// The roll would hold more than [`MAX_MEMBERS`].
    RollFull = 6,
    /// A key is not a point, or is the identity.
    BadKey = 7,
    /// The proposal pays nothing, tips less than nothing, or has closed already.
    InvalidProposal = 8,
    /// The roll has fewer members than the quorum, so no motion could pass.
    RollTooSmall = 9,
    /// The proposer has proposed this already.
    AlreadyProposed = 10,
    /// No motion has this id.
    NoSuchMotion = 11,
    /// The motion has closed: it takes no more approvals.
    Closed = 12,
    /// The motion has paid already.
    AlreadyPaid = 13,
    /// The approval does not have one response for each key in the motion's ring.
    WrongRing = 14,
    /// The approval's member has approved this motion already: its tag is taken.
    AlreadyApproved = 15,
    /// The approval's ring does not close: no member signed it.
    BadSignature = 16,
    /// The motion has fewer approvals than the quorum.
    NoQuorum = 17,
    /// The treasury holds less than the motion pays.
    TreasuryShort = 18,
    /// The motion still takes approvals, so its escrow may still pay tips.
    StillOpen = 19,
    /// The motion's escrow is empty.
    NothingToRelease = 20,
    /// An amount is not positive.
    InvalidAmount = 21,
}

/// The roll grew.
#[derive(Event, Clone, Debug)]
pub struct Enrolled {
    /// The roll's size now.
    pub size: u32,
}

/// The organizer sealed the roll.
#[derive(Event, Clone, Debug)]
pub struct RollSealed {
    pub size: u32,
}

/// Someone added to the treasury.
#[derive(Event, Clone, Debug)]
pub struct Funded {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// Someone proposed a payment.
#[derive(Event, Clone, Debug)]
pub struct Proposed {
    #[topic]
    pub motion: MotionId,
    #[topic]
    pub proposer: ContractAddress,
    pub to: ContractAddress,
    pub amount: i128,
    pub tip: i128,
    pub closes: TimePoint,
    pub memo: SHA256Hash,
    pub ring: u32,
}

/// A member approved a motion. The tag says which member to nobody without their key.
#[derive(Event, Clone, Debug)]
pub struct Approved {
    #[topic]
    pub motion: MotionId,
    pub tag: Point,
    /// Who sent the approval, and took its tip.
    pub sender: ContractAddress,
}

/// A motion paid.
#[derive(Event, Clone, Debug)]
pub struct Paid {
    #[topic]
    pub motion: MotionId,
    pub to: ContractAddress,
    pub amount: i128,
}

/// A motion's proposer took back what its escrow did not pay in tips.
#[derive(Event, Clone, Debug)]
pub struct Released {
    #[topic]
    pub motion: MotionId,
    pub amount: i128,
}

/// What a motion's id hashes: the domain, the chorus's address, the proposer's, then the
/// proposal's fields: `to`, `amount` and `tip` (16 bytes each, big-endian), `closes` (8 bytes of
/// nanoseconds, big-endian) and `memo`.
pub fn motion_preimage(
    chorus: &ContractAddress,
    proposer: &ContractAddress,
    proposal: &Proposal,
) -> [u8; MOTION_PREIMAGE_BYTES] {
    let mut bytes = [0u8; MOTION_PREIMAGE_BYTES];
    let fields: [&[u8]; 8] = [
        MOTION_DOMAIN,
        chorus.as_ref(),
        proposer.as_ref(),
        proposal.to.as_ref(),
        &proposal.amount.to_be_bytes(),
        &proposal.tip.to_be_bytes(),
        &proposal.closes.into_inner().to_be_bytes(),
        &*proposal.memo,
    ];
    let mut at = 0;
    for field in fields {
        bytes[at..at + field.len()].copy_from_slice(field);
        at += field.len();
    }
    bytes
}

/// A motion's id: the SHA-256 of [`motion_preimage`].
pub fn motion_id(
    chorus: &ContractAddress,
    proposer: &ContractAddress,
    proposal: &Proposal,
) -> MotionId {
    sha256(&motion_preimage(chorus, proposer, proposal))
}

/// What a motion's base point is hashed from: the SHA-256 of [`BASE_DOMAIN`] and its id.
pub fn base_seed(motion: &MotionId) -> SHA256Hash {
    let mut bytes = [0u8; BASE_DOMAIN.len() + 32];
    bytes[..BASE_DOMAIN.len()].copy_from_slice(BASE_DOMAIN);
    bytes[BASE_DOMAIN.len()..].copy_from_slice(&**motion);
    sha256(&bytes)
}

/// A treasury that pays when enough of its members approve, without anyone learning which.
///
/// The organizer enrolls the members' Ristretto255 public keys on the roll, and may seal it.
/// Anyone may fund the treasury, and anyone may propose a payment from it. A proposal fixes its
/// ring, the roll as it stands, and gets a base point of its own. A member approves it with a
/// linkable ring signature over the whole ring: see [`ring`]. The chorus checks it, and counts its
/// tag once. Once a motion has the quorum's approvals, anyone may make it pay.
///
/// Anyone may send an approval, since it says nothing of who sent it: a member who sends their
/// own from an account known to be theirs gives their name away. So each approval pays its
/// sender a tip, from an escrow the proposer funds, and anyone may relay approvals for the tips.
///
/// Approvals from a crowd land in one block. Each writes only its own tag, and adds to its
/// motion's count and takes from its escrow, which are `Balance`s: additions and subtractions
/// merge.
#[thruput_sdk::storage]
pub struct Chorus {
    terms: Value<Terms>,
    // How many members the roll holds. An integer item holds no bytes, so it costs the same
    // however large the roll grows; a byte string's integers grow with their values.
    size: NNInt,
    sealed: Value<bool>,
    pages: Map<u32, Value<Page>>,
    treasury: Balance,
    motions: Map<MotionId, Value<Motion>>,
    // Each motion's approvals: a count every approval adds 1 to.
    approval_counts: Map<MotionId, Balance>,
    // What each motion's escrow has left to tip with.
    escrows: Map<MotionId, Balance>,
    // The tags of every approval counted, of every motion. A tag is a point hashed from a
    // member's key and the motion's base, so two motions' tags do not collide.
    tags: Map<Point, Value<bool>>,
}

impl Chorus {
    fn load_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(ChorusError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        let fee = terms.item_fee;
        terms.organizer != ContractAddress::default()
            && currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && (1..=MAX_MEMBERS).contains(&terms.quorum)
            && fee.base >= 0
            && fee.per_byte >= 0
            // The most one call charges: a full roll's pages, in one enrollment.
            && fee
                .per_byte
                .checked_mul(i128::from(PAGE_BYTES))
                .and_then(|bytes| bytes.checked_add(fee.base))
                .and_then(|page| page.checked_mul(i128::from(MAX_MEMBERS / PAGE_KEYS)))
                .is_some()
    }

    fn motion_of(&self, id: &MotionId) -> Motion {
        self.motions
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(ChorusError::NoSuchMotion)
    }

    fn page_of(&self, index: u32) -> Page {
        self.pages
            .at(&index)
            .try_get()
            .none_if_missing()
            .unwrap_or(Page {
                keys: [EMPTY_KEY; PAGE_KEYS as usize],
            })
    }

    // The roll's first `ring` keys, a page at a time.
    fn members(&self, ring: u32) -> impl Iterator<Item = Point> + '_ {
        (0..ring.div_ceil(PAGE_KEYS))
            .flat_map(|index| self.page_of(index).keys)
            .take(ring as usize)
    }

    // Take `fee` from `payer`, in native tokens, on an allowance.
    fn charge(payer: &ContractAddress, fee: i128) {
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
    throws(ChorusError, thruput_erc20_if::ERC20Error),
    emits(Enrolled, RollSealed, Funded, Proposed, Approved, Paid, Released)
)]
impl Chorus {
    /// Start the chorus. Call it in the transaction that deploys the contract.
    ///
    /// The organizer is set; the currency is a token other than this contract and the native
    /// token; the quorum is from 1 to [`MAX_MEMBERS`]; and the item fee's prices are not negative,
    /// and small enough to charge for a full roll in one call. On a network that prices storage,
    /// send the contract's address the native tokens for its own four items first: its terms, its
    /// roll's size, whether the roll is sealed, and its treasury.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            ChorusError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), ChorusError::InvalidTerms);
        self.terms.set_exclusive(&terms);
        self.size.set(0);
        self.sealed.set(&false);
    }

    /// Add `keys` to the roll, in order. Only the organizer may, until the roll is sealed, and up
    /// to [`MAX_MEMBERS`]. Each key is a Ristretto255 point other than the identity. Returns the
    /// roll's size.
    ///
    /// The organizer pays the item fee for each page the keys start. Give it [`ENROLL_GAS`] for a
    /// full roll.
    pub fn enroll(&mut self, keys: Vec<Point>) -> u32 {
        let terms = self.load_terms();
        ensure(get_caller() == terms.organizer, ChorusError::NotOrganizer);
        let roll = self.roll();
        ensure(!roll.sealed, ChorusError::Sealed);
        let size = roll
            .size
            .checked_add(keys.len() as u32)
            .filter(|size| *size <= MAX_MEMBERS)
            .or_throw(ChorusError::RollFull);
        for key in &keys {
            ensure(
                *key != ring::IDENTITY && ring::is_point(key),
                ChorusError::BadKey,
            );
        }

        // Fill the last page, then start new ones, writing each page once.
        let first_page = roll.size / PAGE_KEYS;
        let pages_before = roll.size.div_ceil(PAGE_KEYS);
        let pages_after = size.div_ceil(PAGE_KEYS);
        let mut remaining_keys = keys.iter();
        for index in first_page..pages_after {
            let mut page = self.page_of(index);
            // The slots on this page the new keys fill: from the roll's old end, or the page's
            // start, to the roll's new end, or the page's end.
            let start_slot = roll.size.max(index * PAGE_KEYS) - index * PAGE_KEYS;
            let end_slot = size.min((index + 1) * PAGE_KEYS) - index * PAGE_KEYS;
            for (slot, key) in page.keys[start_slot as usize..end_slot as usize]
                .iter_mut()
                .zip(&mut remaining_keys)
            {
                *slot = *key;
            }
            self.pages.at_mut(&index).set(&page);
        }
        let pages = pages_after - pages_before;
        Self::charge(
            &terms.organizer,
            i128::from(pages) * terms.item_fee.cost(PAGE_BYTES),
        );

        self.size.set(i128::from(size));
        log_event(&Enrolled { size });
        size
    }

    /// Seal the roll, so that nobody joins it any more. Only the organizer may.
    ///
    /// A motion's ring is the roll as it was when the motion was proposed, so a member added
    /// later never counts for it. Sealing is the organizer's promise that no motion will have a
    /// ring larger than this one either: members can check every key on it once, and trust it from
    /// then on.
    pub fn seal(&mut self) {
        let terms = self.load_terms();
        ensure(get_caller() == terms.organizer, ChorusError::NotOrganizer);
        self.sealed.set(&true);
        log_event(&RollSealed {
            size: self.roll().size,
        });
    }

    /// Add `amount` of the currency, on an allowance, to the treasury.
    pub fn fund(&mut self, amount: i128) {
        let terms = self.load_terms();
        ensure(amount > 0, ChorusError::InvalidAmount);
        let funder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&funder, &get_current_address(), amount);
        // Funding only adds, so any number of funders land in one block.
        self.treasury.lazy_increase(amount);
        log_event(&Funded { funder, amount });
    }

    /// Propose a payment from the treasury. Returns the motion's id: see [`motion_id`].
    ///
    /// The ring is the roll as it stands, which must hold at least the quorum. The proposer
    /// escrows a tip for every member of the ring, `ring * tip` of the currency on an allowance:
    /// each approval pays its tip to whoever sends it, and [`release`](Self::release) gives the
    /// rest back. The proposer pays the item fees for the motion, its count of approvals, and its
    /// escrow.
    pub fn propose(&mut self, proposal: Proposal) -> MotionId {
        let terms = self.load_terms();
        ensure(
            proposal.amount > 0 && proposal.tip >= 0 && proposal.closes > get_block_timepoint(),
            ChorusError::InvalidProposal,
        );
        let ring = self.roll().size;
        ensure(ring >= terms.quorum, ChorusError::RollTooSmall);
        let escrow = proposal
            .tip
            .checked_mul(i128::from(ring))
            .or_throw(ChorusError::InvalidProposal);

        let proposer = get_caller();
        let id = motion_id(&get_current_address(), &proposer, &proposal);
        let mut entry = self.motions.at_mut(&id);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            ChorusError::AlreadyProposed,
        );
        let base = ring::hash_to_point(&base_seed(&id)).expect("256 hashes hold a point");
        let motion = Motion {
            proposal,
            proposer,
            ring,
            base,
            paid: false,
        };
        // Exclusive, so that of one proposal sent twice in one block, one lands.
        entry.set_exclusive(&motion);

        let mut fee = terms.item_fee.cost(MOTION_BYTES) + terms.item_fee.cost(COUNTER_BYTES);
        if escrow > 0 {
            terms
                .currency
                .client()
                .transfer_from(&proposer, &get_current_address(), escrow);
            self.escrows.at_mut(&id).increase(escrow);
            fee += terms.item_fee.cost(COUNTER_BYTES);
        }
        Self::charge(&proposer, fee);

        log_event(&Proposed {
            motion: id,
            proposer,
            to: proposal.to,
            amount: proposal.amount,
            tip: proposal.tip,
            closes: proposal.closes,
            memo: proposal.memo,
            ring,
        });
        id
    }

    /// Approve motion `id`, for one of its ring's members. Anyone may send an approval, and takes
    /// the motion's tip for it. Returns the tip.
    ///
    /// The approval must close its ring (see [`ring`]), before the motion closes and while it has
    /// not paid, and its tag must not have been counted. The sender pays the item fee for the
    /// tag. Give it [`APPROVE_GAS`] for a ring of [`MAX_MEMBERS`].
    pub fn approve(&mut self, id: MotionId, approval: Approval) -> i128 {
        let terms = self.load_terms();
        let motion = self.motion_of(&id);
        ensure(
            get_block_timepoint() < motion.proposal.closes,
            ChorusError::Closed,
        );
        ensure(!motion.paid, ChorusError::AlreadyPaid);
        ensure(
            approval.responses.len() == motion.ring as usize,
            ChorusError::WrongRing,
        );
        ensure(!self.approved(approval.tag), ChorusError::AlreadyApproved);

        let prefix = sha256(&ring::prefix_preimage(
            &get_network_hash(),
            &get_current_address(),
            &id,
            motion.ring,
            &approval.tag,
        ));
        ensure(
            ring::verify(
                &prefix,
                &motion.base,
                &approval.tag,
                &approval.first_challenge,
                &approval.responses,
                self.members(motion.ring),
            ),
            ChorusError::BadSignature,
        );

        // Exclusive, so that of two approvals with one tag in one block, which both found it
        // free, one lands.
        self.tags.at_mut(&approval.tag).set_exclusive(&true);
        // The count and the escrow only add and take away, so approvals merge.
        self.approval_counts.at_mut(&id).lazy_increase(1);
        let sender = get_caller();
        let tip = motion.proposal.tip;
        if tip > 0 {
            self.escrows.at_mut(&id).decrease(tip);
            terms.currency.client().transfer(&sender, tip);
        }
        Self::charge(&sender, terms.item_fee.cost(TAG_BYTES));

        log_event(&Approved {
            motion: id,
            tag: approval.tag,
            sender,
        });
        tip
    }

    /// Pay motion `id`, once it has the quorum's approvals. Anyone may; it pays once.
    ///
    /// The approvals are counted as of this block's start: an approval counts from the block
    /// after it lands.
    pub fn execute(&mut self, id: MotionId) {
        let terms = self.load_terms();
        let mut motion = self.motion_of(&id);
        ensure(!motion.paid, ChorusError::AlreadyPaid);
        ensure(self.approvals(id) >= terms.quorum, ChorusError::NoQuorum);
        let amount = motion.proposal.amount;
        ensure(self.treasury.get() >= amount, ChorusError::TreasuryShort);

        motion.paid = true;
        // Exclusive, so that of two executions in one block, one lands.
        self.motions.at_mut(&id).set_exclusive(&motion);
        self.treasury.decrease(amount);
        let to = motion.proposal.to;
        terms.currency.client().transfer(&to, amount);
        log_event(&Paid {
            motion: id,
            to,
            amount,
        });
    }

    /// Give motion `id`'s proposer back what its escrow has left, once it takes no more
    /// approvals: it has closed, or it has paid. Anyone may. Returns the amount.
    pub fn release(&mut self, id: MotionId) -> i128 {
        let terms = self.load_terms();
        let motion = self.motion_of(&id);
        ensure(
            motion.paid || get_block_timepoint() >= motion.proposal.closes,
            ChorusError::StillOpen,
        );
        let amount = self.escrow(id);
        ensure(amount > 0, ChorusError::NothingToRelease);
        self.escrows.at_mut(&id).decrease(amount);
        terms.currency.client().transfer(&motion.proposer, amount);
        log_event(&Released { motion: id, amount });
        amount
    }

    pub fn terms(&self) -> Terms {
        self.load_terms()
    }

    pub fn roll(&self) -> Roll {
        Roll {
            size: self.size.try_get().none_if_missing().unwrap_or(0) as u32,
            sealed: self.sealed.try_get().none_if_missing().unwrap_or(false),
        }
    }

    /// Page `index` of the roll: the keys from `index * PAGE_KEYS`. A client builds a ring from
    /// these.
    pub fn page(&self, index: u32) -> Page {
        self.page_of(index)
    }

    pub fn motion(&self, id: MotionId) -> Option<Motion> {
        self.motions.at(&id).try_get().none_if_missing()
    }

    /// How many approvals motion `id` has, as of this block's start.
    pub fn approvals(&self, id: MotionId) -> u32 {
        self.approval_counts.at(&id).get() as u32
    }

    /// What motion `id`'s escrow has left to tip with.
    pub fn escrow(&self, id: MotionId) -> i128 {
        self.escrows.at(&id).get()
    }

    pub fn treasury(&self) -> i128 {
        self.treasury.get()
    }

    /// Whether an approval with tag `tag` has been counted.
    pub fn approved(&self, tag: Point) -> bool {
        self.tags
            .at(&tag)
            .try_get()
            .none_if_missing()
            .unwrap_or(false)
    }
}
