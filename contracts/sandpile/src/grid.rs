//! The pile's grid, the same off the chain as on it: which cells neighbour which, the colour of
//! each cell, sets of cells, and a reference that stabilizes a pile one cell at a time.
//!
//! A pile is `side × side` cells, numbered along rows from the top left: cell `y * side + x`.
//! Every cell has four neighbours. A neighbour past the edge is the sink: grains toppled that way
//! fall off the pile.

/// The grains a cell must hold to topple. A toppling takes four and gives one to each neighbour.
pub const THRESHOLD: i128 = 4;

/// The widest a pile can be.
pub const MAX_SIDE: u32 = 32;

/// The most cells a pile can have: 1,024.
pub const MAX_CELLS: u32 = MAX_SIDE * MAX_SIDE;

const SET_BYTES: usize = (MAX_CELLS / 8) as usize;

/// A set of cells, a bit each: cell `i` is bit `i % 8` of byte `i / 8`. It has room for the
/// largest pile; a smaller pile leaves the bits past its last cell clear.
pub type Cells = [u8; SET_BYTES];

/// The empty set of cells.
pub const NO_CELLS: Cells = [0; SET_BYTES];

pub fn contains(cells: &Cells, cell: u32) -> bool {
    cell < MAX_CELLS && cells[(cell / 8) as usize] & (1 << (cell % 8)) != 0
}

pub fn insert(cells: &mut Cells, cell: u32) {
    cells[(cell / 8) as usize] |= 1 << (cell % 8);
}

/// The cells in `cells`, in order.
pub fn members(cells: &Cells) -> impl Iterator<Item = u32> + '_ {
    cells
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte != 0)
        .flat_map(|(at, byte)| {
            (0..8)
                .filter(move |bit| byte & (1 << bit) != 0)
                .map(move |bit| at as u32 * 8 + bit)
        })
}

/// The colour of `cell` on a checkerboard: 0 or 1. A cell's neighbours are all the other colour.
pub fn colour(side: u32, cell: u32) -> u32 {
    (cell / side + cell % side) % 2
}

/// The most cells one colour has on a pile: half of them, rounded up.
pub fn most_of_one_colour(side: u32) -> u32 {
    (side * side).div_ceil(2)
}

/// The cells next to `cell`: left, right, up and down. `None` is an edge, where a toppling's grain
/// falls off the pile.
pub fn neighbours(side: u32, cell: u32) -> [Option<u32>; 4] {
    let (x, y) = (cell % side, cell / side);
    [
        (x > 0).then(|| cell - 1),
        (x + 1 < side).then(|| cell + 1),
        (y > 0).then(|| cell - side),
        (y + 1 < side).then(|| cell + side),
    ]
}

/// What toppling took: how many topplings, and how many grains fell off the edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub topplings: i128,
    pub fallen: i128,
}

/// Topple `cell` of `pile` as many times as it can, all at once: take four grains for each
/// toppling, and give each neighbour one. Returns the topplings, and the grains that fell off.
pub fn topple(side: u32, pile: &mut [i128], cell: u32) -> Work {
    let times = pile[cell as usize] / THRESHOLD;
    if times == 0 {
        return Work::default();
    }
    pile[cell as usize] -= THRESHOLD * times;
    let mut fallen = 0;
    for neighbour in neighbours(side, cell) {
        match neighbour {
            Some(next) => pile[next as usize] += times,
            None => fallen += times,
        }
    }
    Work {
        topplings: times,
        fallen,
    }
}

/// Topple `pile` until no cell holds [`THRESHOLD`] grains, one cell at a time: the reference the
/// tests hold the contract to, and what a client runs to see where a pile is headed.
///
/// It sweeps the cells in order, toppling each as many times as it can, until a sweep topples
/// nothing. By the abelian property of the sandpile, every other legal order of topplings ends in
/// the same pile, after the same number of topplings of each cell.
pub fn stabilize(side: u32, pile: &mut [i128]) -> Work {
    let mut work = Work::default();
    loop {
        let mut swept = Work::default();
        for cell in 0..side * side {
            let done = topple(side, pile, cell);
            swept.topplings += done.topplings;
            swept.fallen += done.fallen;
        }
        if swept.topplings == 0 {
            return work;
        }
        work.topplings += swept.topplings;
        work.fallen += swept.fallen;
    }
}
