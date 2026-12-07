#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod curve;
mod implementation;
pub mod ristretto;
pub use implementation::*;
