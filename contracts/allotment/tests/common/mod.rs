//! Helpers the test files share. Each file uses some of them.
#![allow(dead_code)]

use allotment::solve::Bid;
use thruput_sdk::*;

pub const FEE: i128 = 10;
pub const BOND: i128 = 100;

pub fn bid(lots: &[u32], value: i128) -> Bid {
    Bid {
        bundle: lots.iter().map(|lot| 1 << lot).sum(),
        value,
    }
}

pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn bidder_name(k: u32) -> String {
    format!("bidder-{k}")
}

pub fn bidder(k: u32) -> ContractAddress {
    addr(&bidder_name(k))
}

pub fn salt(k: u32) -> SHA256Hash {
    let mut bytes = [7; 32];
    bytes[..4].copy_from_slice(&k.to_be_bytes());
    SHA256Hash::from(bytes)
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
}
