#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

pub mod cell;
mod implementation;
pub mod physics;
pub use implementation::*;

thruput_sdk::declare_mock_contract!();
