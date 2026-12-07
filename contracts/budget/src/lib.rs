#![cfg_attr(not(feature = "dev"), no_std)]

mod bucket;
mod implementation;
pub use bucket::{Limit, refill};
pub use implementation::*;

thruput_sdk::declare_mock_contract!();
