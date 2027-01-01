//! Relay: an assembly where a member who does not vote hands its vote on, to the nearest of the
//! delegates it ranks who can carry it, and where nobody can switch a vote they carry at the last
//! minute.
//!
//! Read in this order:
//!
//! 1. [`delegation`]: whose vote each member's weight follows, and why a shorter chain wins.
//! 2. [`Relay`]: the roster, motions and their freeze, votes and late votes, and the tally.
#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

thruput_sdk::declare_mock_contract!();

pub mod delegation;
mod implementation;

pub use delegation::{MAX_OPTIONS, MAX_RANKS, MIN_OPTIONS, Outcome, Seat};
pub use implementation::*;
