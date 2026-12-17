//! A design: bars between joints, and the force each carries. A design that carries the site's
//! loads has a volume, and the lightest one is what a contest is after.
//!
//! # Force densities
//!
//! A design does not give each bar's force, but its force density `q`: the force over the bar's
//! length. A bar from joint `a` to joint `b` pulls `a` toward `b` with the force `q · (b - a)`, a
//! tension of `q` times its length along the bar. A negative `q` pushes instead: the bar is in
//! compression.
//!
//! Densities keep everything exact. A bar's direction needs no square root, since `b - a` is a
//! pair of integers. Nor does its volume: made of a material that carries one unit of force for
//! each unit of cross-section, in tension or compression alike, a bar of length `L` carrying a
//! force `|q| · L` needs a cross-section of `|q| · L`, so its volume is `|q| · L²`, and `L²` is
//! `dx² + dy²`.
//!
//! So a design carries its loads when, at every joint that is not a support, its bars' pulls and
//! its load add up to zero, which this module checks in integers. The supports push back with
//! whatever force it takes. The design's volume is `Σ |q| · (dx² + dy²)`, and a cheaper design is
//! a lower volume. The densities share a denominator, `scale`, so they can be any fractions.
//!
//! The volume is an upper bound on the least material that carries the loads: that much is enough.
//! A [field](crate::field) proves a lower bound.
//!
//! # What this leaves out
//!
//! This is the problem Michell posed in 1904 and the plastic layout optimization of engineering
//! practice solves: one load case, a material that yields at the same stress in tension and in
//! compression, and bars sized to their forces. A long bar in compression would buckle first, and
//! a real truss must carry more than one load. The README says more.

use crate::site::{Node, Site};
use crate::{Ratio, TrussError};
use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most joints a design may have.
pub const MAX_JOINTS: usize = 256;

/// The most bars a design may have.
pub const MAX_BARS: usize = 512;

/// The largest a design's `scale` may be.
pub const MAX_SCALE: u64 = 1 << 40;

/// The largest a bar's density may be, either way.
pub const MAX_DENSITY: i64 = 1 << 40;

/// A bar from joint `from` to joint `to`, numbers in the design's `joints`, with force density
/// `density / scale`: positive in tension, negative in compression.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Bar {
    pub from: u32,
    pub to: u32,
    pub density: i64,
}

/// A truss: joints at nodes of the grid, and bars between them.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Design {
    pub joints: Vec<Node>,
    pub bars: Vec<Bar>,
    /// The denominator of every bar's density.
    pub scale: u64,
}

impl Design {
    /// The design's volume, if it carries the site's loads, of a site that passed
    /// [`Site::check`].
    ///
    /// Every joint is a different node on the grid, every bar joins two different joints, and
    /// every load is at a joint. At every joint that is not a support, the bars' pulls and the
    /// load, both times the scale, add up to zero.
    ///
    /// It takes a step for each joint and each bar. The bounds on the site and the design keep
    /// every sum below 2^61, and the volume below 2^70.
    pub fn volume(&self, site: &Site) -> Result<Ratio, TrussError> {
        if self.scale == 0 || self.scale > MAX_SCALE {
            return Err(TrussError::Scale);
        }
        if self.joints.len() > MAX_JOINTS || self.bars.is_empty() || self.bars.len() > MAX_BARS {
            return Err(TrussError::DesignSize);
        }

        let mut used = Nodes::default();
        for joint in &self.joints {
            if !site.contains(joint) {
                return Err(TrussError::OffGrid);
            }
            if !used.insert(site.index(joint)) {
                return Err(TrussError::RepeatedJoint);
            }
        }
        if site
            .loads
            .iter()
            .any(|load| !used.contains(site.index(&load.node)))
        {
            return Err(TrussError::LoadNotCarried);
        }

        // The net force on each joint, times the scale: its load to start with, and then each
        // bar's pull.
        let scale = self.scale as i64;
        let mut net = vec![(0i64, 0i64); self.joints.len()];
        for (joint, net) in self.joints.iter().zip(net.iter_mut()) {
            if let Some(load) = site.load_at(joint) {
                *net = (scale * i64::from(load.fx), scale * i64::from(load.fy));
            }
        }

        let mut volume: u128 = 0;
        for bar in &self.bars {
            let (from, to) = (bar.from as usize, bar.to as usize);
            if from == to || from >= self.joints.len() || to >= self.joints.len() {
                return Err(TrussError::BarEnds);
            }
            if bar.density.unsigned_abs() > MAX_DENSITY.unsigned_abs() {
                return Err(TrussError::Density);
            }
            let (a, b) = (self.joints[from], self.joints[to]);
            let dx = i64::from(b.x) - i64::from(a.x);
            let dy = i64::from(b.y) - i64::from(a.y);

            // The bar pulls `a` toward `b`, and `b` toward `a`, equally.
            let (px, py) = (bar.density * dx, bar.density * dy);
            net[from].0 += px;
            net[from].1 += py;
            net[to].0 -= px;
            net[to].1 -= py;

            volume += u128::from(bar.density.unsigned_abs()) * (dx * dx + dy * dy) as u128;
        }

        for (joint, net) in self.joints.iter().zip(&net) {
            if *net != (0, 0) && !site.is_support(joint) {
                return Err(TrussError::Unbalanced);
            }
        }

        Ok(Ratio {
            num: volume,
            den: self.scale,
        })
    }
}

/// A set of the grid's nodes, by their [`Site::index`]: one bit for each.
#[derive(Default)]
struct Nodes([u32; crate::site::MAX_NODES as usize / 32]);

impl Nodes {
    /// Add `index`, returning whether it was new.
    fn insert(&mut self, index: usize) -> bool {
        let new = !self.contains(index);
        self.0[index / 32] |= 1 << (index % 32);
        new
    }

    fn contains(&self, index: usize) -> bool {
        self.0[index / 32] & (1 << (index % 32)) != 0
    }
}
