//! Metadata-enabled Token used by the standard token factory.
//!
//! This contract deliberately inherits the Thruput Token behavior: amounts
//! are signed and bounded by `0..=i128::MAX`, allowance events contain a signed
//! delta, and successful zero-value Token operations still emit their standard
//! events. Destruction lives in the `TokenBurn` (holder) and `TokenClawback`
//! (administrator) extensions.
//! The native token is protocol-managed rather than an instance of this contract, so
//! native funding, fees, and protocol-level native-token behavior are outside this ABI.

#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

mod implementation;

pub use implementation::{Config, TokenContract};
pub use standard_token_factory_if::{StandardTokenInitializer, StandardTokenInitializerClient};
pub use thruput_token_controls_if::{
    ClawbackEvent, TokenBurn, TokenBurnClient, TokenClawback, TokenClawbackClient,
};
pub use thruput_token_if::{
    AllowanceChangeEvent, AllowanceDeleteEvent, Amount, BurnEvent, CONTRACT_ADDR_ZERO, Difference,
    MintEvent, Token, TokenClient, TokenError, TransferEvent,
};
pub use thruput_token_metadata_if::{Name, Symbol, TokenMetadata, TokenMetadataClient};

#[cfg(feature = "dev")]
pub use implementation::{allowance_storage_key, balance_storage_key};

pub use implementation::{ExampleInit, ExampleInitClient};

pub use implementation::{MetadataInit, MetadataInitClient};

pub use thruput_token_if::TokenMintClient;
