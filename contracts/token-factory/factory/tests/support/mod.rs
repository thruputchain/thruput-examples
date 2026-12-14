// Each integration-test crate imports this shared fixture but uses a different subset.
#![allow(dead_code)]

use standard_token_factory::{
    Amount, FactoryConfig, Name, StandardTokenClients, StandardTokenFactoryClient, Symbol,
};
use thruput_sdk::*;
use thruput_token_if::TokenClient;

pub const ROOT: ContractAddress = ContractAddress::new([0x10; 32]);
pub const ADMIN: ContractAddress = ContractAddress::new([0x20; 32]);
pub const HOLDER: ContractAddress = ContractAddress::new([0x30; 32]);
pub const OTHER_HOLDER: ContractAddress = ContractAddress::new([0x31; 32]);
pub const TREASURY: ContractAddress = ContractAddress::new([0x40; 32]);
pub const FACTORY_NONCE: DeployNonce = DeployNonce::new(SHA256Hash::new([0x51; 32]));
pub const NATIVE_NONCE: DeployNonce = DeployNonce::new(SHA256Hash::new([0x52; 32]));
pub const WALLET: ContractAddress = ContractAddress::new([0x53; 32]);
pub const TOKEN_NONCE: SHA256Hash = SHA256Hash::new([0x61; 32]);
pub const REQUIRED_FUNDING: Amount = 100;
pub const FEE: Amount = 25;

#[derive(Clone)]
pub struct Creation {
    pub nonce: SHA256Hash,
    pub administrator: ContractAddress,
    pub name: Name,
    pub symbol: Symbol,
    pub decimals: u32,
    pub initial_holder: ContractAddress,
    pub initial_supply: Amount,
}

impl Default for Creation {
    fn default() -> Self {
        Self {
            nonce: TOKEN_NONCE,
            administrator: ADMIN,
            name: "Standard Token".try_into().unwrap(),
            symbol: "STD".try_into().unwrap(),
            decimals: 9,
            initial_holder: HOLDER,
            initial_supply: 1_000,
        }
    }
}

pub struct Setup {
    pub env: TestEnvironmentHandle,
    pub factory: Address<StandardTokenFactoryClient>,
    pub wallet: ContractAddress,
    pub native_token: Address<TokenClient>,
    pub token_hash: ContractHash<StandardTokenClients>,
    pub fee: Amount,
    pub fee_recipient: Option<ContractAddress>,
}

#[derive(Debug, PartialEq, Eq, ReadXDR, WriteXDR)]
#[xdrs(crate = "::thruput_sdk::__xdrs")]
pub struct NativeState {
    pub wallet: Amount,
    pub predicted: Amount,
    pub treasury: Amount,
    pub factory: Amount,
    pub allowance: Amount,
}

pub fn setup(fee: Amount, recipient: Option<ContractAddress>) -> Setup {
    setup_with_token(fee, recipient, |env| {
        ContractHash::of_mock(&standard_token::register_mock_contract(env))
    })
}

pub fn setup_with_token(
    fee: Amount,
    recipient: Option<ContractAddress>,
    register_token: impl FnOnce(&TestEnvironmentHandle) -> ContractHash<StandardTokenClients>,
) -> Setup {
    let env = TestEnvironment::no_cost();
    let native_hash =
        ContractHash::<TokenClient>::of_mock(&standard_token::register_mock_contract(&env));
    let token_hash = register_token(&env);
    let factory_hash = ContractHash::<StandardTokenFactoryClient>::of_mock(
        &standard_token_factory::register_mock_contract(&env),
    );

    let result = env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            let native_token = native_hash.deploy(&NATIVE_NONCE);
            let factory = factory_hash.deploy(&FACTORY_NONCE);

            let native = native_token.client();
            standard_token::ExampleInitClient::new(&native_token).initialize(&ROOT);
            thruput_token_if::TokenMintClient::new(&native_token).mint(&ROOT, 1_000_000);
            native.transfer(&WALLET, 100_000);

            factory.client().initialize(FactoryConfig {
                token_code_hash: token_hash,
                required_token_funding: REQUIRED_FUNDING,
                native_token,
                creation_fee: fee,
                fee_recipient: recipient,
            });
            (native_token, factory)
        })
    });
    result.assert_success();
    let (native_token, factory) = result.assert_return_as();
    env.advance_block();

    Setup {
        env,
        factory,
        wallet: WALLET,
        native_token,
        token_hash,
        fee,
        fee_recipient: recipient,
    }
}

pub fn predict(setup: &Setup, creation: &Creation) -> Address<StandardTokenClients> {
    let wallet = setup.wallet;
    let factory = setup.factory;
    let nonce = creation.nonce;
    let result = setup.env.transact(|tx| {
        tx.call(&ROOT)
            .run(|| factory.client().predict_token(&wallet, &nonce))
    });
    result.assert_success();
    result.assert_return_as()
}

pub fn fund(setup: &Setup, predicted: &ContractAddress, amount: Amount) {
    let wallet = setup.wallet;
    let native_token = setup.native_token;
    let result = setup.env.transact(|tx| {
        tx.call(&wallet)
            .run(|| native_token.client().transfer(predicted, amount))
    });
    result.assert_success();
    setup.env.advance_block();
}

pub fn adjust_allowance(setup: &Setup, difference: i128) {
    let wallet = setup.wallet;
    let native_token = setup.native_token;
    let factory = setup.factory;
    let result = setup.env.transact(|tx| {
        tx.call(&wallet)
            .run(|| native_token.client().adjust_allowance(&factory, difference))
    });
    result.assert_success();
    setup.env.advance_block();
}

pub fn create(setup: &Setup, creation: &Creation) -> TransactResult {
    let wallet = setup.wallet;
    let factory = setup.factory;
    let creation = creation.clone();
    setup.env.transact(|tx| {
        tx.call(&wallet).run(|| {
            factory.client().create_token(
                &creation.nonce,
                &creation.administrator,
                creation.name,
                creation.symbol,
                creation.decimals,
                &creation.initial_holder,
                creation.initial_supply,
            )
        })
    })
}

pub fn fund_and_create(setup: &Setup, creation: &Creation, funding: Amount) -> TransactResult {
    let wallet = setup.wallet;
    let native_token = setup.native_token;
    let factory = setup.factory;
    let creation = creation.clone();
    setup.env.transact(|tx| {
        tx.call(&wallet).run(|| {
            native_token.client().transfer(
                &factory.client().predict_token(&wallet, &creation.nonce),
                funding,
            );
            factory.client().create_token(
                &creation.nonce,
                &creation.administrator,
                creation.name,
                creation.symbol,
                creation.decimals,
                &creation.initial_holder,
                creation.initial_supply,
            )
        })
    })
}

pub fn native_state(setup: &Setup, predicted: &ContractAddress) -> NativeState {
    let native_token = setup.native_token;
    let wallet = setup.wallet;
    let factory = setup.factory;
    let predicted = *predicted;
    let result = setup.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            let native = native_token.client();
            NativeState {
                wallet: native.get_balance_of(&wallet),
                predicted: native.get_balance_of(&predicted),
                treasury: native.get_balance_of(&TREASURY),
                factory: native.get_balance_of(&factory),
                allowance: native.allowance(&wallet, &factory),
            }
        })
    });
    result.assert_success();
    result.assert_return_as()
}
