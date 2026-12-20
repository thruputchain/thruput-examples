use crate::bridging::{self, Helpfulness, MAX_NOTES, MAX_RATERS, Ratings, Status};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Array, Map, Value};
use thruput_sdk::*;

/// What a note is about: a link, say, or the claim it adds context to.
pub type Subject = heapless::String<96>;

/// What a note says.
pub type Text = heapless::String<280>;

/// The most members a board has: every one may rate.
pub const MAX_MEMBERS: u32 = MAX_RATERS as u32;

/// The most notes a board takes: one for each two bits of a member's row of ratings.
pub const MAX_BOARD_NOTES: u32 = MAX_NOTES as u32;

/// Every note's score, in note order.
pub type Scores = VecM<Score, MAX_BOARD_NOTES>;

/// Gas to give `close`: enough for the costliest close of the largest board, about 133 million
/// in the RV32 guest. A fit costs about the same for any ratings of a given number, so the
/// costliest is the most ratings: 256 members each rating the 63 notes they did not write, 16,320
/// in all, which take 129 million to read and fit. Writing 64 scores and paying 64 rewards adds a
/// few million. See `tests/test_rv32.rs`.
pub const CLOSE_GAS: u64 = 200_000_000;

/// How a board runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token rewards are paid in.
    pub currency: Address<ERC20Client>,

    /// What the author of each note found helpful is paid.
    pub reward: i128,

    /// The most notes the board takes, at most [`MAX_BOARD_NOTES`]. The organizer pays a reward for
    /// each when the board starts, and gets back what is not paid out.
    pub max_notes: u32,

    /// The most notes one member writes.
    pub notes_per_member: u32,

    /// When writing and rating end.
    pub end: TimePoint,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Phase {
    /// Members are writing and rating notes.
    Open = 0,
    /// The notes are scored, and the rewards paid.
    Closed = 1,
}

/// A board: who organizes it, its terms, its phase, and how many members and notes it has.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Board {
    pub organizer: ContractAddress,
    pub terms: Terms,
    pub phase: Phase,
    pub members: u32,
    pub notes: u32,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Member {
    /// Where the member's ratings are kept: members are numbered from zero as they are added.
    pub number: u32,
    /// The notes they have written.
    pub notes: u32,
}

/// A note: who wrote it, what it is about, and what it says.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Note {
    pub author: ContractAddress,
    pub subject: Subject,
    pub text: Text,
}

/// What the ratings say about a note. See [`bridging`].
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Score {
    /// How helpful raters on every side find it, in fixed point: [`bridging::ONE`] is 1.
    pub intercept: i64,
    /// How far one side likes it more than the other, in fixed point. Its sign only says which
    /// side.
    pub factor: i64,
    /// How many ratings it has.
    pub ratings: u32,
    /// Helpful, not helpful, or needing more ratings, by [`bridging::status`].
    pub status: Status,
}

#[contract_exception]
pub enum FootnoteError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a board can run on: see `initialize`.
    InvalidTerms = 3,
    NotOrganizer = 4,
    /// The board is closed.
    BoardClosed = 5,
    TooManyMembers = 6,
    AlreadyAMember = 7,
    NotAMember = 8,
    /// The board has taken all the notes it takes.
    BoardFull = 9,
    /// The member has written all the notes they may.
    NoNotesLeft = 10,
    EmptyNote = 11,
    NoSuchNote = 12,
    /// Members do not rate their own notes.
    OwnNote = 13,
    /// Writing and rating have ended.
    Ended = 14,
    /// Writing and rating have not ended yet.
    NotEnded = 15,
}

#[derive(Event, Clone, Debug)]
pub struct MemberAdded {
    #[topic]
    pub member: ContractAddress,
    pub number: u32,
}

#[derive(Event, Clone, Debug)]
pub struct NoteWritten {
    #[topic]
    pub note: u32,
    #[topic]
    pub author: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Rated {
    #[topic]
    pub note: u32,
    #[topic]
    pub rater: ContractAddress,
    pub helpfulness: Helpfulness,
}

#[derive(Event, Clone, Debug)]
pub struct Paid {
    #[topic]
    pub note: u32,
    #[topic]
    pub author: ContractAddress,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Closed {
    pub helpful: u32,
    pub not_helpful: u32,
}

/// A board of notes that members write and rate, and that the chain scores by how raters who
/// usually disagree rate them.
///
/// The organizer starts a board with a reward for each note it will take, and adds members.
/// Until the end, members write notes, each about a subject, and rate each other's: helpful,
/// somewhat helpful, or not helpful. A member's ratings are all in one cell, two bits a note, so
/// any number of members rate in the same block. After the end, anyone closes the board. The
/// close fits the bridging model to every rating (see [`bridging`]), records each note's status,
/// and pays the reward to the author of each note found helpful.
#[thruput_sdk::storage]
pub struct Footnote {
    board: Value<Board>,
    members: Map<ContractAddress, Value<Member>>,
    // Each member's ratings, by member number: two bits a note, as `bridging::with_rating` packs
    // them. One cell a member, not one a rating, is what lets the close read every rating of the
    // largest board in 256 reads. Storage lengths are `usize`, so these use `bridging`'s caps,
    // which `MAX_MEMBERS` and `MAX_BOARD_NOTES` are as `u32`.
    ratings: Array<Value<u128>, MAX_RATERS>,
    notes: Array<Value<Note>, MAX_NOTES>,
    // Each note's score, written by the close.
    scores: Array<Value<Score>, MAX_NOTES>,
}

impl Footnote {
    fn load(&self) -> Board {
        self.board
            .try_get()
            .none_if_missing()
            .or_throw(FootnoteError::NotInitialized)
    }

    // The board, open, before the end.
    fn open(&self) -> Board {
        let board = self.load();
        ensure(board.phase == Phase::Open, FootnoteError::BoardClosed);
        ensure(
            get_block_timepoint() < board.terms.end,
            FootnoteError::Ended,
        );
        board
    }

    fn member(&self, who: &ContractAddress) -> Member {
        self.members
            .at(who)
            .try_get()
            .none_if_missing()
            .or_throw(FootnoteError::NotAMember)
    }

    fn row(&self, number: u32) -> u128 {
        self.ratings
            .at(number)
            .try_get()
            .none_if_missing()
            .unwrap_or(0)
    }

    fn is_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && terms.reward > 0
            && (1..=MAX_BOARD_NOTES).contains(&terms.max_notes)
            && (1..=terms.max_notes).contains(&terms.notes_per_member)
            && terms
                .reward
                .checked_mul(i128::from(terms.max_notes))
                .is_some()
            && terms.end > get_block_timepoint()
    }

    // Every note's score, from every rating so far. Reads one row a member, and fits the model:
    // nearly all of what the close costs.
    fn fit_scores(&self, board: &Board) -> Vec<Score> {
        let mut table = Ratings::new(board.notes as usize);
        for number in 0..board.members {
            table.add_rater(self.row(number));
        }
        let fit = table.fit();
        (0..table.notes())
            .map(|n| Score {
                intercept: fit.notes[n].intercept,
                factor: fit.notes[n].factor,
                ratings: fit.ratings[n],
                status: fit.status(n),
            })
            .collect()
    }
}

#[contract(
    throws(FootnoteError, thruput_erc20_if::ERC20Error),
    emits(MemberAdded, NoteWritten, Rated, Paid, Closed)
)]
impl Footnote {
    /// Start a board, organized by the caller, and take a reward for each note it takes from
    /// them, on an allowance. Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract, the reward is positive, the board takes
    /// 1 to [`MAX_BOARD_NOTES`] notes and a member writes 1 to that many, and the end is to come.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// items before deploying it: the board, an item for each member, one for each member who
    /// rates, and two for each note.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.board.try_get().none_if_missing().is_none(),
            FootnoteError::AlreadyInitialized,
        );
        ensure(Self::is_valid(&terms), FootnoteError::InvalidTerms);
        let organizer = get_caller();
        terms.currency.client().transfer_from(
            &organizer,
            &get_current_address(),
            terms.reward * i128::from(terms.max_notes),
        );
        self.board.set_exclusive(&Board {
            organizer,
            terms,
            phase: Phase::Open,
            members: 0,
            notes: 0,
        });
    }

    /// Add a member, who may write and rate notes. Returns their number. Organizer only, before
    /// the end.
    pub fn add_member(&mut self, member: ContractAddress) -> u32 {
        let mut board = self.open();
        ensure(board.organizer == get_caller(), FootnoteError::NotOrganizer);
        ensure(board.members < MAX_MEMBERS, FootnoteError::TooManyMembers);
        let mut slot = self.members.at_mut(&member);
        ensure(
            slot.try_get().none_if_missing().is_none(),
            FootnoteError::AlreadyAMember,
        );
        // Exclusive. Two members added in one block would both read the same count, and write the
        // same board. Equal writes do not conflict, so without the lock both would land, with the
        // same number, and share a row of ratings. With it, one lands.
        let number = board.members;
        slot.set_exclusive(&Member { number, notes: 0 });
        board.members += 1;
        self.board.set_exclusive(&board);
        log_event(&MemberAdded { member, number });
        number
    }

    /// Write a note about `subject`. Returns its number. Members only, before the end.
    pub fn write(&mut self, subject: Subject, text: Text) -> u32 {
        let mut board = self.open();
        let author = get_caller();
        let mut member = self.member(&author);
        ensure(!text.trim().is_empty(), FootnoteError::EmptyNote);
        ensure(
            member.notes < board.terms.notes_per_member,
            FootnoteError::NoNotesLeft,
        );
        ensure(
            board.notes < board.terms.max_notes,
            FootnoteError::BoardFull,
        );

        // Exclusive. Two notes in one block would both read the same count and take the same
        // number. With the lock, one lands, and the other is written in a later block.
        let note = board.notes;
        board.notes += 1;
        self.board.set_exclusive(&board);
        self.notes.at_mut(note).set_exclusive(&Note {
            author,
            subject,
            text,
        });
        member.notes += 1;
        self.members.at_mut(&author).set_exclusive(&member);
        log_event(&NoteWritten { note, author });
        note
    }

    /// Rate note `note`, or rate it again. Members only, not their own notes, before the end.
    pub fn rate(&mut self, note: u32, helpfulness: Helpfulness) {
        let board = self.open();
        let rater = get_caller();
        let member = self.member(&rater);
        ensure(note < board.notes, FootnoteError::NoSuchNote);
        ensure(
            self.notes.at(note).get().author != rater,
            FootnoteError::OwnNote,
        );

        // Not exclusive, and need not be. The member's ratings share one cell, and two ratings in
        // one block would each write it from the same start. If they write different rows, the
        // writes conflict, and one lands. If they write the same row, both land, and the row is
        // what either would have written alone: rating twice is rating once. Other members'
        // ratings are in other cells, so they never wait.
        let row = bridging::with_rating(self.row(member.number), note as usize, helpfulness);
        self.ratings.at_mut(member.number).set(&row);
        log_event(&Rated {
            note,
            rater,
            helpfulness,
        });
    }

    /// Every note's score: as of now while the board is open, and as it closed after.
    pub fn standings(&self) -> Scores {
        let board = self.load();
        match board.phase {
            Phase::Open => VecM(self.fit_scores(&board)),
            Phase::Closed => VecM((0..board.notes).map(|n| self.scores.at(n).get()).collect()),
        }
    }

    /// Close the board after the end: score every note, pay the reward to the author of each
    /// note found helpful, and return the rest to the organizer. Anyone may call it. Give it
    /// [`CLOSE_GAS`].
    pub fn close(&mut self) -> Scores {
        let mut board = self.load();
        ensure(board.phase == Phase::Open, FootnoteError::BoardClosed);
        ensure(
            get_block_timepoint() >= board.terms.end,
            FootnoteError::NotEnded,
        );

        let scores = self.fit_scores(&board);
        // Exclusive. Two closes in one block would both find the board open, and write the same
        // scores and the same phase. Equal writes do not conflict, so without the lock both would
        // land, and pay every reward twice. With it, one lands.
        board.phase = Phase::Closed;
        self.board.set_exclusive(&board);

        let currency = board.terms.currency.client();
        let (mut helpful, mut not_helpful) = (0, 0);
        for (n, score) in scores.iter().enumerate() {
            let note = n as u32;
            self.scores.at_mut(note).set_exclusive(score);
            match score.status {
                Status::Helpful => {
                    helpful += 1;
                    let author = self.notes.at(note).get().author;
                    let amount = board.terms.reward;
                    currency.transfer(&author, amount);
                    log_event(&Paid {
                        note,
                        author,
                        amount,
                    });
                }
                Status::NotHelpful => not_helpful += 1,
                Status::NeedsMoreRatings => {}
            }
        }
        let unpaid = board.terms.max_notes - helpful;
        if unpaid > 0 {
            currency.transfer(&board.organizer, board.terms.reward * i128::from(unpaid));
        }
        log_event(&Closed {
            helpful,
            not_helpful,
        });
        VecM(scores)
    }

    pub fn board(&self) -> Board {
        self.load()
    }

    /// `who`'s membership, or `None` if they are not a member.
    pub fn membership(&self, who: ContractAddress) -> Option<Member> {
        self.members.at(&who).try_get().none_if_missing()
    }

    pub fn note(&self, note: u32) -> Note {
        ensure(note < self.load().notes, FootnoteError::NoSuchNote);
        self.notes.at(note).get()
    }

    /// How `rater` rated note `note`, if they have.
    pub fn rating(&self, note: u32, rater: ContractAddress) -> Option<Helpfulness> {
        ensure(note < self.load().notes, FootnoteError::NoSuchNote);
        let member = self.membership(rater)?;
        bridging::rating_in(self.row(member.number), note as usize)
    }
}
