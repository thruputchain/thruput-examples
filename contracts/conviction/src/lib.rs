#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod growth;
mod implementation;
pub mod threshold;
pub use implementation::*;
