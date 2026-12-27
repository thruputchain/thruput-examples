//! A residency match: deferred acceptance over sealed rank lists, run by anyone, in any order.
#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

mod implementation;
pub use implementation::*;

thruput_sdk::declare_mock_contract!();
