//! Factory-specific standard token initialization.

use thruput_sdk::{ContractAddress, contract};
use thruput_token_if::{Amount, TokenError};
use thruput_token_metadata_if::{Name, Symbol};

/// Initialization entrypoint used by a standard token factory immediately
/// after child deployment.
#[contract(client = StandardTokenInitializerClient, throws = TokenError)]
pub trait StandardTokenInitializer {
    /// Initializes token metadata, administration, and initial supply once.
    fn initialize_from_factory(
        &mut self,
        administrator: &ContractAddress,
        name: Name,
        symbol: Symbol,
        decimals: u32,
        initial_holder: &ContractAddress,
        initial_supply: Amount,
    );
}
