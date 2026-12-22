use alloc::vec::Vec;
use thruput_sdk::crypto::sha256;
use thruput_sdk::storage::{Array, Map, NNInt, Node, RCQ, Value};
use thruput_sdk::*;

/// The most programs an applicant may rank.
pub const MAX_CHOICES: u32 = 12;

/// The most applicants a program may rank.
pub const MAX_RANKED: u32 = 48;

/// The most positions a program may offer.
pub const MAX_SEATS: u32 = 8;

/// The most proposals one crank takes from a program's mailbox. A crank takes this many, or all
/// there are, so that a crank's gas is bounded and a small crank cannot hold a program back.
pub const CRANK_BATCH: u32 = 16;

// The same limits as storage lengths.
const CHOICES: usize = MAX_CHOICES as usize;
const SEATS: usize = MAX_SEATS as usize;

/// An applicant's rank list: programs, the most wanted first.
pub type Choices = VecM<ContractAddress, MAX_CHOICES>;

/// A program's rank list: applicants, the most wanted first. A program offers a position only to
/// applicants it ranks.
pub type Ranking = VecM<ContractAddress, MAX_RANKED>;

/// The seats a program holds.
pub type Seats = VecM<Seat, MAX_SEATS>;

/// Tags an applicant's sealed choices.
pub const CHOICES_DOMAIN: &[u8] = b"thruput-examples/stable-match/choices";

/// Tags a program's sealed ranking.
pub const RANKING_DOMAIN: &[u8] = b"thruput-examples/stable-match/ranking";

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// Who admits applicants and programs.
    pub organizer: ContractAddress,
    /// Admission and sealing end here, before anyone's list is opened.
    pub sealing_ends: TimePoint,
    /// Opening ends here, and the match runs from here on.
    pub opening_ends: TimePoint,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The organizer admits; applicants and programs seal their lists.
    Sealing = 0,
    /// Applicants and programs open what they sealed.
    Opening = 1,
    /// Anyone cranks the programs' mailboxes, until none has mail.
    Running = 2,
}

/// A letter in a program's mailbox: an applicant applying to the program, which is `choice` in
/// their list (0 is their first).
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub applicant: ContractAddress,
    pub choice: u32,
}

/// A position a program holds for an applicant until someone it ranks higher applies.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub applicant: ContractAddress,
    /// The applicant's place in the program's ranking (0 is its first).
    pub rank: u32,
    /// The program's place in the applicant's choices (0 is their first).
    pub choice: u32,
}

#[contract_exception]
pub enum MatchError {
    /// `initialize` was called on a match that already has a schedule.
    AlreadyInitialized = 1,
    /// The match has no schedule yet.
    NotInitialized = 2,
    /// The deadlines are not in order: now, then the end of sealing, then the end of opening.
    InvalidSchedule = 3,
    /// The call is not open in the match's current phase.
    WrongPhase = 4,
    /// Only the organizer admits.
    NotOrganizer = 5,
    /// The caller, or a program named, was not admitted in that role.
    NotAdmitted = 6,
    /// Already admitted in that role.
    AlreadyAdmitted = 7,
    /// A program offers from 1 to `MAX_SEATS` positions.
    InvalidSeats = 8,
    /// The list and salt do not open what was sealed.
    WrongSeal = 9,
    /// Already opened.
    AlreadyOpened = 10,
    /// The list is empty (choices only) or names someone twice.
    InvalidList = 11,
}

/// A program took an applicant's application: it holds a seat for them, for now.
#[derive(Event, Clone, Debug)]
pub struct Held {
    #[topic]
    pub program: ContractAddress,
    #[topic]
    pub applicant: ContractAddress,
    pub rank: u32,
}

/// A program gave up an applicant's seat for someone it ranks higher. The applicant applies to
/// their next choice.
#[derive(Event, Clone, Debug)]
pub struct Released {
    #[topic]
    pub program: ContractAddress,
    #[topic]
    pub applicant: ContractAddress,
}

/// Every program an applicant chose has turned them down. They are out of the match.
#[derive(Event, Clone, Debug)]
pub struct Unplaced {
    #[topic]
    pub applicant: ContractAddress,
}

/// What an applicant seals: the SHA-256 of [`CHOICES_DOMAIN`], the match's address, the
/// applicant's, the salt, and the choices, 32 bytes each.
pub fn choices_seal(
    stable_match: &ContractAddress,
    applicant: &ContractAddress,
    salt: &SHA256Hash,
    choices: &[ContractAddress],
) -> SHA256Hash {
    seal(CHOICES_DOMAIN, stable_match, applicant, salt, choices)
}

/// What a program seals: as [`choices_seal`], with [`RANKING_DOMAIN`] and the ranking.
pub fn ranking_seal(
    stable_match: &ContractAddress,
    program: &ContractAddress,
    salt: &SHA256Hash,
    ranking: &[ContractAddress],
) -> SHA256Hash {
    seal(RANKING_DOMAIN, stable_match, program, salt, ranking)
}

// The seal names the participant, so that nobody else can open it, and the salt keeps a list
// drawn from a few programs from being found by trying them all.
fn seal(
    domain: &[u8],
    stable_match: &ContractAddress,
    participant: &ContractAddress,
    salt: &SHA256Hash,
    list: &[ContractAddress],
) -> SHA256Hash {
    let mut bytes = Vec::with_capacity(domain.len() + 32 * (3 + list.len()));
    bytes.extend_from_slice(domain);
    bytes.extend_from_slice(stable_match.as_ref());
    bytes.extend_from_slice(participant.as_ref());
    bytes.extend_from_slice(&**salt);
    for entry in list {
        bytes.extend_from_slice(entry.as_ref());
    }
    sha256(&bytes)
}

#[thruput_sdk::storage]
pub struct Applicant {
    // Admission writes the zero hash, which no list opens, so an admitted applicant always has a
    // seal.
    seal: Value<SHA256Hash>,
    choices: Array<Value<ContractAddress>, CHOICES>,
    // How many choices were opened; absent until they are.
    choice_count: Value<u32>,
}

#[thruput_sdk::storage]
pub struct Program {
    // The positions it offers, set at admission: present exactly when the program is admitted.
    seats: Value<u32>,
    seal: Value<SHA256Hash>,
    opened: Value<bool>,
    // Each ranked applicant's place in the ranking, 0 the best.
    ranks: Map<ContractAddress, Value<u32>>,
    // The seats held, in slots 0..held_count.
    held: Array<Value<Seat>, SEATS>,
    held_count: Value<u32>,
    // Applications waiting to be read. Any number of transactions add to it in a block; one crank
    // reads from it.
    mailbox: RCQ<Proposal>,
}

/// A two-sided match, run by deferred acceptance.
///
/// The organizer admits applicants and programs, and gives each program its number of positions.
/// Each applicant ranks programs, and each program ranks applicants. The lists are sealed, then
/// opened. Then each applicant applies to their first choice, by a letter in its mailbox.
///
/// A crank reads a program's mail. The program holds a seat for each applicant it ranks, while it
/// has seats; when it is full, it keeps those it ranks highest. Anyone it turns down, or lets go,
/// applies to their next choice. Nothing is final until no program has mail: then each held seat
/// is a match, and the match is stable. No applicant and program prefer each other to what they
/// got.
///
/// The outcome does not depend on the order the mail is read in (McVitie and Wilson, 1970). So
/// anyone may crank any program at any time, and the organizer cannot change who goes where by
/// cranking, or by not cranking. Every program's crank can run in one block: a crank writes only
/// its own program's seats, appends to other programs' mailboxes, and adds to one mergeable
/// counter.
#[thruput_sdk::storage]
pub struct StableMatch {
    schedule: Value<Schedule>,
    applicants: Map<ContractAddress, Node<Applicant>>,
    programs: Map<ContractAddress, Node<Program>>,
    // Applicants with a letter in some mailbox. Opening adds to it and cranks take from it; the
    // match is settled when it is zero.
    unsettled: NNInt,
}

impl StableMatch {
    fn schedule(&self) -> Schedule {
        self.schedule
            .try_get()
            .none_if_missing()
            .or_throw(MatchError::NotInitialized)
    }

    fn require(&self, phase: Phase) -> Schedule {
        let schedule = self.schedule();
        ensure(
            phase_at(&schedule, get_block_timepoint()) == phase,
            MatchError::WrongPhase,
        );
        schedule
    }

    fn require_organizer(&self) {
        let schedule = self.require(Phase::Sealing);
        ensure(get_caller() == schedule.organizer, MatchError::NotOrganizer);
    }

    fn is_program(&self, program: &ContractAddress) -> bool {
        self.programs
            .at(program)
            .seats
            .try_get()
            .none_if_missing()
            .is_some()
    }

    // Send the applicant of a turned-down `proposal` on to their next choice. Returns how that
    // changes `unsettled`: 0 if they have one, and -1 if they do not.
    fn pass_on(&mut self, proposal: &Proposal) -> i128 {
        let applicant = self.applicants.at(&proposal.applicant);
        let next = proposal.choice + 1;
        if next < applicant.choice_count.get() {
            let program = applicant.choices.at(next).get();
            self.programs.at_mut(&program).mailbox.insert(&Proposal {
                applicant: proposal.applicant,
                choice: next,
            });
            0
        } else {
            log_event(&Unplaced {
                applicant: proposal.applicant,
            });
            -1
        }
    }
}

/// The phase a match with `schedule` is in at `now`.
pub fn phase_at(schedule: &Schedule, now: TimePoint) -> Phase {
    if now < schedule.sealing_ends {
        Phase::Sealing
    } else if now < schedule.opening_ends {
        Phase::Opening
    } else {
        Phase::Running
    }
}

#[contract(throws = MatchError, emits(Held, Released, Unplaced))]
impl StableMatch {
    /// Start the match on `schedule`. Callable once.
    pub fn initialize(&mut self, schedule: Schedule) {
        ensure(
            self.schedule.try_get().none_if_missing().is_none(),
            MatchError::AlreadyInitialized,
        );
        ensure(
            get_block_timepoint() < schedule.sealing_ends
                && schedule.sealing_ends < schedule.opening_ends,
            MatchError::InvalidSchedule,
        );
        self.schedule.set_exclusive(&schedule);
        self.unsettled.set(0);
    }

    /// Admit `applicant`. The organizer only, while sealing.
    pub fn admit_applicant(&mut self, applicant: ContractAddress) {
        self.require_organizer();
        let mut entry = self.applicants.at_mut(&applicant);
        ensure(
            entry.seal.try_get().none_if_missing().is_none(),
            MatchError::AlreadyAdmitted,
        );
        entry.seal.set_exclusive(&SHA256Hash::default());
    }

    /// Admit `program`, with `seats` positions. The organizer only, while sealing.
    pub fn admit_program(&mut self, program: ContractAddress, seats: u32) {
        self.require_organizer();
        ensure((1..=MAX_SEATS).contains(&seats), MatchError::InvalidSeats);
        ensure(!self.is_program(&program), MatchError::AlreadyAdmitted);
        self.programs.at_mut(&program).seats.set_exclusive(&seats);
    }

    /// Seal the caller's choices: see [`choices_seal`]. An admitted applicant, while sealing; a
    /// later seal replaces an earlier one.
    pub fn seal_choices(&mut self, seal: SHA256Hash) {
        self.require(Phase::Sealing);
        let mut applicant = self.applicants.at_mut(&get_caller());
        ensure(
            applicant.seal.try_get().none_if_missing().is_some(),
            MatchError::NotAdmitted,
        );
        applicant.seal.set(&seal);
    }

    /// Seal the caller's ranking: see [`ranking_seal`]. An admitted program, while sealing; a
    /// later seal replaces an earlier one.
    pub fn seal_ranking(&mut self, seal: SHA256Hash) {
        self.require(Phase::Sealing);
        let caller = get_caller();
        ensure(self.is_program(&caller), MatchError::NotAdmitted);
        self.programs.at_mut(&caller).seal.set(&seal);
    }

    /// Open the caller's sealed choices, and apply to the first. An admitted applicant, while
    /// opening, once.
    pub fn open_choices(&mut self, choices: Choices, salt: SHA256Hash) {
        self.require(Phase::Opening);
        ensure(!choices.is_empty(), MatchError::InvalidList);
        for (index, program) in choices.iter().enumerate() {
            ensure(!choices[..index].contains(program), MatchError::InvalidList);
            ensure(self.is_program(program), MatchError::NotAdmitted);
        }

        let caller = get_caller();
        let mut applicant = self.applicants.at_mut(&caller);
        let sealed = applicant
            .seal
            .try_get()
            .none_if_missing()
            .or_throw(MatchError::NotAdmitted);
        ensure(
            applicant.choice_count.try_get().none_if_missing().is_none(),
            MatchError::AlreadyOpened,
        );
        ensure(
            sealed == choices_seal(&get_current_address(), &caller, &salt, &choices),
            MatchError::WrongSeal,
        );

        for (index, program) in choices.iter().enumerate() {
            applicant.choices.at_mut(index as u32).set(program);
        }
        // Exclusive, so that a second opening in the same block conflicts with this one. The two
        // would write the same count, and identical writes do not conflict: both would commit, and
        // the applicant would apply twice.
        applicant
            .choice_count
            .set_exclusive(&(choices.len() as u32));

        self.programs.at_mut(&choices[0]).mailbox.insert(&Proposal {
            applicant: caller,
            choice: 0,
        });
        self.unsettled.inc(1);
    }

    /// Open the caller's sealed ranking. An admitted program, while opening, once. A program that
    /// does not open its ranking turns everyone down.
    pub fn open_ranking(&mut self, ranking: Ranking, salt: SHA256Hash) {
        self.require(Phase::Opening);
        let caller = get_caller();
        ensure(self.is_program(&caller), MatchError::NotAdmitted);
        let mut program = self.programs.at_mut(&caller);
        let sealed = program
            .seal
            .try_get()
            .none_if_missing()
            .or_throw(MatchError::WrongSeal);
        ensure(
            program.opened.try_get().none_if_missing().is_none(),
            MatchError::AlreadyOpened,
        );
        ensure(
            sealed == ranking_seal(&get_current_address(), &caller, &salt, &ranking),
            MatchError::WrongSeal,
        );

        for (rank, applicant) in ranking.iter().enumerate() {
            let mut entry = program.ranks.at_mut(applicant);
            ensure(
                entry.try_get().none_if_missing().is_none(),
                MatchError::InvalidList,
            );
            entry.set(&(rank as u32));
        }
        program.opened.set_exclusive(&true);
    }

    /// Read `program`'s mail: up to [`CRANK_BATCH`] applications, or all there are. Anyone, once
    /// the match runs. Returns how many were read.
    ///
    /// Only one crank of a program commits in a block, because only one transaction may read from
    /// a mailbox. Cranks of different programs never conflict.
    pub fn crank(&mut self, program: ContractAddress) -> u32 {
        self.require(Phase::Running);
        let mut entry = self.programs.at_mut(&program);
        let seats = entry
            .seats
            .try_get()
            .none_if_missing()
            .or_throw(MatchError::NotAdmitted);
        let opened = entry.opened.try_get().none_if_missing().is_some();

        // The seats, read once and written back once.
        let held_count = entry.held_count.try_get().none_if_missing().unwrap_or(0);
        let mut held: Vec<Seat> = (0..held_count).map(|i| entry.held.at(i).get()).collect();
        let mut changed = [false; SEATS];

        // Who was turned down or let go: they apply on, once this program's seats are settled.
        let mut turned_down: Vec<Proposal> = Vec::new();
        let mut unsettled: i128 = 0;
        let mut read = 0;
        while read < CRANK_BATCH {
            let Some(proposal) = entry.mailbox.try_consume().none_if_missing() else {
                break;
            };
            read += 1;

            let rank = if opened {
                entry
                    .ranks
                    .at(&proposal.applicant)
                    .try_get()
                    .none_if_missing()
            } else {
                None
            };
            let Some(rank) = rank else {
                turned_down.push(proposal);
                continue;
            };
            let seat = Seat {
                applicant: proposal.applicant,
                rank,
                choice: proposal.choice,
            };

            // A free seat: the applicant takes it, and is settled for now.
            if held.len() < seats as usize {
                changed[held.len()] = true;
                held.push(seat);
                unsettled -= 1;
                log_event(&Held {
                    program,
                    applicant: seat.applicant,
                    rank,
                });
                continue;
            }

            // Full: the applicant displaces whoever the program ranks lowest, if it ranks them
            // higher. The one settles and the other unsettles, so `unsettled` does not change.
            let (lowest, _) = held
                .iter()
                .enumerate()
                .max_by_key(|(_, held)| held.rank)
                .expect("a program offers at least one seat");
            if rank < held[lowest].rank {
                let released = core::mem::replace(&mut held[lowest], seat);
                changed[lowest] = true;
                log_event(&Held {
                    program,
                    applicant: seat.applicant,
                    rank,
                });
                log_event(&Released {
                    program,
                    applicant: released.applicant,
                });
                turned_down.push(Proposal {
                    applicant: released.applicant,
                    choice: released.choice,
                });
            } else {
                turned_down.push(proposal);
            }
        }

        for (slot, seat) in held.iter().enumerate() {
            if changed[slot] {
                entry.held.at_mut(slot as u32).set(seat);
            }
        }
        if held.len() as u32 != held_count {
            entry.held_count.set(&(held.len() as u32));
        }

        for proposal in &turned_down {
            unsettled += self.pass_on(proposal);
        }
        // Every crank adds to the one counter, and additions merge, so cranks of different
        // programs share a block. No crank can take it below zero: it counts real letters, and a
        // crank removes only letters it read.
        if unsettled != 0 {
            self.unsettled.inc(unsettled);
        }
        read
    }

    /// The match's schedule.
    pub fn get_schedule(&self) -> Schedule {
        self.schedule()
    }

    /// The match's phase now.
    pub fn phase(&self) -> Phase {
        phase_at(&self.schedule(), get_block_timepoint())
    }

    /// How many applicants have a letter in a mailbox.
    pub fn unsettled(&self) -> u64 {
        self.unsettled.get() as u64
    }

    /// Whether the match is over: it runs, and no program has mail. Every seat held is then final.
    pub fn settled(&self) -> bool {
        self.phase() == Phase::Running && self.unsettled.get() == 0
    }

    /// Whether `program` has mail: whether a crank of it would read anything.
    pub fn has_mail(&self, program: ContractAddress) -> bool {
        self.programs
            .at(&program)
            .mailbox
            .try_peek()
            .none_if_missing()
            .is_some()
    }

    /// The seats `program` holds, in no particular order. Final once the match is settled.
    pub fn seats(&self, program: ContractAddress) -> Seats {
        let entry = self.programs.at(&program);
        let held_count = entry.held_count.try_get().none_if_missing().unwrap_or(0);
        VecM((0..held_count).map(|i| entry.held.at(i).get()).collect())
    }

    /// The choices `applicant` opened, if they have.
    pub fn choices(&self, applicant: ContractAddress) -> Choices {
        let entry = self.applicants.at(&applicant);
        let count = entry.choice_count.try_get().none_if_missing().unwrap_or(0);
        VecM((0..count).map(|i| entry.choices.at(i).get()).collect())
    }
}
