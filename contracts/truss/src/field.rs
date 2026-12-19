//! A field: an imagined move of every node of the grid, which proves that no design can be
//! lighter than some volume.
//!
//! # Why a field bounds every design
//!
//! Move each node `p` by `u(p)`, holding the supports still. Take any design that carries the
//! loads, and add up, over its joints, the work its forces do through the moves. At a support the
//! move is zero; at any other joint the forces add up to zero. So it all comes to nothing, which
//! says that the loads' work equals the bars' work:
//!
//! ```text
//! Σ_loads  f · u(p)  =  Σ_bars  q · (b - a) · (u(b) - u(a))
//! ```
//!
//! Now say the field never stretches or squeezes any pair of nodes too much:
//!
//! ```text
//! |(b - a) · (u(b) - u(a))|  ≤  |b - a|²      for every pair of nodes a, b
//! ```
//!
//! Then each bar's term is at most `|q| · |b - a|²`, which is that bar's volume, and so the loads'
//! work is at most the design's volume. That holds for every design on the grid, since every bar
//! joins some pair of nodes. The work is a lower bound on the lightest design there can be.
//!
//! In the language of linear programming, a design is a solution of the problem whose variables
//! are the bars' densities, and a field is a solution of its dual. That every field's work is at
//! most every design's volume is weak duality. Strong duality says more: the lightest design and
//! the best field meet, at exactly the same number. When a contest's best design and best field
//! meet, the chain has proved the design is the lightest there is.
//!
//! # Every pair
//!
//! The condition is on every pair of nodes, not just neighbors, because a design may join any two.
//! A field can pass every check between neighbors and still fail a pair further apart: the README
//! has one that fails only at a knight's move, and claims a bound above a design that exists. So
//! checking a field takes a step for each pair of nodes, about half a million on the largest grid.
//!
//! Moves are integers over a shared denominator, `scale`, and the condition is checked as
//! `|stretch| ≤ scale · |b - a|²`, exactly.

use crate::site::{Node, Site};
use crate::{Ratio, TrussError};
use alloc::vec::Vec;
use thruput_sdk::*;

/// A move of every node of the grid: node `i`, in [`Site::index`] order, moves by
/// `moves[2i] / scale` across and `moves[2i + 1] / scale` up.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Field {
    pub moves: Vec<i32>,
    pub scale: u32,
}

impl Field {
    /// The work the site's loads do through the field: the bound it proves, if it passes
    /// [`check`](Self::check).
    ///
    /// Checks the field's shape first: two moves for every node, the supports held still, and a
    /// scale that is not zero. Cheap: a step for each support and each load. A contract can see
    /// whether a field would be worth checking before it pays for [`check`](Self::check).
    pub fn work(&self, site: &Site) -> Result<Ratio, TrussError> {
        if self.scale == 0 {
            return Err(TrussError::Scale);
        }
        if self.moves.len() != 2 * site.nodes() {
            return Err(TrussError::FieldSize);
        }
        if site.supports.iter().any(|s| self.at(site, s) != (0, 0)) {
            return Err(TrussError::SupportMoves);
        }

        // Each term is below 2^52, and there are at most 16.
        let work: i64 = site
            .loads
            .iter()
            .map(|load| {
                let (u, v) = self.at(site, &load.node);
                i64::from(load.fx) * u + i64::from(load.fy) * v
            })
            .sum();
        if work <= 0 {
            return Err(TrussError::NothingProven);
        }

        Ok(Ratio {
            num: work as u128,
            den: u64::from(self.scale),
        })
    }

    /// Whether the field stretches or squeezes no pair of nodes by more than it may: for every
    /// pair `a`, `b`, `|(b - a) · (u(b) - u(a))| ≤ scale · |b - a|²`. Of a field that passed
    /// [`work`](Self::work).
    ///
    /// A step for each pair of nodes. On a grid of [`MAX_NODES`](crate::site::MAX_NODES), half a
    /// million. With moves below 2^31 and grids below 2^10 a side, every product is below 2^53.
    pub fn check(&self, site: &Site) -> Result<(), TrussError> {
        let width = i64::from(site.width);
        let scale = i64::from(self.scale);
        // Each node's move, across and up.
        let (nodes, _) = self.moves.as_chunks::<2>();

        for (i, [ua, va]) in nodes.iter().enumerate() {
            let (xa, ya) = (i as i64 % width, i as i64 / width);
            let (ua, va) = (i64::from(*ua), i64::from(*va));

            // Every node after `a`, in order: along `a`'s row, then the rows above.
            let (mut xb, mut yb) = (xa, ya);
            for [ub, vb] in &nodes[i + 1..] {
                xb += 1;
                if xb == width {
                    xb = 0;
                    yb += 1;
                }
                let (dx, dy) = (xb - xa, yb - ya);
                let stretch = (i64::from(*ub) - ua) * dx + (i64::from(*vb) - va) * dy;
                if stretch.abs() > scale * (dx * dx + dy * dy) {
                    return Err(TrussError::Overstrained);
                }
            }
        }
        Ok(())
    }

    /// The move of `node`, a node of the grid, as integers over the scale.
    pub fn at(&self, site: &Site, node: &Node) -> (i64, i64) {
        let i = site.index(node);
        (
            i64::from(self.moves[2 * i]),
            i64::from(self.moves[2 * i + 1]),
        )
    }
}
