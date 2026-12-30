//! Jukebox: a music subscription that pays each listener's fee to the artists that listener
//! played, and to no one else.
//!
//! Read in this order:
//!
//! 1. [`split`]: how one listener's fee is divided among the artists they played, exactly.
//! 2. [`Jukebox`]: subscribing, playing, settling and withdrawing, and which writes merge.
#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

thruput_sdk::declare_mock_contract!();

mod implementation;
pub mod split;

pub use implementation::*;
