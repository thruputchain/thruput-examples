//! The checks a client runs off the chain, and the contract runs on it: a site's, a design's and a
//! field's. Pure, so these run with no contract and no executor.

mod common;

use common::*;
use truss::design::{Design, MAX_BARS, MAX_DENSITY, MAX_JOINTS, MAX_SCALE};
use truss::field::Field;
use truss::site::{Load, MAX_FORCE, MAX_LOADS, MAX_NODES, MAX_SUPPORTS, Site};
use truss::{Ratio, TrussError};

fn ratio(num: u128, den: u64) -> Ratio {
    Ratio { num, den }
}

// The bound a field proves: its work, if it passes the pairs.
fn proves(site: &Site, field: &Field) -> Result<Ratio, TrussError> {
    let work = field.work(site)?;
    field.check(site)?;
    Ok(work)
}

/////////////////////// The bracket and the anchor //////////////////////////////////////////////

// Two bars carry the bracket's weight in 15, and a detour in 17. A shear proves no design can do
// with less than 12, and the best field proves 15: two bars are the lightest.
#[test]
fn two_bars_are_proved_the_lightest_bracket() {
    let site = bracket();
    site.check().unwrap();
    assert_eq!(two_bars().volume(&site), Ok(ratio(15, 1)));
    assert_eq!(detour().volume(&site), Ok(ratio(17, 1)));
    assert_eq!(proves(&site, &shear(&site)), Ok(ratio(12, 1)));
    assert_eq!(proves(&site, &bracket_proof()), Ok(ratio(15, 1)));
}

// Every pair of nodes the knight field moves, it moves within the limit, except a knight's move
// apart. Checking neighbors alone would let it prove 7, above a tie of 5 that carries the pull.
#[test]
fn a_field_that_every_neighbor_passes_can_fail_a_knights_move() {
    let site = anchor();
    let knight = knight();
    assert_eq!(tie().volume(&site), Ok(ratio(5, 1)));
    assert_eq!(knight.work(&site), Ok(ratio(7, 1)));
    assert_eq!(knight.check(&site), Err(TrussError::Overstrained));

    // The pairs it fails are exactly those a knight's move apart along the stretched diagonal.
    let moves = |x: i64, y: i64| (x + y, x - y);
    for (a, b) in pairs(&site) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (ua, ub) = (moves(a.0, a.1), moves(b.0, b.1));
        let stretch = (ub.0 - ua.0) * dx + (ub.1 - ua.1) * dy;
        let fails = stretch.abs() > dx * dx + dy * dy;
        assert_eq!(
            fails,
            (dx.abs(), dy.abs()) == (2, 1) && dx * dy > 0,
            "{a:?} {b:?}"
        );
    }

    assert_eq!(proves(&site, &anchor_proof()), Ok(ratio(5, 1)));
}

// Every pair of nodes of `site`, once each.
fn pairs(site: &Site) -> Vec<((i64, i64), (i64, i64))> {
    let nodes: Vec<_> = (0..site.height as i64)
        .flat_map(|y| (0..site.width as i64).map(move |x| (x, y)))
        .collect();
    let mut pairs = vec![];
    for (i, a) in nodes.iter().enumerate() {
        for b in &nodes[i + 1..] {
            pairs.push((*a, *b));
        }
    }
    pairs
}

// On the largest grid the shear proves the 45-degree bracket's two bars the lightest, through
// every one of its half a million pairs of nodes.
#[test]
fn the_largest_grid_is_proved_too() {
    let site = big_bracket();
    site.check().unwrap();
    assert_eq!(site.nodes(), MAX_NODES as usize);
    assert_eq!(big_two_bars().volume(&site), Ok(ratio(900, 1)));
    assert_eq!(proves(&site, &shear(&site)), Ok(ratio(900, 1)));

    let site = long_row();
    site.check().unwrap();
    let tie = long_tie();
    assert_eq!((tie.joints.len(), tie.bars.len()), (MAX_JOINTS, MAX_BARS));
    assert_eq!(tie.volume(&site), Ok(ratio(255, 1)));
}

/////////////////////// No field bounds above a design ////////////////////////////////////////////

// A small generator, so the cases are the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + self.below((high - low + 1) as u64) as i64
    }
}

// Weak duality, which the contest rests on: whatever design and field the checks accept on a
// site, the field's bound is at most the design's volume. And the tightest scale a random field
// can have is tight: one less, and it fails.
//
// Each case puts bars with random densities between random joints, and loads the site with
// whatever balances them, so the design carries its loads by construction.
#[test]
fn no_field_bounds_above_any_design() {
    let mut rng = Rng(0x7255_5eed);
    let mut compared = 0;
    for _ in 0..400 {
        let (width, height) = (rng.between(2, 6) as u32, rng.between(2, 6) as u32);
        let mut nodes: Vec<_> = (0..height)
            .flat_map(|y| (0..width).map(move |x| node(x, y)))
            .collect();
        for i in (1..nodes.len()).rev() {
            nodes.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let joints: Vec<_> = nodes[..rng.between(3, 8.min(nodes.len() as i64)) as usize].to_vec();
        let supports = joints[..2].to_vec();

        let mut bars = vec![];
        for _ in 0..rng.between(1, 12) {
            let (from, to) = (
                rng.below(joints.len() as u64),
                rng.below(joints.len() as u64),
            );
            if from != to {
                bars.push(bar(from as u32, to as u32, rng.between(-5, 5)));
            }
        }
        if bars.is_empty() {
            continue;
        }

        // Each free joint's net pull, and a load that balances it.
        let mut loads = vec![];
        for (j, joint) in joints.iter().enumerate().skip(2) {
            let (mut fx, mut fy) = (0, 0);
            for b in &bars {
                let (from, to) = (b.from as usize, b.to as usize);
                let (pa, pb) = (joints[from], joints[to]);
                let (dx, dy) = (pb.x as i64 - pa.x as i64, pb.y as i64 - pa.y as i64);
                if from == j {
                    (fx, fy) = (fx + b.density * dx, fy + b.density * dy);
                }
                if to == j {
                    (fx, fy) = (fx - b.density * dx, fy - b.density * dy);
                }
            }
            if (fx, fy) != (0, 0) {
                loads.push(Load {
                    node: *joint,
                    fx: -fx as i32,
                    fy: -fy as i32,
                });
            }
        }
        if loads.is_empty() {
            continue;
        }

        let site = Site {
            width,
            height,
            supports,
            loads,
        };
        site.check().unwrap();
        let design = Design {
            joints,
            bars,
            scale: 1,
        };
        let volume = design.volume(&site).unwrap();

        // A random field, held still at the supports, at the tightest scale its pairs allow.
        let mut moves = vec![];
        for y in 0..height {
            for x in 0..width {
                let still = site.is_support(&node(x, y));
                for _ in 0..2 {
                    moves.push(if still {
                        0
                    } else {
                        rng.between(-20, 20) as i32
                    });
                }
            }
        }
        let mut field = Field { moves, scale: 1 };
        for (a, b) in pairs(&site) {
            let (ua, ub) = (
                field.at(&site, &node(a.0 as u32, a.1 as u32)),
                field.at(&site, &node(b.0 as u32, b.1 as u32)),
            );
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let stretch = ((ub.0 - ua.0) * dx + (ub.1 - ua.1) * dy).unsigned_abs();
            let d = (dx * dx + dy * dy) as u64;
            field.scale = field.scale.max(stretch.div_ceil(d) as u32);
        }
        if let Ok(bound) = proves(&site, &field) {
            assert!(bound <= volume, "{bound:?} > {volume:?} on {site:?}");
            compared += 1;
        }
        if field.scale > 1 {
            field.scale -= 1;
            assert_eq!(field.check(&site), Err(TrussError::Overstrained));
        }
    }
    assert!(compared > 100, "only {compared} cases compared");
}

/////////////////////// What the checks refuse ///////////////////////////////////////////////////

#[test]
fn a_site_is_a_grid_with_supports_and_loads() {
    let refused = |change: fn(&mut Site), error| {
        let mut site = bracket();
        change(&mut site);
        assert_eq!(site.check(), Err(error));
    };
    refused(|s| s.width = 0, TrussError::GridSize);
    refused(
        |s| (s.width, s.height) = (MAX_NODES + 1, 1),
        TrussError::GridSize,
    );
    refused(
        |s| (s.width, s.height) = (1 << 16, 1 << 16),
        TrussError::GridSize,
    );
    refused(|s| s.supports.clear(), TrussError::Supports);
    refused(|s| s.supports.push(node(0, 0)), TrussError::Supports);
    refused(
        |s| {
            s.supports = (0..MAX_SUPPORTS as u32 + 1)
                .map(|i| node(0, i % 3))
                .collect()
        },
        TrussError::Supports,
    );
    refused(|s| s.supports[1] = node(0, 3), TrussError::OffGrid);
    refused(|s| s.loads.clear(), TrussError::Loads);
    refused(|s| s.loads[0].node = node(3, 1), TrussError::OffGrid);
    refused(|s| s.loads[0].node = node(0, 2), TrussError::Loads);
    refused(|s| s.loads[0].fy = 0, TrussError::Loads);
    refused(|s| s.loads[0].fy = -MAX_FORCE - 1, TrussError::Loads);
    refused(|s| s.loads.push(s.loads[0]), TrussError::Loads);
    refused(
        |s| {
            s.loads = (0..MAX_LOADS as u32 + 1)
                .map(|i| Load {
                    node: node(1 + i % 2, i % 3),
                    fx: 1,
                    fy: 0,
                })
                .collect()
        },
        TrussError::Loads,
    );

    let mut largest = bracket();
    largest.loads[0].fy = -MAX_FORCE;
    assert_eq!(largest.check(), Ok(()));
}

#[test]
fn a_design_must_carry_its_loads() {
    let site = bracket();
    let refused = |change: fn(&mut Design), error| {
        let mut design = two_bars();
        change(&mut design);
        assert_eq!(design.volume(&site), Err(error));
    };
    refused(|d| d.scale = 0, TrussError::Scale);
    refused(|d| d.scale = MAX_SCALE + 1, TrussError::Scale);
    refused(|d| d.bars.clear(), TrussError::DesignSize);
    refused(
        |d| d.bars = vec![d.bars[0]; MAX_BARS + 1],
        TrussError::DesignSize,
    );
    refused(
        |d| d.joints.extend((0..MAX_JOINTS as u32).map(|i| node(i, 9))),
        TrussError::DesignSize,
    );
    refused(|d| d.joints[2] = node(0, 3), TrussError::OffGrid);
    refused(|d| d.joints.push(node(0, 0)), TrussError::RepeatedJoint);
    refused(|d| d.bars[0].to = 0, TrussError::BarEnds);
    refused(|d| d.bars[0].to = 3, TrussError::BarEnds);
    refused(
        |d| d.bars[0].density = -MAX_DENSITY - 1,
        TrussError::Density,
    );
    refused(|d| d.joints[0] = node(1, 1), TrussError::LoadNotCarried);
    // One bar a little stronger than its share: the weight is no longer balanced.
    refused(|d| d.bars[0].density = -4, TrussError::Unbalanced);
    // The same forces over a different scale are different forces.
    refused(|d| d.scale = 1, TrussError::Unbalanced);

    // Both densities and the scale doubled are the same design, and the same volume.
    let mut doubled = two_bars();
    doubled.scale = 4;
    doubled.bars.iter_mut().for_each(|b| b.density *= 2);
    assert_eq!(doubled.volume(&site), Ok(ratio(15, 1)));
    assert_eq!(doubled.volume(&site).unwrap(), ratio(60, 4));

    // A support needs no balance: the pin pushes back with whatever it takes.
    let mut braced = two_bars();
    braced.bars.push(bar(1, 2, 7));
    assert_eq!(braced.volume(&site), Ok(ratio(15 + 7 * 4 / 2, 1)));
}

#[test]
fn a_field_must_hold_the_supports_and_do_work() {
    let site = bracket();
    let refused = |change: fn(&mut Field), error| {
        let mut field = bracket_proof();
        change(&mut field);
        assert_eq!(proves(&site, &field), Err(error));
    };
    refused(|f| f.scale = 0, TrussError::Scale);
    refused(
        |f| {
            f.moves.pop();
        },
        TrussError::FieldSize,
    );
    refused(|f| f.moves.extend([0, 0]), TrussError::FieldSize);
    refused(|f| f.moves[1] = 1, TrussError::SupportMoves);
    refused(
        |f| f.moves.iter_mut().for_each(|m| *m = 0),
        TrussError::NothingProven,
    );
    refused(
        |f| f.moves.iter_mut().for_each(|m| *m = -*m),
        TrussError::NothingProven,
    );
    // Moving the weight's node further than its neighbors allow.
    refused(|f| f.moves[11] = -6, TrussError::Overstrained);
}

#[test]
fn ratios_compare_by_value() {
    assert_eq!(ratio(1, 2), ratio(2, 4));
    assert!(ratio(1, 3) < ratio(1, 2));
    assert!(ratio(15, 1) > ratio(29, 2));
    let largest = ratio((1 << 70) - 1, 1 << 40);
    assert!(largest > ratio(1 << 29, 1));
    assert!(largest < ratio(1 << 30, 1));
}
