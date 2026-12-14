use crate::model::Model;
use thruput_sdk::*;
use thruput_token_if::*;
use token::{TokenBurnClient, TokenClawbackClient};

#[cfg(feature = "metadata")]
mod metadata {
    pub use thruput_token_metadata_if::*;

    pub const TOKEN_NAME: &str = "Test Token";
    pub const TOKEN_SYMBOL: &str = "TEST-TOK";
    pub const TOKEN_DECIMALS: u32 = 18;
}
#[cfg(feature = "metadata")]
use metadata::*;

hash_ident! { static TEST_NONCE: DeployNonce;  }
hash_ident! { static OTHER_ADMIN_NONCE: DeployNonce; }
hash_ident! { static OTHER: ContractAddress; }

/// The interfaces of the token under test.
#[cfg(not(feature = "metadata"))]
pub type Token = (TokenClient, TokenBurnClient, TokenClawbackClient);
#[cfg(feature = "metadata")]
pub type Token = (
    TokenClient,
    TokenBurnClient,
    TokenClawbackClient,
    TokenMetadataClient,
);

pub fn token_test_setup(code: &ContractHash<Token>) -> Address<Token> {
    // Deploy the target contract
    code.deploy(&TEST_NONCE)
}

/// Test the logic of a Token contract
pub fn token_test(deployed_addr: &Address<Token>) -> Model {
    let owner = get_current_address();
    let other = &OTHER;

    let mut m = Model::default();
    m.initialize(&owner);

    let client = TokenClient::at(deployed_addr);
    let burn_client = TokenBurnClient::at(deployed_addr);
    let clawback_client = TokenClawbackClient::at(deployed_addr);

    #[cfg(feature = "metadata")]
    {
        let client_meta = TokenMetadataClient::at(deployed_addr);
        token::MetadataInitClient::new(deployed_addr).initialize(
            &owner,
            TOKEN_NAME.try_into().unwrap(),
            TOKEN_SYMBOL.try_into().unwrap(),
            TOKEN_DECIMALS,
        );

        let name = client_meta.name();
        let symbol = client_meta.symbol();

        assert_eq!(TOKEN_NAME, name.as_str());
        assert_eq!(TOKEN_SYMBOL, symbol.as_str());
        assert_eq!(TOKEN_DECIMALS, client_meta.decimals());

        println!("Using token: {TOKEN_NAME} ({TOKEN_SYMBOL}; {TOKEN_DECIMALS} decimals)");
    }

    #[cfg(not(feature = "metadata"))]
    token::ExampleInitClient::new(deployed_addr).initialize(&owner);

    // Mint (an amount != 100, so a hardcoded event amount can't hide)
    let amt = 101;
    TokenMintClient::new(deployed_addr).mint(&owner, amt);
    m.mint(&owner, amt);

    // A negative amount is refused before anything else is checked
    assert_eq!(
        TokenMintClient::new(deployed_addr)
            .try_mint(&owner, -1)
            .unwrap_err()
            .try_as(),
        Some(TokenError::NegativeAmount)
    );

    // Burn our own tokens
    let amt = 50;
    burn_client.burn(amt);
    m.clawback(&owner, amt);

    {
        // Burn too much
        let amt = 60;
        assert!(m.balances[&owner] < amt);
        assert_eq!(
            burn_client.try_burn(amt).unwrap_err().try_as(),
            Some(TokenError::TooLarge)
        );
    }

    // Transfer
    let amt = 25;
    client.transfer(other, amt);
    m.transfer(other, amt);

    {
        // Transfer too much
        assert!(m.balances[&owner] < 1000);
        assert_eq!(
            client.try_transfer(other, 1000).unwrap_err().try_as(),
            Some(TokenError::TooLarge)
        );
    }

    // Force a burn from another address: the administrator's clawback
    let amt = 5;
    clawback_client.clawback(other, amt);
    m.clawback(other, amt);

    // Approve spending by "other"
    let amt = 17;
    client.adjust_allowance(other, amt);
    m.adjust_allowance(other, amt);

    // Withdraw too much approval
    assert_eq!(
        client
            .try_adjust_allowance(other, -20)
            .unwrap_err()
            .try_as(),
        Some(TokenError::TooLarge)
    );

    // Withdraw some approval
    let amt = 10;
    client.adjust_allowance(other, -amt);
    m.adjust_allowance(other, -amt);

    // Grant some more
    let amt = 3;
    client.adjust_allowance(other, amt);
    m.adjust_allowance(other, amt);

    // Revoke the allowance entirely; the amount removed is reported
    client.delete_allowance(other);
    m.delete_allowance(other);
    assert_eq!(client.allowance(&owner, other), 0);

    // A nonzero balance can't be deleted ...
    let balance = m.balances[&owner];
    assert!(balance > 0);
    assert_eq!(
        client.try_delete_balance().unwrap_err().try_as(),
        Some(TokenError::BalanceNotZero)
    );

    // ... but an emptied one can, and reads as zero afterwards
    client.transfer(other, balance);
    m.transfer(other, balance);
    client.delete_balance();
    assert_eq!(client.get_balance(), 0);

    // Check client state against the model
    m.check(&client);

    m
}

/// Test the administrator checks: initialization happens once, and only the
/// configured administrator can mint or claw back.
pub fn token_admin_test(code: &ContractHash<Token>, deployed_addr: &Address<Token>) {
    let caller = get_current_address();

    // `deployed_addr` is already initialized by `token_test`
    assert_eq!(
        token::ExampleInitClient::new(deployed_addr)
            .try_initialize(&caller)
            .unwrap_err()
            .try_as(),
        Some(TokenError::AlreadyInitialized)
    );

    // A second token administered by another address refuses this caller
    let token = code.deploy(&OTHER_ADMIN_NONCE);
    let client = TokenMintClient::new(&token);
    token::ExampleInitClient::new(&token).initialize(&OTHER);
    assert_eq!(
        client.try_mint(&caller, 1).unwrap_err().try_as(),
        Some(TokenError::MustBeContractOwner)
    );
    assert_eq!(
        TokenClawbackClient::at(&token)
            .try_clawback(&OTHER, 1)
            .unwrap_err()
            .try_as(),
        Some(TokenError::MustBeContractOwner)
    );
}
