//! Where a truss stands: a grid of nodes it may have joints at, the supports it rests on, and the
//! loads it must carry.
//!
//! Lengths are in grid units and forces in whole units, so that every check in this crate is
//! exact, in integers.

use crate::TrussError;
use alloc::vec::Vec;
use thruput_sdk::*;

/// The most nodes a grid may have. Checking a field takes a step for every pair of nodes: about
/// half a million at this size. See [`Field::check`](crate::field::Field::check).
pub const MAX_NODES: u32 = 1024;

/// The most supports a site may have.
pub const MAX_SUPPORTS: usize = 8;

/// The most loads a site may have.
pub const MAX_LOADS: usize = 8;

/// The largest a load may be across, or up or down.
pub const MAX_FORCE: i32 = 1 << 20;

/// A node of the grid: `x` across, from 0 to the width less one, and `y` up, from 0 to the height
/// less one.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Node {
    pub x: u32,
    pub y: u32,
}

/// A force the truss must carry at a node: `fx` across and `fy` up. A weight pulls down, so its
/// `fy` is negative.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Load {
    pub node: Node,
    pub fx: i32,
    pub fy: i32,
}

/// What a contest asks for: a truss that carries `loads` to `supports`, with its joints at nodes
/// of a `width` by `height` grid, made of as little material as possible.
///
/// A support is a pin. It holds its node still, against a force in any direction.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Site {
    pub width: u32,
    pub height: u32,
    pub supports: Vec<Node>,
    pub loads: Vec<Load>,
}

impl Site {
    /// Whether a contest can run on the site: a grid of 1 to [`MAX_NODES`] nodes, 1 to
    /// [`MAX_SUPPORTS`] supports at different nodes, and 1 to [`MAX_LOADS`] loads at different
    /// nodes, none on a support, none zero, and none past [`MAX_FORCE`]. All on the grid.
    ///
    /// These bounds are what keep the arithmetic of designs and fields within 64 bits.
    pub fn check(&self) -> Result<(), TrussError> {
        let nodes = u64::from(self.width) * u64::from(self.height);
        if nodes == 0 || nodes > u64::from(MAX_NODES) {
            return Err(TrussError::GridSize);
        }

        let supports = &self.supports;
        if supports.is_empty() || supports.len() > MAX_SUPPORTS {
            return Err(TrussError::Supports);
        }
        for (i, support) in supports.iter().enumerate() {
            if !self.contains(support) {
                return Err(TrussError::OffGrid);
            }
            if supports[..i].contains(support) {
                return Err(TrussError::Supports);
            }
        }

        let loads = &self.loads;
        if loads.is_empty() || loads.len() > MAX_LOADS {
            return Err(TrussError::Loads);
        }
        for (i, load) in loads.iter().enumerate() {
            if !self.contains(&load.node) {
                return Err(TrussError::OffGrid);
            }
            let repeated = loads[..i].iter().any(|other| other.node == load.node);
            let zero = load.fx == 0 && load.fy == 0;
            let large = load.fx.unsigned_abs() > MAX_FORCE.unsigned_abs()
                || load.fy.unsigned_abs() > MAX_FORCE.unsigned_abs();
            if repeated || zero || large || self.is_support(&load.node) {
                return Err(TrussError::Loads);
            }
        }
        Ok(())
    }

    /// How many nodes the grid has.
    pub fn nodes(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Whether `node` is on the grid.
    pub fn contains(&self, node: &Node) -> bool {
        node.x < self.width && node.y < self.height
    }

    /// Where `node` comes in the grid's nodes, row by row from the bottom: `y * width + x`.
    pub fn index(&self, node: &Node) -> usize {
        node.y as usize * self.width as usize + node.x as usize
    }

    /// Whether `node` is a support.
    pub fn is_support(&self, node: &Node) -> bool {
        self.supports.contains(node)
    }

    /// The load at `node`, if there is one.
    pub fn load_at(&self, node: &Node) -> Option<&Load> {
        self.loads.iter().find(|load| load.node == *node)
    }
}
