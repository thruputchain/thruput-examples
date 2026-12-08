use multi_impl::*;
use multi_impl_if::*;
use thruput_sdk::*;

static CONTRACT_NONCE: DeployNonce = DeployNonce::new(thruput_sdk::sha256_static!("MULTI_IMPL"));

/// Helper: register both trait implementations on a single contract.
fn setup() -> (
    TestEnvironmentHandle,
    ContractHash<(AdderClient, MultiplierClient)>,
) {
    let env = TestEnvironment::no_cost();
    let contract = {
        let mut c = env.add_contract();
        c.register(<MathContract as Adder>::__mock)
            .register(<MathContract as Multiplier>::__mock);
        c.as_contract()
    };
    let code = ContractHash::new(env.setup_create_contract(&contract));
    (env, code)
}

#[test]
fn test_add() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);
            let client = AdderClient::at(&addr);

            assert_eq!(client.add(2, 3), 5);
            assert_eq!(client.add(0, 0), 0);
            assert_eq!(client.add(100, 200), 300);
        })
    });
    result.assert_success();
}

#[test]
fn test_add_overflow() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);
            let client = AdderClient::at(&addr);

            // Adding u64::MAX + 1 should throw AdderError::Overflow
            let err = client.try_add(u64::MAX, 1).unwrap_err();
            assert_eq!(err.try_as(), Some(AdderError::Overflow));
        })
    });
    result.assert_success();
}

#[test]
fn test_multiply() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);
            let client = MultiplierClient::at(&addr);

            assert_eq!(client.multiply(3, 4), 12);
            assert_eq!(client.multiply(0, 100), 0);
            assert_eq!(client.multiply(7, 7), 49);
        })
    });
    result.assert_success();
}

#[test]
fn test_square() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);
            let client = MultiplierClient::at(&addr);

            assert_eq!(client.square(5), 25);
            assert_eq!(client.square(0), 0);
            assert_eq!(client.square(10), 100);
        })
    });
    result.assert_success();
}

#[test]
fn test_multiply_overflow() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);
            let client = MultiplierClient::at(&addr);

            // Multiplying u64::MAX * 2 should throw MultiplierError::Overflow
            let err = client.try_multiply(u64::MAX, 2).unwrap_err();
            assert_eq!(err.try_as(), Some(MultiplierError::Overflow));
        })
    });
    result.assert_success();
}

/// Demonstrates both traits working on the same deployed contract.
#[test]
fn test_both_traits_same_contract() {
    let (env, code) = setup();

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller")).run(|| {
            let addr = code.deploy(&CONTRACT_NONCE);

            // Both clients point to the same contract address
            let adder = AdderClient::at(&addr);
            let multiplier = MultiplierClient::at(&addr);

            let sum = adder.add(3, 4);
            assert_eq!(sum, 7);

            let product = multiplier.multiply(3, 4);
            assert_eq!(product, 12);

            let squared = multiplier.square(sum);
            assert_eq!(squared, 49);
        })
    });
    result.assert_success();
}
