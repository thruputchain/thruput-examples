//! The clock, and conviction from the two sums, against the formula they stand for.

mod common;

use common::{Rng, in_frame};
use conviction::growth::{
    CLOCK_AT_START, MAX_HALF_LIVES, MAX_STAKE, clock, conviction, earnings_to_end,
};
use conviction::{MAX_HALF_LIFE, MIN_HALF_LIFE};
use thruput_sdk::*;

const HOUR: TimeSpan = TimeSpan::from_hours(1);
const HALF_LIVES: [TimeSpan; 3] = [MIN_HALF_LIFE, HOUR, MAX_HALF_LIFE];

// The longest a proposal with `half_life` lives.
fn longest_life(half_life: TimeSpan) -> TimeSpan {
    half_life * u64::from(MAX_HALF_LIVES)
}

// `CLOCK_AT_START · 2^(elapsed / half_life)`, in floating point.
fn ideal_clock(elapsed: TimeSpan, half_life: TimeSpan) -> f64 {
    let exponent = elapsed.as_nanos() as f64 / half_life.as_nanos() as f64;
    CLOCK_AT_START as f64 * exponent.exp2()
}

// The time `fraction` of the way through a proposal's longest life.
fn into_life(fraction: u64, of: u64, half_life: TimeSpan) -> TimeSpan {
    let nanos = longest_life(half_life).as_nanos() * u128::from(fraction) / u128::from(of);
    TimeSpan::from_nanos(u64::try_from(nanos).unwrap())
}

#[test]
fn the_clock_doubles_every_half_life() {
    in_frame(|| {
        for half_life in HALF_LIVES {
            for k in 0..=MAX_HALF_LIVES {
                assert_eq!(
                    clock(half_life * u64::from(k), half_life),
                    CLOCK_AT_START << k
                );
            }
        }
    });
}

// Rounded down, and within a part in 2^40 of two to the power, wherever it is read.
#[test]
fn the_clock_reads_two_to_the_power() {
    in_frame(|| {
        let mut rng = Rng(0x2545_f491);
        for half_life in HALF_LIVES {
            for _ in 0..2_000 {
                let elapsed = into_life(rng.below(1 << 40), 1 << 40, half_life);
                let reading = clock(elapsed, half_life) as f64;
                let ideal = ideal_clock(elapsed, half_life);
                assert!(
                    reading <= ideal * (1.0 + 1e-15),
                    "{elapsed:?}: {reading} > {ideal}"
                );
                assert!(
                    ideal - reading <= ideal / 2f64.powi(40) + 1.0,
                    "{elapsed:?}"
                );
            }
        }
    });
}

// A later reading is never less, so a withdrawal never takes out more than its stake put in.
#[test]
fn the_clock_never_runs_backward() {
    in_frame(|| {
        let mut rng = Rng(0x9e37_79b9);
        for half_life in HALF_LIVES {
            let mut times: Vec<TimeSpan> = (0..2_000)
                .map(|_| into_life(rng.below(1 << 40), 1 << 40, half_life))
                .collect();
            // Either side of every whole half-life, a nanosecond apart.
            for k in 1..=MAX_HALF_LIVES {
                let whole = half_life * u64::from(k);
                times.push(whole - TimeSpan::from_nanos(1));
                times.push(whole);
            }
            times.sort();
            let clocks: Vec<i128> = times.iter().map(|&t| clock(t, half_life)).collect();
            for (pair, at) in clocks.windows(2).zip(&times) {
                assert!(pair[0] <= pair[1], "{at:?}: {} > {}", pair[0], pair[1]);
            }
        }
    });
}

// Random histories of stakes and withdrawals, kept as the two sums the contract keeps: the
// conviction they give is every stake's own, summed, and neither sum ever goes below zero.
#[test]
fn the_sums_give_every_stake_summed() {
    in_frame(|| {
        let mut rng = Rng(0xdead_beef);
        let end = longest_life(HOUR);
        for _ in 0..200 {
            // Each event: when, and how much was staked (or, if negative, withdrawn). Thirty events
            // at most an hour apart stay within the proposal's life.
            let mut events: Vec<(TimeSpan, i128)> = Vec::new();
            let (mut stake, mut earnings) = (0i128, 0i128);
            let mut at = TimeSpan::ZERO;
            for _ in 0..1 + rng.below(30) {
                at += TimeSpan::from_secs(1 + rng.below(3_600));
                let reading = clock(at, HOUR);
                let change = if stake > 0 && rng.below(3) == 0 {
                    -(1 + (stake - 1) * i128::from(rng.below(1 << 20)) / (1 << 20))
                } else {
                    let room = MAX_STAKE - stake;
                    1 + i128::from(rng.next_u64()) % room.min(1 << 70)
                };
                stake += change;
                earnings += earnings_to_end(change, reading);
                assert!(earnings >= earnings_to_end(stake, reading));
                events.push((at, change));
            }

            for then in [at, at + (end - at) / 3, end] {
                let ours = conviction(stake, earnings, clock(then, HOUR));
                let summed: f64 = events
                    .iter()
                    .map(|&(made, change)| {
                        let fade = ((then - made).as_nanos() as f64 / HOUR.as_nanos() as f64)
                            .exp2()
                            .recip();
                        change as f64 * (1.0 - fade)
                    })
                    .sum();
                let moved: f64 = events.iter().map(|&(_, change)| change.abs() as f64).sum();
                assert!(ours >= 0);
                assert!(
                    (ours as f64 - summed).abs() <= 2.0 * moved / CLOCK_AT_START as f64 + 1.0,
                    "{events:?} at {then:?}: {ours} against {summed}"
                );
            }
        }
    });
}

// At the most a proposal holds, the sums stay below 2^126.
#[test]
fn the_largest_stake_fits() {
    assert!(earnings_to_end(MAX_STAKE, CLOCK_AT_START) < 1 << 126);
    in_frame(|| {
        let earnings = earnings_to_end(MAX_STAKE, CLOCK_AT_START);
        assert_eq!(
            conviction(MAX_STAKE, earnings, clock(longest_life(HOUR), HOUR)),
            MAX_STAKE - MAX_STAKE / (1 << MAX_HALF_LIVES)
        );
    });
}
