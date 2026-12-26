use thruput_sdk::storage::Balance;
use thruput_sdk::*;

#[contract_exception]
pub enum CounterError {
    NotAuthorized = 1,
    /// The count no longer fits the `u64` that `get` returns.
    TooLarge = 2,
}

#[derive(Event, Clone, Debug)]
pub struct PingEvent {
    #[topic]
    pub tag: u64,
}

/// A nonnegative counter using Balance. Compatible increases and
/// decreases can merge across concurrent transactions within bounds.
#[derive(Debug)]
#[thruput_sdk::storage]
pub struct Counter {
    value: Balance,
}

#[contract(throws = CounterError, emits(PingEvent))]
impl Counter {
    pub fn initialize(&mut self, initial_value: u64) {
        self.value.increase(i128::from(initial_value));
    }

    pub fn increment(&mut self, amount: u64) {
        self.value.increase(i128::from(amount));
    }

    pub fn decrement(&mut self, amount: u64) {
        self.value.decrease(i128::from(amount));
    }

    pub fn get(&self) -> u64 {
        u64::try_from(self.value.get()).or_throw(CounterError::TooLarge)
    }

    pub fn ping(&self, tag: u64) {
        log_event(&PingEvent { tag });
    }

    pub fn error(&self) -> u64 {
        throw(CounterError::NotAuthorized);
    }
}
