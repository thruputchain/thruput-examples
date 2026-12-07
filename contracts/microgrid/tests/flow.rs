//! The shift factors, natively: how power from one bus spreads over the grid's lines.

mod common;

use common::*;
use microgrid::flow::{self, *};

// A third of a watt, in shift-factor units, rounded.
const THIRD: i64 = (SHIFT_ONE + 1) / 3;

fn factors(terms: &microgrid::Terms) -> Vec<Column> {
    common::shift_factors(terms)
}

// Whether two factors agree to within a few units in the last place: 32 fractional bits.
fn close(a: i64, b: i64) -> bool {
    (a - b).abs() <= 4
}

// Kirchhoff's current law, for a watt in at `k` and out at bus 0: at every bus, the flows its
// lines carry away add up to the watt entering there.
fn conserves(terms: &microgrid::Terms, shifts: &[Column]) {
    let lines = &terms.lines;
    for (k, column) in shifts.iter().enumerate() {
        for bus in 0..terms.buses {
            let away: i64 = lines
                .iter()
                .zip(column.iter())
                .map(|(line, flow)| {
                    if line.from == bus {
                        *flow
                    } else if line.to == bus {
                        -flow
                    } else {
                        0
                    }
                })
                .sum();
            let entering = match bus as usize {
                b if b == k && k != 0 => SHIFT_ONE,
                0 if k != 0 => -SHIFT_ONE,
                _ => 0,
            };
            // Each factor is rounded on its own, so the sum may be out by a unit a line.
            assert!(
                (away - entering).abs() <= lines.len() as i64,
                "bus {bus}, watt in at {k}: {away} away, {entering} entering"
            );
        }
    }
}

#[test]
fn a_single_line_carries_the_whole_watt() {
    let shifts = factors(&terms(2, vec![line(0, 1, 7, 100)]));
    // A watt in at bus 1 and out at bus 0 crosses the line against its direction.
    assert_eq!(shifts[0].0, vec![0]);
    assert_eq!(shifts[1].0, vec![-SHIFT_ONE]);
}

#[test]
fn a_triangle_sends_two_thirds_direct_and_a_third_round() {
    let t = triangle(1_000);
    let shifts = factors(&t);
    conserves(&t, &shifts);
    let one_to_two = transfer(&shifts[1], &shifts[2]);
    // Line 0 is 0-1, line 1 is 1-2, line 2 is 0-2. A third goes 1 -> 0 -> 2: against line 0's
    // direction, and along line 2's.
    assert!(close(one_to_two[0], -THIRD), "{one_to_two:?}");
    assert!(close(one_to_two[1], SHIFT_ONE - THIRD), "{one_to_two:?}");
    assert!(close(one_to_two[2], THIRD), "{one_to_two:?}");
}

#[test]
fn parallel_lines_share_in_proportion_to_susceptance() {
    let t = terms(2, vec![line(0, 1, 1, 100), line(1, 0, 3, 100)]);
    let shifts = factors(&t);
    conserves(&t, &shifts);
    // From bus 1 to bus 0: a quarter on the first line, against its direction, and three
    // quarters on the second, along it.
    assert!(close(shifts[1][0], -SHIFT_ONE / 4), "{:?}", shifts[1]);
    assert!(close(shifts[1][1], 3 * SHIFT_ONE / 4), "{:?}", shifts[1]);
}

#[test]
fn a_grid_without_loops_has_one_route_for_every_watt() {
    // A tree: 0-1, 1-2, 1-3, 3-4.
    let t = terms(
        5,
        vec![
            line(0, 1, 5, 100),
            line(1, 2, 9, 100),
            line(3, 1, 2, 100),
            line(3, 4, 1, 100),
        ],
    );
    let shifts = factors(&t);
    conserves(&t, &shifts);
    for column in &shifts {
        for &factor in column.iter() {
            assert!([0, SHIFT_ONE, -SHIFT_ONE].contains(&factor), "{column:?}");
        }
    }
    // From bus 4 to bus 2: along 3-4 backwards, 3-1 forwards, 1-2 forwards, and not on 0-1.
    assert_eq!(
        transfer(&shifts[4], &shifts[2]),
        vec![0, SHIFT_ONE, SHIFT_ONE, -SHIFT_ONE]
    );
}

#[test]
fn a_trade_puts_power_on_a_line_that_touches_neither_end() {
    // A ring of four: 0-1, 1-2, 2-3, 3-0. A watt from bus 1 to bus 2, neighbours, sends a quarter
    // the long way round, over line 3-0, which neither of them is on.
    let t = terms(
        4,
        vec![
            line(0, 1, 1, 100),
            line(1, 2, 1, 100),
            line(2, 3, 1, 100),
            line(3, 0, 1, 100),
        ],
    );
    let shifts = factors(&t);
    conserves(&t, &shifts);
    let one_to_two = transfer(&shifts[1], &shifts[2]);
    let quarter = SHIFT_ONE / 4;
    assert!(close(one_to_two[1], 3 * quarter), "{one_to_two:?}");
    for l in [0, 2, 3] {
        assert!(close(one_to_two[l], -quarter), "{one_to_two:?}");
    }
}

#[test]
fn the_largest_grid_fits_its_integers_and_conserves_power() {
    let t = largest();
    let shifts = factors(&t);
    conserves(&t, &shifts);
    // Most lines carry some of most transfers.
    let loaded = transfer(&shifts[3], &shifts[11])
        .iter()
        .filter(|f| **f != 0)
        .count();
    assert!(loaded >= 30, "{loaded}");

    // The worst case for the angles: a path of 16 buses of the weakest lines, with the strongest
    // lines hanging off it in parallel.
    let mut lines: Vec<Line> = (0..15).map(|b| line(b, b + 1, 1, 100)).collect();
    lines.extend((0..15).map(|b| line(b + 1, b, MAX_SUSCEPTANCE, 100)));
    lines.push(line(15, 0, MAX_SUSCEPTANCE, 100));
    lines.push(line(0, 15, 1, 100));
    let t = terms(16, lines);
    conserves(&t, &factors(&t));

    let path: Vec<Line> = (0..15).map(|b| line(b, b + 1, 1, 100)).collect();
    let t = terms(16, path);
    let shifts = factors(&t);
    conserves(&t, &shifts);
    assert_eq!(shifts[15][14], -SHIFT_ONE);
}

#[test]
fn grids_that_are_not_one_grid_are_refused() {
    let refused = |buses, lines: Vec<Line>| {
        in_transaction(|| flow::shift_factors(buses, &lines).unwrap_err())
    };
    assert_eq!(
        refused(3, vec![line(0, 1, 1, 1), line(0, 1, 1, 1)]),
        GridError::Disconnected
    );
    assert_eq!(
        refused(4, vec![line(0, 1, 1, 1), line(2, 3, 1, 1)]),
        GridError::Disconnected
    );
    assert_eq!(refused(2, vec![line(1, 1, 1, 1)]), GridError::BadLine);
    assert_eq!(refused(2, vec![line(0, 2, 1, 1)]), GridError::BadLine);
    assert_eq!(refused(2, vec![line(0, 1, 0, 1)]), GridError::BadLine);
    assert_eq!(
        refused(2, vec![line(0, 1, MAX_SUSCEPTANCE + 1, 1)]),
        GridError::BadLine
    );
    assert_eq!(refused(1, vec![line(0, 0, 1, 1)]), GridError::Size);
    assert_eq!(refused(2, vec![]), GridError::Size);
    assert_eq!(
        refused(MAX_BUSES + 1, vec![line(0, 1, 1, 1)]),
        GridError::Size
    );
    assert_eq!(
        refused(2, vec![line(0, 1, 1, 1); MAX_LINES as usize + 1]),
        GridError::Size
    );
}
