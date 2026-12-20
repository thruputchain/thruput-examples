//! The bridging model, alone: what it finds, and that the fixed-point fit finds what floating
//! point does.

use footnote::bridging::*;

/////////////////////// Tables to fit ///////////////////////////////////////////////////////////////

// xorshift64*: a few lines of deterministic randomness, enough to build tables.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn chance(&mut self, p: f64) -> bool {
        ((self.next() >> 11) as f64) / ((1u64 << 53) as f64) < p
    }
}

// What a note's raters think of it, by side.
#[derive(Clone, Copy)]
enum Kind {
    // Side A finds it helpful, side B not.
    ForA,
    ForB,
    // Both sides find it helpful, or not.
    Good,
    Bad,
    // Side A finds it helpful, and side B does not rate it.
    OnlyA,
}

use Helpfulness::{Helpful, NotHelpful, SomewhatHelpful};

// What a rater on side A (or B) gives a note of `kind`. One rating in ten is "somewhat", for noise.
fn opinion(kind: Kind, a: bool, rng: &mut Rng) -> Option<Helpfulness> {
    if rng.chance(0.1) {
        return Some(SomewhatHelpful);
    }
    Some(match (kind, a) {
        (Kind::ForA, true) | (Kind::ForB, false) | (Kind::Good, _) | (Kind::OnlyA, true) => Helpful,
        (Kind::OnlyA, false) => return None,
        _ => NotHelpful,
    })
}

// A table rated by `a` raters on side A and `b` on side B, each rating each note with
// probability `density`.
fn camps(a: usize, b: usize, density: f64, kinds: &[Kind], seed: u64) -> Grid {
    let mut rng = Rng(seed);
    let rows = (0..a + b)
        .map(|u| {
            kinds
                .iter()
                .map(|&kind| {
                    if rng.chance(density) {
                        opinion(kind, u < a, &mut rng)
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect();
    Grid { rows }
}

// Eight notes each side likes, four both like, and four neither does.
fn background() -> Vec<Kind> {
    let mut kinds = vec![Kind::ForA; 8];
    kinds.extend([Kind::ForB; 8]);
    kinds.extend([Kind::Good; 4]);
    kinds.extend([Kind::Bad; 4]);
    kinds
}

// A table as a grid, for the floating-point reference and for building tables a test changes.
#[derive(Clone)]
struct Grid {
    rows: Vec<Vec<Option<Helpfulness>>>,
}

impl Grid {
    fn notes(&self) -> usize {
        self.rows[0].len()
    }

    fn ratings(&self) -> Ratings {
        let mut table = Ratings::new(self.notes());
        for row in &self.rows {
            table.add_rater(pack(row));
        }
        table
    }
}

fn pack(row: &[Option<Helpfulness>]) -> u128 {
    row.iter()
        .enumerate()
        .fold(0, |packed, (n, rating)| match rating {
            Some(r) => with_rating(packed, n, *r),
            None => packed,
        })
}

fn real(x: i64) -> f64 {
    x as f64 / ONE as f64
}

/////////////////////// A floating-point reference /////////////////////////////////////////////////

// The same fit, in `f64`: the same start, the same sweeps, the same moves along the directions
// that change no prediction. With `settle` false, alternating least squares alone.
struct Reference {
    mean: f64,
    raters: Vec<(f64, f64)>,
    notes: Vec<(f64, f64)>,
}

// The penalties, from the crate's, so that the reference cannot drift from what it mirrors.
const INTERCEPT_PENALTY_F64: f64 = INTERCEPT_PENALTY as f64 / ONE as f64;
const FACTOR_PENALTY_F64: f64 = FACTOR_PENALTY as f64 / ONE as f64;

// The intercept and factor a ridge regression of residuals `y` on factors `g` gives, for points
// `(y, g)`, with penalties `a` on the intercept and `b` on the factor.
fn ridge(points: &[(f64, f64)], a: f64, b: f64) -> (f64, f64) {
    if points.is_empty() {
        return (0.0, 0.0);
    }
    let k = points.len() as f64;
    let (g, gg, y, yg) = points.iter().fold((0.0, 0.0, 0.0, 0.0), |s, &(y, g)| {
        (s.0 + g, s.1 + g * g, s.2 + y, s.3 + y * g)
    });
    let (a11, a12, a22) = (k + a, g, gg + b);
    let det = a11 * a22 - a12 * a12;
    ((a22 * y - a12 * yg) / det, (a11 * yg - a12 * y) / det)
}

// Every rating in a grid, as `(rater, note, value)`.
fn cells(grid: &Grid) -> Vec<(usize, usize, f64)> {
    let mut cells = Vec::new();
    for (u, row) in grid.rows.iter().enumerate() {
        for (n, rating) in row.iter().enumerate() {
            if let Some(r) = rating {
                cells.push((u, n, real(r.value())));
            }
        }
    }
    cells
}

fn reference(grid: &Grid, sweeps: u32, settle: bool) -> Reference {
    let (raters, notes) = (grid.rows.len(), grid.notes());
    let cells = cells(grid);
    let active_u: Vec<usize> = (0..raters)
        .filter(|&u| cells.iter().any(|c| c.0 == u))
        .collect();
    let active_n: Vec<usize> = (0..notes)
        .filter(|&n| cells.iter().any(|c| c.1 == n))
        .collect();
    let count = cells.len() as f64;
    let (au, bu) = (
        INTERCEPT_PENALTY_F64 * count / active_u.len() as f64,
        FACTOR_PENALTY_F64 * count / active_u.len() as f64,
    );
    let (an, bn) = (
        INTERCEPT_PENALTY_F64 * count / active_n.len() as f64,
        FACTOR_PENALTY_F64 * count / active_n.len() as f64,
    );
    let am = INTERCEPT_PENALTY_F64 * count;
    let mut fit = Reference {
        mean: cells.iter().map(|c| c.2).sum::<f64>() / count,
        raters: vec![(0.0, 0.0); raters],
        notes: vec![(0.0, 0.0); notes],
    };
    for &n in &active_n {
        let start = (n as u32 + 1).wrapping_mul(0x9E37_79B9) as i32;
        fit.notes[n].1 = f64::from(start) / f64::from(1u32 << 31);
    }
    for _ in 0..sweeps {
        for &u in &active_u {
            let points: Vec<_> = cells
                .iter()
                .filter(|c| c.0 == u)
                .map(|&(_, n, r)| (r - fit.mean - fit.notes[n].0, fit.notes[n].1))
                .collect();
            fit.raters[u] = ridge(&points, au, bu);
        }
        for &n in &active_n {
            let points: Vec<_> = cells
                .iter()
                .filter(|c| c.1 == n)
                .map(|&(u, _, r)| (r - fit.mean - fit.raters[u].0, fit.raters[u].1))
                .collect();
            fit.notes[n] = ridge(&points, an, bn);
        }
        let residual: f64 = cells
            .iter()
            .map(|&(u, n, r)| {
                r - fit.raters[u].0 - fit.notes[n].0 - fit.raters[u].1 * fit.notes[n].1
            })
            .sum();
        fit.mean = residual / (count + am);
        if !settle {
            continue;
        }

        let shift =
            |from: &[(f64, f64)], fs: &[usize], a: f64, to: &[(f64, f64)], ts: &[usize], b: f64| {
                let fi: f64 = fs.iter().map(|&k| from[k].1 * from[k].0).sum();
                let ff: f64 = fs.iter().map(|&k| from[k].1 * from[k].1).sum();
                let f: f64 = ts.iter().map(|&k| to[k].1).sum();
                (a * fi - b * f) / (b * ts.len() as f64 + a * ff)
            };
        let c = shift(&fit.notes, &active_n, an, &fit.raters, &active_u, bu);
        active_u.iter().for_each(|&u| fit.raters[u].1 += c);
        active_n
            .iter()
            .for_each(|&n| fit.notes[n].0 -= c * fit.notes[n].1);
        let d = shift(&fit.raters, &active_u, au, &fit.notes, &active_n, bn);
        active_n.iter().for_each(|&n| fit.notes[n].1 += d);
        active_u
            .iter()
            .for_each(|&u| fit.raters[u].0 -= d * fit.raters[u].1);
        let sum: f64 = active_u.iter().map(|&u| fit.raters[u].0).sum();
        let e = (au * sum - am * fit.mean) / (am + au * active_u.len() as f64);
        fit.mean += e;
        active_u.iter().for_each(|&u| fit.raters[u].0 -= e);
        let sum: f64 = active_n.iter().map(|&n| fit.notes[n].0).sum();
        let e = (an * sum - am * fit.mean) / (am + an * active_n.len() as f64);
        fit.mean += e;
        active_n.iter().for_each(|&n| fit.notes[n].0 -= e);
        let su: f64 = active_u.iter().map(|&u| fit.raters[u].1.powi(2)).sum();
        let sn: f64 = active_n.iter().map(|&n| fit.notes[n].1.powi(2)).sum();
        if su > 0.0 && sn > 0.0 {
            let s = (bn * sn / (bu * su)).clamp(1.0 / 16.0, 16.0).powf(0.25);
            active_u.iter().for_each(|&u| fit.raters[u].1 *= s);
            active_n.iter().for_each(|&n| fit.notes[n].1 /= s);
        }
    }
    fit
}

// The model's loss for a fixed-point fit, in `f64`.
fn loss(grid: &Grid, fit: &Fit) -> f64 {
    let cells = cells(grid);
    let error = cells
        .iter()
        .map(|&(u, n, r)| (r - real(fit.predict(u, n))).powi(2))
        .sum::<f64>()
        / cells.len() as f64;
    let raters: Vec<Params> = (0..grid.rows.len())
        .filter(|&u| cells.iter().any(|c| c.0 == u))
        .map(|u| fit.raters[u])
        .collect();
    let notes: Vec<Params> = (0..grid.notes())
        .filter(|&n| fit.ratings[n] > 0)
        .map(|n| fit.notes[n])
        .collect();
    let mean_square = |params: &[Params], part: fn(&Params) -> i64| {
        params.iter().map(|p| real(part(p)).powi(2)).sum::<f64>() / params.len() as f64
    };
    let intercepts = real(fit.mean).powi(2)
        + mean_square(&raters, |p| p.intercept)
        + mean_square(&notes, |p| p.intercept);
    let factors = mean_square(&raters, |p| p.factor) + mean_square(&notes, |p| p.factor);
    error + INTERCEPT_PENALTY_F64 * intercepts + FACTOR_PENALTY_F64 * factors
}

// The tables most tests fit: both sides the same size, one much larger, and few ratings each.
fn tables() -> Vec<Grid> {
    vec![
        camps(60, 60, 0.5, &background(), 1),
        camps(150, 30, 0.3, &background(), 2),
        camps(40, 40, 0.25, &background(), 3),
        camps(128, 128, 0.2, &background(), 4),
    ]
}

/////////////////////// The fit ////////////////////////////////////////////////////////////////////

// The fixed-point fit is the floating-point one, up to rounding: within `2^-20` of every
// parameter after the same sweeps, and on the largest tables too.
#[test]
fn the_fit_matches_floating_point() {
    for grid in tables() {
        let fit = grid.ratings().fit();
        let exact = reference(&grid, SWEEPS, true);
        let close = |a: i64, b: f64| (real(a) - b).abs() < 1e-6;
        assert!(close(fit.mean, exact.mean));
        for (n, &(intercept, factor)) in exact.notes.iter().enumerate() {
            assert!(close(fit.notes[n].intercept, intercept), "note {n}");
            assert!(close(fit.notes[n].factor, factor), "note {n}");
        }
        for (u, &(intercept, factor)) in exact.raters.iter().enumerate() {
            assert!(close(fit.raters[u].intercept, intercept), "rater {u}");
            assert!(close(fit.raters[u].factor, factor), "rater {u}");
        }
    }
}

// More sweeps change nothing a status depends on: the fit has arrived.
#[test]
fn more_sweeps_change_nothing() {
    for grid in tables() {
        let table = grid.ratings();
        let (fit, longer) = (table.fit(), table.fit_for(8 * SWEEPS));
        for n in 0..grid.notes() {
            let (a, b) = (fit.notes[n], longer.notes[n]);
            assert!((a.intercept - b.intercept).abs() < ONE / 10_000, "note {n}");
            assert!((a.factor - b.factor).abs() < ONE / 10_000, "note {n}");
            assert_eq!(fit.status(n), longer.status(n));
        }
    }
}

// Every sweep lowers the loss, up to rounding.
#[test]
fn every_sweep_lowers_the_loss() {
    for grid in tables() {
        let table = grid.ratings();
        let mut last = f64::INFINITY;
        for sweeps in 1..=SWEEPS {
            let now = loss(&grid, &table.fit_for(sweeps));
            assert!(now <= last + 1e-6, "sweep {sweeps}: {now} after {last}");
            last = now;
        }
    }
}

// The moves along the directions that change no prediction are what let 24 sweeps suffice.
// Without them, alternating least squares is still off by more than `10^-4` after 24 sweeps;
// with them, it is within `10^-6`.
#[test]
fn settling_speeds_the_fit() {
    let grid = camps(60, 60, 0.5, &background(), 1);
    let exact = reference(&grid, 10 * SWEEPS, true);
    let off = |fit: &Reference| {
        (0..grid.notes())
            .map(|n| (fit.notes[n].0 - exact.notes[n].0).abs())
            .fold(0.0, f64::max)
    };
    assert!(off(&reference(&grid, SWEEPS, false)) > 1e-4);
    assert!(off(&reference(&grid, SWEEPS, true)) < 1e-6);
}

// Sums are exact, so the order of the raters plays no part: reversed, the notes come out the
// same to the last bit.
#[test]
fn the_order_of_the_raters_does_not_matter() {
    for grid in tables() {
        let mut reversed = grid.clone();
        reversed.rows.reverse();
        let (a, b) = (grid.ratings().fit(), reversed.ratings().fit());
        assert_eq!(a.mean, b.mean);
        assert_eq!(a.notes, b.notes);
        let mut raters = b.raters.clone();
        raters.reverse();
        assert_eq!(a.raters, raters);
    }
}

/////////////////////// What it finds //////////////////////////////////////////////////////////////

// Notes both sides like are helpful, notes neither likes are not, and notes one side likes and
// the other does not are neither, on every table.
#[test]
fn only_notes_both_sides_like_are_helpful() {
    for grid in tables() {
        let fit = grid.ratings().fit();
        for (n, kind) in background().iter().enumerate() {
            let expected = match kind {
                Kind::Good => Status::Helpful,
                Kind::Bad => Status::NotHelpful,
                _ => Status::NeedsMoreRatings,
            };
            assert_eq!(fit.status(n), expected, "note {n}");
        }
    }
}

// The factor finds the sides without being told them: every rater on side A is on one side of
// zero, and every rater on side B on the other.
#[test]
fn the_factor_finds_the_sides() {
    let grid = camps(60, 60, 0.5, &background(), 1);
    let fit = grid.ratings().fit();
    let sign = fit.raters[0].factor.signum();
    assert!(fit.raters[..60].iter().all(|r| r.factor.signum() == sign));
    assert!(fit.raters[60..].iter().all(|r| r.factor.signum() == -sign));
    // And notes each side likes are on that side's.
    assert!(fit.notes[..8].iter().all(|p| p.factor.signum() == sign));
    assert!(fit.notes[8..16].iter().all(|p| p.factor.signum() == -sign));
}

// A note that every member of the larger side rates helpful, and the smaller side never rates,
// is not helpful: its support is all from one side, which the factor explains. Even five to one.
#[test]
fn a_brigade_cannot_make_its_note_helpful() {
    for (a, b) in [(60, 60), (150, 50), (200, 40)] {
        let mut kinds = background();
        kinds.push(Kind::OnlyA);
        let mut grid = camps(a, b, 0.5, &kinds, 5);
        // Every one of side A, and only side A, rates the last note.
        for (u, row) in grid.rows.iter_mut().enumerate() {
            row[24] = (u < a).then_some(Helpful);
        }
        let fit = grid.ratings().fit();
        assert_eq!(fit.ratings[24], a as u32);
        assert_eq!(fit.status(24), Status::NeedsMoreRatings, "{a} to {b}");
        assert!(fit.notes[24].intercept < HELPFUL_INTERCEPT, "{a} to {b}");
    }
}

// One side cannot sink a note both sides like. If side A turns on it and rates it not helpful,
// it is no longer helpful, since only side B is left liking it; but it is not "not helpful"
// either, since side B still does.
#[test]
fn one_side_cannot_sink_a_note_the_other_likes() {
    let mut grid = camps(60, 60, 0.5, &background(), 6);
    for row in &mut grid.rows[..60] {
        row[16] = Some(NotHelpful);
    }
    let fit = grid.ratings().fit();
    assert_eq!(fit.status(16), Status::NeedsMoreRatings);
    // The other notes both sides like are untouched.
    for n in 17..20 {
        assert_eq!(fit.status(n), Status::Helpful);
    }
}

// A note with fewer than `MIN_RATINGS` ratings needs more, however they fall.
#[test]
fn a_note_needs_five_ratings() {
    let mut grid = camps(60, 60, 0.5, &background(), 7);
    for (u, row) in grid.rows.iter_mut().enumerate() {
        row.push((u % 30 == 0).then_some(Helpful));
    }
    let fit = grid.ratings().fit();
    assert_eq!(fit.ratings[24], 4);
    assert_eq!(fit.status(24), Status::NeedsMoreRatings);
}

/////////////////////// Limits /////////////////////////////////////////////////////////////////////

// The largest tables, rated in the most lopsided ways, fit without overflow (the tests run with
// overflow checks), and keep every parameter within `LIMIT`.
#[test]
fn the_most_lopsided_tables_stay_in_range() {
    let full = |rate: &dyn Fn(usize, usize) -> Option<Helpfulness>| Grid {
        rows: (0..MAX_RATERS)
            .map(|u| (0..MAX_NOTES).map(|n| rate(u, n)).collect())
            .collect(),
    };
    let tables = [
        full(&|_, _| Some(Helpful)),
        full(&|_, _| Some(NotHelpful)),
        full(&|u, n| {
            Some(if (u + n) % 2 == 0 {
                Helpful
            } else {
                NotHelpful
            })
        }),
        full(&|u, _| Some(if u == 0 { Helpful } else { NotHelpful })),
        full(&|u, n| (u == n).then_some(Helpful)),
        full(&|u, n| (n == 0 || u == 0).then_some(if u < 128 { Helpful } else { NotHelpful })),
    ];
    for grid in tables {
        let fit = grid.ratings().fit();
        let all = fit.raters.iter().chain(&fit.notes);
        for p in all {
            assert!(p.intercept.abs() <= LIMIT && p.factor.abs() <= LIMIT);
        }
        assert!(fit.mean.abs() <= LIMIT);
    }
}

// Nobody rated anything: every parameter is zero, and every note needs ratings.
#[test]
fn an_empty_table_needs_ratings() {
    let mut table = Ratings::new(3);
    table.add_rater(0);
    let fit = table.fit();
    assert_eq!(fit.mean, 0);
    assert!(fit.notes.iter().all(|p| *p == Params::default()));
    assert!((0..3).all(|n| fit.status(n) == Status::NeedsMoreRatings));
}

// A rating replaces the one before, and leaves the others in the row alone.
#[test]
fn a_row_holds_two_bits_a_note() {
    let row = with_rating(0, 63, Helpful);
    let row = with_rating(row, 0, SomewhatHelpful);
    assert_eq!(rating_in(row, 63), Some(Helpful));
    assert_eq!(rating_in(row, 0), Some(SomewhatHelpful));
    assert_eq!(rating_in(row, 1), None);
    let row = with_rating(row, 63, NotHelpful);
    assert_eq!(rating_in(row, 63), Some(NotHelpful));
    assert_eq!(rating_in(row, 0), Some(SomewhatHelpful));
}

// The thresholds, at their edges.
#[test]
fn statuses_at_the_thresholds() {
    let at = |intercept: f64, factor: f64| Params {
        intercept: (intercept * ONE as f64) as i64,
        factor: (factor * ONE as f64) as i64,
    };
    assert_eq!(status(at(0.40, 0.0), 5), Status::Helpful);
    assert_eq!(status(at(0.40, 0.0), 4), Status::NeedsMoreRatings);
    assert_eq!(status(at(0.39, 0.0), 5), Status::NeedsMoreRatings);
    assert_eq!(status(at(0.60, 0.49), 5), Status::Helpful);
    assert_eq!(status(at(0.60, -0.50), 5), Status::NeedsMoreRatings);
    assert_eq!(status(at(-0.051, 0.0), 5), Status::NotHelpful);
    assert_eq!(status(at(-0.049, 0.0), 5), Status::NeedsMoreRatings);
    // The further one side likes it, the lower a note must go to be not helpful.
    assert_eq!(status(at(-0.40, 0.5), 5), Status::NeedsMoreRatings);
    assert_eq!(status(at(-0.46, -0.5), 5), Status::NotHelpful);
}
