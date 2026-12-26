#![cfg_attr(not(feature = "dev"), no_std)]

thruput_sdk::declare_mock_contract!();

mod implementation;

pub use implementation::Counter;
pub use implementation::CounterClient;
pub use implementation::CounterError;
#[cfg(feature = "remote")]
pub use implementation::CounterRemote;
pub use implementation::PingEvent;
