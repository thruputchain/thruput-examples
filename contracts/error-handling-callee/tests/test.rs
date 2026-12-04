use error_handling_callee::*;
use thruput_sdk::*;

static CALLEE_NONCE: DeployNonce =
    DeployNonce::new(thruput_sdk::sha256_static!("CALLEE_TEST_NONCE"));

/// Helper: set up the callee contract in a test environment.
fn setup() -> (
    TestEnvironmentHandle,
    ContractHash<ErrorHandlingCalleeClient>,
) {
    let env = TestEnvironment::no_cost();
    let contract = error_handling_callee::register_mock_contract(&env);
    (env, ContractHash::of_mock(&contract))
}

#[test]
fn test_succeed() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let client = code.deploy(&CALLEE_NONCE).client();

            assert_eq!(client.succeed(42), 42);
            assert_eq!(client.succeed(0), 0);
        })
    });
    result.assert_success();
}

#[test]
fn test_throw_error() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let client = code.deploy(&CALLEE_NONCE).client();

            // throw_error throws CalleeError::Deliberate
            let err = client.try_throw_error().unwrap_err();
            assert_eq!(err.try_as(), Some(CalleeError::Deliberate));
        })
    });
    result.assert_success();
}

#[test]
fn test_fault() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let client = code.deploy(&CALLEE_NONCE).client();

            // fault() panics, which becomes a Fault error
            match client.try_fault() {
                Err(CallError::Fault(_)) => {}
                other => panic!("Expected Fault, got: {:?}", other),
            }
        })
    });
    result.assert_success();
}

#[test]
fn test_spin_completes() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let client = code.deploy(&CALLEE_NONCE).client();

            assert_eq!(client.spin(10), 10);
        })
    });
    result.assert_success();
}
