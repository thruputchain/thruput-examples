//! How power flows through a grid: the shift factors of a DC power flow.
//!
//! Power does not take the route a trade names. It spreads over every route between the seller
//! and the buyer, more of it over the routes that conduct better, as Kirchhoff's laws require. In
//! the DC approximation, which grid operators schedule with, that split is linear. One watt
//! entering at bus `k` and leaving at bus 0 puts a fixed fraction of a watt on each line: the
//! line's *shift factor* for `k`, in the trade a power transfer distribution factor (PTDF). A
//! transfer from bus `s` to bus `d` is the transfer from `s` to bus 0 less the one from `d` to
//! bus 0, so it puts `shift[s][l] - shift[d][l]` of each watt on line `l` (see [`transfer`]). And
//! flows add: a line carries the sum of what every trade puts on it.
//!
//! The factors depend only on the grid's shape, so the contract works them out once, when the
//! grid is built, from the lines it is given. Nobody has to supply them, and nobody can get them
//! wrong in their own favour.
//!
//! # The computation
//!
//! A line from bus `f` to bus `t` with susceptance `b` carries `b * (θf - θt)`, where `θ` is the
//! voltage angle at each bus. The power entering each bus is what its lines carry away, so
//! `P = B θ`, where `B` is the grid's susceptance matrix: each line adds `b` to the diagonal at
//! both its ends, and takes `b` off the two entries between them. Bus 0 is the reference, with an
//! angle of zero. Without its row and column, `B` is invertible exactly when the grid is
//! connected, and one watt in at bus `k` sets the angles to column `k` of `X = B⁻¹`. So line `l`
//! carries `b * (X[f][k] - X[t][k])` of it.
//!
//! `X` comes from Gauss-Jordan elimination. The matrix is symmetric and diagonally dominant, so
//! the elimination needs no pivoting: every pivot is positive, and no multiplier is larger than
//! one. The arithmetic is in 64-bit fixed point, in `i128`, and every product and quotient goes
//! through the runtime's exact 256-bit multiply-and-divide, so nothing here uses floating point,
//! and every node computes the same factors. They are rounded to 32-bit fixed point at the end:
//! [`SHIFT_ONE`] is a factor of one.

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most buses a grid can have. Bus 0 is the reference bus.
pub const MAX_BUSES: u32 = 16;

/// The most lines a grid can have. A trade writes two values for each line it puts power on.
pub const MAX_LINES: u32 = 32;

/// The largest susceptance a line can have. Susceptances only matter relative to each other, so
/// any unit will do, as long as every line uses the same one.
pub const MAX_SUSCEPTANCE: u32 = 1 << 16;

/// Shift factors are in fixed point with this many fractional bits.
pub const SHIFT_BITS: u32 = 32;

/// A shift factor of one: every watt of the transfer crosses the line, from its `from` bus to its
/// `to` bus.
pub const SHIFT_ONE: i64 = 1 << SHIFT_BITS;

/// A line between two buses.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    /// The bus the line's direction starts at. Flow from `from` to `to` is positive.
    pub from: u32,
    pub to: u32,
    /// How well the line conducts: the inverse of its reactance. From 1 to [`MAX_SUSCEPTANCE`].
    pub susceptance: u32,
    /// The most the line may carry, either way, in watts.
    pub limit: u64,
}

/// A shift factor for each line, in the order the grid lists them.
pub type Column = VecM<i64, MAX_LINES>;

/// Why a grid has no shift factors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridError {
    /// Fewer than 2 buses or more than [`MAX_BUSES`]; no lines, or more than [`MAX_LINES`].
    Size,
    /// A line that names a bus the grid does not have, joins a bus to itself, or has a
    /// susceptance of zero or above [`MAX_SUSCEPTANCE`].
    BadLine,
    /// Some bus cannot be reached from bus 0.
    Disconnected,
    /// A value outgrew its integer. Within the bounds above, this does not happen.
    Overflow,
}

/// Check that `lines` join `buses` buses into one grid.
pub fn check_grid(buses: u32, lines: &[Line]) -> Result<(), GridError> {
    if !(2..=MAX_BUSES).contains(&buses) || lines.is_empty() || lines.len() > MAX_LINES as usize {
        return Err(GridError::Size);
    }
    for line in lines {
        if line.from >= buses
            || line.to >= buses
            || line.from == line.to
            || !(1..=MAX_SUSCEPTANCE).contains(&line.susceptance)
        {
            return Err(GridError::BadLine);
        }
    }

    // Spread out from bus 0 along the lines, a step a pass, until no pass reaches further.
    let mut reached: u32 = 1;
    loop {
        let before = reached;
        for line in lines {
            if reached & (1 << line.from) != 0 || reached & (1 << line.to) != 0 {
                reached |= (1 << line.from) | (1 << line.to);
            }
        }
        if reached == before {
            break;
        }
    }
    if reached != (1 << buses) - 1 {
        return Err(GridError::Disconnected);
    }
    Ok(())
}

/// The shift factors of every bus, a [`Column`] each, starting with bus 0, whose are all zero.
///
/// `shift_factors(buses, lines)?[k][l]` is the flow on line `l`, from its `from` bus to its `to`
/// bus, when one watt enters at bus `k` and leaves at bus 0, in units of [`SHIFT_ONE`].
pub fn shift_factors(buses: u32, lines: &[Line]) -> Result<Vec<Column>, GridError> {
    check_grid(buses, lines)?;
    let x = inverse(&reduced_susceptance(buses, lines))?;

    // The angle at `bus` when a watt enters at bus `k`: zero at the reference bus.
    let angle = |bus: u32, k: usize| match bus {
        0 => 0,
        bus => x[bus as usize - 1][k - 1],
    };

    let mut columns = vec![VecM(vec![0; lines.len()])];
    for k in 1..buses as usize {
        let mut column = Vec::with_capacity(lines.len());
        for line in lines {
            // An angle is at most a path's resistance, 15 lines of susceptance 1, so the
            // difference is below 2^69 in fixed point, and times a susceptance below 2^86.
            let flow = (angle(line.from, k) - angle(line.to, k))
                .checked_mul(i128::from(line.susceptance))
                .ok_or(GridError::Overflow)?;
            column.push(to_shift(flow));
        }
        columns.push(VecM(column));
    }
    Ok(columns)
}

/// The share of each watt sent from the bus whose column is `from` to the bus whose column is
/// `to` that crosses each line, in units of [`SHIFT_ONE`]. Each is between `-2 * SHIFT_ONE` and
/// `2 * SHIFT_ONE`.
pub fn transfer(from: &Column, to: &Column) -> Vec<i64> {
    from.iter().zip(to.iter()).map(|(f, t)| f - t).collect()
}

// 64-bit fixed point, for the elimination.
const FIXED_ONE: i128 = 1 << 64;

fn mul_fixed(a: i128, b: i128) -> Result<i128, GridError> {
    checked_mul_div_i128(a, b, FIXED_ONE).ok_or(GridError::Overflow)
}

fn div_fixed(a: i128, b: i128) -> Result<i128, GridError> {
    checked_mul_div_i128(a, FIXED_ONE, b).ok_or(GridError::Overflow)
}

// A 64-bit fixed-point factor rounded to the nearest 32-bit one, and kept within one: rounding
// can leave a factor a hair outside it, and no line carries more than the whole transfer.
fn to_shift(x: i128) -> i64 {
    let half = 1i128 << (63 - SHIFT_BITS);
    let rounded = (x + half) >> (64 - SHIFT_BITS);
    rounded.clamp(-i128::from(SHIFT_ONE), i128::from(SHIFT_ONE)) as i64
}

// The susceptance matrix without bus 0's row and column, in fixed point. An entry is at most a
// bus's lines' susceptances added up, below 2^21, so below 2^85 in fixed point.
fn reduced_susceptance(buses: u32, lines: &[Line]) -> Vec<Vec<i128>> {
    let n = buses as usize - 1;
    let mut b = vec![vec![0i128; n]; n];
    for line in lines {
        let s = i128::from(line.susceptance) * FIXED_ONE;
        let (f, t) = (line.from as usize, line.to as usize);
        if f > 0 {
            b[f - 1][f - 1] += s;
        }
        if t > 0 {
            b[t - 1][t - 1] += s;
        }
        if f > 0 && t > 0 {
            b[f - 1][t - 1] -= s;
            b[t - 1][f - 1] -= s;
        }
    }
    b
}

// The inverse of `a`, by Gauss-Jordan elimination without pivoting, which `a` being symmetric and
// diagonally dominant allows. `a` is reduced to a diagonal while the same row operations turn the
// identity into `diag(a) * a⁻¹`.
fn inverse(a: &[Vec<i128>]) -> Result<Vec<Vec<i128>>, GridError> {
    let n = a.len();
    let mut a = a.to_vec();
    let mut x = vec![vec![0i128; n]; n];
    for (i, row) in x.iter_mut().enumerate() {
        row[i] = FIXED_ONE;
    }

    for k in 0..n {
        let pivot = a[k][k];
        if pivot <= 0 {
            // A connected grid's pivots are all positive.
            return Err(GridError::Disconnected);
        }
        // Subtract a multiple of row `k` from every other row, to clear column `k` there.
        let (a_k, x_k) = (a[k].clone(), x[k].clone());
        for (i, (row, inverse_row)) in a.iter_mut().zip(x.iter_mut()).enumerate() {
            if i == k || row[k] == 0 {
                continue;
            }
            // Diagonal dominance keeps this within one.
            let factor = div_fixed(row[k], pivot)?;
            // Row `k` is zero left of column `k`: those columns are already eliminated.
            for (entry, &above) in row.iter_mut().zip(&a_k).skip(k + 1) {
                if above != 0 {
                    *entry -= mul_fixed(factor, above)?;
                }
            }
            row[k] = 0;
            for (entry, &above) in inverse_row.iter_mut().zip(&x_k) {
                if above != 0 {
                    *entry -= mul_fixed(factor, above)?;
                }
            }
        }
    }

    for (i, row) in x.iter_mut().enumerate() {
        for value in row.iter_mut() {
            *value = div_fixed(*value, a[i][i])?;
        }
    }
    Ok(x)
}
