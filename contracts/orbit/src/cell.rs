//! A push cell: one integer that sums the pushes on one satellite, along one axis, in one tick.
//!
//! Any number of transactions in a block can add to one stored integer, and the runtime merges
//! the additions. A cell is such an integer, with a label in its high bits saying which tick and
//! which satellite its sum is for:
//!
//! ```text
//!  bit 126          96 95           64 63                        0
//!     | tick mod 2^31 | satellite id  |  2^63 + the sum of pushes |
//! ```
//!
//! A push adds its amount to the low 64 bits. They start at 2^63, so a sum can go negative
//! without the integer doing so. Reaching either end of the 64 bits would take more than 2^53
//! pushes of [`MAX_PUSH`](crate::MAX_PUSH) in one tick, which no fee allows.
//!
//! The contract keeps eight cells per satellite slot and axis, a ring indexed by tick. When a push
//! finds a cell labelled for some other tick or satellite, it starts the cell over: it sets it to
//! [`empty`] for its own tick and satellite, then adds. Every push in that block finds the same old
//! label and sets the same value, and the runtime lets identical sets of one key commit together.
//! So the first block of pushes on a tick never conflicts either.

/// The low 64 bits of an empty cell: a sum of zero.
pub const OFFSET: i128 = 1 << 63;

const LOW: i128 = (1 << 64) - 1;

/// The label a cell carries for `tick` and satellite `id`, as an integer under 2^63.
pub fn label(tick: u64, id: u32) -> i128 {
    (((tick & 0x7FFF_FFFF) as i128) << 32) | id as i128
}

/// A cell for `tick` and satellite `id` that holds no pushes yet.
pub fn empty(tick: u64, id: u32) -> i128 {
    (label(tick, id) << 64) | OFFSET
}

/// The label of a stored cell.
pub fn label_of(cell: i128) -> i128 {
    cell >> 64
}

/// The sum of the pushes in a stored cell, in push units.
pub fn sum(cell: i128) -> i64 {
    // The low bits are within 2^63 of OFFSET; see the module docs.
    ((cell & LOW) - OFFSET) as i64
}

/// The sum in `cell` if it is labelled for `tick` and `id`, and zero otherwise: a cell labelled
/// for anything else holds pushes for a tick already integrated, or for a satellite already lost.
pub fn sum_for(cell: i128, tick: u64, id: u32) -> i64 {
    if label_of(cell) == label(tick, id) {
        sum(cell)
    } else {
        0
    }
}
