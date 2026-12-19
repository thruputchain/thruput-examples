//! One USD quote per whole token. All three ERC20s use the same token precision.
use crate::accounting::Error;
use thruput_sdk::*;

#[contract_type]
pub struct Quote {
    pub asset: ContractAddress,
    pub micros: u64,
    pub seconds: u64,
}

#[contract]
pub trait Oracle {
    fn price(&self, asset: &ContractAddress) -> Option<Quote>;
}

pub fn now() -> u64 {
    get_block_timepoint()
        .duration_since(TimePoint::UNIX_EPOCH)
        .as_secs()
}

pub fn read(oracle: &Address<OracleClient>, asset: &ContractAddress, max_age: u64) -> u128 {
    let q = oracle.client().price(asset).or_throw(Error::InvalidPrice);
    ensure(
        q.asset == *asset
            && q.micros > 0
            && q.seconds > 0
            && now()
                .checked_sub(q.seconds)
                .is_some_and(|age| age <= max_age),
        Error::InvalidPrice,
    );
    q.micros.into()
}
