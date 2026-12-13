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

/// Gas to give `topple` for a call that names `cells` cells, all of them with four grains or more
/// rested: about twice what it takes in the RV32 guest. A call takes 0.12 million, and each cell
/// 44 thousand more, nearly all of it reading the cell's rested slot. Toppling every cell of the
/// largest pile, 1,024 of them, takes 45 million. See `tests/test_rv32.rs`.
pub fn topple_gas(cells: u32) -> u64 {
    300_000 + 90_000 * u64::from(cells)
}

/// The unit of [`Terms::share_ppm`]: a million parts.
pub const PPM: u32 = 1_000_000;

/// The things a pile stores: its terms, two slots for each cell, and four counters. `initialize`
/// creates every one of them, and nothing creates any more.
pub fn items(side: u32) -> u32 {
    1 + 2 * side * side + 4
}

/// The most bytes an item holds: the terms, at 56. A slot or a counter is a mergeable integer, of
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
    /// million divided by the pile's cells, so that a block in which every cell topples pays out
    /// no more than the pot held.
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
            && u64::from(self.share_ppm) * u64::from(self.cells()) <= u64::from(PPM)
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
    /// Cells toppled: each once, however many times at once.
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
    pub cells: u32,
    pub topplings: i128,
    pub fallen: i128,
    pub paid: i128,
}

/// Which of each cell's two slots this block adds grains to: the parity of its height. Topplings
/// in this block spend the other slot, which this block adds nothing to.
pub fn fresh_slot() -> u32 {
    get_block_height().into_inner().rem_euclid(2) as u32
}

// Where slot `slot` of `cell` is kept.
fn slot(cell: u32, slot: u32) -> u32 {
    2 * cell + slot
}

/// A sandpile that a crowd builds and topples at once.
///
/// Anyone may pour grains onto a cell, at a price per grain. A cell that holds four grains or
/// more is unstable, and anyone may topple it: it gives one grain to each of its four neighbours,
/// and a grain given past the edge falls off. Toppling one cell can make its neighbours unstable,
/// and an avalanche runs until every cell holds three grains or fewer. Whoever topples a cell is
/// paid a share of the pot, which is what the grains were bought with.
///
/// Each cell's grains are kept in two mergeable integers, its slots, and pours and topplings only
/// add to and take from them. The runtime admits a block's takings from an integer only up to
/// what it held when the block began; what is added to it counts from the next block.
///
/// Grains rest for the rest of the block they land in. Everything a block adds to a cell, poured
/// or given by a toppling neighbour, goes into the cell's fresh slot for that block (see
/// [`fresh_slot`]), and a toppling spends only the other slot, which nothing adds to in that
/// block. So a toppling spends only grains its cell held when the block began, and the runtime
/// admits no more topplings of the cell than those grains allow, however many transactions, calls
/// and pours the block holds. That is the rule of the pile. Without the rest, a transaction could
/// pour onto a cell and topple it again, or topple two neighbours on each other's grains, further
/// than any order of topplings could. See the README.
///
/// The pile ends the same whatever order anything lands in. This is the abelian property of the
/// sandpile (Dhar, 1990): every legal order of topplings, starting from the same grains, ends in
/// the same pile, after the same number of topplings of each cell.
#[thruput_sdk::storage]
pub struct Sandpile {
    terms: Value<Terms>,

    // Each cell's grains, in two slots: cell `c`'s are at `2c` and `2c + 1`. A pour adds to its
    // cell, and a toppling takes from its cell and adds to the cell's neighbours: every write is
    // an addition, and additions merge.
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

    // The grains on `cell`, in both slots.
    fn grains(&self, cell: u32) -> i128 {
        self.cells.at(&slot(cell, 0)).get() + self.cells.at(&slot(cell, 1)).get()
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
    /// share small enough that toppling every cell takes at most the whole pot.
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
        for index in 0..2 * terms.cells() {
            self.cells.at_mut(&index).set(0);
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
    /// A pour only adds, so any number of pours land in one block, onto one cell or many. The
    /// grains rest for the rest of the block, and can topple from the next.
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

        self.cells.at_mut(&slot(cell, fresh_slot())).inc(grains);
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

    /// Topple every cell in `cells`, each as many times at once as the grains it has rested
    /// allow, and pay the caller [`Terms::share_ppm`] of the pot for each cell toppled. Returns
    /// what was done.
    ///
    /// A cell's rested grains are those in the slot this block adds nothing to. A toppling takes
    /// all of them: four for each time it topples, which go to the neighbours' fresh slots, and
    /// what is left over, which joins the cell's own fresh slot. So a cell named here also
    /// gathers its grains into one slot, and one that has fewer than four rested, though more
    /// in all, can topple in the next block. A cell with no rested grains is skipped.
    ///
    /// Two transactions that topple one cell in one block each take all its rested grains. The
    /// runtime admits the first, and leaves the other out of the block with nothing written, so a
    /// cell topples once a block, and is paid for once. Topplings of different cells in one
    /// block all land, though their grains land on the same neighbours.
    pub fn topple(&mut self, cells: Cells) -> Toppling {
        let terms = self.load();
        let fresh = fresh_slot();
        let rested = 1 - fresh;
        let toppler = get_caller();
        // The pot as this call finds it: as the block began, with what this transaction poured,
        // less what it was paid.
        let pot = self.pot.get();

        let mut done = Toppling::default();
        for cell in grid::members(&cells) {
            ensure(cell < terms.cells(), SandpileError::NoSuchCell);
            // Nothing adds to this slot in this block, so these are grains the cell held when the
            // block began, less what this transaction has already taken.
            let held = self.cells.at(&slot(cell, rested)).get();
            if held == 0 {
                continue;
            }
            let times = held / THRESHOLD;
            // Take them all, without checking what is there: the runtime does that, for the sum of
            // every taking from this slot in the block.
            self.cells.at_mut(&slot(cell, rested)).inc(-held);
            let left = held - THRESHOLD * times;
            if left > 0 {
                self.cells.at_mut(&slot(cell, fresh)).inc(left);
            }
            if times == 0 {
                continue;
            }
            for neighbour in grid::neighbours(terms.side, cell) {
                match neighbour {
                    Some(next) => self.cells.at_mut(&slot(next, fresh)).inc(times),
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
        // At most `share_ppm` of the pot for each cell, which `initialize` checked adds up to at
        // most the pot over every cell of the pile. A cell topples once a block, so the block's
        // payments add up to no more than the pot held as it began. (What this transaction poured
        // raises its payment by less than it put in.)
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

    /// The cells that hold four grains or more, in both slots, as of this block's start: what a
    /// toppler names.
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

    /// The slot this block adds grains to. Topplings in it spend the other.
    pub fn fresh(&self) -> u32 {
        fresh_slot()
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
