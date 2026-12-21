//! One ERC721 collection and its paid sale.
#![cfg_attr(not(feature = "dev"), no_std)]

extern crate alloc;
thruput_sdk::declare_mock_contract!();

mod implementation;
pub use implementation::*;
