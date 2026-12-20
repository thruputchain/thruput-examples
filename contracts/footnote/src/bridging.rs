//! Bridging: which notes people who usually disagree both find helpful, from a table of ratings.
//!
//! This is the model behind Community Notes, from "Birdwatch: Crowd Wisdom and Bridging
//! Algorithms can Inform Understanding and Reduce the Spread of Misinformation" (Wojcik et al.,
//! 2022). Each rating, `r` = 0 for "not helpful", 1/2 for "somewhat" and 1 for "helpful", is
//! explained as
//!
//! ```text
//! r_un ≈ mean + i_u + i_n + f_u f_n
//! ```
//!
//! for rater `u` and note `n`. The factors `f_u` and `f_n` place raters and notes on one axis:
//! whatever most divides the raters, found from the ratings and never named. A note that one side
//! rates helpful and the other does not is explained by its factor. What is left over, the note's
//! intercept `i_n`, is how helpful raters find it whichever side they are on. A note is helpful
//! when its intercept is high and its factor small.
//!
//! The model is fitted, as Community Notes' open-source scorer fits it, by minimizing
//!
//! ```text
//! avg (r_un - mean - i_u - i_n - f_u f_n)^2
//!     + INTERCEPT_PENALTY (mean^2 + avg_u i_u^2 + avg_n i_n^2)
//!     + FACTOR_PENALTY (avg_u f_u^2 + avg_n f_n^2)
//! ```
//!
//! where the first average is over the ratings there are, and the others over the raters and the
//! notes that have them. Intercepts cost five times what factors do, so a note that only one side
//! likes is cheaper to explain with a factor than an intercept, however many of that side rate
//! it. That is what stops a majority, or a brigade, from making its own notes helpful. Penalizing
//! averages, not sums, keeps the raters' factors on the same scale as the notes', however many
//! more raters there are. On sums, raters' factors would shrink as raters were added, until
//! explaining one side's support with a factor cost more than with an intercept.
//!
//! The mean and the two kinds of intercept are charged alike, so they share the ratings' overall
//! level between them. A note's intercept is how much more helpful raters find it than they find
//! notes in general, and a rater's helpful rating counts for more from a rater who rarely gives
//! one. The thresholds in [`status`] are Community Notes', set for a crowd that finds most notes
//! not helpful: on a board where every note is excellent, fewer stand out.
//!
//! # Fitting
//!
//! With the notes' parameters held still, each rater's intercept and factor are a ridge
//! regression on the notes they rated: two equations in two unknowns. With the raters' held, so
//! are each note's. Alternating the two, and then the mean, is alternating least squares. Every
//! step lowers the loss.
//!
//! Alone, alternating least squares is slow here, because the model has directions that change
//! no prediction. Adding `c` to every rater's factor and taking `c f_n` from every note's
//! intercept is one; moving `e` from every rater's intercept to the mean is another; scaling the
//! rater factors up and the note factors down is a third. Along them only the penalty changes,
//! and alternating steps creep along them, taking dozens of sweeps more. So each sweep ends by
//! moving to the cheapest point along each of them, in closed form: see `Fit::settle`. Then a
//! dozen or so sweeps reach the optimum on the ratings the tests try, and the fit takes
//! [`SWEEPS`], to spare.
//!
//! The loss is not convex: a product of two unknowns never is. When there are few ratings for
//! each rater, it can have more than one minimum, and where the fit ends can depend on where it
//! started. The fit starts every note's factor from a fixed value, so it is still a function of
//! the ratings alone. The order they came in plays no part.
//!
//! # Arithmetic
//!
//! Fixed point with [`FRAC`] fractional bits, in `i64`. Every parameter is clamped to [`LIMIT`]
//! after each step, so a rating's residual is below 9, its products below `2^54`, and a row's sums
//! of them below `2^62`: the loops over ratings, which are nearly all of a fit's cost, are in `i64`,
//! which the 32-bit guest multiplies in a few instructions. The two-by-two solves and the moves
//! between sweeps, once a row, are in `i128`. Sums are exact, so they do not depend on the order
//! the ratings are added in. Divisions round toward zero, which treats a factor and its negation
//! alike.

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most raters a table holds.
pub const MAX_RATERS: usize = 256;

/// The most notes a table holds: one row is a `u128`, two bits a note.
pub const MAX_NOTES: usize = 64;

/// Fractional bits.
pub const FRAC: u32 = 24;

/// One, in fixed point.
pub const ONE: i64 = 1 << FRAC;

/// The penalty on the mean square of intercepts, and on the square of the mean: 0.15, as in
/// Community Notes.
pub const INTERCEPT_PENALTY: i64 = 15 * ONE / 100;

/// The penalty on the mean square of factors: 0.03, a fifth of [`INTERCEPT_PENALTY`].
pub const FACTOR_PENALTY: i64 = 3 * ONE / 100;

/// Sweeps of alternating least squares a fit takes.
pub const SWEEPS: u32 = 24;

/// No parameter goes further from zero than 4. The optimum's are below 2 on every table the
/// tests try: this only bounds the arithmetic on tables built to break it.
pub const LIMIT: i64 = 4 * ONE;

/// Spreads the notes' starting factors over (-1, 1): note `n` starts at `(n + 1) FACTOR_SEED`, as
/// a signed 32-bit fraction. The golden ratio, as a 32-bit fraction, spreads them evenly.
pub const FACTOR_SEED: u32 = 0x9E37_79B9;

/// A note needs this many ratings to be helpful or not.
pub const MIN_RATINGS: u32 = 5;

/// A note is helpful when its intercept is at least 0.40 ...
pub const HELPFUL_INTERCEPT: i64 = 40 * ONE / 100;

/// ... and its factor is smaller than 0.50 either way.
pub const HELPFUL_MAX_FACTOR: i64 = ONE / 2;

/// A note is not helpful when its intercept is at most -0.05 ...
pub const NOT_HELPFUL_INTERCEPT: i64 = -(5 * ONE / 100);

/// ... less 0.8 times its factor either way: the further one side likes it, the lower it must go.
pub const NOT_HELPFUL_FACTOR_SLOPE: i64 = 8 * ONE / 10;

/// How a rater rated a note.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Helpfulness {
    NotHelpful = 0,
    SomewhatHelpful = 1,
    Helpful = 2,
}

impl Helpfulness {
    /// The rating, in fixed point: 0, 1/2 or 1.
    pub fn value(self) -> i64 {
        code_value(self.code() as u32)
    }

    // The two bits a row holds it as. Zero is a note not rated.
    fn code(self) -> u128 {
        self as u128 + 1
    }

    fn from_code(code: u128) -> Option<Self> {
        match code {
            1 => Some(Self::NotHelpful),
            2 => Some(Self::SomewhatHelpful),
            3 => Some(Self::Helpful),
            _ => None,
        }
    }
}

// The value of a rating, from the two bits a row holds it as: codes 1, 2 and 3 are 0, 1/2 and 1.
// Inlined, since `RowRatings` calls it for every rating a fit visits.
#[inline(always)]
fn code_value(code: u32) -> i64 {
    i64::from(code - 1) * (ONE / 2)
}

/// What the ratings say about a note.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Too few ratings, or the ratings do not agree enough either way.
    NeedsMoreRatings = 0,
    /// Raters on both sides find it helpful.
    Helpful = 1,
    /// Raters on both sides find it not helpful.
    NotHelpful = 2,
}

/// A note's status, from its intercept, factor and ratings.
///
/// Helpful when it has [`MIN_RATINGS`], an intercept of at least [`HELPFUL_INTERCEPT`] and a
/// factor smaller than [`HELPFUL_MAX_FACTOR`]. Not helpful when it has [`MIN_RATINGS`] and an
/// intercept of at most [`NOT_HELPFUL_INTERCEPT`] less [`NOT_HELPFUL_FACTOR_SLOPE`] times its
/// factor.
pub fn status(params: Params, ratings: u32) -> Status {
    let factor = params.factor.abs();
    if ratings < MIN_RATINGS {
        Status::NeedsMoreRatings
    } else if params.intercept >= HELPFUL_INTERCEPT && factor < HELPFUL_MAX_FACTOR {
        Status::Helpful
    } else if params.intercept <= NOT_HELPFUL_INTERCEPT - mul(NOT_HELPFUL_FACTOR_SLOPE, factor) {
        Status::NotHelpful
    } else {
        Status::NeedsMoreRatings
    }
}

/// A row with `rating` of note `note` in it, in place of whatever was there.
pub fn with_rating(row: u128, note: usize, rating: Helpfulness) -> u128 {
    let shift = 2 * note;
    (row & !(3 << shift)) | (rating.code() << shift)
}

/// How a row rates note `note`, if it does.
pub fn rating_in(row: u128, note: usize) -> Option<Helpfulness> {
    Helpfulness::from_code((row >> (2 * note)) & 3)
}

/// A rater's or a note's parameters, in fixed point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Params {
    pub intercept: i64,
    pub factor: i64,
}

/// Ratings of up to [`MAX_NOTES`] notes, by up to [`MAX_RATERS`] raters: one row a rater, two
/// bits a note.
pub struct Ratings {
    notes: usize,
    rows: Vec<u128>,
}

/// What [`Ratings::fit`] found.
pub struct Fit {
    pub mean: i64,
    /// Each rater's parameters. A rater who rated nothing has zeros.
    pub raters: Vec<Params>,
    /// Each note's parameters. A note nobody rated has zeros.
    pub notes: Vec<Params>,
    /// Each note's ratings.
    pub ratings: Vec<u32>,
}

// Who a fit is over: the raters who rated something, the notes somebody rated, and how many
// ratings there are in all.
struct Shape {
    raters: Vec<usize>,
    notes: Vec<usize>,
    total_ratings: i128,
}

// What the loss, multiplied through by the number of ratings, charges each rater (or each note)
// per unit squared of its intercept and of its factor, in fixed point. An average over `count`
// raters of a penalty `lambda`, against an average over `ratings` ratings, is `lambda ratings /
// count` on each.
#[derive(Clone, Copy)]
struct Penalty {
    intercept: i128,
    factor: i128,
}

impl Penalty {
    fn per(ratings: i128, count: usize) -> Self {
        let count = count as i128;
        Self {
            intercept: i128::from(INTERCEPT_PENALTY) * ratings / count,
            factor: i128::from(FACTOR_PENALTY) * ratings / count,
        }
    }
}

// What a ridge regression of residuals `y` on a factor `g` needs: `k` ratings, then the sums of
// `g` and `y` in fixed point, and of `g^2` and `y g` in double fixed point. At most 256 terms,
// each below `2^54`: see the module docs.
#[derive(Clone, Copy, Default)]
struct Sums {
    k: i64,
    g: i64,
    gg: i64,
    y: i64,
    yg: i64,
}

impl Sums {
    #[inline(always)]
    fn add(&mut self, y: i64, g: i64) {
        self.k += 1;
        self.g += g;
        self.gg += g * g;
        self.y += y;
        self.yg += y * g;
    }

    // The intercept and factor minimizing `sum (y - intercept - factor g)^2
    // + penalty.intercept intercept^2 + penalty.factor factor^2`: the solution of
    //
    //     [k + penalty.intercept   sum g                   ] [intercept]   [sum y  ]
    //     [sum g                   sum g^2 + penalty.factor] [factor   ] = [sum y g]
    //
    // by Cramer's rule. The determinant is at least the product of the penalties, by
    // Cauchy-Schwarz, so it is never zero.
    fn solve(&self, penalty: Penalty) -> Params {
        if self.k == 0 {
            return Params::default();
        }
        let one = i128::from(ONE);
        let a11 = i128::from(self.k) * one + penalty.intercept;
        let a12 = i128::from(self.g);
        let a22 = i128::from(self.gg) / one + penalty.factor;
        let (b1, b2) = (i128::from(self.y), i128::from(self.yg) / one);
        let det = a11 * a22 - a12 * a12;
        Params {
            intercept: clamp_to_limit(div(a22 * b1 - a12 * b2, det)),
            factor: clamp_to_limit(div(a11 * b2 - a12 * b1, det)),
        }
    }
}

// Each note a row rates, with the rating's value. Walks the row's set bits, 32 at a time: the
// guest is 32-bit, and shifting a `u128` by a variable amount takes many instructions. Inlined,
// since it is the inner loop of a fit.
struct RowRatings {
    row: u128,
    word: usize,
    bits: u32,
}

impl RowRatings {
    fn new(row: u128) -> Self {
        Self {
            row,
            word: 0,
            bits: row as u32,
        }
    }
}

impl Iterator for RowRatings {
    type Item = (usize, i64);

    #[inline(always)]
    fn next(&mut self) -> Option<(usize, i64)> {
        while self.bits == 0 {
            self.word += 1;
            if self.word == 4 {
                return None;
            }
            self.bits = (self.row >> (32 * self.word)) as u32;
        }
        let shift = self.bits.trailing_zeros() & !1;
        let code = (self.bits >> shift) & 3;
        self.bits &= !(3 << shift);
        let note = 16 * self.word + shift as usize / 2;
        Some((note, code_value(code)))
    }
}

impl Ratings {
    /// No ratings, of `notes` notes, at most [`MAX_NOTES`].
    pub fn new(notes: usize) -> Self {
        assert!(notes <= MAX_NOTES, "too many notes");
        Self {
            notes,
            rows: Vec::new(),
        }
    }

    /// Add a rater, whose ratings are `row`. Ratings of notes past the table's are left out.
    pub fn add_rater(&mut self, row: u128) {
        assert!(self.rows.len() < MAX_RATERS, "too many raters");
        let kept = if self.notes == MAX_NOTES {
            row
        } else {
            row & ((1 << (2 * self.notes)) - 1)
        };
        self.rows.push(kept);
    }

    /// Raters in the table.
    pub fn raters(&self) -> usize {
        self.rows.len()
    }

    /// Notes in the table.
    pub fn notes(&self) -> usize {
        self.notes
    }

    /// Fit the model with [`SWEEPS`] sweeps. See the [module docs](self).
    pub fn fit(&self) -> Fit {
        self.fit_for(SWEEPS)
    }

    /// Fit the model with `sweeps` sweeps.
    pub fn fit_for(&self, sweeps: u32) -> Fit {
        let mut fit = Fit {
            mean: 0,
            raters: vec![Params::default(); self.rows.len()],
            notes: vec![Params::default(); self.notes],
            ratings: vec![0; self.notes],
        };
        let mut total_value = 0i128;
        for &row in &self.rows {
            for (n, value) in RowRatings::new(row) {
                fit.ratings[n] += 1;
                total_value += i128::from(value);
            }
        }
        let total_ratings = fit.ratings.iter().map(|&k| i128::from(k)).sum::<i128>();
        if total_ratings == 0 {
            return fit;
        }
        let shape = Shape {
            raters: (0..self.rows.len())
                .filter(|&u| self.rows[u] != 0)
                .collect(),
            notes: (0..self.notes).filter(|&n| fit.ratings[n] > 0).collect(),
            total_ratings,
        };
        let (rater_penalty, note_penalty) = (
            Penalty::per(total_ratings, shape.raters.len()),
            Penalty::per(total_ratings, shape.notes.len()),
        );

        // Start from the average rating, and from note factors spread over (-1, 1) by the golden
        // ratio. A start of all zeros would stay there: no factor would ever be worth a penalty.
        fit.mean = (total_value / total_ratings) as i64;
        for &n in &shape.notes {
            let spread = i64::from((n as u32 + 1).wrapping_mul(FACTOR_SEED) as i32);
            fit.notes[n].factor = spread * ONE / (1 << 31);
        }

        // Each note's sums, reused every sweep: the guest's heap is small, and never freed.
        let mut sums = vec![Sums::default(); self.notes];
        for _ in 0..sweeps {
            // What the raters' intercepts take from all the ratings: the mean needs it.
            let mut rater_level = 0i128;
            for &u in &shape.raters {
                let mut rater = Sums::default();
                for (n, value) in RowRatings::new(self.rows[u]) {
                    let note = fit.notes[n];
                    rater.add(value - fit.mean - note.intercept, note.factor);
                }
                fit.raters[u] = rater.solve(rater_penalty);
                rater_level += i128::from(rater.k) * i128::from(fit.raters[u].intercept);
            }

            sums.fill(Sums::default());
            for &u in &shape.raters {
                let rater = fit.raters[u];
                for (n, value) in RowRatings::new(self.rows[u]) {
                    sums[n].add(value - fit.mean - rater.intercept, rater.factor);
                }
            }
            for &n in &shape.notes {
                fit.notes[n] = sums[n].solve(note_penalty);
            }

            // The mean minimizing `sum (r - mean - ...)^2 + INTERCEPT_PENALTY ratings mean^2`. The
            // sum of every rating's residual needs no pass over the ratings: it is the ratings'
            // total value, less what the raters' intercepts take, what the notes' take, and the sum
            // over notes of `f_n` times the rater factors summed in `sums`.
            let one = i128::from(ONE);
            let mut residual = total_value - rater_level;
            for &n in &shape.notes {
                let note = fit.notes[n];
                residual -= i128::from(sums[n].k) * i128::from(note.intercept);
                residual -= i128::from(note.factor) * i128::from(sums[n].g) / one;
            }
            fit.mean = clamp_to_limit(div(
                residual,
                total_ratings * (one + i128::from(INTERCEPT_PENALTY)),
            ));

            fit.settle(&shape, rater_penalty, note_penalty);
        }
        fit
    }
}

impl Fit {
    /// The model's prediction of how rater `u` rates note `n`, in fixed point.
    pub fn predict(&self, u: usize, n: usize) -> i64 {
        let (rater, note) = (self.raters[u], self.notes[n]);
        self.mean + rater.intercept + note.intercept + mul(rater.factor, note.factor)
    }

    /// Note `n`'s status.
    pub fn status(&self, n: usize) -> Status {
        status(self.notes[n], self.ratings[n])
    }

    // Move to the cheapest point along each direction that changes no prediction. Each move
    // leaves every prediction as it was, up to rounding, and lowers the penalty. In the loss
    // multiplied through by the number of ratings, `a_u` and `b_u` are what a rater's intercept
    // and factor are charged (`rater`), `a_n` and `b_n` a note's (`note`), and `a_m` the mean's.
    fn settle(&mut self, shape: &Shape, rater: Penalty, note: Penalty) {
        let one = i128::from(ONE);
        let mean_penalty = i128::from(INTERCEPT_PENALTY) * shape.total_ratings;

        // Add `c` to every rater's factor, and take `c f_n` from every note's intercept. The
        // penalty `b_u sum (f_u + c)^2 + a_n sum (i_n - c f_n)^2` is least at
        // `c = (a_n sum f_n i_n - b_u sum f_u) / (b_u raters + a_n sum f_n^2)`. Then the same
        // with raters and notes swapped. Factors move on the `to` side and intercepts on the
        // `from` side, so `a_n` is `from_penalty.intercept` and `b_u` is `to_penalty.factor`.
        let shift = |from: &[Params],
                     from_set: &[usize],
                     from_penalty: Penalty,
                     to: &[Params],
                     to_set: &[usize],
                     to_penalty: Penalty| {
            let (mut fi, mut ff) = (0i128, 0i128);
            for &k in from_set {
                let p = from[k];
                fi += i128::from(p.factor) * i128::from(p.intercept);
                ff += i128::from(p.factor) * i128::from(p.factor);
            }
            let f = to_set
                .iter()
                .map(|&k| i128::from(to[k].factor))
                .sum::<i128>();
            let num = from_penalty.intercept * fi / one - to_penalty.factor * f;
            let den =
                to_penalty.factor * to_set.len() as i128 * one + from_penalty.intercept * ff / one;
            clamp_to_limit(div(num, den))
        };
        let c = shift(
            &self.notes,
            &shape.notes,
            note,
            &self.raters,
            &shape.raters,
            rater,
        );
        for &u in &shape.raters {
            self.raters[u].factor =
                clamp_to_limit(i128::from(self.raters[u].factor) + i128::from(c));
        }
        for &n in &shape.notes {
            let p = &mut self.notes[n];
            p.intercept = clamp_to_limit(i128::from(p.intercept) - i128::from(mul(c, p.factor)));
        }
        let d = shift(
            &self.raters,
            &shape.raters,
            rater,
            &self.notes,
            &shape.notes,
            note,
        );
        for &n in &shape.notes {
            self.notes[n].factor = clamp_to_limit(i128::from(self.notes[n].factor) + i128::from(d));
        }
        for &u in &shape.raters {
            let p = &mut self.raters[u];
            p.intercept = clamp_to_limit(i128::from(p.intercept) - i128::from(mul(d, p.factor)));
        }

        // Move `e` from every rater's intercept to the mean. The penalty
        // `a_m (mean + e)^2 + a_u sum (i_u - e)^2` is least at
        // `e = (a_u sum i_u - a_m mean) / (a_m + a_u raters)`. Then the same with the notes'.
        let level = |mean: i64, params: &mut [Params], set: &[usize], a: Penalty| {
            let sum = set
                .iter()
                .map(|&k| i128::from(params[k].intercept))
                .sum::<i128>();
            let num = a.intercept * sum - mean_penalty * i128::from(mean);
            let den = (mean_penalty + a.intercept * set.len() as i128) * one;
            let e = clamp_to_limit(div(num, den));
            for &k in set {
                params[k].intercept =
                    clamp_to_limit(i128::from(params[k].intercept) - i128::from(e));
            }
            clamp_to_limit(i128::from(mean) + i128::from(e))
        };
        self.mean = level(self.mean, &mut self.raters, &shape.raters, rater);
        self.mean = level(self.mean, &mut self.notes, &shape.notes, note);

        // Scale rater factors by `s` and note factors by `1 / s`. The penalty
        // `b_u s^2 sum f_u^2 + b_n sum f_n^2 / s^2` is least at
        // `s^4 = b_n sum f_n^2 / (b_u sum f_u^2)`. Each sweep moves `s` at most twofold either way.
        let squares = |params: &[Params], set: &[usize], b: Penalty| {
            let sum = set
                .iter()
                .map(|&k| i128::from(params[k].factor).pow(2))
                .sum::<i128>();
            b.factor * (sum / one)
        };
        let (rater_squares, note_squares) = (
            squares(&self.raters, &shape.raters, rater),
            squares(&self.notes, &shape.notes, note),
        );
        if rater_squares > 0 && note_squares > 0 {
            let ratio = div(note_squares, rater_squares).clamp(one / 16, 16 * one);
            let s = sqrt(sqrt(ratio));
            for &u in &shape.raters {
                self.raters[u].factor = clamp_to_limit(i128::from(self.raters[u].factor) * s / one);
            }
            for &n in &shape.notes {
                self.notes[n].factor = clamp_to_limit(i128::from(self.notes[n].factor) * one / s);
            }
        }
    }
}

// `a b`, in fixed point, rounded toward zero.
fn mul(a: i64, b: i64) -> i64 {
    (i128::from(a) * i128::from(b) / i128::from(ONE)) as i64
}

// `num / den` in fixed point, rounded toward zero, for a positive `den`. The whole part and the
// remainder are divided separately, so that shifting `num` up never overflows.
fn div(num: i128, den: i128) -> i128 {
    let one = i128::from(ONE);
    num / den * one + num % den * one / den
}

// The square root of a fixed-point `x`, at least zero, rounded down.
fn sqrt(x: i128) -> i128 {
    ((x as u128) << FRAC).isqrt() as i128
}

// `x`, within `LIMIT` of zero.
fn clamp_to_limit(x: i128) -> i64 {
    x.clamp(-i128::from(LIMIT), i128::from(LIMIT)) as i64
}
