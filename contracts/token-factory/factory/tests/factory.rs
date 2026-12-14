use standard_token::TokenClawbackClient;
use standard_token::TokenMetadataClient;
use standard_token_factory::*;
use standard_token_factory_if::predicted_token;
use thruput_sdk::call::RawCallError;
use thruput_sdk::*;
use thruput_token_if::{CONTRACT_ADDR_ZERO, MintEvent, TokenClient, TokenError};

const ROOT: ContractAddress = ContractAddress::new([0x10; 32]);
const ADMIN: ContractAddress = ContractAddress::new([0x20; 32]);
const HOLDER: ContractAddress = ContractAddress::new([0x30; 32]);
const RECEIVER: ContractAddress = ContractAddress::new([0x40; 32]);
const SPENDER: ContractAddress = ContractAddress::new([0x50; 32]);
const FACTORY_NONCE: DeployNonce = DeployNonce::new(SHA256Hash::new([0x61; 32]));
const NATIVE_NONCE: DeployNonce = DeployNonce::new(SHA256Hash::new([0x62; 32]));
const WALLET: ContractAddress = ContractAddress::new([0x63; 32]);
const SECOND_WALLET: ContractAddress = ContractAddress::new([0x64; 32]);
const TOKEN_NONCE: SHA256Hash = SHA256Hash::new([0x71; 32]);
const SECOND_TOKEN_NONCE: SHA256Hash = SHA256Hash::new([0x72; 32]);
const MAX_SUPPLY_NONCE: SHA256Hash = SHA256Hash::new([0x73; 32]);
const REQUIRED_FUNDING: Amount = 100;

struct Setup {
    env: TestEnvironmentHandle,
    factory: Address<StandardTokenFactoryClient>,
    wallet: ContractAddress,
    native_token: Address<TokenClient>,
    token_hash: ContractHash<StandardTokenClients>,
    config: FactoryConfig,
}

fn config(
    token_hash: ContractHash<StandardTokenClients>,
    native_token: Address<TokenClient>,
) -> FactoryConfig {
    FactoryConfig {
        token_code_hash: token_hash,
        required_token_funding: REQUIRED_FUNDING,
        native_token,
        creation_fee: 0,
        fee_recipient: None,
    }
}

fn setup() -> Setup {
    let env = TestEnvironment::no_cost();
    let token_hash = ContractHash::<StandardTokenClients>::of_mock(
        &standard_token::register_mock_contract(&env),
    );
    let factory_hash = factory_code(&env);

    let deployed = env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            // The native token here is a standard token too, used only through `Token`.
            let native_token: Address<TokenClient> = token_hash.deploy(&NATIVE_NONCE).narrow();
            let factory = factory_hash.deploy(&FACTORY_NONCE);

            let native = native_token.client();
            standard_token::ExampleInitClient::new(&native_token).initialize(&ROOT);
            thruput_token_if::TokenMintClient::new(&native_token).mint(&ROOT, 100_000);
            native.transfer(&WALLET, 10_000);

            let factory_config = config(token_hash, native_token);
            factory.client().initialize(factory_config);
            (native_token, factory, factory_config)
        })
    });
    deployed.assert_success();
    let (native_token, factory, factory_config) = deployed.assert_return_as();
    env.advance_block();

    Setup {
        env,
        factory,
        wallet: WALLET,
        native_token,
        token_hash,
        config: factory_config,
    }
}

fn predict(
    setup: &Setup,
    wallet: &ContractAddress,
    nonce: &SHA256Hash,
) -> Address<StandardTokenClients> {
    let factory = setup.factory;
    let result = setup.env.transact(|tx| {
        tx.call(&ROOT)
            .run(|| factory.client().predict_token(wallet, nonce))
    });
    result.assert_success();
    result.assert_return_as()
}

fn fund(setup: &Setup, wallet: &ContractAddress, token: &ContractAddress, amount: Amount) {
    let native_token = setup.native_token;
    let result = setup.env.transact(|tx| {
        tx.call(wallet)
            .run(|| native_token.client().transfer(token, amount))
    });
    result.assert_success();
    setup.env.advance_block();
}

#[expect(
    clippy::too_many_arguments,
    reason = "the helper mirrors the fixed factory creation ABI"
)]
fn create(
    setup: &Setup,
    wallet: &ContractAddress,
    nonce: &SHA256Hash,
    administrator: &ContractAddress,
    name: Name,
    symbol: Symbol,
    decimals: u32,
    initial_holder: &ContractAddress,
    initial_supply: Amount,
) -> TransactResult {
    let factory = setup.factory;
    setup.env.transact(|tx| {
        tx.call(wallet).run(|| {
            factory.client().create_token(
                nonce,
                administrator,
                name,
                symbol,
                decimals,
                initial_holder,
                initial_supply,
            )
        })
    })
}

fn assert_factory_error(result: &TransactResult, expected: TokenFactoryError) {
    result.assert_abort();
    result.assert_no_events();
    match into_root_call_result::<ContractAddress>(result) {
        Err(RawCallError::Exception(error)) => {
            assert_eq!(error.try_as::<TokenFactoryError>(), Some(expected));
        }
        other => panic!("expected factory error {expected:?}, got {other:?}"),
    }
}

fn assert_init_error(result: &TransactResult, expected: TokenFactoryError) {
    result.assert_abort();
    result.assert_no_events();
    match into_root_call_result::<()>(result) {
        Err(RawCallError::Exception(error)) => {
            assert_eq!(error.try_as::<TokenFactoryError>(), Some(expected));
        }
        other => panic!("expected factory error {expected:?}, got {other:?}"),
    }
}

fn assert_token_error(result: &TransactResult, expected: TokenError) {
    result.assert_abort();
    result.assert_no_events();
    match into_root_call_result::<()>(result) {
        Err(RawCallError::Exception(error)) => {
            assert_eq!(error.try_as::<TokenError>(), Some(expected));
        }
        other => panic!("expected Token error {expected:?}, got {other:?}"),
    }
}

fn factory_code(env: &TestEnvironmentHandle) -> ContractHash<StandardTokenFactoryClient> {
    ContractHash::of_mock(&standard_token_factory::register_mock_contract(env))
}

fn deploy_bare_factory(
    env: &TestEnvironmentHandle,
    factory_hash: &ContractHash<StandardTokenFactoryClient>,
    nonce_byte: u8,
) -> Address<StandardTokenFactoryClient> {
    let result = env.transact(|tx| {
        tx.call(&ROOT)
            .run(|| factory_hash.deploy(&DeployNonce::new(SHA256Hash::new([nonce_byte; 32]))))
    });
    result.assert_success();
    let factory = result.assert_return_as();
    env.advance_block();
    factory
}

#[test]
fn initialization_validates_configuration_and_exposes_immutable_views() {
    let env = TestEnvironment::no_cost();
    let factory_hash = factory_code(&env);
    let valid = config(
        ContractHash::new(SHA256Hash::new([0x81; 32])),
        ContractAddress::new([0x82; 32]).into(),
    );

    let invalid = [
        FactoryConfig {
            token_code_hash: ContractHash::default(),
            ..valid
        },
        FactoryConfig {
            native_token: (*CONTRACT_ADDR_ZERO).into(),
            ..valid
        },
        FactoryConfig {
            required_token_funding: 0,
            ..valid
        },
        FactoryConfig {
            required_token_funding: -1,
            ..valid
        },
        FactoryConfig {
            fee_recipient: Some(ContractAddress::new([0x83; 32])),
            ..valid
        },
    ];

    for (index, invalid_config) in invalid.into_iter().enumerate() {
        let factory = deploy_bare_factory(&env, &factory_hash, 0x90 + index as u8);
        let rejected = env.transact(|tx| {
            tx.call(&ROOT)
                .run(|| factory.client().initialize(invalid_config))
        });
        assert_init_error(&rejected, TokenFactoryError::InvalidConfig);

        let accepted = env.transact(|tx| tx.call(&ROOT).run(|| factory.client().initialize(valid)));
        accepted.assert_success();
        env.advance_block();
    }

    let factory = deploy_bare_factory(&env, &factory_hash, 0xa0);
    env.transact(|tx| tx.call(&ROOT).run(|| factory.client().initialize(valid)))
        .assert_success();
    env.advance_block();

    let views = env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            let client = factory.client();
            (
                client.config(),
                client.required_token_funding(),
                client.creation_fee(),
            )
        })
    });
    views.assert_success();
    assert_eq!(
        views.assert_return_as::<(FactoryConfig, Amount, Amount)>(),
        (valid, REQUIRED_FUNDING, 0)
    );

    let repeated = env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            factory.client().initialize(FactoryConfig {
                token_code_hash: ContractHash::default(),
                ..valid
            })
        })
    });
    assert_init_error(&repeated, TokenFactoryError::AlreadyInitialized);
}

#[test]
fn identical_same_block_initializations_commit_exactly_once() {
    let env = TestEnvironment::no_cost();
    let factory_hash = factory_code(&env);
    let factory = deploy_bare_factory(&env, &factory_hash, 0xa1);
    let config = config(
        ContractHash::new(SHA256Hash::new([0xa2; 32])),
        ContractAddress::new([0xa3; 32]).into(),
    );
    let mut tx_a = env.transaction().build();
    let mut tx_b = env.transaction().build();

    tx_a.call(&ROOT)
        .run(|| factory.client().initialize(config))
        .assert_success();
    tx_b.call(&ADMIN)
        .run(|| factory.client().initialize(config))
        .assert_success();

    assert_eq!(tx_a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(matches!(
        tx_b.try_commit_transaction(),
        TryCommitResult::TxNonDeterministicError(_)
    ));
    drop(tx_a);
    drop(tx_b);
    env.advance_block();

    let stored = env.transact(|tx| tx.call(&ROOT).run(|| factory.client().config()));
    stored.assert_success();
    assert_eq!(stored.assert_return_as::<FactoryConfig>(), config);
}

#[test]
fn prediction_uses_factory_wallet_nonce_and_configured_hash() {
    let setup = setup();
    let predicted = predict(&setup, &setup.wallet, &TOKEN_NONCE);
    let expected = setup.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            predicted_token(
                &setup.factory,
                &setup.wallet,
                &TOKEN_NONCE,
                &setup.token_hash,
            )
        })
    });
    expected.assert_success();
    assert_eq!(
        predicted,
        expected.assert_return_as::<Address<StandardTokenClients>>()
    );

    assert_ne!(predicted, predict(&setup, &SECOND_WALLET, &TOKEN_NONCE));
    assert_ne!(
        predicted,
        predict(&setup, &setup.wallet, &SECOND_TOKEN_NONCE)
    );
}

#[test]
fn token_validation_and_funding_fail_before_deployment_and_can_be_retried() {
    let setup = setup();

    for (administrator, holder, supply) in [
        (*CONTRACT_ADDR_ZERO, HOLDER, 1),
        (ADMIN, *CONTRACT_ADDR_ZERO, 1),
        (ADMIN, HOLDER, -1),
    ] {
        let rejected = create(
            &setup,
            &setup.wallet,
            &TOKEN_NONCE,
            &administrator,
            "Test".try_into().unwrap(),
            "T".try_into().unwrap(),
            7,
            &holder,
            supply,
        );
        assert_factory_error(&rejected, TokenFactoryError::InvalidTokenConfig);
    }

    let predicted = predict(&setup, &setup.wallet, &TOKEN_NONCE);
    fund(&setup, &setup.wallet, &predicted, REQUIRED_FUNDING - 1);
    let underfunded = create(
        &setup,
        &setup.wallet,
        &TOKEN_NONCE,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        1,
    );
    assert_factory_error(&underfunded, TokenFactoryError::InsufficientTokenFunding);

    fund(&setup, &setup.wallet, &predicted, 1);
    let retried = create(
        &setup,
        &setup.wallet,
        &TOKEN_NONCE,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        1,
    );
    retried.assert_success();
    assert_eq!(retried.assert_return_as::<ContractAddress>(), predicted);
}

#[test]
fn maximum_signed_supply_is_accepted_through_the_factory() {
    let setup = setup();
    let predicted = predict(&setup, &setup.wallet, &MAX_SUPPLY_NONCE);
    fund(&setup, &setup.wallet, &predicted, REQUIRED_FUNDING);

    let created = create(
        &setup,
        &setup.wallet,
        &MAX_SUPPLY_NONCE,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        i128::MAX,
    );
    created.assert_success();
    assert_eq!(created.assert_return_as::<ContractAddress>(), predicted);
    setup.env.advance_block();

    let supply = setup.env.transact(|tx| {
        tx.call(&ROOT)
            .run(|| TokenClient::at(&predicted).total_supply())
    });
    supply.assert_success();
    assert_eq!(supply.assert_return_as::<Amount>(), i128::MAX);
}

#[test]
fn nonzero_supply_creation_emits_exact_discovery_and_supports_full_lifecycle() {
    let setup = setup();
    let predicted = predict(&setup, &setup.wallet, &TOKEN_NONCE);
    fund(&setup, &setup.wallet, &predicted, REQUIRED_FUNDING);
    let name_text = "N".repeat(100);
    let symbol_text = "S".repeat(10);
    let name: Name = name_text.as_str().try_into().unwrap();
    let symbol: Symbol = symbol_text.as_str().try_into().unwrap();

    let created = create(
        &setup,
        &setup.wallet,
        &TOKEN_NONCE,
        &ADMIN,
        name.clone(),
        symbol.clone(),
        u32::MAX,
        &HOLDER,
        1_000,
    );
    created.assert_success();
    created.assert_event_count(2);
    assert_eq!(created.assert_return_as::<ContractAddress>(), predicted);
    assert!(created.events_from(&setup.native_token).is_empty());
    created.assert_event::<MintEvent<'_>>(0, |event| {
        assert_eq!(event.topic(1).unwrap(), HOLDER.as_ref());
        assert_eq!(event.payload().amount, 1_000);
    });
    assert_eq!(created.filter_events::<MintEvent<'_>>(&predicted).len(), 1);
    created.assert_event::<TokenCreated>(1, |event| {
        assert_eq!(event.topic(0).unwrap(), TokenCreated::SIGNATURE);
        assert_eq!(event.topic(1).unwrap(), predicted.address().as_ref());
        assert_eq!(event.topic(2).unwrap(), setup.wallet.as_ref());
        assert_eq!(event.payload().administrator, ADMIN);
        assert_eq!(event.payload().initial_holder, HOLDER);
        assert_eq!(event.payload().initial_supply, 1_000);
        assert_eq!(event.payload().name, name.clone());
        assert_eq!(event.payload().symbol, symbol.clone());
        assert_eq!(event.payload().decimals, u32::MAX);
        assert_eq!(event.payload().token_code_hash, setup.token_hash);
    });
    assert_eq!(
        created.filter_events::<TokenCreated>(&setup.factory).len(),
        1
    );
    setup.env.advance_block();

    let initial_state = setup.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            let token = TokenClient::at(&predicted);
            let metadata = TokenMetadataClient::at(&predicted);
            (
                token.get_balance_of(&HOLDER),
                token.total_supply(),
                metadata.name(),
                metadata.symbol(),
                metadata.decimals(),
                setup
                    .native_token
                    .client()
                    .allowance(&setup.wallet, &setup.factory),
            )
        })
    });
    initial_state.assert_success();
    assert_eq!(
        initial_state.assert_return_as::<(Amount, Amount, Name, Symbol, u32, Amount,)>(),
        (1_000, 1_000, name, symbol, u32::MAX, 0)
    );

    let unauthorized = setup.env.transact(|tx| {
        tx.call(&setup.factory)
            .run(|| thruput_token_if::TokenMintClient::new(&predicted).mint(&setup.factory, 1))
    });
    assert_token_error(&unauthorized, TokenError::MustBeContractOwner);

    for (caller, operation) in [
        (ADMIN, 0_u8),
        (HOLDER, 1),
        (HOLDER, 2),
        (SPENDER, 3),
        (ADMIN, 4),
    ] {
        let result = setup.env.transact(|tx| {
            tx.call(&caller).run(|| {
                let token = TokenClient::at(&predicted);
                match operation {
                    0 => thruput_token_if::TokenMintClient::new(&predicted).mint(&HOLDER, 100),
                    1 => token.transfer(&RECEIVER, 200),
                    2 => token.adjust_allowance(&SPENDER, 150),
                    3 => token.transfer_from(&HOLDER, &RECEIVER, 75),
                    4 => TokenClawbackClient::new(&predicted).clawback(&RECEIVER, 25),
                    _ => unreachable!(),
                }
            })
        });
        result.assert_success();
        setup.env.advance_block();
    }

    let final_state = setup.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            let token = TokenClient::at(&predicted);
            (
                token.get_balance_of(&HOLDER),
                token.get_balance_of(&RECEIVER),
                token.allowance(&HOLDER, &SPENDER),
                token.total_supply(),
            )
        })
    });
    final_state.assert_success();
    assert_eq!(
        final_state.assert_return_as::<(Amount, Amount, Amount, Amount)>(),
        (825, 250, 75, 1_075)
    );
}

#[test]
fn zero_supply_creation_accepts_excess_funding_and_emits_only_discovery() {
    let setup = setup();
    let predicted = predict(&setup, &setup.wallet, &SECOND_TOKEN_NONCE);
    fund(&setup, &setup.wallet, &predicted, REQUIRED_FUNDING + 50);

    let created = create(
        &setup,
        &setup.wallet,
        &SECOND_TOKEN_NONCE,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        0,
    );
    created.assert_success();
    created.assert_event_count(1);
    assert_eq!(created.assert_return_as::<ContractAddress>(), predicted);
    assert!(
        created
            .filter_events::<MintEvent<'_>>(&predicted)
            .is_empty()
    );
    let discovery = created.filter_events::<TokenCreated>(&setup.factory);
    assert_eq!(discovery.len(), 1);
    assert_eq!(discovery[0].topic(0).unwrap(), TokenCreated::SIGNATURE);
    assert_eq!(discovery[0].topic(1).unwrap(), predicted.address().as_ref());
    assert_eq!(discovery[0].topic(2).unwrap(), setup.wallet.as_ref());
    assert_eq!(discovery[0].payload().administrator, ADMIN);
    assert_eq!(discovery[0].payload().initial_holder, HOLDER);
    assert_eq!(discovery[0].payload().initial_supply, 0);
    assert_eq!(discovery[0].payload().name.as_str(), "Test");
    assert_eq!(discovery[0].payload().symbol.as_str(), "T");
    assert_eq!(discovery[0].payload().decimals, 7);
    assert_eq!(discovery[0].payload().token_code_hash, setup.token_hash);
    setup.env.advance_block();

    let state = setup.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            (
                TokenClient::at(&predicted).get_balance_of(&HOLDER),
                TokenClient::at(&predicted).total_supply(),
                setup.native_token.client().get_balance_of(&predicted),
            )
        })
    });
    state.assert_success();
    assert_eq!(
        state.assert_return_as::<(Amount, Amount, Amount)>(),
        (0, 0, REQUIRED_FUNDING + 50)
    );
    assert_eq!(setup.config.creation_fee, 0);
}
