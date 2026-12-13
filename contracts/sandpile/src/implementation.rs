use crate::grid::{self, Cells, MAX_CELLS, MAX_SIDE, NO_CELLS, THRESHOLD};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, NNInt, Value};
use thruput_sdk::*;

/// The most grains one pour can add.
pub const MAX_POUR: i128 = 1 << 32;

/// Gas to give `pour`: about twice the 0.13 million it takes in the RV32 guest. See
/// `tests/test_rv32.rs`.
pub const POUR_GAS: u64 = 250_000;

/// Gas to give `topple` for a call that names `cells` cells of this block's colour, all of them
/// unstable: about twice what it takes in the RV32 guest. A call takes 0.12 million, and each
/// cell 43 thousand more, nearly all of it reading the cell. Toppling every cell of a colour on
/// the largest pile, 512 of them, takes 22 million. See `tests/test_rv32.rs`.
pub fn topple_gas(cells: u32) -> u64 {
    300_000 + 90_000 * u64::from(cells)
}

/// The unit of [`Terms::share_ppm`]: a million parts.
pub const PPM: u32 = 1_000_000;

/// The things a pile stores: its terms, its cells, and four counters. `initialize` creates every
/// one of them, and nothing creates any more.
pub fn items(side: u32) -> u32 {
    1 + side * side + 4
}

/// The most bytes an item holds: the terms, at 56. A cell or a counter is a mergeable integer, of
/// 16 bytes.
pub const MAX_ITEM_BYTES: u32 = 64;

/// The native tokens a pile of `side` needs before it starts, to pay for its items at the
/// network's prices: send them to its address before `initialize`.
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn storage_needed(side: u32, base: u64, per_byte: u32) -> i128 {
    i128::from(items(side)) * (i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES))
}

/// How a pile runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// Cells across, and down: 1 to [`MAX_SIDE`].
    pub side: u32,

    /// The token grains are bought with, and topplers are paid in. Not the native token, which
    /// pays for the pile's storage.
    pub currency: Address<ERC20Client>,

    /// What a grain costs, in the currency: positive. All of it goes to the pot that pays
    /// topplers.
    pub price: i128,

    /// What toppling a cell pays its toppler, in millionths ([`PPM`]) of the pot. At most a
    /// million divided by the cells of one colour, so that a block in which every cell of a
    /// colour topples pays out no more than the pot held.
    pub share_ppm: u32,
}

impl Terms {
    fn is_valid(&self) -> bool {
        let currency = self.currency;
        (1..=MAX_SIDE).contains(&self.side)
            && currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && self.price > 0
            && self.price.checked_mul(MAX_POUR).is_some()
            && u64::from(self.share_ppm) * u64::from(grid::most_of_one_colour(self.side))
                <= u64::from(PPM)
    }

    fn cells(&self) -> u32 {
        self.side * self.side
    }
}

/// What a pile has done since it started.
#[contract_type]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Totals {
    /// Grains poured.
    pub poured: i128,

    /// Topplings. A cell that topples `k` times at once counts `k`.
    pub topplings: i128,

    /// Grains toppled off the edge. The pile holds `poured - fallen`.
    pub fallen: i128,
}

/// What one call to `topple` did.
#[contract_type]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Toppling {
    /// Cells toppled.
    pub cells: u32,

    /// Topplings: a cell that toppled `k` times at once counts `k`.
    pub topplings: i128,

    /// Grains that fell off the edge.
    pub fallen: i128,

    /// What the toppler was paid, from the pot.
    pub paid: i128,
}

#[contract_exception]
pub enum SandpileError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a pile can run on: see `initialize`.
    InvalidTerms = 3,
    /// A cell off the pile.
    NoSuchCell = 4,
    /// A pour of no grains, or of more than [`MAX_POUR`].
    InvalidGrains = 5,
}

#[derive(Event, Clone, Debug)]
pub struct Poured {
    #[topic]
    pub pourer: ContractAddress,
    pub cell: u32,
    pub grains: i128,
    pub paid: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Toppled {
    #[topic]
    pub toppler: ContractAddress,
    /// The colour that toppled: this block's.
    pub colour: u32,
    pub cells: u32,
    pub topplings: i128,
    pub fallen: i128,
    pub paid: i128,
}

/// The colour of the cells that may topple in this block: the parity of its height. Even blocks
/// topple the cells of colour 0, and odd blocks those of colour 1.
pub fn colour_now() -> u32 {
    get_block_height().into_inner().rem_euclid(2) as u32
}

/// A sandpile that a crowd builds and topples at once.
///
/// Anyone may pour grains onto a cell, at a price per grain. A cell that holds four grains or
/// more is unstable, and anyone may topple it: it gives one grain to each of its four neighbours,
/// and a grain given past the edge falls off. Toppling one cell can make its neighbours unstable,
/// and an avalanche runs until every cell holds three grains or fewer. Whoever topples a cell is
/// paid a share of the pot, which is what the grains were bought with.
///
/// Each cell's grains are a mergeable integer, and a toppling only adds to and takes from them.
/// The runtime admits a block's takings from an integer only up to what it held when the block
/// began; what is added to it counts from the next block. That is the rule of the pile: in each
/// block, a cell can topple at most as many times as the grains it started the block with allow.
/// So any number of pourers and topplers act in one block, and none of them can topple a cell on
/// grains it does not have.
///
/// In a block, only cells of one colour of a checkerboard may topple: those of colour 0 in even
/// blocks, and of colour 1 in odd ones. A toppling cell's neighbours are the other colour, so no
/// cell gains grains in a block from a toppling it could then spend in the same block. Without
/// that, two transactions that each topple two neighbouring cells could each pay for one cell's
/// toppling with the other's grains, and between them topple both cells further than any order
/// of topplings could. See the README.
///
/// The pile ends the same whatever order anything lands in. This is the abelian property of the
/// sandpile (Dhar, 1990): every legal order of topplings, starting from the same grains, ends in
/// the same pile, after the same number of topplings of each cell.
#[thruput_sdk::storage]
pub struct Sandpile {
    terms: Value<Terms>,

    // Each cell's grains. A pour adds to its cell, and a toppling takes from its cell and adds to
    // the cell's neighbours: every write is an addition, and additions merge.
    cells: Map<u32, NNInt>,

    // What topplers are paid from: everything pours paid, less what topplings took.
    pot: NNInt,

    poured: NNInt,
    topplings: NNInt,
    fallen: NNInt,
}

impl Sandpile {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(SandpileError::NotInitialized)
    }

    fn grains(&self, cell: u32) -> i128 {
        self.cells.at(&cell).get()
    }
}

#[contract(
    throws(SandpileError, thruput_erc20_if::ERC20Error),
    emits(Poured, Toppled)
)]
impl Sandpile {
    /// Start an empty pile. Call it in the transaction that deploys the contract.
    ///
    /// The terms give a side from 1 to [`MAX_SIDE`], a currency other than this contract and the
    /// native token, a positive price that a pour of [`MAX_POUR`] grains can be paid at, and a
    /// share small enough that toppling every cell of one colour takes at most the whole pot.
    ///
    /// This creates every item the pile will ever store: see [`items`]. On a network that prices
    /// storage, send the contract's address [`storage_needed`] native tokens before this call.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            SandpileError::AlreadyInitialized,
        );
        ensure(terms.is_valid(), SandpileError::InvalidTerms);
        // Exclusive, so that of two `initialize` calls in one block, one commits.
        self.terms.set_exclusive(&terms);
        for cell in 0..terms.cells() {
            self.cells.at_mut(&cell).set(0);
        }
        for counter in [
            &mut self.pot,
            &mut self.poured,
            &mut self.topplings,
            &mut self.fallen,
        ] {
            counter.set(0);
        }
    }

    /// Pour `grains` onto `cell`, paying the price of each in the currency, on an allowance
    /// granted to this contract. Returns what was paid.
    ///
    /// A pour only adds, so any number of pours land in one block, onto one cell or many.
    pub fn pour(&mut self, cell: u32, grains: i128) -> i128 {
        let terms = self.load();
        ensure(cell < terms.cells(), SandpileError::NoSuchCell);
        ensure(
            grains > 0 && grains <= MAX_POUR,
            SandpileError::InvalidGrains,
        );
        // `initialize` checked that this fits.
        let paid = grains * terms.price;
        let pourer = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&pourer, &get_current_address(), paid);

        self.cells.at_mut(&cell).inc(grains);
        self.pot.inc(paid);
        self.poured.inc(grains);
        log_event(&Poured {
            pourer,
            cell,
            grains,
            paid,
        });
        paid
    }

    /// Topple every cell in `cells` that is this block's colour (see [`colour_now`]) and holds
    /// four grains or more, each as many times as it can at once, and skip the rest. Pays the
    /// caller [`Terms::share_ppm`] of the pot for each cell toppled. Returns what was done.
    ///
    /// A client may name every unstable cell (see `unstable`) and let the block pick the colour.
    ///
    /// Two transactions that topple one cell in one block each take all its grains. The runtime
    /// admits the first, and leaves the other out of the block with nothing written, so a cell
    /// topples once a block, and is paid for once. Topplings of different cells in one block all
    /// land, though their grains land on the same neighbours.
    pub fn topple(&mut self, cells: Cells) -> Toppling {
        let terms = self.load();
        let colour = colour_now();
        let toppler = get_caller();
        // The pot as this call finds it: as the block began, and with what this transaction poured.
        let pot = self.pot.get();

        let mut done = Toppling::default();
        for cell in grid::members(&cells) {
            ensure(cell < terms.cells(), SandpileError::NoSuchCell);
            if grid::colour(terms.side, cell) != colour {
                continue;
            }
            // No toppling in this block can have added to this cell, since its neighbours are the
            // other colour. So these are the grains it began the block with, and whatever this
            // transaction poured onto it.
            let times = self.grains(cell) / THRESHOLD;
            if times == 0 {
                continue;
            }
            // Take the grains, without checking what is left: the runtime does that, for the sum
            // of every taking from this cell in the block.
            self.cells.at_mut(&cell).inc(-THRESHOLD * times);
            for neighbour in grid::neighbours(terms.side, cell) {
                match neighbour {
                    Some(next) => self.cells.at_mut(&next).inc(times),
                    None => done.fallen += times,
                }
            }
            done.cells += 1;
            done.topplings += times;
        }
        if done.cells == 0 {
            return done;
        }

        self.topplings.inc(done.topplings);
        self.fallen.inc(done.fallen);
        // At most `share_ppm` of the pot for each of at most half the pile's cells, which
        // `initialize` checked is at most the pot. A cell topples in one transaction a block, so
        // the block's payments add up to no more than the pot held as it began.
        done.paid = mul_div_i128(
            pot,
            i128::from(terms.share_ppm) * i128::from(done.cells),
            i128::from(PPM),
        );
        if done.paid > 0 {
            self.pot.inc(-done.paid);
            terms.currency.client().transfer(&toppler, done.paid);
        }
        log_event(&Toppled {
            toppler,
            colour,
            cells: done.cells,
            topplings: done.topplings,
            fallen: done.fallen,
            paid: done.paid,
        });
        done
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// The grains on `cell`, as of this block's start.
    pub fn cell(&self, cell: u32) -> i128 {
        let terms = self.load();
        ensure(cell < terms.cells(), SandpileError::NoSuchCell);
        self.grains(cell)
    }

    /// The grains on each cell of row `y`, left to right, as of this block's start. A pile
    /// narrower than [`MAX_SIDE`] leaves the rest zero.
    pub fn row(&self, y: u32) -> [i128; MAX_SIDE as usize] {
        let terms = self.load();
        ensure(y < terms.side, SandpileError::NoSuchCell);
        let mut row = [0; MAX_SIDE as usize];
        for (x, grains) in row.iter_mut().take(terms.side as usize).enumerate() {
            *grains = self.grains(y * terms.side + x as u32);
        }
        row
    }

    /// The cells that hold four grains or more, as of this block's start: what a toppler names.
    pub fn unstable(&self) -> Cells {
        let terms = self.load();
        let mut unstable = NO_CELLS;
        for cell in 0..terms.cells() {
            if self.grains(cell) >= THRESHOLD {
                grid::insert(&mut unstable, cell);
            }
        }
        unstable
    }

    /// The colour that may topple in this block.
    pub fn colour(&self) -> u32 {
        colour_now()
    }

    /// What the pot holds for topplers, as of this block's start.
    pub fn pot(&self) -> i128 {
        self.pot.get()
    }

    pub fn totals(&self) -> Totals {
        Totals {
            poured: self.poured.get(),
            topplings: self.topplings.get(),
            fallen: self.fallen.get(),
        }
    }
}

const _: () = assert!(MAX_CELLS.is_multiple_of(8));
