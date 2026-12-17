//! A contest for the lightest truss that carries a load, where the chain checks every design, and
//! every proof that nothing lighter exists.
//!
//! Read [`site`], [`design`] and [`field`] first: they are pure, and a client runs them off the
//! chain before it submits anything. The contract is in `implementation.rs`.

#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

pub mod design;
pub mod field;
pub mod site;

mod implementation;

pub use implementation::*;

use core::cmp::Ordering;
use thruput_sdk::*;

thruput_sdk::declare_mock_contract!();

/// An exact non-negative number, `num / den`: a design's volume, or the bound a field proves.
///
/// Two are equal when their values are, whatever their denominators: `1/2` is `2/4`.
#[contract_type]
#[derive(Clone, Copy)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Ratio {
    pub num: u128,
    pub den: u64,
}

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> Ordering {
        // A volume's numerator is below 2^70 and a bound's below 2^55; a denominator is at most
        // 2^40. So each product is below 2^110, and comparing them compares the values.
        (self.num * u128::from(other.den)).cmp(&(other.num * u128::from(self.den)))
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ratio {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Ratio {}

#[contract_exception]
pub enum TrussError {
    /// The contest has not started.
    NotInitialized = 1,
    /// The contest has started already.
    AlreadyInitialized = 2,
    /// The terms are not ones a contest can run on: see `initialize`.
    InvalidTerms = 3,
    /// The contest has closed: it takes no more commitments or entries.
    Closed = 4,
    /// The contest has not closed yet.
    NotClosed = 5,
    /// The contest has paid out already.
    AlreadySettled = 6,
    /// No commitment to this entry, by this caller, from an earlier block.
    NotCommitted = 7,
    /// The entry would not take the record: it is not better than the record, nor as good and
    /// committed to first.
    NotARecord = 8,
    /// The grid has no nodes, or more than `MAX_NODES`.
    GridSize = 9,
    /// A node is not on the grid.
    OffGrid = 10,
    /// The site has no supports, more than `MAX_SUPPORTS`, or one twice.
    Supports = 11,
    /// The site has no loads, more than `MAX_LOADS`, two at one node, one on a support, or one
    /// that is zero or past `MAX_FORCE`.
    Loads = 12,
    /// A scale is zero, or a design's is past `MAX_SCALE`.
    Scale = 13,
    /// The design has no bars, more than `MAX_BARS`, or more joints than `MAX_JOINTS`.
    DesignSize = 14,
    /// Two joints of the design are at one node.
    RepeatedJoint = 15,
    /// A bar's end is not one of the design's joints, or both its ends are one joint.
    BarEnds = 16,
    /// A bar's force density is past `MAX_DENSITY`.
    Density = 17,
    /// A load is at a node where the design has no joint.
    LoadNotCarried = 18,
    /// The forces at a joint that is not a support do not add up to zero.
    Unbalanced = 19,
    /// The field does not give two moves, across and up, for every node of the grid.
    FieldSize = 20,
    /// The field moves a support.
    SupportMoves = 21,
    /// The loads do no positive work through the field, so it proves nothing.
    NothingProven = 22,
    /// The field stretches or squeezes some pair of nodes by more than it may: see `Field::check`.
    Overstrained = 23,
}
