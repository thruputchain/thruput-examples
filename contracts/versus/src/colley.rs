//! Colley's method: ratings from a table of verdicts, found by solving one linear system.
//!
//! Wesley Colley's ranking ("Colley's Bias Free College Football Ranking Method", 2002) was one of
//! the computer rankings in college football's Bowl Championship Series. It starts from Laplace's
//! rule of succession: an entry that has won `w` of `g` games is rated `(1 + w) / (2 + g)`, so
//! that an entry nobody has judged is rated 1/2, not 0 or 1. Then it adjusts for whom each entry
//! met. Every game counts the opponent's rating in place of the 1/2 an average opponent would have
//! been, so a win over a strong entry counts for more than a win over a weak one. That makes the
//! ratings depend on each other: they are the solution of
//!
//! ```text
//! (2 + g_i) r_i - sum_j g_ij r_j = 1 + (w_i - l_i) / 2        for every entry i
//! ```
//!
//! where `g_ij` is the games between `i` and `j`, `g_i` all of `i`'s games, and `w_i` and `l_i`
//! its wins and losses, a tie counting half of each. The matrix is 2 on the diagonal plus a graph
//! Laplacian, so it is symmetric and positive definite with every eigenvalue at least 2. The
//! system has exactly one solution, whatever the verdicts, and needs no prior, step size or
//! stopping rule of its own. The ratings average exactly 1/2, and no rating can go further from
//! zero than half the largest `|1 + (w_i - l_i) / 2|`, however the verdicts fall.
//!
//! # Why this rating suits a contract
//!
//! The ratings are a function of the table alone: how many half-points each entry took from each
//! other. The order the verdicts came in plays no part. Online ratings like Elo are different:
//! each verdict moves two ratings from where the last left them, so the same verdicts in another
//! order give other ratings (see the test `elo_depends_on_the_order_colley_does_not`). On a chain,
//! the order is the block proposer's to choose. And a table is a sum, so verdicts can be added to
//! it concurrently: see the contract.
//!
//! # Arithmetic
//!
//! The table is kept in half-points, so a tie is whole: a win gives the winner 2, a tie gives each
//! side 1. In half-points, and times 4 to clear the fractions, the system is
//!
//! ```text
//! (8 + 2 h_i) r_i - 2 sum_j h_ij r_j = 4 + w_i - l_i
//! ```
//!
//! with `h_ij` the half-points `i` and `j` played for, `h_i` all `i` played for, and `w_i` and
//! `l_i` the half-points it won and lost. [`Table::ratings`] solves it by conjugate gradients, in
//! fixed point with 48 fractional bits, from every rating at 1/2. The matrix's entries are exact
//! integers, so applying it is exact. The only rounding is where a vector is scaled by one of the
//! method's two scalars, which treats every entry alike. So two entries whose records are mirror
//! images get the same rating to the last bit (see the test `mirror_images_tie_to_the_last_bit`).
//! Two entries whose exact ratings are equal for other reasons can come out a few bits apart:
//! [`TIE`] is how close the contest counts as equal.
//!
//! Conjugate gradients solve a system of `n` equations in at most `n` steps in exact arithmetic;
//! here, with every eigenvalue of the scaled matrix at least 8, they reach the stopping point
//! ([`TOLERANCE`]) in a dozen or so on the tables the tests try. A step costs one product with the
//! matrix: two multiply-adds for each pair of entries.
//!
//! # Bounds
//!
//! A table holds at most [`MAX_ENTRIES`] entries and [`MAX_HALF_POINTS`] half-points. So every
//! `h_i`, `w_i` and `l_i` fits a `u32`, the scaled matrix's entries are below `2^19`, and a rating
//! is below `2^15` in magnitude, `2^63` in fixed point. The first residual is below `2^66`; on the
//! most lopsided tables the tests try, the vectors the method works with stay there, and their
//! products with the matrix below `2^86`, so `i128` holds them with room to spare. Inner
//! products, which square them, are taken in [`I256`]. The two scalars are ratios of inner
//! products, in 64-bit fixed point. If either is not positive or would not fit an `i128`, the
//! method stops where it is rather than overflow.

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::{I256, mul_div_i128};

/// The most entries a table holds.
pub const MAX_ENTRIES: usize = 64;

/// The most half-points a table holds: two for each of 65,536 verdicts.
pub const MAX_HALF_POINTS: u32 = 1 << 17;

/// A rating of one, in the fixed point ratings are given in: a rating `r` is `r * 2^FRAC`.
pub const RATING_ONE: i64 = 1 << FRAC;

/// Fractional bits in a rating.
const FRAC: u32 = 48;

/// The method stops once no equation is off by more than this, in fixed point: `2^-37`. Each
/// rating is then within `2^-40` of the exact solution, since the scaled matrix's inverse has
/// norm `1/8`. A single verdict moves a rating by about `1 / (2 + g_i)`: at least `2^-17`.
pub const TOLERANCE: i128 = 1 << (FRAC - 37);

/// Ratings this close are a tie: `2^-32`, in fixed point.
///
/// Rounding can leave two entries whose exact ratings are equal a few bits apart, when their
/// records are not mirror images (see `equal_ratings_that_round_apart_still_tie` in the contest's
/// tests). The solver stops with every rating within `2^-40` of the exact one, so two equal ones
/// come out within `2^-39` of each other: well inside this. Ratings that really differ by less
/// than it are not told apart.
pub const TIE: i64 = 1 << (FRAC - 32);

/// The most steps the method takes: twice what exact arithmetic needs.
pub const MAX_STEPS: u32 = 2 * MAX_ENTRIES as u32;

/// Verdicts between entries, in half-points.
pub struct Table {
    n: usize,
    // Half-points each entry won, and lost.
    won: [u32; MAX_ENTRIES],
    lost: [u32; MAX_ENTRIES],
    // Half-points each pair `i < j` played for, both sides together, row by row. On the heap: for
    // 64 entries it is 8 KiB, a quarter of the guest's stack.
    played: Vec<u32>,
}

/// What [`Table::ratings`] found.
pub struct Ratings {
    /// Each entry's rating, in fixed point: `r * RATING_ONE`. Entries past the table's are zero.
    pub values: [i64; MAX_ENTRIES],
    /// The steps the method took.
    pub steps: u32,
}

impl Table {
    /// An empty table for `n` entries, at most [`MAX_ENTRIES`].
    pub fn new(n: usize) -> Self {
        assert!(n <= MAX_ENTRIES, "too many entries");
        Self {
            n,
            won: [0; MAX_ENTRIES],
            lost: [0; MAX_ENTRIES],
            played: vec![0; n * n.saturating_sub(1) / 2],
        }
    }

    /// Entries in the table.
    pub fn len(&self) -> usize {
        self.n
    }

    /// Whether the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Record that entry `from` took `half_points` from entry `to`. A win is 2; a tie is 1 each
    /// way, recorded as two calls. The caller keeps the total within [`MAX_HALF_POINTS`].
    pub fn add(&mut self, from: usize, to: usize, half_points: u32) {
        assert!(from != to && from < self.n && to < self.n, "no such pair");
        self.won[from] += half_points;
        self.lost[to] += half_points;
        let at = self.pair_index(from, to);
        self.played[at] += half_points;
    }

    /// Half-points entry `i` won and lost.
    pub fn record(&self, i: usize) -> (u32, u32) {
        (self.won[i], self.lost[i])
    }

    /// Verdicts in the table: half its half-points.
    pub fn verdicts(&self) -> u32 {
        self.won[..self.n].iter().sum::<u32>() / 2
    }

    // Where pair `{i, j}` is in `played`.
    fn pair_index(&self, i: usize, j: usize) -> usize {
        let (i, j) = if i < j { (i, j) } else { (j, i) };
        // The rows before `i` hold `n - 1`, `n - 2`, ..., `n - i` pairs.
        i * (2 * self.n - i - 1) / 2 + (j - i - 1)
    }

    // `out = A v`, for the scaled matrix `A = 8 I + 2 (diag(h) - H)`. Exact.
    fn apply(&self, v: &[i128; MAX_ENTRIES], out: &mut [i128; MAX_ENTRIES]) {
        let n = self.n;
        for i in 0..n {
            let h = i128::from(self.won[i]) + i128::from(self.lost[i]);
            out[i] = (8 + 2 * h) * v[i];
        }
        let mut k = 0;
        for i in 0..n {
            for j in i + 1..n {
                let h = 2 * i128::from(self.played[k]);
                k += 1;
                if h != 0 {
                    out[i] -= h * v[j];
                    out[j] -= h * v[i];
                }
            }
        }
    }

    /// The Colley ratings. See the [module docs](self).
    pub fn ratings(&self) -> Ratings {
        let n = self.n;
        let one = 1i128 << FRAC;
        let mut values = [0; MAX_ENTRIES];
        if n == 0 {
            return Ratings { values, steps: 0 };
        }

        // Start from every rating at 1/2, which is the answer when nobody has voted, and whose
        // ratings average 1/2 as the answer's always do.
        let mut x = [0i128; MAX_ENTRIES];
        x[..n].fill(one / 2);
        let mut ax = [0i128; MAX_ENTRIES];
        self.apply(&x, &mut ax);
        let mut r = [0i128; MAX_ENTRIES];
        for i in 0..n {
            let b = 4 + i128::from(self.won[i]) - i128::from(self.lost[i]);
            r[i] = b * one - ax[i];
        }
        let mut p = r;
        let mut rr = dot(&r, &r, n);
        let mut ap = [0i128; MAX_ENTRIES];

        // The method's usual names: `x` the ratings, `r` the residual `b - A x`, `p` the search
        // direction, `ap` its product `A p`, and `rr` the residual's squared length.
        let mut steps = 0;
        while steps < MAX_STEPS && r[..n].iter().any(|e| e.abs() > TOLERANCE) {
            self.apply(&p, &mut ap);
            let pap = dot(&p, &ap, n);
            let Some(alpha) = ratio(rr, pap) else { break };
            for i in 0..n {
                x[i] += scale(alpha, p[i]);
                r[i] -= scale(alpha, ap[i]);
            }
            let next = dot(&r, &r, n);
            steps += 1;
            let Some(beta) = ratio(next, rr) else { break };
            for i in 0..n {
                p[i] = r[i] + scale(beta, p[i]);
            }
            rr = next;
        }

        for i in 0..n {
            // Saturate rather than wrap. The bounds in the module docs keep a rating within `i64`.
            values[i] = x[i].clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        }
        Ratings { values, steps }
    }
}

// `sum a_i b_i`, exactly.
fn dot(a: &[i128; MAX_ENTRIES], b: &[i128; MAX_ENTRIES], n: usize) -> I256 {
    let mut sum = I256::ZERO;
    for i in 0..n {
        sum += I256::from(a[i]) * I256::from(b[i]);
    }
    sum
}

// `num / den` in 64-bit fixed point, or `None` when the denominator is not positive, the numerator
// is negative, or the result does not fit.
fn ratio(num: I256, den: I256) -> Option<i128> {
    if !den.is_positive() || num.is_negative() {
        return None;
    }
    i128::try_from((num << 64u32) / den).ok()
}

// `q * v`, for `q` in 64-bit fixed point, truncated toward zero.
fn scale(q: i128, v: i128) -> i128 {
    mul_div_i128(q, v, 1 << 64)
}
