use thruput_sdk::*;

use crate::oracle::{OracleClient, PriceUpdate};

#[contract_exception]
pub enum ConsumerError {
    FutureObservation = 1,
    StaleObservation = 2,
    InvalidPrecision = 3,
    Overflow = 4,
    InvalidObservation = 5,
}

/// Stateless consumer. The caller selects a trusted oracle and feed explicitly.
pub struct OracleConsumer;

#[contract(throws = ConsumerError)]
impl OracleConsumer {
    /// Fetch a price, preserving its precision, round, and source timestamp.
    pub fn latest_price(
        oracle: &Address<OracleClient>,
        feed_id: u32,
        max_age_seconds: u64,
    ) -> PriceUpdate {
        let observation = oracle.client().get_price(feed_id).observation;
        ensure(
            observation.feed_id == feed_id
                && observation.price > 0
                && observation.timestamp > 0
                && observation.round > 0,
            ConsumerError::InvalidObservation,
        );
        ensure(observation.decimals <= 18, ConsumerError::InvalidPrecision);
        // Use source time, not the time at which the relay published the price. The relay reports
        // whole seconds since the Unix epoch; one too large to represent is in the future too.
        let observed = TimeSpan::from_secs(1)
            .checked_mul(observation.timestamp)
            .and_then(|since_epoch| TimePoint::UNIX_EPOCH.checked_add(since_epoch))
            .or_throw(ConsumerError::FutureObservation);
        let age = get_block_timepoint()
            .checked_duration_since(observed)
            .or_throw(ConsumerError::FutureObservation);
        ensure(
            age.as_secs() <= max_age_seconds,
            ConsumerError::StaleObservation,
        );
        observation
    }

    /// Return floor(amount * price / 10^amount_decimals) in feed precision.
    pub fn value(
        oracle: &Address<OracleClient>,
        feed_id: u32,
        amount: u128,
        amount_decimals: u32,
        max_age_seconds: u64,
    ) -> u128 {
        ensure(amount_decimals <= 18, ConsumerError::InvalidPrecision);
        let observation = Self::latest_price(oracle, feed_id, max_age_seconds);
        #[expect(clippy::cast_sign_loss, reason = "`latest_price` rejects prices <= 0")]
        let price = observation.price as u128;
        // A 256-bit intermediate avoids rejecting a product whose quotient fits.
        checked_mul_div_u128(amount, price, 10_u128.pow(amount_decimals))
            .or_throw(ConsumerError::Overflow)
    }
}
