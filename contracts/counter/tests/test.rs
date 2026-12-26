use counter::{CounterClient, CounterError, PingEvent, register_mock_contract};
use thruput_sdk::*;

static NONCE: DeployNonce = DeployNonce::new(thruput_sdk::sha256_static!("COUNTER_NONCE"));

fn setup() -> (TestEnvironmentHandle, ContractHash<CounterClient>) {
    let env = TestEnvironment::no_cost();
    let test_contract = register_mock_contract(&env);
    (env, ContractHash::of_mock(&test_contract))
}

#[test]
fn test_counter() {
    let (env, code) = setup();

    env.transact(|tx| {
        let caller = <ContractAddress as Named>::named("test_counter");
        tx.call(&caller).run(move || {
            let client = code.deploy(&NONCE).client();

            assert_eq!(client.get(), 0);
            client.initialize(10);
            assert_eq!(client.get(), 10);

            client.increment(5);
            assert_eq!(client.get(), 15);

            client.decrement(3);
            assert_eq!(client.get(), 12);
        })
    })
    .assert_success();
}

#[test]
fn test_counter_underflow() {
    let (env, code) = setup();

    env.transact(|tx| {
        let caller = <ContractAddress as Named>::named("test_counter_underflow");
        tx.call(&caller).run(move || {
            let client = code.deploy(&NONCE).client();

            client.initialize(5);

            // Balance rejects a decrease below zero during execution.
            match client.try_decrement(10) {
                Ok(_) => panic!("expected underflow"),
                Err(err) => assert_eq!(
                    err.try_as(),
                    Some(LibraryExn::NonNegativeIntUnderflow),
                    "expected underflow, got: {err:?}"
                ),
            }
            assert_eq!(client.get(), 5);
            client.decrement(5);
            assert_eq!(client.get(), 0);
        })
    })
    .assert_success();
}

#[test]
fn test_counter_get_past_u64() {
    let (env, code) = setup();

    env.transact(|tx| {
        let caller = <ContractAddress as Named>::named("test_counter_get_past_u64");
        tx.call(&caller).run(move || {
            let client = code.deploy(&NONCE).client();

            client.initialize(u64::MAX);
            client.increment(1);

            // The count is u64::MAX + 1, which `get` cannot return.
            match client.try_get() {
                Ok(count) => panic!("expected TooLarge, got {count}"),
                Err(err) => assert_eq!(
                    err.try_as(),
                    Some(CounterError::TooLarge),
                    "expected TooLarge, got: {err:?}"
                ),
            }
        })
    })
    .assert_success();
}

#[test]
fn test_counter_event() {
    let (env, code) = setup();
    let tag = 42u64;

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("test_counter_event"))
            .run(|| {
                code.deploy(&NONCE).client().ping(tag);
            })
    });

    result.assert_success();
    result.assert_event_count(1);
    result.assert_event::<PingEvent>(0, |event| {
        assert_eq!(event.num_topics(), 2);
        let expected: Topic = tag.into_topic().into();
        assert_eq!(event.topic(1), Some(&expected));
    });
}
