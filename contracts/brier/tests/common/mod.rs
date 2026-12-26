//! Helpers the test files share. Each file uses some of them.
#![allow(dead_code)]

use brier::{Chances, EntryId};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

pub const MIN_WAGER: i128 = 10;
pub const FEE: i128 = 1;

pub fn forecast(chances: &[u32]) -> Chances {
    VecM(chances.to_vec())
}

/// When every pool starts: a fixed time well clear of the epoch, so that tests replay alike.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn forecaster_name(k: u32) -> String {
    format!("forecaster-{k}")
}

pub fn forecaster(k: u32) -> ContractAddress {
    addr(&forecaster_name(k))
}

/// Forecaster `k`'s entry 0.
pub fn entry_id(k: u32) -> EntryId {
    EntryId {
        forecaster: forecaster(k),
        number: 0,
    }
}

pub fn salt(k: u32) -> SHA256Hash {
    let mut bytes = [7; 32];
    bytes[..4].copy_from_slice(&k.to_be_bytes());
    SHA256Hash::from(bytes)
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

/// Run `f` in a call frame and return what it returns. Payouts divide through a runtime
/// operation, which a native test answers only inside a frame.
pub fn in_frame<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    call_as(&TestEnvironment::no_cost(), &addr("tester"), f)
}

// A small deterministic generator, so that a failing case can be replayed.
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

    /// A random forecast over `outcomes` outcomes, from cuts at random points of `0..=PRECISION`.
    pub fn chances(&mut self, outcomes: u32) -> Vec<u32> {
        let precision = u64::from(brier::score::PRECISION);
        let mut cuts: Vec<u32> = (1..outcomes)
            .map(|_| self.below(precision + 1) as u32)
            .collect();
        cuts.push(0);
        cuts.push(brier::score::PRECISION);
        cuts.sort();
        cuts.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }
}
