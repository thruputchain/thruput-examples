//! Colley's method on its own: the solver against a direct solve, and the properties the contest
//! relies on.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;
use versus::colley::*;

// The ratings of `table`, solved in a call frame, where the host answers the solver's 256-bit
// arithmetic as the guest's own code does on chain.
fn rate(table: Table) -> Ratings {
    let env = TestEnvironment::no_cost();
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("tester"))
            .run(AssertUnwindSafe(move || {
                *sink.lock().unwrap() = Some(table.ratings());
            }))
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

/// A rating as a float, for comparing.
fn real(rating: i64) -> f64 {
    rating as f64 / RATING_ONE as f64
}

// A small deterministic generator, so the tests need no crate for randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pair(&mut self, n: usize) -> (usize, usize) {
        let a = self.below(n);
        let b = (a + 1 + self.below(n - 1)) % n;
        (a, b)
    }
}

// Record a verdict between `a` and `b`: a win for `a`, a win for `b`, or a tie.
fn verdict(table: &mut Table, a: usize, b: usize, outcome: u64) {
    match outcome {
        0 => table.add(a, b, 2),
        1 => table.add(b, a, 2),
        _ => {
            table.add(a, b, 1);
            table.add(b, a, 1);
        }
    }
}

// `verdicts` random verdicts among `n` entries. Entry `i` has strength `2^(i/8)`, so later entries
// tend to win, and one verdict in ten is a tie.
fn random_table(n: usize, verdicts: usize, seed: u64) -> Table {
    let mut rng = Rng(seed);
    let mut table = Table::new(n);
    for _ in 0..verdicts {
        let (a, b) = rng.pair(n);
        let (sa, sb) = (2f64.powf(a as f64 / 8.0), 2f64.powf(b as f64 / 8.0));
        let u = rng.below(1000) as f64 / 1000.0;
        let outcome = if u < 0.1 {
            2
        } else if u < 0.1 + 0.9 * sa / (sa + sb) {
            0
        } else {
            1
        };
        verdict(&mut table, a, b, outcome);
    }
    table
}

// The same system, solved directly in floats by Gaussian elimination: a check written apart from
// the contract's solver. `wins[i][j]` is the half-points `i` took from `j`.
fn direct(n: usize, wins: &[Vec<u32>]) -> Vec<f64> {
    let mut a = vec![vec![0f64; n + 1]; n];
    for i in 0..n {
        let won: u32 = wins[i].iter().sum();
        let lost: u32 = (0..n).map(|j| wins[j][i]).sum();
        a[i][i] = 8.0 + 2.0 * f64::from(won + lost);
        for j in 0..n {
            if j != i {
                a[i][j] = -2.0 * f64::from(wins[i][j] + wins[j][i]);
            }
        }
        a[i][n] = 4.0 + f64::from(won) - f64::from(lost);
    }
    for c in 0..n {
        let pivot = a[c].clone();
        for row in a.iter_mut().skip(c + 1) {
            let f = row[c] / pivot[c];
            for (value, above) in row.iter_mut().zip(&pivot).skip(c) {
                *value -= f * above;
            }
        }
    }
    let mut x = vec![0f64; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| a[i][k] * x[k]).sum();
        x[i] = (a[i][n] - s) / a[i][i];
    }
    x
}

// A table and the same verdicts as a matrix, from a list of `(winner, loser, half_points)`.
fn both(n: usize, verdicts: &[(usize, usize, u32)]) -> (Table, Vec<Vec<u32>>) {
    let mut table = Table::new(n);
    let mut wins = vec![vec![0u32; n]; n];
    for &(w, l, p) in verdicts {
        table.add(w, l, p);
        wins[w][l] += p;
    }
    (table, wins)
}

fn random_verdicts(n: usize, count: usize, seed: u64) -> Vec<(usize, usize, u32)> {
    let mut rng = Rng(seed);
    let mut out = Vec::new();
    for _ in 0..count {
        let (a, b) = rng.pair(n);
        match rng.below(3) {
            0 => out.push((a, b, 2)),
            1 => out.push((b, a, 2)),
            _ => {
                out.push((a, b, 1));
                out.push((b, a, 1));
            }
        }
    }
    out
}

fn assert_close_to_direct(n: usize, verdicts: &[(usize, usize, u32)]) -> u32 {
    let (table, wins) = both(n, verdicts);
    let ratings = rate(table);
    let expected = direct(n, &wins);
    for (i, (&rating, expected)) in ratings.values.iter().zip(&expected).enumerate() {
        let error = (real(rating) - expected).abs();
        assert!(
            error < 1e-9,
            "entry {i} of {n}: {} vs {expected}",
            real(rating)
        );
    }
    ratings.steps
}

#[test]
fn nobody_judged_rates_everyone_one_half() {
    let ratings = rate(Table::new(MAX_ENTRIES));
    assert_eq!(ratings.steps, 0);
    assert!(ratings.values.iter().all(|&r| r == RATING_ONE / 2));
}

// One win between two entries: Laplace's rule gives 2/3 and 1/3; Colley, counting the opponent's
// rating, 5/8 and 3/8.
#[test]
fn one_win_rates_five_eighths_to_three() {
    let mut table = Table::new(2);
    table.add(0, 1, 2);
    let ratings = rate(table);
    assert!((real(ratings.values[0]) - 0.625).abs() < 1e-12);
    assert!((real(ratings.values[1]) - 0.375).abs() < 1e-12);
}

#[test]
fn ratings_match_a_direct_solve() {
    let mut most = 0;
    for (n, count, seed) in [
        (2, 3, 1),
        (3, 50, 2),
        (5, 7, 3),
        (17, 300, 4),
        (40, 2_000, 5),
        (64, 4_096, 6),
        (64, 65_536, 7),
    ] {
        let steps = assert_close_to_direct(n, &random_verdicts(n, count, seed));
        most = most.max(steps);
    }
    println!("most steps: {most}");
    assert!(most <= MAX_STEPS);
}

// The ratings always average 1/2: the system's equations sum to that.
#[test]
fn ratings_average_one_half() {
    for seed in 0..10 {
        let ratings = rate(random_table(64, 1_000 + 500 * seed as usize, seed + 11));
        let sum: i128 = ratings.values.iter().map(|&r| i128::from(r)).sum();
        let half = 32 * i128::from(RATING_ONE);
        assert!((sum - half).abs() < 1 << 20, "seed {seed}: {sum} vs {half}");
    }
}

// Beating a strong entry counts for more than beating a weak one. A and B each won once, but A
// beat the entry that has beaten everyone, and B the entry that has lost to everyone.
#[test]
fn a_win_over_a_strong_entry_counts_for_more() {
    let (a, b, strong, weak) = (0, 1, 2, 3);
    let mut table = Table::new(4);
    for _ in 0..5 {
        table.add(strong, weak, 2);
    }
    table.add(a, strong, 2);
    table.add(b, weak, 2);
    assert_eq!(table.record(a), table.record(b));
    let ratings = rate(table);
    assert!(ratings.values[a] > ratings.values[b]);
}

// Two entries whose records are mirror images, against everyone else and against each other, get
// the same rating to the last bit: the solver rounds every entry alike.
#[test]
fn mirror_images_tie_to_the_last_bit() {
    for seed in 0..20 {
        let n = 12;
        let (twin, other) = (3, 7);
        let mut rng = Rng(seed + 100);
        let mut table = Table::new(n);
        for _ in 0..200 {
            let (a, b) = rng.pair(n);
            if [a, b].contains(&twin) || [a, b].contains(&other) {
                continue;
            }
            verdict(&mut table, a, b, rng.next() % 3);
        }
        // The twins meet everyone else alike, and tie each other.
        for k in (0..n).filter(|k| ![twin, other].contains(k)) {
            let outcome = rng.next() % 3;
            for _ in 0..1 + rng.below(3) {
                verdict(&mut table, twin, k, outcome);
                verdict(&mut table, other, k, outcome);
            }
        }
        verdict(&mut table, twin, other, 2);
        let ratings = rate(table);
        assert_eq!(ratings.values[twin], ratings.values[other], "seed {seed}");
    }
}

// Elo, as many leaderboards run it: each verdict moves both ratings from where the last left them.
fn elo(n: usize, verdicts: &[(usize, usize)]) -> Vec<f64> {
    let mut rating = vec![1500.0; n];
    for &(winner, loser) in verdicts {
        let expected = 1.0 / (1.0 + 10f64.powf((rating[loser] - rating[winner]) / 400.0));
        rating[winner] += 32.0 * (1.0 - expected);
        rating[loser] -= 32.0 * (1.0 - expected);
    }
    rating
}

// The same two verdicts, one each way, in either order. Elo puts whoever won last ahead, so on a
// chain the block's proposer would pick the leader. Colley sees only the table, and ties them.
#[test]
fn elo_depends_on_the_order_colley_does_not() {
    let (a, b) = (0, 1);
    let one_way = elo(2, &[(a, b), (b, a)]);
    let other_way = elo(2, &[(b, a), (a, b)]);
    assert!(one_way[b] > one_way[a]);
    assert!(other_way[a] > other_way[b]);

    let mut table = Table::new(2);
    table.add(a, b, 2);
    table.add(b, a, 2);
    let ratings = rate(table);
    assert_eq!(ratings.values[a], ratings.values[b]);
}

// The tables furthest from even, at the most half-points a contest can hold: every verdict
// consistent with one order, and every verdict on one pair. The solver stays in range, and agrees
// with the direct solve.
#[test]
fn the_most_lopsided_tables_stay_in_range() {
    let n = MAX_ENTRIES;
    let verdicts = (MAX_HALF_POINTS / 2) as usize;

    let mut rng = Rng(42);
    let mut ordered = Vec::new();
    for _ in 0..verdicts {
        let (a, b) = rng.pair(n);
        ordered.push((a.min(b), a.max(b), 2));
    }
    let steps = assert_close_to_direct(n, &ordered);
    println!("every verdict in one order: {steps} steps");
    let (table, _) = both(n, &ordered);
    let ratings = rate(table);
    let top = (0..n).max_by_key(|&i| ratings.values[i]).unwrap();
    let bottom = (0..n).min_by_key(|&i| ratings.values[i]).unwrap();
    assert_eq!((top, bottom), (0, n - 1));

    let one_pair = vec![(0, 1, 2); verdicts];
    assert_close_to_direct(2, &one_pair);
    assert_close_to_direct(n, &one_pair);
}

// Colley rates results, adjusted for whom each entry met; it is not a bracket. With every verdict
// in one order, entry 2 beat entry 3 every time they met, but lost more often to entries 0 and 1,
// which beat everyone. So entry 3, which met them less, is rated just above it.
#[test]
fn a_rating_follows_the_whole_record_not_one_meeting() {
    let n = MAX_ENTRIES;
    let mut rng = Rng(42);
    let mut met = vec![vec![0u32; n]; n];
    let mut table = Table::new(n);
    for _ in 0..MAX_HALF_POINTS / 2 {
        let (a, b) = rng.pair(n);
        table.add(a.min(b), a.max(b), 2);
        met[a][b] += 1;
        met[b][a] += 1;
    }
    let meetings_with_the_best = |i: usize| met[i][0] + met[i][1];
    println!(
        "entry 2 met entries 0 and 1 {} times; entry 3, {}",
        meetings_with_the_best(2),
        meetings_with_the_best(3)
    );
    assert!(meetings_with_the_best(2) > meetings_with_the_best(3));
    let ratings = rate(table);
    assert!(ratings.values[3] > ratings.values[2]);
}
