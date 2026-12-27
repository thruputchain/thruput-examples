//! Helpers the test files share. Each file uses some of them.
#![allow(dead_code)]

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

/// When every treasury starts: a fixed time well clear of the epoch, so that tests replay alike.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// The SHA-256 every test proposal's text has.
pub fn about() -> SHA256Hash {
    SHA256Hash::from([1; 32])
}

pub fn supporter_name(k: u32) -> String {
    format!("supporter-{k}")
}

pub fn supporter(k: u32) -> ContractAddress {
    addr(&supporter_name(k))
}

/// Run `f` as `caller` in the current block of `env`, require it to succeed, and return what it
/// returned.
pub fn call_as<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    caller: &ContractAddress,
    f: impl FnOnce() -> T,
) -> T {
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(caller).run(AssertUnwindSafe(move || {
            *sink.lock().unwrap() = Some(f());
        }))
    })
    .assert_success();
    let value = out.lock().unwrap().take();
    value.unwrap()
}

/// Run `f` in a call frame and return what it returns. The clock and the threshold divide
/// through runtime operations, which a native test answers only inside a frame.
pub fn in_frame<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    call_as(&TestEnvironment::no_cost(), &addr("tester"), f)
}

/// A small deterministic generator, so that a failing case can be replayed.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}
