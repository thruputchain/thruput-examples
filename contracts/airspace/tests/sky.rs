//! The sky's geometry, off chain: what a plan holds, and why flights that hold no spot in common
//! keep a cell apart.

mod common;

use airspace::sky::*;
use common::*;
use std::collections::HashSet;

/// Where a flight on `plan` is, in eighths of a cell from the sky's corner, an `eighth` of the
/// way through `slot`, if it is in the sky then. It flies the straight line between centres at an
/// even speed.
fn position(plan: &Plan, slot: u64, eighth: u64) -> Option<[i64; 3]> {
    if slot < plan.depart || slot > plan.arrival() {
        return None;
    }
    let path = path(plan);
    let k = (slot - plan.depart) as usize;
    let from = path[k];
    let to = path.get(k + 1).copied().unwrap_or(from);
    let at = |a: u32, b: u32| 8 * i64::from(a) + 4 + (i64::from(b) - i64::from(a)) * eighth as i64;
    Some([at(from.x, to.x), at(from.y, to.y), at(from.z, to.z)])
}

/// The cells a flight on `plan` is in as each of its slots begins.
fn path(plan: &Plan) -> Vec<Cell> {
    let mut cells = vec![plan.start];
    for step in plan.moves.iter() {
        let at = *cells.last().unwrap();
        cells.push(step.from(at).unwrap());
    }
    cells
}

/// The least distance, squared and in eighths of a cell, between flights on `a` and `b` at any
/// eighth of a slot, if they are ever in the sky together.
fn closest(a: &Plan, b: &Plan) -> Option<i64> {
    let mut least = None;
    for slot in a.depart.max(b.depart)..=a.arrival().min(b.arrival()) {
        for eighth in 0..=8 {
            let (p, q) = (position(a, slot, eighth)?, position(b, slot, eighth)?);
            let d: i64 = (0..3).map(|i| (p[i] - q[i]).pow(2)).sum();
            least = Some(least.map_or(d, |l: i64| l.min(d)));
        }
    }
    least
}

/// A small generator, so that the test is the same every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

#[test]
fn a_plan_holds_where_it_is_and_where_it_flies_to() {
    let sky = sky(4, 4, 2);
    // East, hold, then up: the cells it leaves and enters while it moves, one while it holds,
    // and where it arrives.
    let spots = sky.held(&plan((0, 0, 0), 10, "E.U")).unwrap();
    assert_eq!(
        spots,
        vec![
            spot(0, 0, 0, 10),
            spot(1, 0, 0, 10),
            spot(1, 0, 0, 11),
            spot(1, 0, 0, 12),
            spot(1, 0, 1, 12),
            spot(1, 0, 1, 13),
        ]
    );
    // A plan with no moves holds its cell for one slot.
    assert_eq!(
        sky.held(&plan((3, 3, 1), 5, "")).unwrap(),
        vec![spot(3, 3, 1, 5)]
    );
    // The most a plan can hold: a move into a new cell in every slot.
    let zigzag = "EN".repeat(MAX_MOVES as usize / 2);
    let sky = common::sky(64, 64, 8);
    assert_eq!(
        sky.held(&plan((0, 0, 0), 0, &zigzag)).unwrap().len(),
        MAX_HELD as usize
    );
}

#[test]
fn a_plan_stays_inside_the_sky_and_out_of_its_zones() {
    let mut sky = sky(4, 4, 2);
    assert_eq!(sky.held(&plan((0, 0, 0), 0, "W")), Err(Fault::OffTheMap));
    assert_eq!(sky.held(&plan((0, 0, 1), 0, "U")), Err(Fault::OffTheMap));
    assert_eq!(sky.held(&plan((3, 0, 0), 0, "E")), Err(Fault::OffTheMap));
    assert_eq!(sky.held(&plan((4, 0, 0), 0, "")), Err(Fault::OffTheMap));

    // A stadium in the middle of the lower layer.
    sky.zones.0.push(Zone {
        low: cell(1, 1, 0),
        high: cell(2, 2, 0),
    });
    assert!(sky.check());
    assert_eq!(sky.held(&plan((0, 1, 0), 0, "E")), Err(Fault::Restricted));
    assert_eq!(sky.held(&plan((1, 1, 0), 0, "")), Err(Fault::Restricted));
    // Over it, a layer up, is open.
    assert!(sky.held(&plan((0, 1, 0), 0, "UEEED")).is_ok());
}

#[test]
fn a_sky_has_a_shape_a_contract_can_keep() {
    assert!(sky(1, 1, 1).check());
    assert!(sky(MAX_SIDE, MAX_SIDE, MAX_LAYERS).check());
    assert!(!sky(0, 4, 1).check());
    assert!(!sky(4, MAX_SIDE + 1, 1).check());
    assert!(!sky(4, 4, MAX_LAYERS + 1).check());
    let mut zoned = sky(4, 4, 1);
    zoned.zones.0.push(Zone {
        low: cell(2, 2, 0),
        high: cell(1, 3, 0),
    });
    assert!(!zoned.check(), "corners out of order");
    zoned.zones.0[0].high = cell(4, 3, 0);
    assert!(!zoned.check(), "a corner outside");
}

// A swap in mid-air: each drone flies into the cell the other leaves, and they meet halfway. Each
// holds the other's cell in that slot, so they share spots, and a sky with room for one admits
// only one of them.
#[test]
fn drones_that_swap_cells_share_spots() {
    let sky = sky(4, 4, 1);
    let (a, b) = (plan((0, 0, 0), 0, "E"), plan((1, 0, 0), 0, "W"));
    assert_eq!(closest(&a, &b), Some(0));
    let a_spots: HashSet<_> = sky.held(&a).unwrap().into_iter().collect();
    assert!(sky.held(&b).unwrap().iter().any(|s| a_spots.contains(s)));
}

// Hundreds of random plans in a small, crowded sky, kept or dropped as a sky with room for one
// would: a plan that shares a spot with one kept is dropped. Every two kept are a cell apart at
// every eighth of every slot, and many pass within one cell, so the bound is tight.
#[test]
fn flights_that_hold_no_spot_in_common_stay_a_cell_apart() {
    let sky = sky(6, 6, 2);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let letters = ['.', 'E', 'W', 'N', 'S', 'U', 'D'];
    let mut kept: Vec<Plan> = Vec::new();
    let mut taken = HashSet::new();
    for _ in 0..2_000 {
        let start = (
            rng.below(6) as u32,
            rng.below(6) as u32,
            rng.below(2) as u32,
        );
        let moves: String = (0..1 + rng.below(12))
            .map(|_| letters[rng.below(7) as usize])
            .collect();
        let plan = plan(start, rng.below(16), &moves);
        let Ok(spots) = sky.held(&plan) else {
            continue;
        };
        if spots.iter().any(|s| taken.contains(s)) {
            continue;
        }
        taken.extend(spots);
        kept.push(plan);
    }
    assert!(kept.len() > 100, "{} kept", kept.len());

    let mut touching = 0;
    for (i, a) in kept.iter().enumerate() {
        for b in &kept[i + 1..] {
            if let Some(d) = closest(a, b) {
                assert!(d >= 64, "{a:?} and {b:?} come within {d}/64 of a cell");
                touching += usize::from(d == 64);
            }
        }
    }
    assert!(touching > 0);
}
