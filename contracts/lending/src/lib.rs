//! A single base asset lent against separately escrowed collateral.
#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod accounting;
pub mod oracle;

mod market;
pub use accounting::Error;
pub use market::*;
