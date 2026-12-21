//! A binary batch auction with independent settlement.
#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod engine;
pub use engine::*;
mod market;
pub use market::*;
