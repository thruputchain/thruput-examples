//! Trunk: a line a street pays for together. Each house pays an equal part of every segment it
//! uses, never more than it bid, and a house that will not pay its part is left off.
//!
//! Read in this order:
//!
//! 1. [`share`]: which houses the line reaches and what each pays, and why nobody gains by bidding
//!    anything but what a connection is worth to them.
//! 2. [`Trunk`]: the plan, the bids, settling and claiming, and which writes merge.
#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

thruput_sdk::declare_mock_contract!();

mod implementation;
pub mod share;

pub use implementation::*;
pub use share::{MAX_SEGMENTS, Outcome};
