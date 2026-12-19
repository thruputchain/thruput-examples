use crate::dictionary::{self, Proof};
use crate::grid::{Direction, Fault, Grid, MAX_WRITES, Placement, Plan, Square, Word, is_word};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// Gas to give `place`: about twice what the costliest placement takes in the RV32 guest, 1.52
/// million for a word of [`MAX_LEN`](crate::grid::MAX_LEN) letters that adds all but one, each
/// beside a square nobody has written, with a proof of [`MAX_PROOF`](dictionary::MAX_PROOF)
/// siblings and storage priced. Most of it is reading the squares it writes. See
/// `tests/test_rv32.rs`.
pub const PLACE_GAS: u64 = 3_000_000;

/// The most bytes an item the crossword stores can hold: a word's entry, the largest. Its player
/// takes 32, its square up to 10, and its direction 1, since an integer is stored in as few bytes
/// as it needs. A square takes 3, and a score is an integer: an item with no bytes.
pub const MAX_ITEM_BYTES: u32 = 44;

/// The most items one placement stores: every square it writes, the word's entry, and the
/// player's score.
pub const MAX_ITEMS: u32 = MAX_WRITES + 2;

/// The item fee that pays for the largest item the crossword stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How a crossword runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Terms {
    pub grid: Grid,

    /// The root of the dictionary's Merkle tree: see [`dictionary`].
    pub dictionary: SHA256Hash,

    /// Native tokens a placement pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A word on the grid: who placed it, and where.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub player: ContractAddress,
    pub x: u32,
    pub y: u32,
    pub direction: Direction,
}

/// What placing a word would score and pay, as of this block's start.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quote {
    /// Its letters, crossings included.
    pub points: u32,
    /// The items it would store.
    pub items: u32,
    /// What it would pay for them, in native tokens.
    pub fee: i128,
}

#[contract_exception]
pub enum CrosswordError {
    /// The crossword has not been started: see [`Crossword::initialize`].
    NotInitialized = 1,
    /// The crossword has been started already.
    AlreadyInitialized = 2,
    /// The terms are not ones a crossword can run on: see [`Terms`].
    InvalidTerms = 3,
    /// See [`Fault::BadWord`].
    BadWord = 4,
    /// The proof does not lead to the dictionary's root.
    NotInDictionary = 5,
    /// See [`Fault::OffTheGrid`].
    OffTheGrid = 6,
    /// The word is on the grid already: each word goes on once.
    AlreadyPlaced = 7,
    /// See [`Fault::Blocked`].
    Blocked = 8,
    /// See [`Fault::Mismatch`].
    Mismatch = 9,
    /// See [`Fault::Touches`].
    Touches = 10,
    /// See [`Fault::Overlaps`].
    Overlaps = 11,
    /// The word crosses no letter on the grid. Every word after the first must cross one.
    Unconnected = 12,
}

impl From<Fault> for CrosswordError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::BadWord => CrosswordError::BadWord,
            Fault::OffTheGrid => CrosswordError::OffTheGrid,
            Fault::Blocked => CrosswordError::Blocked,
            Fault::Mismatch => CrosswordError::Mismatch,
            Fault::Touches => CrosswordError::Touches,
            Fault::Overlaps => CrosswordError::Overlaps,
        }
    }
}

/// A word went on the grid. A client rebuilds the grid from these.
#[derive(Event, Clone, Debug)]
pub struct Placed {
    #[topic]
    pub player: ContractAddress,
    pub word: Word,
    pub x: u32,
    pub y: u32,
    pub direction: Direction,
    pub points: u32,
}

/// A crossword that a crowd fills at once.
///
/// Anyone may place a word from the dictionary, once, where it crosses a letter already on the
/// grid and keeps the grid a crossword: see [`crate::grid`] for the rules, and for why a word
/// writes blocks and cuts around itself. Words in different parts of the grid never touch the same
/// square, so they land together, in any number. Words that clash write one square differently,
/// and the runtime lets one of them land.
///
/// A word scores a point a letter for its player, crossings included. Scores are `Balance`s,
/// which a player's placements in one block add to without conflict.
#[thruput_sdk::storage]
pub struct Crossword {
    terms: Value<Terms>,
    squares: Map<u32, Value<Square>>,
    words: Map<SHA256Hash, Value<Entry>>,
    scores: Map<ContractAddress, Balance>,
}

impl Crossword {
    fn load_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(CrosswordError::NotInitialized)
    }

    fn is_valid(terms: &Terms) -> bool {
        terms.grid.check()
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(MAX_ITEMS.into()).is_some()
    }

    // Check `placement` against the dictionary and the grid as of this block's start, and return
    // its leaf and what it writes. Does not check that it crosses a letter. The cheap checks come
    // first: reading the squares is most of the cost.
    fn plan(&self, terms: &Terms, placement: &Placement, proof: &Proof) -> (SHA256Hash, Plan) {
        ensure(is_word(&placement.word), CrosswordError::BadWord);
        let leaf = dictionary::leaf(&placement.word);
        ensure(
            dictionary::root(leaf, proof) == terms.dictionary,
            CrosswordError::NotInDictionary,
        );
        ensure(
            self.words.at(&leaf).try_get().none_if_missing().is_none(),
            CrosswordError::AlreadyPlaced,
        );

        let plan = terms
            .grid
            .plan(placement, |index| {
                self.squares.at(&index).try_get().none_if_missing()
            })
            .unwrap_or_else(|fault| throw(CrosswordError::from(fault)));
        (leaf, plan)
    }

    // Write the word and its squares. Returns how many items that stored.
    fn write(
        &mut self,
        player: ContractAddress,
        leaf: SHA256Hash,
        placement: &Placement,
        plan: &Plan,
    ) -> u32 {
        // Exclusive, so that of two placements of one word in one block, one lands. A player who
        // sends one placement twice would otherwise write this entry and every square alike, and
        // identical writes merge: the word would score twice.
        self.words.at_mut(&leaf).set_exclusive(&Entry {
            player,
            x: placement.x,
            y: placement.y,
            direction: placement.direction,
        });
        let mut stored = 1;
        for write in &plan.writes {
            self.squares.at_mut(&write.index).set(&write.square);
            if write.is_new {
                stored += 1;
            }
        }
        stored
    }

    // Whether `player` has no score yet: their first placement stores one.
    fn unscored(&self, player: &ContractAddress) -> bool {
        self.scores.at(player).get() == 0
    }
}

#[contract(throws(CrosswordError, thruput_erc20_if::ERC20Error), emits(Placed))]
impl Crossword {
    /// Start the crossword with its first word, `seed`, which crosses nothing and scores nothing.
    /// Call it in the transaction that deploys the contract.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// terms and the seed first. It needs nothing more: every placement pays for what it stores,
    /// in its own transaction.
    pub fn initialize(&mut self, terms: Terms, seed: Placement, proof: Proof) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            CrosswordError::AlreadyInitialized,
        );
        ensure(Self::is_valid(&terms), CrosswordError::InvalidTerms);
        self.terms.set_exclusive(&terms);

        let player = get_caller();
        let (leaf, plan) = self.plan(&terms, &seed, &proof);
        self.write(player, leaf, &seed, &plan);
        log_event(&Placed {
            player,
            word: seed.word,
            x: seed.x,
            y: seed.y,
            direction: seed.direction,
            points: 0,
        });
    }

    /// Place a word for the caller, with the proof that it is in the dictionary. Returns the points
    /// it scored: one for each of its letters.
    ///
    /// The word must keep the grid a crossword as this block began, and cross at least one letter
    /// already on it. The runtime admits it only if no other word in the
    /// block writes one of its squares differently.
    ///
    /// The caller pays the item fee for each item it stores, in native tokens, on an allowance.
    /// Give it [`PLACE_GAS`].
    pub fn place(&mut self, placement: Placement, proof: Proof) -> u32 {
        let terms = self.load_terms();
        let (leaf, plan) = self.plan(&terms, &placement, &proof);
        ensure(plan.crossed > 0, CrosswordError::Unconnected);

        let player = get_caller();
        let mut stored = self.write(player, leaf, &placement, &plan);
        if self.unscored(&player) {
            stored += 1;
        }
        let points = placement.word.len() as u32;
        self.scores.at_mut(&player).increase(points.into());

        // `initialize` checked that this fits.
        let fee = terms.item_fee * i128::from(stored);
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &player,
                &get_current_address(),
                fee,
            );
        }
        log_event(&Placed {
            player,
            word: placement.word,
            x: placement.x,
            y: placement.y,
            direction: placement.direction,
            points,
        });
        points
    }

    /// What placing a word would score and pay, as of this block's start. Throws as `place` would.
    pub fn quote(&self, placement: Placement, proof: Proof) -> Quote {
        let terms = self.load_terms();
        let (_, plan) = self.plan(&terms, &placement, &proof);
        ensure(plan.crossed > 0, CrosswordError::Unconnected);

        let squares = plan.writes.iter().filter(|write| write.is_new).count() as u32;
        let items = squares + 1 + u32::from(self.unscored(&get_caller()));
        Quote {
            points: placement.word.len() as u32,
            items,
            fee: terms.item_fee * i128::from(items),
        }
    }

    pub fn terms(&self) -> Terms {
        self.load_terms()
    }

    /// Square `(x, y)`, as of this block's start: [`Square::EMPTY`] where nothing is stored.
    pub fn square(&self, x: u32, y: u32) -> Square {
        let grid = self.load_terms().grid;
        ensure(grid.inside(x, y), CrosswordError::OffTheGrid);
        self.squares
            .at(&grid.index(x, y))
            .try_get()
            .none_if_missing()
            .unwrap_or(Square::EMPTY)
    }

    /// Where `word` is on the grid, and who placed it.
    pub fn entry(&self, word: Word) -> Option<Entry> {
        self.words
            .at(&dictionary::leaf(&word))
            .try_get()
            .none_if_missing()
    }

    pub fn score(&self, player: ContractAddress) -> u64 {
        self.scores.at(&player).get() as u64
    }
}
