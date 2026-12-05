#![cfg_attr(not(feature = "dev"), no_std)]

pub mod log2;
pub mod serum;

mod implementation;
pub use implementation::*;

thruput_sdk::declare_mock_contract!();
