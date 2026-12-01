use crate::web::{self, Capacities, MAX_VOUCHES, Vouches, Web};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, Value};
use thruput_sdk::time::period_at;
use thruput_sdk::*;

/// Gas to give a tally: twice what the largest web measures in the RV32 guest, 5.8 million.
///
/// A tally reads the vouches of at most 43 members, which takes about 2 million, then searches
/// for trust once for each member it admits and writes each one's membership, about 14,000 a
/// member. A search crosses at most the whole web, which in the largest web is about twice what it
/// crosses on average. See `tests/test_rv32.rs`.
pub const TALLY_GAS: u64 = 12_000_000;

/// What each member may claim once a tally.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Stipend {
    pub token: Address<ERC20Client>,
    pub amount: i128,
}

/// How the community runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// How much trust a member at each level holds, from the seed's down: they keep one unit and
    /// may pass the rest on. See [`web::valid`].
    pub capacities: Capacities,

    /// How long an epoch lasts. Membership is tallied at most once an epoch.
    pub epoch: TimeSpan,

    /// Native tokens a member pays each time they vouch, and does not get back. It pays for what
    /// the vouch can add to the community's storage; see [`vouch_fee_needed`].
    pub vouch_fee: i128,

    /// What each member may claim once a tally, from whatever this contract holds of its token.
    /// Anyone may fund it by sending the token here.
    pub stipend: Stipend,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Community {
    /// The member trust flows out from, at level 0: whoever started the community. They have no
    /// power over it beyond their own vouches.
    pub seed: ContractAddress,

    /// When it started: the start of epoch 0.
    pub start: TimePoint,

    pub terms: Terms,
}

/// A tally: the epoch it was in, and how many members it admitted.
///
/// Epochs are counted in a `u64`, like the nanoseconds of a [`TimeSpan`], so that however short
/// an epoch is, the count cannot run out: there are never more epochs than nanoseconds.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    pub epoch: u64,
    pub members: u32,
}

/// A member's standing, as of the tally that admitted them.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    /// The epoch of the tally.
    pub epoch: u64,
    /// How many vouches separate the member from the seed.
    pub level: u32,
}

#[contract_exception]
pub enum VouchError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not a community that can run: see `initialize`.
    InvalidTerms = 3,
    /// A vouch for oneself, or for anyone twice.
    InvalidVouches = 4,
    /// This epoch has already been tallied.
    AlreadyTallied = 5,
    /// Not a member as of the latest tally.
    NotAMember = 6,
    /// The member has already claimed their stipend for the latest tally.
    AlreadyClaimed = 7,
}

#[derive(Event, Clone, Debug)]
pub struct Vouched {
    #[topic]
    pub voucher: ContractAddress,
    pub vouches: Vouches,
}

#[derive(Event, Clone, Debug)]
pub struct Tallied {
    pub tally: Tally,
    /// How many people the tally found within reach of the seed, admitted or not.
    pub reached: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub member: ContractAddress,
    pub epoch: u64,
    pub amount: i128,
}

/// The vouch fee that pays for what one vouch can add to storage: the voucher's list, and for each
/// person on it a membership and a claim record, should a tally admit them.
///
/// `item` is the network's price of the largest of these, a full list: a data item of
/// [`MAX_VOUCHES`] addresses and a length, 196 bytes.
pub fn vouch_fee_needed(item: i128) -> i128 {
    item.saturating_mul(1 + 2 * MAX_VOUCHES as i128)
}

/// A community whose members are admitted by a trust metric over who vouches for whom.
///
/// Anyone may vouch for up to [`MAX_VOUCHES`] people. Once an epoch, anyone may tally: the
/// contract reads the web of vouches out from the seed, finds how far trust flows through it (see
/// [`crate::web`]), and records who it admits. Each member admitted may claim a stipend once per
/// tally.
///
/// Vouching writes only the voucher's own list, and claiming only the member's own record and a
/// token balance that merges, so any number of members vouch and claim in one block without
/// conflict. A tally reads the vouches as they stood when its block began, so it never conflicts
/// with them either: what they change counts from the next tally.
#[thruput_sdk::storage]
pub struct Vouch {
    community: Value<Community>,

    // Whom each voucher vouches for, as of their latest vouch.
    vouches: Map<ContractAddress, Value<Vouches>>,

    // Each member's standing as of the latest tally that admitted them. A tally writes one for
    // everyone it admits; a record from an earlier tally is someone no longer admitted.
    members: Map<ContractAddress, Value<Membership>>,

    // The latest tally. Only a tally writes it, exclusively, so one tally lands in a block.
    latest: Value<Tally>,

    // The epoch of the tally each member last claimed a stipend for.
    claimed: Map<ContractAddress, Value<u64>>,
}

impl Vouch {
    fn load(&self) -> Community {
        self.community
            .try_get()
            .none_if_missing()
            .or_throw(VouchError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let here = get_current_address();
        web::valid(&terms.capacities)
            && terms.epoch > TimeSpan::ZERO
            && terms.vouch_fee >= 0
            && terms.stipend.amount > 0
            && terms.stipend.token != ContractAddress::default()
            && terms.stipend.token != here
            && terms.stipend.token != ADDRESS_NATIVE_TOKEN
    }

    fn epoch_now(community: &Community) -> u64 {
        period_at(
            community.start,
            community.terms.epoch,
            get_block_timepoint(),
        )
        .map_or(0, |period| period.index)
    }

    fn current(&self, member: &ContractAddress) -> Option<Membership> {
        let latest = self.latest.try_get().none_if_missing()?;
        self.members
            .at(member)
            .try_get()
            .none_if_missing()
            .filter(|membership| membership.epoch == latest.epoch)
    }
}

#[contract(
    throws(VouchError, thruput_erc20_if::ERC20Error),
    emits(Vouched, Tallied, Claimed)
)]
impl Vouch {
    /// Start the community, with the caller as its seed. Call it in the transaction that deploys
    /// the contract.
    ///
    /// The capacities must be [`web::valid`], the epoch longer than zero, the vouch fee not
    /// negative, and the stipend more than nothing of some token other than this contract and the
    /// native token, which is what pays for the community's storage.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// own items before deploying it: the community, the latest tally, and the seed's membership
    /// and claim records.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.community.try_get().none_if_missing().is_none(),
            VouchError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), VouchError::InvalidTerms);
        self.community.set_exclusive(&Community {
            seed: get_caller(),
            start: get_block_timepoint(),
            terms,
        });
    }

    /// Vouch for up to [`MAX_VOUCHES`] people, in place of whomever the caller vouched for before.
    /// An empty list withdraws every vouch.
    ///
    /// Each vouch pays the vouch fee, in native tokens, on an allowance the caller grants this
    /// contract. It counts from the next tally.
    pub fn vouch(&mut self, vouches: Vouches) {
        let Community { terms, .. } = self.load();
        let voucher = get_caller();
        let distinct = vouches
            .iter()
            .enumerate()
            .all(|(i, named)| *named != voucher && !vouches[..i].contains(named));
        ensure(distinct, VouchError::InvalidVouches);

        self.vouches.at_mut(&voucher).set(&vouches);
        if terms.vouch_fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &voucher,
                &get_current_address(),
                terms.vouch_fee,
            );
        }
        log_event(&Vouched { voucher, vouches });
    }

    /// Tally the members: run the trust metric over the web of vouches as it stood when this block
    /// began, and record everyone it admits. Anyone may call it, once an epoch, with a gas limit
    /// of [`TALLY_GAS`].
    pub fn tally(&mut self) -> Tally {
        let community = self.load();
        let epoch = Self::epoch_now(&community);
        if let Some(latest) = self.latest.try_get().none_if_missing() {
            ensure(latest.epoch < epoch, VouchError::AlreadyTallied);
        }

        let web = Web::discover(community.seed, |member| {
            self.vouches.at(member).try_get().none_if_missing()
        });
        let admitted = web.admit(&community.terms.capacities);

        let mut members = 0;
        for ((member, &level), _) in web
            .members()
            .iter()
            .zip(web.levels())
            .zip(&admitted)
            .filter(|(_, admitted)| **admitted)
        {
            self.members.at_mut(member).set(&Membership {
                epoch,
                level: u32::from(level),
            });
            members += 1;
        }

        let tally = Tally { epoch, members };
        // Exclusive, so that a second tally in this block, which also found this epoch untallied,
        // conflicts with this one instead of landing beside it.
        self.latest.set_exclusive(&tally);
        log_event(&Tallied {
            tally,
            reached: web.len() as u32,
        });
        tally
    }

    /// Pay `member` their stipend for the latest tally, if it admitted them and they have not
    /// been paid it. Anyone may claim for anyone, since the stipend only ever goes to the member.
    ///
    /// It is paid from what this contract holds of the stipend's token. If that is not enough,
    /// the claim fails, and can be made again once someone has sent more.
    pub fn claim(&mut self, member: &ContractAddress) -> i128 {
        let Community { terms, .. } = self.load();
        let Membership { epoch, .. } = self.current(member).or_throw(VouchError::NotAMember);

        let mut claimed = self.claimed.at_mut(member);
        ensure(
            claimed.try_get().none_if_missing() != Some(epoch),
            VouchError::AlreadyClaimed,
        );
        // Exclusive, so that a second claim in this block, which also found it unclaimed,
        // conflicts with this one instead of paying again.
        claimed.set_exclusive(&epoch);

        let amount = terms.stipend.amount;
        terms.stipend.token.client().transfer(member, amount);
        log_event(&Claimed {
            member: *member,
            epoch,
            amount,
        });
        amount
    }

    pub fn community(&self) -> Community {
        self.load()
    }

    /// Whom `voucher` vouches for.
    pub fn vouches_of(&self, voucher: &ContractAddress) -> Vouches {
        self.vouches
            .at(voucher)
            .try_get()
            .none_if_missing()
            .unwrap_or_default()
    }

    /// The latest tally, if there has been one.
    pub fn latest(&self) -> Option<Tally> {
        self.latest.try_get().none_if_missing()
    }

    /// `member`'s standing, if the latest tally admitted them.
    pub fn membership(&self, member: &ContractAddress) -> Option<Membership> {
        self.current(member)
    }

    /// Whether the latest tally admitted `member`.
    pub fn is_member(&self, member: &ContractAddress) -> bool {
        self.current(member).is_some()
    }

    /// The epoch this block is in.
    pub fn epoch(&self) -> u64 {
        Self::epoch_now(&self.load())
    }
}
