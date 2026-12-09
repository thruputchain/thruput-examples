use oracle_consumer::OracleConsumerClient;
use oracle_consumer::oracle::{OracleClient, PriceRecord, PriceUpdate};
use thruput_sdk::{storage::Value, *};

// Test-only publisher: deliberately accepts invalid data to exercise the consumer.
#[storage(domain = "oracle-consumer-test-fixture")]
pub struct OracleFixture {
    record: Value<PriceRecord>,
}

#[contract_exception]
pub enum FixtureError {
    MissingPrice = 1,
    UnknownFeed = 2,
}

// Match the relay's interface name as well as its method signature and version.
#[contract(interface = "Contract", version = "0.1.0", client = OracleFixtureClient, throws = FixtureError)]
impl OracleFixture {
    pub fn set_price(&mut self, record: PriceRecord) {
        self.record.set_exclusive(&record);
    }

    pub fn get_price(&self, feed_id: u32) -> PriceRecord {
        ensure(feed_id == 1, FixtureError::UnknownFeed);
        self.record
            .try_get()
            .none_if_missing()
            .or_throw(FixtureError::MissingPrice)
    }
}

pub fn price() -> PriceRecord {
    let now = get_block_timepoint()
        .duration_since(TimePoint::UNIX_EPOCH)
        .as_secs();
    PriceRecord {
        observation: PriceUpdate {
            feed_id: 1,
            price: 30_000_000_001,
            decimals: 6,
            timestamp: now - 100,
            round: 42,
        },
        accepted_at: now,
    }
}

/// The fixture serves the relay's interface, and the setter only tests call.
pub type FixtureClients = (OracleClient, OracleFixtureClient);

pub fn setup(
    env: &TestEnvironmentHandle,
    consumer_hash: ContractHash<OracleConsumerClient>,
) -> (Address<OracleClient>, Address<OracleConsumerClient>) {
    let oracle_hash =
        ContractHash::<FixtureClients>::of_mock(&env.register_mock(OracleFixture::__mock));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("oracle-consumer-tests"))
            .run(|| {
                let oracle = oracle_hash.deploy(&DeployNonce::new(sha256_static!("oracle")));
                let consumer = consumer_hash.deploy(&DeployNonce::new(sha256_static!("consumer")));
                OracleFixtureClient::at(&oracle).set_price(price());
                (
                    oracle.narrow::<OracleClient, _>(),
                    consumer,
                    get_block_timepoint(),
                )
            })
    });
    result.assert_success();
    let (oracle, consumer, timepoint) = result.assert_return_as();
    // Commit setup without letting wall-clock time age the boundary observation.
    env.advance_block_at(timepoint);
    (oracle, consumer)
}
