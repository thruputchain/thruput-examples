use crate::bf::{self, MAX_PROGRAM, MAX_TARGET, Miss};
use crate::leaderboard::{LEVELS, Leaderboard, MAX_SCORE};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Map, Node, Value};
use thruput_sdk::time::period_at;
use thruput_sdk::*;

/// The most steps a hole may let an entry run for: about 16.8 million. An entry that takes them
/// all needs [`reveal_gas`]`(MAX_STEPS)`, about 670 million gas, which a transaction may budget on
/// a network with the default `max_tx_gas` of a billion.
pub const MAX_STEPS: u32 = 1 << 24;

/// Gas a reveal takes besides running its entry, with room to spare: reading the commitment and
/// checking it, pairing the brackets, and writing the card and the counts. Measured at under
/// 80,000 in the RV32 guest; see `tests/test_rv32.rs`.
pub const REVEAL_GAS: u64 = 500_000;

/// Gas a step of an entry takes, with room to spare. Measured at 31.4 in the RV32 guest.
pub const STEP_GAS: u64 = 40;

/// The gas limit to give a reveal of an entry that takes `steps` steps. A golfer knows the steps
/// before revealing, by running the entry off the chain with [`bf::run`].
pub const fn reveal_gas(steps: u32) -> u64 {
    REVEAL_GAS + STEP_GAS * steps as u64
}

const _: () = assert!(reveal_gas(MAX_STEPS) < 1_000_000_000);

/// Gas settling or claiming may take, at most: each walks the leaderboard, and the deepest walk
/// reads 320 counts. Measured at 12.3 million in the RV32 guest.
pub const WALK_GAS: u64 = 16_000_000;

/// How finely commitments are ordered. Two golfers who commit entries of the same length in the
/// same tick tie, and share the prize.
pub const TICK: TimeSpan = TimeSpan::from_secs(1);

// A score packs an entry's length above the tick it was committed in, so that a shorter entry
// scores lower whenever it was committed, and of two entries of one length the earlier does.
const TICK_BITS: u32 = 21;

/// The most ticks a hole's play can last: about 24 days.
pub const MAX_TICKS: u64 = 1 << TICK_BITS;

const _: () =
    assert!((((MAX_PROGRAM as u64 - 1) << TICK_BITS) | (MAX_TICKS - 1)) <= MAX_SCORE as u64);

/// An entry: a Brainfuck program. See [`crate::bf`] for the rules it runs under.
pub type Program = heapless::Vec<u8, MAX_PROGRAM>;

/// What a hole asks its entries to print.
pub type Target = heapless::Vec<u8, MAX_TARGET>;

/// Tags a commitment as one to an entry in a hole of this contract, so it is no use anywhere else.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/golf/commitment";

/// What a golfer commits to in play: the SHA-256 of [`COMMITMENT_DOMAIN`], then the hole's address,
/// the golfer's address and the salt, 32 bytes each, then the program.
///
/// The commitment names the golfer, so nobody else can reveal it, and the hole, so it cannot be
/// replayed in another. The salt keeps a short program from being guessed from its commitment.
pub fn commitment(
    hole: &ContractAddress,
    golfer: &ContractAddress,
    salt: &SHA256Hash,
    program: &[u8],
) -> SHA256Hash {
    // `update` takes a reference to a sized value, so the two slices go in as `&&[u8]`.
    let mut hasher = Hasher::new();
    hasher.update(&COMMITMENT_DOMAIN);
    hasher.update(hole);
    hasher.update(golfer);
    hasher.update(&**salt);
    hasher.update(&program);
    hasher.finish()
}

/// What a hole pays.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Prize {
    pub token: Address<ERC20Client>,
    pub amount: i128,
}

/// How a hole runs. Fixed when it opens.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// What an entry must print.
    pub target: Target,

    /// The most steps an entry may take, at most [`MAX_STEPS`].
    pub max_steps: u32,

    /// A block whose timepoint is at or after this takes no more commitments, and is the first
    /// that takes reveals.
    pub play_end: TimePoint,

    /// A block whose timepoint is at or after this takes no more reveals, and is the first in
    /// which the hole can settle.
    pub reveal_end: TimePoint,

    /// Escrowed from the sponsor when the hole opens, and shared by the winners.
    pub prize: Prize,

    /// Native tokens a golfer pays with their first commitment, and does not get back. It pays
    /// for what they leave in the hole's storage; see [`green_fee_needed`]. What it does not
    /// spend goes to the sponsor when the hole settles.
    pub green_fee: i128,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Hole {
    /// Who opened the hole and put up its prize. They have no power over it once it is open.
    pub sponsor: ContractAddress,

    /// When it opened: tick 0.
    pub start: TimePoint,

    pub terms: Terms,
}

/// A golfer's commitment: the hash of their entry, and the tick they made it in.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Commitment {
    pub hash: SHA256Hash,
    pub tick: u32,
}

/// A revealed entry's score card. It stays in storage as the hole's public record.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    /// Bytes in the program.
    pub length: u32,
    /// The tick of the commitment it was revealed from.
    pub tick: u32,
    /// Steps it took to print the target.
    pub steps: u32,
}

impl Card {
    /// Where the card ranks on the leaderboard: lower is better.
    pub fn score(&self) -> u32 {
        ((self.length - 1) << TICK_BITS) | self.tick
    }
}

/// The best entry so far, or the winning one: its length and tick, and how many golfers share it.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leader {
    pub length: u32,
    pub tick: u32,
    pub golfers: u32,
}

#[contract_exception]
pub enum GolfError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not a hole anyone could play: see `initialize`.
    InvalidTerms = 3,
    /// Play has closed: no more commitments.
    PlayClosed = 4,
    /// Reveals open when play closes.
    StillInPlay = 5,
    /// Reveals have closed.
    RevealsClosed = 6,
    /// The caller has no commitment in this hole.
    NotCommitted = 7,
    /// The caller has already revealed their entry.
    AlreadyRevealed = 8,
    /// The program and salt are not what the caller committed to.
    NotWhatWasCommitted = 9,
    /// The program is longer than [`MAX_PROGRAM`].
    TooLong = 10,
    /// The program has a byte that is not one of `+ - < > [ ] .`.
    BadInstruction = 11,
    /// The program has a bracket without its partner.
    UnmatchedBracket = 12,
    /// The program moved the pointer off an end of the tape.
    FellOffTape = 13,
    /// The program printed something other than the target.
    WrongOutput = 14,
    /// The program ended before printing the whole target.
    TooShort = 15,
    /// The program had not ended after the hole's `max_steps`.
    OutOfSteps = 16,
    /// Nothing can be settled or claimed until reveals close.
    RevealsOpen = 17,
    AlreadySettled = 18,
    /// The golfer has no score card here, or it is not the winning one.
    NotAWinner = 19,
    /// The golfer has already been paid.
    AlreadyClaimed = 20,
}

fn missed(miss: Miss) -> GolfError {
    match miss {
        Miss::TooLong => GolfError::TooLong,
        Miss::BadInstruction => GolfError::BadInstruction,
        Miss::UnmatchedBracket => GolfError::UnmatchedBracket,
        Miss::FellOffTape => GolfError::FellOffTape,
        Miss::WrongOutput => GolfError::WrongOutput,
        Miss::TooShort => GolfError::TooShort,
        Miss::OutOfSteps => GolfError::OutOfSteps,
    }
}

#[derive(Event, Clone, Debug)]
pub struct Committed {
    #[topic]
    pub golfer: ContractAddress,
    pub tick: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub golfer: ContractAddress,
    pub card: Card,
    pub program: Program,
}

#[derive(Event, Clone, Debug)]
pub struct Settled {
    /// The winning entry, if anyone revealed one.
    pub winner: Option<Leader>,
    /// What went back to the sponsor: the prize, if nobody won, or what did not divide evenly.
    pub returned: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub golfer: ContractAddress,
    pub amount: i128,
}

/// The green fee that pays for what one golfer stores: their commitment, their score card, and
/// a count at each of the leaderboard's five levels, each of which may be the first there.
///
/// `item_cost` is the network's price of the largest of these, a commitment: a data item of 36
/// bytes.
pub fn green_fee_needed(item_cost: i128) -> i128 {
    item_cost.saturating_mul(2 + i128::from(LEVELS))
}

/// One hole of code golf.
///
/// A sponsor opens the hole with a target, an output of up to [`MAX_TARGET`] bytes, and a prize.
/// In play, golfers commit to Brainfuck programs that print it, by hash. Once play closes, each
/// reveals their program, and the contract runs it: if it prints the target within the hole's
/// step budget, its length and the tick of its commitment go on the leaderboard. When reveals
/// close, the shortest entry wins, the earliest commitment breaking a tie in length. Golfers who
/// tie in both share the prize.
///
/// Committing and revealing write only the golfer's own entries and counts that merge, so any
/// number of golfers commit and reveal in one block without conflict. Once reveals close, the
/// leaderboard no longer changes, and it is the outcome: settling and claiming read the winner
/// from it, in a bounded walk.
#[thruput_sdk::storage]
pub struct Golf {
    hole: Value<Hole>,

    // Each golfer's latest commitment. A winner's is deleted when they are paid.
    commitments: Map<ContractAddress, Value<Commitment>>,

    // Each golfer's score card, from their reveal on.
    cards: Map<ContractAddress, Value<Card>>,

    // Every revealed card's score.
    board: Node<Leaderboard>,

    // Set when the hole opens, and deleted, exclusively, when it settles. Settling writes nothing
    // else here, so it needs no storage deposit, and can give the sponsor every native token the
    // hole holds.
    open: Value<bool>,
}

impl Golf {
    fn load(&self) -> Hole {
        self.hole
            .try_get()
            .none_if_missing()
            .or_throw(GolfError::NotInitialized)
    }

    fn valid(terms: &Terms, now: TimePoint) -> bool {
        let latest_play_end = now.saturating_add(TICK * MAX_TICKS);
        let here = get_current_address();
        now < terms.play_end
            && terms.play_end <= latest_play_end
            && terms.play_end < terms.reveal_end
            && !terms.target.is_empty()
            && (1..=MAX_STEPS).contains(&terms.max_steps)
            && terms.prize.amount > 0
            && terms.prize.token != ContractAddress::default()
            && terms.prize.token != here
            && terms.prize.token != ADDRESS_NATIVE_TOKEN
            && terms.green_fee >= 0
    }

    // A share of the prize for each golfer tied for the win.
    fn share(prize: &Prize, winner: &Leader) -> i128 {
        prize.amount / i128::from(winner.golfers)
    }

    fn leader(&self) -> Option<Leader> {
        let (score, golfers) = self.board.lowest()?;
        Some(Leader {
            length: (score >> TICK_BITS) + 1,
            tick: score & (MAX_TICKS as u32 - 1),
            golfers,
        })
    }
}

#[contract(
    throws(GolfError, thruput_erc20_if::ERC20Error),
    emits(Committed, Revealed, Settled, Claimed)
)]
impl Golf {
    /// Open the hole: the caller is its sponsor, and pays its prize, on an allowance of the prize
    /// token they grant this contract. Call it in the transaction that deploys the contract.
    ///
    /// Play must close in the future, but within [`MAX_TICKS`] ticks, and reveals after play. The
    /// target is not empty, the step budget is 1 to [`MAX_STEPS`], the prize is of some token
    /// other than this contract and the native token, the native token being what pays for the
    /// hole's storage, and the green fee is not negative.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// own two items before deploying it: the hole's terms, about 150 bytes, and a marker.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.hole.try_get().none_if_missing().is_none(),
            GolfError::AlreadyInitialized,
        );
        let now = get_block_timepoint();
        ensure(Self::valid(&terms, now), GolfError::InvalidTerms);

        let sponsor = get_caller();
        let prize = terms.prize;
        self.hole.set_exclusive(&Hole {
            sponsor,
            start: now,
            terms,
        });
        self.open.set(&true);

        prize
            .token
            .client()
            .transfer_from(&sponsor, &get_current_address(), prize.amount);
    }

    /// Commit to an entry, by its [`commitment`]. A golfer's first commitment pays the green fee,
    /// in native tokens on an allowance they grant this contract. A later one replaces it, at no
    /// fee, and dates from its own tick.
    ///
    /// Two first commitments from one golfer in one block cannot both commit.
    pub fn commit(&mut self, hash: SHA256Hash) {
        let Hole { start, terms, .. } = self.load();
        let now = get_block_timepoint();
        ensure(now < terms.play_end, GolfError::PlayClosed);

        // Play lasts at most `MAX_TICKS`, so this fits.
        let tick = period_at(start, TICK, now).map_or(0, |period| period.index as u32);
        let golfer = get_caller();
        let commitment = Commitment { hash, tick };
        let mut entry = self.commitments.at_mut(&golfer);
        if entry.try_get().none_if_missing().is_some() {
            entry.set(&commitment);
        } else {
            // Exclusive, so that a second first commitment in this block, which also found none,
            // conflicts with this one instead of paying the fee twice for one key.
            entry.set_exclusive(&commitment);
            if terms.green_fee > 0 {
                ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                    &golfer,
                    &get_current_address(),
                    terms.green_fee,
                );
            }
        }

        log_event(&Committed { golfer, tick });
    }

    /// Reveal the caller's entry: the program and salt they committed to. If the program prints
    /// the target within the hole's step budget, its card goes on the leaderboard. If it does
    /// not, the reveal is refused with the reason.
    ///
    /// The run is paid for by the reveal's own gas, so a long one costs only its golfer.
    pub fn reveal(&mut self, program: Program, salt: SHA256Hash) -> Card {
        let Hole { terms, .. } = self.load();
        let now = get_block_timepoint();
        ensure(now >= terms.play_end, GolfError::StillInPlay);
        ensure(now < terms.reveal_end, GolfError::RevealsClosed);

        let golfer = get_caller();
        let Commitment { hash, tick } = self
            .commitments
            .at(&golfer)
            .try_get()
            .none_if_missing()
            .or_throw(GolfError::NotCommitted);
        ensure(
            commitment(&get_current_address(), &golfer, &salt, &program) == hash,
            GolfError::NotWhatWasCommitted,
        );
        let mut entry = self.cards.at_mut(&golfer);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            GolfError::AlreadyRevealed,
        );

        let steps = bf::run(&program, &terms.target, terms.max_steps)
            .unwrap_or_else(|miss| throw(missed(miss)));
        let card = Card {
            length: program.len() as u32,
            tick,
            steps,
        };
        // Exclusive, so that a second reveal in this block, which also found no card, conflicts
        // with this one instead of posting the score twice.
        entry.set_exclusive(&card);
        self.board.post(card.score());

        log_event(&Revealed {
            golfer,
            card,
            program,
        });
        card
    }

    /// Settle the hole, once reveals have closed. Anyone may call it, once.
    ///
    /// The winners are paid by their claims. Settling pays the sponsor the rest: what does not
    /// divide evenly among the winners, or the whole prize if nobody revealed an entry, and every
    /// native token the hole holds, which is what the green fees did not spend on storage.
    pub fn settle(&mut self) -> Option<Leader> {
        let Hole { sponsor, terms, .. } = self.load();
        ensure(
            get_block_timepoint() >= terms.reveal_end,
            GolfError::RevealsOpen,
        );
        // An exclusive delete, so that two settlements in one block cannot both commit and both
        // pay the sponsor. Deleting gives a deposit back rather than taking one.
        ensure(
            self.open.try_get().none_if_missing().is_some(),
            GolfError::AlreadySettled,
        );
        self.open.delete_exclusive();

        let prize = terms.prize;
        let winner = self.leader();
        let returned = match &winner {
            Some(winner) => prize.amount - Self::share(&prize, winner) * i128::from(winner.golfers),
            None => prize.amount,
        };
        if returned > 0 {
            prize.token.client().transfer(&sponsor, returned);
        }
        // Nothing the hole does from here on needs a deposit: claims only delete.
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let left = native.get_balance_of(&get_current_address());
        if left > 0 {
            native.transfer(&sponsor, left);
        }

        log_event(&Settled { winner, returned });
        winner
    }

    /// Pay `golfer` their share of the prize, if their card is the winning one, once reveals have
    /// closed. Anyone may claim for anyone, since the share only ever goes to the golfer.
    pub fn claim(&mut self, golfer: &ContractAddress) -> i128 {
        let Hole { terms, .. } = self.load();
        ensure(
            get_block_timepoint() >= terms.reveal_end,
            GolfError::RevealsOpen,
        );
        let card = self.cards.at(golfer).try_get().none_if_missing();
        let winner = self
            .leader()
            .filter(|winner| {
                card.is_some_and(|card| card.length == winner.length && card.tick == winner.tick)
            })
            .or_throw(GolfError::NotAWinner);

        // An exclusive delete is what makes a claim pay once: two claims for one golfer in one
        // block both find the commitment, but the second conflicts and cannot commit, and in any
        // later block it is gone. (Two plain deletes of one key do not conflict.) The card stays,
        // as the record of the win.
        let mut entry = self.commitments.at_mut(golfer);
        ensure(
            entry.try_get().none_if_missing().is_some(),
            GolfError::AlreadyClaimed,
        );
        entry.delete_exclusive();

        let share = Self::share(&terms.prize, &winner);
        if share > 0 {
            terms.prize.token.client().transfer(golfer, share);
        }
        log_event(&Claimed {
            golfer: *golfer,
            amount: share,
        });
        share
    }

    pub fn hole(&self) -> Hole {
        self.load()
    }

    /// `golfer`'s latest commitment, until they are paid.
    pub fn commitment_of(&self, golfer: &ContractAddress) -> Option<Commitment> {
        self.commitments.at(golfer).try_get().none_if_missing()
    }

    /// `golfer`'s score card, once they have revealed.
    pub fn card_of(&self, golfer: &ContractAddress) -> Option<Card> {
        self.cards.at(golfer).try_get().none_if_missing()
    }

    /// The best entry revealed so far, as of this block's start. Once reveals close, the winner.
    pub fn leader_now(&self) -> Option<Leader> {
        self.leader()
    }

    /// Whether the hole has settled.
    pub fn settled(&self) -> bool {
        self.load();
        self.open.try_get().none_if_missing().is_none()
    }
}
