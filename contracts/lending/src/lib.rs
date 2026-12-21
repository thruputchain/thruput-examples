//! One lending portfolio backed by three independent reserves.
#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod accounting;
pub mod oracle;

mod market;
mod reserve;
pub use accounting::Error;
pub use market::*;
pub use reserve::ReserveView;
