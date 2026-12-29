//! Drip: a time-weighted AMM. A constant-product pool whose long orders sell a sliver every second,
//! filled in closed form by whichever call next touches the pool.
//!
//! - [`curve`] is the arithmetic: what a stretch of time does to the pool, and the walk across the
//!   boundaries where orders end. It touches no storage.
//! - [`Drip`] is the contract. Every call first catches the pool up to its block's time. Every
//!   transaction in a block computes the same caught-up state from the same snapshot and writes
//!   the same values, which do not conflict; each then adds its own change, which merges.
//!
//! The [README](https://github.com/thruputchain/thruput-examples/blob/main/contracts/drip/README.md)
//! walks through an order, the closed form, and what the pool does and does not protect against.

#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

pub mod curve;
mod implementation;

pub use implementation::*;
