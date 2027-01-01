use crate::delegation::{
    self, Elector, MAX_ELECTORS, MAX_OPTIONS, MAX_RANKS, MIN_OPTIONS, Outcome, Seat,
};
use alloc::vec::Vec;
use thruput_sdk::storage::{Map, Value, Vector};
use thruput_sdk::*;

/// The most members an assembly can have: a tally must fit in the guest's heap (see
/// [`delegation`]).
pub const MAX_MEMBERS: u32 = 768;
const _: () = assert!(MAX_MEMBERS <= MAX_ELECTORS);

/// The most members one `enroll` adds.
pub const MAX_ENROLL: u32 = 64;

/// What a motion asks, in a few words. The full text lives off chain.
pub type Subject = heapless::String<120>;

/// A member's delegates, highest-ranked first, as it ranks them.
pub type Delegates = VecM<Seat, MAX_RANKS>;

/// A member's delegates as stored: the first `len` of `seats`, highest-ranked first.
///
/// A fixed array rather than a list, so that reading a record allocates nothing: a tally reads
/// every record, and the guest's heap is never freed during a call.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, __xdrs::ConstXDRSize)]
pub struct Ranking {
    pub seats: [Seat; MAX_RANKS as usize],
    pub len: u32,
}

impl Ranking {
    /// The delegates, highest-ranked first.
    pub fn as_slice(&self) -> &[Seat] {
        &self.seats[..usize::try_from(self.len).expect("at most `MAX_RANKS`")]
    }
}

impl From<&Delegates> for Ranking {
    fn from(delegates: &Delegates) -> Self {
        let mut ranking = Ranking::default();
        for (slot, &delegate) in ranking.seats.iter_mut().zip(delegates.iter()) {
            *slot = delegate;
        }
        ranking.len = u32::try_from(delegates.len()).expect("at most `MAX_RANKS`");
        ranking
    }
}

#[contract_exception]
pub enum RelayError {
    /// `initialize` was called on an assembly that already has terms.
    AlreadyInitialized = 1,
    /// The assembly has not been initialized.
    NotInitialized = 2,
    /// `initialize` was given a notice or quiet period of zero.
    InvalidTerms = 3,
    /// The caller is not the chair.
    NotChair = 4,
    /// The caller holds no seat.
    NotMember = 5,
    /// An address to enroll already holds a seat, or appears twice.
    AlreadyMember = 6,
    /// Enrolling would take the assembly past `MAX_MEMBERS`.
    AssemblyFull = 7,
    /// A member's weight must be at least one, and the assembly's weights must add up to at most
    /// `u32::MAX`.
    InvalidWeight = 8,
    /// The last motion has not been tallied, so the roster and the agenda are fixed.
    MotionPending = 9,
    /// The motion's options, freeze or close break the assembly's terms.
    InvalidMotion = 10,
    /// No motion has been tabled.
    NoMotion = 11,
    /// The motion has closed: votes are no longer taken.
    VotingClosed = 12,
    /// The motion has not closed yet, so it cannot be tallied.
    VotingOpen = 13,
    /// The motion has already been tallied.
    AlreadyTallied = 14,
    /// The option is not one the motion offers.
    InvalidOption = 15,
    /// A delegate is the member itself, is listed twice, or holds no seat.
    InvalidDelegates = 16,
    /// The seat asked about is empty.
    NoSuchSeat = 17,
}

/// The assembly's terms, fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    /// Who enrolls members and tables motions.
    pub chair: ContractAddress,
    /// The least time between tabling a motion and its freeze: how long members have to vote,
    /// and to choose their delegates, before what they choose binds the members who follow them.
    pub notice: TimeSpan,
    /// The least time between a motion's freeze and its close: how long delegators have to see
    /// where their weight goes, and to vote themselves instead.
    pub quiet: TimeSpan,
}

/// Someone to enroll, and the weight of their vote.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Enrollee {
    pub member: ContractAddress,
    pub weight: u32,
}

/// A question put to the assembly.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Motion {
    /// The motion's number: the first is 1.
    pub id: u32,
    pub subject: Subject,
    /// How many options it offers, numbered from zero.
    pub options: u32,
    /// From here on, votes and delegations are fixed for the members who follow them.
    pub freeze: TimePoint,
    /// From here on, no votes are taken, and anyone may tally.
    pub close: TimePoint,
}

/// A member's delegates as they stood at the freeze of a motion, kept when the member changes
/// them afterward, so that the motion is counted with the delegates its delegators saw.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq, __xdrs::ConstXDRSize)]
pub struct Frozen {
    pub motion: u32,
    pub delegates: Ranking,
}

/// A member's votes on one motion.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, __xdrs::ConstXDRSize)]
pub struct Ballot {
    pub motion: u32,
    /// Cast before the freeze. Counts for the member, and for whoever's chain ends here.
    pub vote: Option<u32>,
    /// Cast after the freeze. Counts for the member alone.
    pub late: Option<u32>,
}

/// Everything the tally needs to know about one member, in one stored value.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq, __xdrs::ConstXDRSize)]
pub struct Member {
    pub weight: u32,
    /// Its delegates now, highest-ranked first. They carry over from motion to motion.
    pub delegates: Ranking,
    /// Its delegates at the last freeze, if they have changed since.
    pub frozen: Option<Frozen>,
    /// Its votes on the last motion it voted on.
    pub ballot: Option<Ballot>,
}

/// Where a member's weight goes on the current motion, if it were counted now.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    /// The delegate the weight passes to. `None` if the member voted, or no chain reaches a vote.
    pub next_hop: Option<Seat>,
    /// The member whose vote decides the weight's way, unless the member has voted late.
    pub voter: Option<Seat>,
    /// How many delegations lie between the member and that voter, if there is one.
    pub hops: Option<u32>,
    /// The option the weight goes to: the member's late vote if it has one, and otherwise the
    /// voter's vote.
    pub option: Option<u32>,
}

/// A member joined.
#[derive(Event)]
pub struct Enrolled<'a> {
    #[topic]
    pub member: &'a ContractAddress,
    pub seat: Seat,
    pub weight: u32,
}

/// A motion was put to the assembly.
#[derive(Event)]
pub struct Tabled {
    #[topic]
    pub motion: u32,
    pub options: u32,
    pub freeze: TimePoint,
    pub close: TimePoint,
}

/// A member ranked new delegates.
#[derive(Event)]
pub struct Delegated {
    #[topic]
    pub seat: Seat,
    pub delegates: Delegates,
}

/// A member's votes on a motion changed.
#[derive(Event)]
pub struct Voted {
    #[topic]
    pub motion: u32,
    #[topic]
    pub seat: Seat,
    pub vote: Option<u32>,
    pub late: Option<u32>,
}

/// A motion was counted, with the outcome `outcome` gives. Every tally in the tallying block logs
/// one.
#[derive(Event)]
pub struct Tallied {
    #[topic]
    pub motion: u32,
    pub winner: Option<u32>,
    pub unrepresented: u64,
}

/// An assembly that decides motions by vote, where a member who does not vote can hand its vote
/// on to the delegates it ranks.
///
/// The chair enrolls members, each with a weight, and tables motions one at a time. Each motion
/// has a **freeze** and a **close**. Before the freeze, a member votes, or lets its delegates
/// decide. At the freeze, the votes and delegations that members follow are fixed: a vote cast
/// from then until the close is *late*, and counts for the member alone. So a delegate cannot
/// switch the votes of those who follow it at the last minute, and they have the whole quiet
/// period to see where their weight goes and vote themselves. After the close, anyone tallies;
/// [`delegation`] says how the weight is followed.
///
/// What may share a block:
///
/// - Members never conflict with each other. Each member's record is one stored value that only
///   the member writes, and nothing sums them until the tally. A whole assembly can vote in one
///   block, and the tally does not depend on the order it voted in.
/// - Members create no storage: enrollment creates each record, and a member only rewrites its
///   own.
/// - A member's own two changes in one block conflict, unless they are the same change.
/// - Tallies write the same outcome whoever runs them, so tallies in one block merge.
#[storage]
pub struct Relay {
    /// The assembly's terms, fixed when it starts.
    terms: Value<Terms>,
    /// Each member's record, by seat.
    records: Vector<Value<Member>>,
    /// Who holds each seat.
    holders: Vector<Value<ContractAddress>>,
    /// Each member's seat.
    seats: Map<ContractAddress, Value<Seat>>,
    /// The members' weights, added up: kept within a `u32`, so no count can overflow one.
    total_weight: Value<u32>,
    /// The motion tabled last.
    motion: Value<Motion>,
    /// Each tallied motion's outcome, by motion.
    outcomes: Map<u32, Value<Outcome>>,
}

#[contract(throws(RelayError), emits(Enrolled, Tabled, Delegated, Voted, Tallied))]
impl Relay {
    /// Start an assembly. Callable once. The chair then enrolls members and tables motions.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            RelayError::AlreadyInitialized,
        );
        ensure(
            terms.notice > TimeSpan::ZERO && terms.quiet > TimeSpan::ZERO,
            RelayError::InvalidTerms,
        );
        self.terms.set_exclusive(&terms);
    }

    /// Give each of `enrollees` a seat, in order. Only the chair may, and not while a motion is
    /// pending. Returns the first new seat.
    ///
    /// Each seat is three stored values, paid for out of the assembly's native tokens: see
    /// [`seat_storage_cost`].
    pub fn enroll(&mut self, enrollees: VecM<Enrollee, MAX_ENROLL>) -> Seat {
        self.ensure_chair();
        ensure(!self.pending(), RelayError::MotionPending);
        let first = self.records.len();
        let fits = u32::try_from(enrollees.len())
            .ok()
            .and_then(|added| first.checked_add(added))
            .is_some_and(|total| total <= MAX_MEMBERS);
        ensure(fits, RelayError::AssemblyFull);

        let mut total_weight = self.total_weight.try_get().none_if_missing().unwrap_or(0);
        for (enrollee, seat) in enrollees.iter().zip(first..) {
            // The seats written so far in this call are visible here, so this also refuses an
            // address listed twice.
            ensure(
                self.seat(&enrollee.member).is_none(),
                RelayError::AlreadyMember,
            );
            ensure(enrollee.weight > 0, RelayError::InvalidWeight);
            total_weight = total_weight
                .checked_add(enrollee.weight)
                .or_throw(RelayError::InvalidWeight);
            self.seats.at_mut(&enrollee.member).set(&seat);
            self.holders.push_with(|slot| slot.set(&enrollee.member));
            self.records.push_with(|slot| {
                slot.set(&Member {
                    weight: enrollee.weight,
                    delegates: Ranking::default(),
                    frozen: None,
                    ballot: None,
                })
            });
            log_event(&Enrolled {
                member: &enrollee.member,
                seat,
                weight: enrollee.weight,
            });
        }
        self.total_weight.set(&total_weight);
        first
    }

    /// Put a motion to the assembly, with `options` options, frozen at `freeze` and closed at
    /// `close`. Only the chair may, once the last motion is tallied. Returns its number.
    ///
    /// The freeze must be at least the terms' notice away, and the close at least their quiet
    /// period after it, so the chair cannot leave members too little time to act.
    pub fn table(
        &mut self,
        subject: Subject,
        options: u32,
        freeze: TimePoint,
        close: TimePoint,
    ) -> u32 {
        let terms = self.ensure_chair();
        ensure(!self.pending(), RelayError::MotionPending);
        let now = get_block_timepoint();
        let noticed = now.checked_add(terms.notice).is_some_and(|t| t <= freeze);
        let quieted = freeze.checked_add(terms.quiet).is_some_and(|t| t <= close);
        ensure(
            (MIN_OPTIONS..=MAX_OPTIONS).contains(&options) && noticed && quieted,
            RelayError::InvalidMotion,
        );

        let id = self.motion().map_or(1, |m| m.id + 1);
        self.motion.set(&Motion {
            id,
            subject,
            options,
            freeze,
            close,
        });
        log_event(&Tabled {
            motion: id,
            options,
            freeze,
            close,
        });
        id
    }

    /// Rank `delegates`, highest first, to decide the caller's weight whenever it does not vote.
    /// An empty list delegates to nobody. The ranking carries over from motion to motion.
    ///
    /// Once a motion is frozen, a new ranking waits for the next one: the motion is counted with
    /// the ranking the caller's delegators saw at the freeze.
    pub fn delegate(&mut self, delegates: Delegates) {
        let (seat, mut member) = self.caller_record();
        let member_count = self.records.len();
        for (rank, &delegate) in delegates.iter().enumerate() {
            ensure(
                delegate != seat
                    && delegate < member_count
                    && !delegates[..rank].contains(&delegate),
                RelayError::InvalidDelegates,
            );
        }

        member.frozen = match self.frozen_motion_id() {
            // Frozen, and this is the first change since: keep the ranking the freeze saw.
            Some(id) if member.frozen.is_none_or(|f| f.motion != id) => Some(Frozen {
                motion: id,
                delegates: member.delegates,
            }),
            Some(_) => member.frozen,
            // Nothing is frozen: nothing needs the old ranking.
            None => None,
        };
        member.delegates = Ranking::from(&delegates);
        self.records.at_mut(seat).set(&member);
        log_event(&Delegated { seat, delegates });
    }

    /// Vote for `option` on the current motion. Before the freeze, whoever's chain ends at the
    /// caller follows this vote. After it, the vote is late: it counts for the caller alone.
    pub fn vote(&mut self, option: u32) {
        let motion = self.open_motion();
        ensure(option < motion.options, RelayError::InvalidOption);
        self.mark(&motion, Some(option));
    }

    /// Take back the caller's vote on the current motion: its vote before the freeze, or its late
    /// vote after it. A vote cast before the freeze cannot be taken back after it.
    pub fn retract(&mut self) {
        let motion = self.open_motion();
        self.mark(&motion, None);
    }

    /// Count the current motion, once it has closed. Anyone may.
    ///
    /// Each member's weight goes to its late vote, if it cast one, and otherwise follows its
    /// delegations, as they stood at the freeze, to a vote cast before the freeze.
    pub fn tally(&mut self) -> Outcome {
        let motion = self.motion().or_throw(RelayError::NoMotion);
        ensure(
            get_block_timepoint() >= motion.close,
            RelayError::VotingOpen,
        );
        ensure(
            self.outcome(motion.id).is_none(),
            RelayError::AlreadyTallied,
        );
        let outcome = self.count(&motion);
        self.outcomes.at_mut(&motion.id).set(&outcome);
        log_event(&Tallied {
            motion: motion.id,
            winner: outcome.winner,
            unrepresented: outcome.unrepresented,
        });
        outcome
    }

    /// The assembly's terms.
    pub fn terms(&self) -> Terms {
        self.terms_or_throw()
    }

    /// How many members the assembly has.
    pub fn member_count(&self) -> u32 {
        self.records.len()
    }

    /// The seat `member` holds, if any.
    pub fn seat_of(&self, member: ContractAddress) -> Option<Seat> {
        self.seat(&member)
    }

    /// Who holds `seat`.
    pub fn holder(&self, seat: Seat) -> ContractAddress {
        self.ensure_seat(seat);
        self.holders.at(seat).get()
    }

    /// The record of the member at `seat`.
    pub fn member(&self, seat: Seat) -> Member {
        self.ensure_seat(seat);
        self.records.at(seat).get()
    }

    /// The motion tabled last, if any.
    pub fn motion(&self) -> Option<Motion> {
        self.motion.try_get().none_if_missing()
    }

    /// The outcome of motion `id`, once tallied.
    pub fn outcome(&self, id: u32) -> Option<Outcome> {
        self.outcomes.at(&id).try_get().none_if_missing()
    }

    /// The current motion's outcome, if it were counted with the votes and delegations as they
    /// stand now.
    pub fn preview(&self) -> Outcome {
        let motion = self.motion().or_throw(RelayError::NoMotion);
        self.count(&motion)
    }

    /// Where the weight of the member at `seat` goes on the current motion, if it were counted
    /// now.
    pub fn route(&self, seat: Seat) -> Route {
        self.ensure_seat(seat);
        let motion = self.motion().or_throw(RelayError::NoMotion);
        let electors = self.electors(&motion);
        let resolution = delegation::resolve(&electors);
        Route {
            next_hop: resolution.next_hop(seat),
            voter: resolution.voter(seat),
            hops: resolution.hops(seat),
            option: resolution.choice(seat),
        }
    }
}

/// What storing one seat costs at most, at the network's storage prices: `baseDataItemCost` and
/// `bytestringCostPerByte` in the RPC's storage costs. A seat is three stored values (the
/// member's record at its largest, its address, and its seat number), and the assembly pays for
/// them out of its own native tokens, so the chair sends it at least this much for every seat.
pub fn seat_storage_cost(base_data_item_cost: i128, bytestring_cost_per_byte: i128) -> i128 {
    const DATA_ITEMS: i128 = 3;
    let bytes = max_size::<Member>() + max_size::<ContractAddress>() + max_size::<Seat>();
    let bytes = i128::try_from(bytes).expect("a few hundred bytes");
    DATA_ITEMS * base_data_item_cost + bytes * bytestring_cost_per_byte
}

/// The most bytes a `T` takes in storage.
const fn max_size<T: __xdrs::cxs::ConstMaxSize>() -> usize {
    match T::MAX_SIZE {
        Some(bytes) => bytes,
        None => panic!("a stored value has a largest encoding"),
    }
}

impl Relay {
    // The assembly's terms, or `NotInitialized` if it has none.
    fn terms_or_throw(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(RelayError::NotInitialized)
    }

    // The terms, or `NotChair` unless the caller chairs the assembly.
    fn ensure_chair(&self) -> Terms {
        let terms = self.terms_or_throw();
        ensure(get_caller() == terms.chair, RelayError::NotChair);
        terms
    }

    // `NoSuchSeat` unless `seat` is held.
    fn ensure_seat(&self, seat: Seat) {
        ensure(seat < self.records.len(), RelayError::NoSuchSeat);
    }

    fn seat(&self, member: &ContractAddress) -> Option<Seat> {
        self.seats.at(member).try_get().none_if_missing()
    }

    // Whether a motion has been tabled and not yet tallied.
    fn pending(&self) -> bool {
        self.motion().is_some_and(|m| self.outcome(m.id).is_none())
    }

    // The motion now frozen and not yet tallied, if any: the one whose count needs the
    // delegations as they stood at its freeze.
    fn frozen_motion_id(&self) -> Option<u32> {
        self.motion()
            .filter(|m| get_block_timepoint() >= m.freeze && self.outcome(m.id).is_none())
            .map(|m| m.id)
    }

    // The current motion, or `NoMotion` or `VotingClosed` unless it is taking votes.
    fn open_motion(&self) -> Motion {
        let motion = self.motion().or_throw(RelayError::NoMotion);
        ensure(
            get_block_timepoint() < motion.close,
            RelayError::VotingClosed,
        );
        motion
    }

    // The caller's seat and record, or `NotMember`.
    fn caller_record(&self) -> (Seat, Member) {
        let seat = self.seat(&get_caller()).or_throw(RelayError::NotMember);
        (seat, self.records.at(seat).get())
    }

    // Set the caller's vote on `motion` to `option`: its vote before the freeze, or its late vote
    // after.
    fn mark(&mut self, motion: &Motion, option: Option<u32>) {
        let (seat, mut member) = self.caller_record();
        let mut ballot = member
            .ballot
            .filter(|b| b.motion == motion.id)
            .unwrap_or(Ballot {
                motion: motion.id,
                ..Ballot::default()
            });
        if get_block_timepoint() < motion.freeze {
            ballot.vote = option;
            ballot.late = None;
        } else {
            ballot.late = option;
        }
        member.ballot = Some(ballot);
        self.records.at_mut(seat).set(&member);
        log_event(&Voted {
            motion: motion.id,
            seat,
            vote: ballot.vote,
            late: ballot.late,
        });
    }

    // Every member as `motion`'s count sees it: its votes on the motion, and its delegates as
    // they stood at the motion's freeze.
    fn electors(&self, motion: &Motion) -> Vec<Elector> {
        let records = self.records.iter();
        let mut electors = Vec::with_capacity(records.len());
        for record in records {
            let member = record.get();
            let delegates = match member.frozen {
                Some(frozen) if frozen.motion == motion.id => frozen.delegates,
                _ => member.delegates,
            };
            let ballot = member.ballot.filter(|b| b.motion == motion.id);
            electors.push(Elector::new(
                member.weight,
                delegates.as_slice(),
                ballot.and_then(|b| b.vote),
                ballot.and_then(|b| b.late),
            ));
        }
        electors
    }

    fn count(&self, motion: &Motion) -> Outcome {
        delegation::count_votes(&self.electors(motion), motion.options)
    }
}
