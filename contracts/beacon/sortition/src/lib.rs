#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

thruput_sdk::declare_mock_contract!();

mod implementation;
pub mod shuffle;

pub use implementation::*;
