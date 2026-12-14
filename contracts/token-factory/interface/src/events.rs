//! Standard token factory events.

use thruput_sdk::{Address, ContractAddress, ContractHash, Event};
use thruput_token_if::Amount;
use thruput_token_metadata_if::{Name, Symbol};

use crate::StandardTokenClients;

/// Canonical discovery and provenance record for a factory-created token.
#[derive(Event, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct TokenCreated {
    /// Newly deployed standard token address.
    #[topic]
    pub token: Address<StandardTokenClients>,
    /// Immediate wallet caller that requested creation.
    #[topic]
    pub creator: ContractAddress,
    /// Token administrator selected by the creator.
    pub administrator: ContractAddress,
    /// Address receiving the initial supply.
    pub initial_holder: ContractAddress,
    /// Amount minted during initialization.
    pub initial_supply: Amount,
    /// Optional display name.
    pub name: Name,
    /// Optional display symbol.
    pub symbol: Symbol,
    /// Optional display precision.
    pub decimals: u32,
    /// Immutable token artifact hash deployed by the factory.
    pub token_code_hash: ContractHash<StandardTokenClients>,
}
