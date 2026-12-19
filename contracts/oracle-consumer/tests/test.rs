mod common;

use common::*;
use oracle_consumer::ConsumerError;
use thruput_sdk::*;

fn run(
    test: impl FnOnce(
        &Address<oracle_consumer::oracle::OracleClient>,
        &oracle_consumer::OracleConsumerClient,
    ) + std::panic::UnwindSafe,
) {
    let env = TestEnvironment::no_cost();
    let hash = ContractHash::of_mock(&oracle_consumer::register_mock_contract(&env));
    let (oracle, consumer) = setup(&env, hash);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("reader")).run(|| {
            test(&oracle, &consumer.client());
        })
    })
    .assert_success();
}

#[test]
fn read_interface_matches_relay_entrypoint() {
    run(|oracle, _| {
        // Pinned to src/generated/oracle.ts at relay revision 286c485.
        let config = InvokeConfig::default();
        let record: oracle_consumer::oracle::PriceRecord =
            call::try_call_raw_with::<_, _, core::convert::Infallible>(
                oracle,
                contract::ContractEntrypointID::from_u64(0x8c8947ffd495b451),
                config.gas_limit,
                &1_u32,
                config.flags,
                |exception| exception.re_throw(),
            )
            .or_re_throw();
        assert_eq!(oracle.client().get_price(1), record);
    });
}

#[test]
fn reads_price_and_preserves_source_metadata_at_age_limit() {
    run(|oracle, consumer| {
        assert_eq!(consumer.latest_price(oracle, 1, 100), price().observation);
    });
}

#[test]
fn values_fractional_tokens_and_rounds_down() {
    run(|oracle, consumer| {
        // 1.5 tokens at 30,000.000001 USD: 45,000.000001 USD, rounded down.
        assert_eq!(consumer.value(oracle, 1, 15, 1, 100), 45_000_000_001);
    });
}

#[test]
fn stale_source_is_rejected_even_when_just_published() {
    run(|oracle, consumer| {
        let error = consumer.try_latest_price(oracle, 1, 99).unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::StaleObservation));
    });
}

#[test]
fn future_source_is_rejected() {
    run(|oracle, consumer| {
        let mut record = price();
        record.observation.timestamp = record.accepted_at + 1;
        OracleFixtureClient::new(oracle).set_price(record);
        let error = consumer.try_latest_price(oracle, 1, 100).unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::FutureObservation));
    });
}

#[test]
fn source_time_past_the_representable_range_is_in_the_future() {
    run(|oracle, consumer| {
        let mut record = price();
        // `u64::MAX` seconds is past the latest `TimePoint`.
        record.observation.timestamp = u64::MAX;
        OracleFixtureClient::new(oracle).set_price(record);
        let error = consumer.try_latest_price(oracle, 1, u64::MAX).unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::FutureObservation));
    });
}

#[test]
fn age_counts_whole_seconds_of_the_block_time() {
    let env = TestEnvironment::no_cost();
    let hash = ContractHash::of_mock(&oracle_consumer::register_mock_contract(&env));
    let (oracle, consumer) = setup(&env, hash);
    // A block just short of a whole second past `NOW`.
    const NOW: u64 = 3_000_000_000;
    let block =
        TimePoint::UNIX_EPOCH + TimeSpan::from_secs(NOW) + TimeSpan::from_nanos(999_999_999);
    env.advance_block_at(block);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("reader")).run(|| {
            assert_eq!(get_block_timepoint(), block);
            let client = consumer.client();
            let stale = |max_age| {
                client
                    .try_latest_price(&oracle, 1, max_age)
                    .unwrap_err()
                    .try_as()
            };

            // 100.999999999 s old: 100 whole seconds, so within a 100-second limit.
            let mut record = price();
            assert_eq!(record.observation.timestamp, NOW - 100);
            OracleFixtureClient::new(&oracle).set_price(record.clone());
            assert_eq!(client.latest_price(&oracle, 1, 100), record.observation);
            assert_eq!(stale(99), Some(ConsumerError::StaleObservation));

            // From the block's own second: no whole second old.
            record.observation.timestamp = NOW;
            OracleFixtureClient::new(&oracle).set_price(record.clone());
            assert_eq!(client.latest_price(&oracle, 1, 0), record.observation);

            // From the next second: still in the future.
            record.observation.timestamp = NOW + 1;
            OracleFixtureClient::new(&oracle).set_price(record);
            assert_eq!(stale(100), Some(ConsumerError::FutureObservation));
        })
    })
    .assert_success();
}

#[test]
fn unknown_feed_error_propagates_from_oracle() {
    run(|oracle, consumer| {
        let error = consumer.try_latest_price(oracle, 2, 100).unwrap_err();
        assert_eq!(error.try_as(), Some(FixtureError::UnknownFeed));
    });
}

#[test]
fn missing_price_error_propagates_from_oracle() {
    let env = TestEnvironment::no_cost();
    let oracle_hash =
        ContractHash::<FixtureClients>::of_mock(&env.register_mock(OracleFixture::__mock));
    let consumer_hash = ContractHash::<oracle_consumer::OracleConsumerClient>::of_mock(
        &oracle_consumer::register_mock_contract(&env),
    );
    env.transact(|tx| {
        tx.call(&ContractAddress::named("reader")).run(|| {
            let oracle = oracle_hash.deploy(&DeployNonce::new(sha256_static!("empty-oracle")));
            let consumer = consumer_hash.deploy(&DeployNonce::new(sha256_static!("consumer")));
            let error = consumer
                .client()
                .try_latest_price(&oracle.narrow(), 1, 100)
                .unwrap_err();
            assert_eq!(error.try_as(), Some(FixtureError::MissingPrice));
        })
    })
    .assert_success();
}

#[test]
fn invalid_observations_are_rejected() {
    run(|oracle, consumer| {
        for field in ["price", "negative-price", "timestamp", "round", "feed"] {
            let mut record = price();
            match field {
                "price" => record.observation.price = 0,
                "negative-price" => record.observation.price = -1,
                "timestamp" => record.observation.timestamp = 0,
                "round" => record.observation.round = 0,
                "feed" => record.observation.feed_id = 2,
                _ => unreachable!(),
            }
            OracleFixtureClient::new(oracle).set_price(record);
            let error = consumer.try_latest_price(oracle, 1, 100).unwrap_err();
            assert_eq!(
                error.try_as(),
                Some(ConsumerError::InvalidObservation),
                "{field}"
            );
        }
    });
}

#[test]
fn invalid_feed_and_amount_precision_are_rejected() {
    run(|oracle, consumer| {
        let error = consumer.try_value(oracle, 1, 1, 19, 100).unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::InvalidPrecision));
        let mut record = price();
        record.observation.decimals = 19;
        OracleFixtureClient::new(oracle).set_price(record);
        let error = consumer.try_latest_price(oracle, 1, 100).unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::InvalidPrecision));
    });
}

#[test]
fn wide_intermediate_succeeds_when_final_value_fits() {
    run(|oracle, consumer| {
        let mut record = price();
        record.observation.price = 10;
        OracleFixtureClient::new(oracle).set_price(record);
        assert_eq!(consumer.value(oracle, 1, u128::MAX, 1, 100), u128::MAX);
    });
}

#[test]
fn final_value_overflow_is_rejected() {
    run(|oracle, consumer| {
        let error = consumer
            .try_value(oracle, 1, u128::MAX, 0, 100)
            .unwrap_err();
        assert_eq!(error.try_as(), Some(ConsumerError::Overflow));
    });
}

#[test]
fn zero_amount_has_zero_value() {
    run(|oracle, consumer| assert_eq!(consumer.value(oracle, 1, 0, 18, 100), 0));
}
