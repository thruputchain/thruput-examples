use standard_token::*;
use thruput_sdk::call::RawCallError;
use thruput_sdk::*;
use thruput_xdr::storage_item::WireStorageItem;

const DEPLOYER: ContractAddress = ContractAddress::new([0x10; 32]);
const ADMIN: ContractAddress = ContractAddress::new([0x20; 32]);
const HOLDER: ContractAddress = ContractAddress::new([0x30; 32]);
const RECEIVER: ContractAddress = ContractAddress::new([0x40; 32]);
const SPENDER: ContractAddress = ContractAddress::new([0x50; 32]);
const OUTSIDER: ContractAddress = ContractAddress::new([0x60; 32]);

/// Every interface the standard token implements.
type Token = (
    TokenClient,
    TokenMetadataClient,
    TokenBurnClient,
    TokenClawbackClient,
    StandardTokenInitializerClient,
);

fn setup() -> (TestEnvironmentHandle, Address<Token>) {
    let env = TestEnvironment::no_cost();
    let code = ContractHash::<Token>::of_mock(&register_mock_contract(&env));
    let deployed = env.transact(|tx| {
        tx.call(&DEPLOYER)
            .run(|| code.deploy(&DeployNonce::new(SHA256Hash::new([0x77; 32]))))
    });
    deployed.assert_success();
    let address = deployed.assert_return_as();
    env.advance_block();
    (env, address)
}

fn name(value: &str) -> Name {
    value.try_into().unwrap()
}

fn symbol(value: &str) -> Symbol {
    value.try_into().unwrap()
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

fn commit(env: &TestEnvironmentHandle, result: TransactResult) {
    result.assert_success();
    env.advance_block();
}

#[expect(
    clippy::too_many_arguments,
    reason = "the helper mirrors the fixed factory initializer ABI"
)]
fn factory_initialize(
    env: &TestEnvironmentHandle,
    token: &Address<Token>,
    caller: &ContractAddress,
    administrator: &ContractAddress,
    token_name: Name,
    token_symbol: Symbol,
    decimals: u32,
    holder: &ContractAddress,
    supply: Amount,
) -> TransactResult {
    env.transact(|tx| {
        tx.call(caller).run(|| {
            StandardTokenInitializerClient::at(token).initialize_from_factory(
                administrator,
                token_name,
                token_symbol,
                decimals,
                holder,
                supply,
            );
        })
    })
}

#[test]
fn regular_token_lifecycle_preserves_balances_supply_allowances_and_authority() {
    let (env, token) = setup();

    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenMintClient::new(&token).mint(&ADMIN, 1_000))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenClient::at(&token).transfer(&RECEIVER, 250))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, 200))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&SPENDER)
                .run(|| TokenClient::at(&token).transfer_from(&ADMIN, &HOLDER, 125))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenClawbackClient::at(&token).clawback(&RECEIVER, 50))
        }),
    );

    let state = env.transact(|tx| {
        tx.call(&ADMIN).run(|| {
            let client = TokenClient::at(&token);
            (
                client.get_balance(),
                client.get_balance_of(&RECEIVER),
                client.get_balance_of(&HOLDER),
                client.allowance(&ADMIN, &SPENDER),
                client.total_supply(),
            )
        })
    });
    state.assert_success();
    assert_eq!(
        state.assert_return_as::<(i128, i128, i128, i128, i128)>(),
        (625, 200, 125, 75, 950)
    );

    let unauthorized_mint = env.transact(|tx| {
        tx.call(&OUTSIDER)
            .run(|| TokenMintClient::new(&token).mint(&OUTSIDER, 1))
    });
    assert_token_error(&unauthorized_mint, TokenError::MustBeContractOwner);
    let unauthorized_clawback = env.transact(|tx| {
        tx.call(&OUTSIDER)
            .run(|| TokenClawbackClient::at(&token).clawback(&ADMIN, 1))
    });
    assert_token_error(&unauthorized_clawback, TokenError::MustBeContractOwner);

    // Holders burn their own tokens without any authority; a holder with an
    // allowance burns the owner's through it.
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&RECEIVER)
                .run(|| TokenBurnClient::at(&token).burn(100))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&SPENDER)
                .run(|| TokenBurnClient::at(&token).burn_from(&ADMIN, 25))
        }),
    );
    let state = env.transact(|tx| {
        tx.call(&ADMIN).run(|| {
            let client = TokenClient::at(&token);
            (
                client.get_balance(),
                client.get_balance_of(&RECEIVER),
                client.allowance(&ADMIN, &SPENDER),
                client.total_supply(),
            )
        })
    });
    state.assert_success();
    assert_eq!(
        state.assert_return_as::<(i128, i128, i128, i128)>(),
        (600, 100, 50, 825)
    );
}

#[test]
fn mint_overflow_throws_too_large_before_state_or_events() {
    let (env, token) = setup();
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenMintClient::new(&token).mint(&ADMIN, i128::MAX))
        }),
    );

    let overflow = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenMintClient::new(&token).mint(&RECEIVER, 1))
    });
    assert_token_error(&overflow, TokenError::TooLarge);

    let state = env.transact(|tx| {
        tx.call(&OUTSIDER).run(|| {
            let client = TokenClient::at(&token);
            (
                client.get_balance_of(&ADMIN),
                client.get_balance_of(&RECEIVER),
                client.total_supply(),
            )
        })
    });
    assert_eq!(
        state.assert_return_as::<(i128, i128, i128)>(),
        (i128::MAX, 0, i128::MAX)
    );
}

#[test]
fn overdrafts_and_allowance_overflow_throw_without_events() {
    let (env, token) = setup();
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );

    let transfer = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenClient::at(&token).transfer(&RECEIVER, 1))
    });
    assert_token_error(&transfer, TokenError::TooLarge);

    let delegated = env.transact(|tx| {
        tx.call(&SPENDER)
            .run(|| TokenClient::at(&token).transfer_from(&ADMIN, &RECEIVER, 1))
    });
    assert_token_error(&delegated, TokenError::TooLarge);

    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, i128::MAX))
        }),
    );
    let allowance_overflow = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, 1))
    });
    assert_token_error(&allowance_overflow, TokenError::TooLarge);

    let allowance = env.transact(|tx| {
        tx.call(&OUTSIDER)
            .run(|| TokenClient::at(&token).allowance(&ADMIN, &SPENDER))
    });
    assert_eq!(allowance.assert_return_as::<i128>(), i128::MAX);
}

#[test]
fn zero_operations_emit_canonical_transfer_and_approval_events() {
    let (env, token) = setup();
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );

    let transfer = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenClient::at(&token).transfer(&RECEIVER, 0))
    });
    transfer.assert_success();
    transfer.assert_event_count(1);
    transfer.assert_event::<TransferEvent<'_>>(0, |event| {
        assert_eq!(event.topic(1).unwrap(), ADMIN.as_ref());
        assert_eq!(event.topic(2).unwrap(), RECEIVER.as_ref());
        assert_eq!(event.payload().amount, 0);
    });

    let approval = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, 0))
    });
    approval.assert_success();
    approval.assert_event_count(1);
    approval.assert_event::<AllowanceChangeEvent<'_>>(0, |event| {
        assert_eq!(event.topic(1).unwrap(), ADMIN.as_ref());
        assert_eq!(event.topic(2).unwrap(), SPENDER.as_ref());
        assert_eq!(event.payload().difference, 0);
    });
}

#[test]
fn metadata_initializer_sets_views() {
    let (env, token) = setup();
    let result = env.transact(|tx| {
        tx.call(&ADMIN).run(|| {
            MetadataInitClient::new(&token).initialize(
                &ADMIN,
                name("Thruput Token"),
                symbol("THRU"),
                9,
            )
        })
    });
    result.assert_success();
    env.advance_block();

    let views = env.transact(|tx| {
        tx.call(&OUTSIDER).run(|| {
            let client = TokenMetadataClient::at(&token);
            (client.name(), client.symbol(), client.decimals())
        })
    });
    views.assert_success();
    assert_eq!(
        views.assert_return_as::<(Name, Symbol, u32)>(),
        (name("Thruput Token"), symbol("THRU"), 9)
    );
}

#[test]
fn factory_initializer_accepts_short_and_maximum_metadata() {
    let cases = [
        ("Test".try_into().unwrap(), "T".try_into().unwrap(), 7),
        (name("T"), symbol("T"), 0),
        (name(&"N".repeat(100)), symbol(&"S".repeat(10)), u32::MAX),
    ];

    for (token_name, token_symbol, decimals) in cases {
        let (env, token) = setup();
        let result = factory_initialize(
            &env,
            &token,
            &DEPLOYER,
            &ADMIN,
            token_name.clone(),
            token_symbol.clone(),
            decimals,
            &HOLDER,
            321,
        );
        result.assert_success();
        env.advance_block();

        let views = env.transact(|tx| {
            tx.call(&OUTSIDER).run(|| {
                let metadata = TokenMetadataClient::at(&token);
                let token = TokenClient::at(&token);
                (
                    token.get_balance_of(&HOLDER),
                    token.total_supply(),
                    metadata.name(),
                    metadata.symbol(),
                    metadata.decimals(),
                )
            })
        });
        views.assert_success();
        assert_eq!(
            views.assert_return_as::<(i128, i128, Name, Symbol, u32)>(),
            (321, 321, token_name, token_symbol, decimals)
        );
    }
}

#[test]
fn zero_factory_supply_materializes_a_zero_nnint_holder_row() {
    let (env, token) = setup();
    let result = factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        0,
    );
    result.assert_success();
    result.assert_no_events();
    env.advance_block();

    let key_result = env.transact(|tx| tx.call(&token).run(|| balance_storage_key(&HOLDER)));
    key_result.assert_success();
    let key = key_result.assert_return_as();
    match env.get_snapshot_storage_item(&token, &key) {
        Some(WireStorageItem::kItemTypeNonnegativeInt { nnint }) => {
            assert_eq!(i128::from(nnint), 0);
        }
        other => panic!("expected physical zero NNInt holder row, got {other:?}"),
    }
}

#[test]
fn factory_supply_bound_accepts_max_and_rejects_negative_before_writes() {
    let max = i128::MAX;
    let (env, token) = setup();
    let accepted = factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        max,
    );
    accepted.assert_success();
    accepted.assert_event_count(1);
    env.advance_block();
    let state = env.transact(|tx| {
        tx.call(&OUTSIDER).run(|| {
            let client = TokenClient::at(&token);
            (client.get_balance_of(&HOLDER), client.total_supply())
        })
    });
    assert_eq!(state.assert_return_as::<(i128, i128)>(), (max, max));

    let (env, token) = setup();
    let rejected = factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        name("must rollback"),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        -1,
    );
    assert_token_error(&rejected, TokenError::NegativeAmount);
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );
}

#[test]
fn factory_initializer_rejects_zero_administrator_and_holder_before_writes() {
    for (administrator, holder) in [(*CONTRACT_ADDR_ZERO, HOLDER), (ADMIN, *CONTRACT_ADDR_ZERO)] {
        let (env, token) = setup();
        let result = factory_initialize(
            &env,
            &token,
            &DEPLOYER,
            &administrator,
            "Test".try_into().unwrap(),
            "T".try_into().unwrap(),
            7,
            &holder,
            1,
        );
        assert_token_error(&result, TokenError::TooLarge);
        commit(
            &env,
            env.transact(|tx| {
                tx.call(&ADMIN)
                    .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
            }),
        );
    }
}

#[test]
fn all_initializer_entrypoints_share_the_already_initialized_guard() {
    let (env, token) = setup();
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );

    let metadata = env.transact(|tx| {
        tx.call(&ADMIN).run(|| {
            MetadataInitClient::new(&token).initialize(
                &ADMIN,
                name("second"),
                "T".try_into().unwrap(),
                7,
            )
        })
    });
    assert_token_error(&metadata, TokenError::AlreadyInitialized);
    let factory = factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        1,
    );
    assert_token_error(&factory, TokenError::AlreadyInitialized);
    let regular = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
    });
    assert_token_error(&regular, TokenError::AlreadyInitialized);
}

#[test]
fn identical_same_block_factory_initializations_commit_exactly_once() {
    let (env, token) = setup();
    let mut tx_a = env.transaction().build();
    let mut tx_b = env.transaction().build();
    let frame_a = tx_a.call(&DEPLOYER).run(|| {
        StandardTokenInitializerClient::at(&token).initialize_from_factory(
            &ADMIN,
            "Test".try_into().unwrap(),
            "T".try_into().unwrap(),
            7,
            &HOLDER,
            500,
        )
    });
    let frame_b = tx_b.call(&DEPLOYER).run(|| {
        StandardTokenInitializerClient::at(&token).initialize_from_factory(
            &ADMIN,
            "Test".try_into().unwrap(),
            "T".try_into().unwrap(),
            7,
            &HOLDER,
            500,
        )
    });
    frame_a.assert_event_count(1);
    frame_b.assert_event_count(1);

    assert_eq!(tx_a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(matches!(
        tx_b.try_commit_transaction(),
        TryCommitResult::TxNonDeterministicError(_)
    ));
    drop(tx_a);
    drop(tx_b);
    env.advance_block();

    let state = env.transact(|tx| {
        tx.call(&OUTSIDER).run(|| {
            let client = TokenClient::at(&token);
            (client.get_balance_of(&HOLDER), client.total_supply())
        })
    });
    state.assert_success();
    assert_eq!(state.assert_return_as::<(i128, i128)>(), (500, 500));
}

#[test]
fn factory_initial_mint_event_is_canonical_and_zero_supply_emits_none() {
    let (env, token) = setup();
    let minted = factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        42,
    );
    minted.assert_success();
    minted.assert_event_count(1);
    minted.assert_event::<MintEvent<'_>>(0, |event| {
        assert_eq!(event.topic(1).unwrap(), HOLDER.as_ref());
        assert_eq!(event.payload().amount, 42);
    });

    let (env, token) = setup();
    factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        0,
    )
    .assert_no_events();
}

#[test]
fn factory_caller_has_no_implicit_mint_authority() {
    let (env, token) = setup();
    factory_initialize(
        &env,
        &token,
        &DEPLOYER,
        &ADMIN,
        "Test".try_into().unwrap(),
        "T".try_into().unwrap(),
        7,
        &HOLDER,
        0,
    )
    .assert_success();
    env.advance_block();

    let caller_mint = env.transact(|tx| {
        tx.call(&DEPLOYER)
            .run(|| TokenMintClient::new(&token).mint(&DEPLOYER, 1))
    });
    assert_token_error(&caller_mint, TokenError::MustBeContractOwner);
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenMintClient::new(&token).mint(&ADMIN, 1))
        }),
    );
}

#[test]
fn token_identity_comes_from_the_pinned_interface_crates() {
    assert_eq!(TokenClient::INTERFACE_VERSION, "0.1.84");
    assert_eq!(TokenMetadataClient::INTERFACE_VERSION, "0.1.84");
    assert_eq!(
        TransferEvent::SIGNATURE,
        thruput_token_if::TransferEvent::SIGNATURE
    );
    let amount: Amount = i128::MAX;
    let difference: Difference = amount;
    assert_eq!(difference, i128::MAX);
    assert_eq!(TokenError::TooLarge, thruput_token_if::TokenError::TooLarge);
}

#[test]
fn zero_allowance_adjustment_emits_but_writes_no_storage_row() {
    let (env, token) = setup();
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| ExampleInitClient::new(&token).initialize(&ADMIN))
        }),
    );

    let key_result = env.transact(|tx| {
        tx.call(&token)
            .run(|| allowance_storage_key(&ADMIN, &SPENDER))
    });
    key_result.assert_success();
    let key = key_result.assert_return_as();

    // A zero change is reported but recorded nowhere: no allowance row exists
    // for the pair afterwards, so the owner pays nothing for it.
    let zero = env.transact(|tx| {
        tx.call(&ADMIN)
            .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, 0))
    });
    zero.assert_success();
    zero.assert_event_count(1);
    env.advance_block();
    assert!(env.get_snapshot_storage_item(&token, &key).is_none());

    // A real grant materializes the row.
    commit(
        &env,
        env.transact(|tx| {
            tx.call(&ADMIN)
                .run(|| TokenClient::at(&token).adjust_allowance(&SPENDER, 5))
        }),
    );
    match env.get_snapshot_storage_item(&token, &key) {
        Some(WireStorageItem::kItemTypeNonnegativeInt { nnint }) => {
            assert_eq!(i128::from(nnint), 5);
        }
        other => panic!("expected an allowance row after a nonzero grant, got {other:?}"),
    }
}
