//! Token contract interface and implementation

#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

// A trait describing the contract interface
mod interface {
    pub use thruput_token_controls_if::{
        ClawbackEvent, TokenBurn, TokenBurnClient, TokenClawback, TokenClawbackClient,
    };
    pub use thruput_token_if::*;

    #[cfg(feature = "metadata")]
    pub use thruput_token_metadata_if::*;

    #[cfg(feature = "permit")]
    pub use thruput_token_permit_if::*;
}

// A client stub that provides the interface via cross-contract calls
pub use interface::TokenClient;

// Destruction lives in extensions: holders burn what they hold (or hold an
// allowance for) through `TokenBurn`; the administrator forces a burn from
// any holder through `TokenClawback`.
pub use interface::{
    ClawbackEvent, TokenBurn, TokenBurnClient, TokenClawback, TokenClawbackClient,
};

#[cfg(feature = "metadata")]
pub use interface::TokenMetadataClient;

#[cfg(feature = "permit")]
pub use interface::{
    DeleteAllowanceGrant, DeleteAllowanceRequest, PermitGrant, PermitRequest, TokenPermit,
    TokenPermitClient, TokenPermitError,
};

// An implementation of the contract interface
mod implementation;

// The actual implementation, exposed for use in tests
pub use implementation::TokenContract;

// Re-export the Token trait so tests can write `dyn token::Token`, and its
// error so they can name what a refused call throws.
pub use interface::{Token, TokenError};

pub use implementation::{ExampleInit, ExampleInitClient};

#[cfg(feature = "metadata")]
pub use implementation::{MetadataInit, MetadataInitClient};

pub use thruput_token_if::TokenMintClient;

#[cfg(feature = "remote")]
pub use implementation::ExampleInitRemote;
