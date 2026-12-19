#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;

thruput_sdk::declare_mock_contract!();

pub mod colley;
mod implementation;
pub use implementation::*;
