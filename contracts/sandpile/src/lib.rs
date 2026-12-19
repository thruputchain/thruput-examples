#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod grid;
mod implementation;
pub use implementation::*;
