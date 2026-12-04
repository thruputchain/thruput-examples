use error_handling_callee::ErrorHandlingCalleeClient;
use error_handling_caller::*;
use fibonacci::FibonacciClient;
use thruput_sdk::*;

static CALLEE_NONCE: DeployNonce =
    DeployNonce::new(thruput_sdk::sha256_static!("ERROR_HANDLING_CALLEE_NONCE"));
static CALLER_NONCE: DeployNonce =
    DeployNonce::new(thruput_sdk::sha256_static!("ERROR_HANDLING_CALLER_NONCE"));
static FIB_NONCE: DeployNonce =
    DeployNonce::new(thruput_sdk::sha256_static!("ERROR_HANDLING_FIB_NONCE"));

/// Set up both contracts in a test environment.
fn setup() -> (
    TestEnvironmentHandle,
    ContractHash<ErrorHandlingCalleeClient>,
    ContractHash<ErrorHandlingCallerClient>,
) {
    let env = TestEnvironment::no_cost();

    let callee_contract = error_handling_callee::register_mock_contract(&env);
    let caller_contract = error_handling_caller::register_mock_contract(&env);
    (
        env,
        ContractHash::of_mock(&callee_contract),
        ContractHash::of_mock(&caller_contract),
    )
}

/// Deploy both contracts and return their addresses.
fn deploy_both(
    callee_hash: &ContractHash<ErrorHandlingCalleeClient>,
    caller_hash: &ContractHash<ErrorHandlingCallerClient>,
) -> (
    Address<ErrorHandlingCalleeClient>,
    Address<ErrorHandlingCallerClient>,
) {
    (
        callee_hash.deploy(&CALLEE_NONCE),
        caller_hash.deploy(&CALLER_NONCE),
    )
}

// ── Happy path ────────────────────────────────────────────────────────────

#[test]
fn test_callee_succeeds() {
    let (env, callee_hash, caller_hash) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let (callee_addr, caller_addr) = deploy_both(&callee_hash, &caller_hash);
            let client = caller_addr.client();

            assert_eq!(client.call_succeed(&callee_addr, 42), 42);
        })
    });
    result.assert_success();
}

// ── Callee throws, caller catches ─────────────────────────────────────────

#[test]
fn test_callee_error_caught() {
    let (env, callee_hash, caller_hash) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let (callee_addr, caller_addr) = deploy_both(&callee_hash, &caller_hash);
            let client = caller_addr.client();

            assert!(client.call_and_catch_error(&callee_addr));
        })
    });
    result.assert_success();
}

// ── Callee faults, caller catches ─────────────────────────────────────────

#[test]
fn test_callee_fault_caught() {
    let (env, callee_hash, caller_hash) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let (callee_addr, caller_addr) = deploy_both(&callee_hash, &caller_hash);
            let client = caller_addr.client();

            assert!(client.call_and_catch_fault(&callee_addr));
        })
    });
    result.assert_success();
}

// ── Gas exhaustion caught ─────────────────────────────────────────────────

#[test]
fn test_gas_exhaustion_caught() {
    let (env, callee_hash, caller_hash) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let (callee_addr, caller_addr) = deploy_both(&callee_hash, &caller_hash);
            let client = caller_addr.client();

            // Gas limit of 1 is guaranteed too small for 1000 sha256 iterations
            assert!(client.call_with_gas_limit(&callee_addr, 1000, 1));
        })
    });
    result.assert_success();
}

// ── Nonexistent address ───────────────────────────────────────────────────

#[test]
fn test_nonexistent_address() {
    let (env, _callee_hash, caller_hash) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let client = caller_hash.deploy(&CALLER_NONCE).client();

            assert!(client.call_nonexistent_address());
        })
    });
    result.assert_success();
}

// ── Wrong contract (fibonacci instead of callee) ──────────────────────────

#[test]
fn test_wrong_contract() {
    let env = TestEnvironment::no_cost();

    let fib_contract = fibonacci::register_mock_contract(&env);
    let fib_hash = ContractHash::<FibonacciClient>::of_mock(&fib_contract);

    let caller_contract = error_handling_caller::register_mock_contract(&env);
    let caller_hash = ContractHash::<ErrorHandlingCallerClient>::of_mock(&caller_contract);

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let fib_addr = fib_hash.deploy(&FIB_NONCE);
            let client = caller_hash.deploy(&CALLER_NONCE).client();

            assert!(client.call_wrong_contract(&fib_addr));
        })
    });
    result.assert_success();
}
