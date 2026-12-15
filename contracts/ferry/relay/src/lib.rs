#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;
thruput_sdk::declare_mock_contract!();

pub mod bitcoin;
mod implementation;
pub use implementation::*;
