#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod bf;
mod implementation;
pub mod leaderboard;
pub use implementation::*;
