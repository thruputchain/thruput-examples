//! Factory for deterministic deployments of the canonical standard token.

#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

mod implementation;

pub use implementation::StandardTokenFactoryContract;
pub use standard_token_factory_if::{
    Amount, FactoryConfig, Name, StandardTokenClients, StandardTokenFactory,
    StandardTokenFactoryClient, Symbol, TokenCreated, TokenFactoryError,
};
