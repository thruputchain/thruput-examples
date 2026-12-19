//! The sky as a grid of cells, and the cells a flight plan holds, slot by slot.
//!
//! Pure: a client uses it off chain to check a plan, and to see what it will hold, before booking.

use alloc::vec::Vec;
use thruput_sdk::*;

/// The most cells a sky has along `x`, and along `y`.
pub const MAX_SIDE: u32 = 64;

/// The most layers a sky has, one above the other.
pub const MAX_LAYERS: u32 = 8;

/// The most restricted zones a sky has.
pub const MAX_ZONES: u32 = 8;

/// The most moves a plan makes.
pub const MAX_MOVES: u32 = 64;

/// The most spots a plan holds: one in each of the `MAX_MOVES + 1` slots it spans, and one more in
/// each slot whose move changes cell.
pub const MAX_HELD: u32 = 2 * MAX_MOVES + 1;

/// A cell of the sky: `x` east, `y` north, and `z` up, from 0.
// `Cell`, `Move` and `Plan` derive `Debug` on every target, as the `Booked` event they are in does.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Hash))]
pub struct Cell {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

/// What a flight does in one slot: hold its cell, or fly to a neighbour across one face.
///
/// There are no diagonal moves. A drone flying diagonally passes the corner that four cells share,
/// so it would come as close to drones in the other two as to one in its own.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Hold = 0,
    East = 1,
    West = 2,
    North = 3,
    South = 4,
    Up = 5,
    Down = 6,
}

impl Move {
    /// The cell a move from `cell` reaches, or `None` below 0 on some axis. [`Sky::inside`]
    /// checks the other edges.
    pub fn from(self, cell: Cell) -> Option<Cell> {
        let Cell { x, y, z } = cell;
        Some(match self {
            Move::Hold => cell,
            Move::East => Cell { x: x + 1, y, z },
            Move::West => Cell {
                x: x.checked_sub(1)?,
                y,
                z,
            },
            Move::North => Cell { x, y: y + 1, z },
            Move::South => Cell {
                x,
                y: y.checked_sub(1)?,
                z,
            },
            Move::Up => Cell { x, y, z: z + 1 },
            Move::Down => Cell {
                x,
                y,
                z: z.checked_sub(1)?,
            },
        })
    }

    /// The move's code in [`crate::flight_id`].
    pub fn code(self) -> u8 {
        self as u8
    }
}

/// A box of cells nobody may fly in: a stadium, an airport's approach, a hospital's helipad.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Zone {
    /// The corner with the smallest coordinates.
    pub low: Cell,
    /// The corner with the largest, inclusive.
    pub high: Cell,
}

impl Zone {
    pub fn contains(&self, cell: Cell) -> bool {
        (self.low.x..=self.high.x).contains(&cell.x)
            && (self.low.y..=self.high.y).contains(&cell.y)
            && (self.low.z..=self.high.z).contains(&cell.z)
    }
}

/// The shape of the sky: `width` cells east, `depth` north, and `layers` up, less its zones.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Sky {
    pub width: u32,
    pub depth: u32,
    pub layers: u32,
    pub zones: VecM<Zone, MAX_ZONES>,
}

/// A flight plan: where a flight starts, the slot it starts in, and a move for each slot after.
///
/// The flight is at `start` when slot `depart` begins, and at the cell its `k`th move reaches when
/// slot `depart + k + 1` begins. It arrives at its last cell when slot [`Plan::arrival`] begins,
/// and stays there for that slot: it lands, or leaves the sky.
#[contract_type]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    pub start: Cell,
    pub depart: u64,
    pub moves: VecM<Move, MAX_MOVES>,
}

impl Plan {
    /// The last slot the flight is in the sky.
    pub fn arrival(&self) -> u64 {
        self.depart.saturating_add(self.moves.len() as u64)
    }
}

/// A cell, for a slot.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug, Hash))]
pub struct Spot {
    pub cell: Cell,
    pub slot: u64,
}

/// Why a plan cannot be flown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// It leaves the sky.
    OffTheMap,
    /// It enters a zone.
    Restricted,
}

impl Sky {
    /// Whether the sky is one a contract can keep: 1 to [`MAX_SIDE`] cells each way, 1 to
    /// [`MAX_LAYERS`] layers, and zones whose corners are in order and inside it.
    pub fn check(&self) -> bool {
        (1..=MAX_SIDE).contains(&self.width)
            && (1..=MAX_SIDE).contains(&self.depth)
            && (1..=MAX_LAYERS).contains(&self.layers)
            && self.zones.iter().all(|zone| {
                self.inside(zone.high)
                    && zone.low.x <= zone.high.x
                    && zone.low.y <= zone.high.y
                    && zone.low.z <= zone.high.z
            })
    }

    /// How many cells the sky has.
    pub fn cells(&self) -> u32 {
        self.width * self.depth * self.layers
    }

    pub fn inside(&self, cell: Cell) -> bool {
        cell.x < self.width && cell.y < self.depth && cell.z < self.layers
    }

    pub fn restricted(&self, cell: Cell) -> bool {
        self.zones.iter().any(|zone| zone.contains(cell))
    }

    /// The cell's number, below [`Sky::cells`]. The cell must be inside.
    pub fn index(&self, cell: Cell) -> u32 {
        cell.x + self.width * (cell.y + self.depth * cell.z)
    }

    fn open(&self, cell: Cell) -> Result<Cell, Fault> {
        if !self.inside(cell) {
            Err(Fault::OffTheMap)
        } else if self.restricted(cell) {
            Err(Fault::Restricted)
        } else {
            Ok(cell)
        }
    }

    /// The spots a flight on `plan` holds: in each slot, the cell it is in when the slot begins,
    /// and, if it moves, the cell it reaches when the slot ends. In its last slot, its last cell.
    ///
    /// No spot is held twice, and each slot from `depart` to the arrival has one or two.
    ///
    /// While two flights hold no spot in common, they are at least a cell apart, as long as each
    /// flies the straight line between the centres of the cells it holds. In a slot, a flight is
    /// on the segment between the centres of its cells there. Take a point on each of two such
    /// segments, less than a cell apart on every axis. Each point is at a centre's coordinate on
    /// every axis but the one its segment runs along. Taking the second point's coordinate along
    /// the first segment's axis, and the first's along the second's, gives a centre on both
    /// segments: a cell both flights hold. Two segments along one line, whose cells differ, have a
    /// cell between them. See `tests/sky.rs`.
    pub fn held(&self, plan: &Plan) -> Result<Vec<Spot>, Fault> {
        let mut spots = Vec::with_capacity(2 * plan.moves.len() + 1);
        let mut hold = |cell: Cell, slot: u64| spots.push(Spot { cell, slot });
        let mut at = self.open(plan.start)?;
        for (k, step) in plan.moves.iter().enumerate() {
            let slot = plan.depart.saturating_add(k as u64);
            hold(at, slot);
            let next = self.open(step.from(at).ok_or(Fault::OffTheMap)?)?;
            if next != at {
                hold(next, slot);
            }
            at = next;
        }
        hold(at, plan.arrival());
        Ok(spots)
    }
}
