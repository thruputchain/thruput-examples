//! One binary question, with ERC20 collateral and fully funded limit bids.
#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

mod market;
pub use market::*;
