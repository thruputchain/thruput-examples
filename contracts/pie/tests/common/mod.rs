//! Helpers the test files share. Each file uses some of them.
#![allow(dead_code)]

use pie::split::{self, MAX_RECIPIENTS, PERCENT, Shares, Slice, Split};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

/// When every pot starts: a fixed time well clear of the epoch, so that tests replay alike.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn giver_name(k: u32) -> String {
    format!("giver-{k}")
}

pub fn giver(k: u32) -> ContractAddress {
    addr(&giver_name(k))
}

pub fn split_of(percents: &[u32]) -> Split {
    Split::from_slice(percents).unwrap()
}

/// A giver's weight and the split they wish for.
pub type Wish = (u128, Split);

/// `k` as an index, from any unsigned width.
pub fn to_index<T: TryInto<usize, Error: std::fmt::Debug>>(k: T) -> usize {
    k.try_into().unwrap()
}

/// `split::solve` on `gifts`, also returning how many counts it asked for.
pub fn solve_counting(recipients: usize, gifts: &[Wish]) -> (Shares, u32) {
    let mut counts = vec![vec![0u128; to_index(PERCENT) + 1]; recipients];
    for (weight, split) in gifts {
        for (row, &percent) in counts.iter_mut().zip(split) {
            if percent > 0 {
                row[to_index(percent)] += weight;
            }
        }
    }
    let backing: Vec<u128> = counts.iter().map(|row| row.iter().sum()).collect();
    let mut asked = 0;
    let shares = split::solve(&backing, |recipient, percent| {
        asked += 1;
        counts[to_index(recipient)][to_index(percent)]
    });
    (shares, asked)
}

pub fn solve(recipients: usize, gifts: &[Wish]) -> Shares {
    solve_counting(recipients, gifts).0
}

/// Each recipient's share in percent, as numerators over one denominator.
pub fn fractions(shares: &Shares) -> (Vec<u128>, u128) {
    let den = match shares.rising_demand {
        U256::ZERO => 1,
        rising => u128::try_from(rising).unwrap(),
    };
    let nums = shares
        .slices
        .iter()
        .map(|slice| match *slice {
            Slice::Level(level) => u128::from(level) * den,
            Slice::Rising(demand) => u128::from(shares.spare) * demand,
        })
        .collect();
    (nums, den)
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

    /// A number from `low` to `high`, both included.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }

    /// An index below `len`.
    pub fn index_below(&mut self, len: usize) -> usize {
        to_index(self.below(u64::try_from(len).unwrap()))
    }

    /// A count from `low` to `high`, both included.
    pub fn count_between(&mut self, low: usize, high: usize) -> usize {
        low + self.index_below(high - low + 1)
    }

    /// A split of the pot among `recipients`: cuts at random places, so that some get nothing.
    pub fn split(&mut self, recipients: usize) -> Split {
        assert!((1..=MAX_RECIPIENTS).contains(&recipients));
        let mut cuts: Vec<u32> = (1..recipients)
            .map(|_| u32::try_from(self.below(u64::from(PERCENT) + 1)).unwrap())
            .collect();
        cuts.sort();
        cuts.push(PERCENT);
        let mut previous = 0;
        let mut out = Split::new();
        for cut in cuts {
            out.push(cut - previous).unwrap();
            previous = cut;
        }
        // Shuffle, so that the last recipient is not the one most often given the most.
        for k in (1..out.len()).rev() {
            let other = self.index_below(k + 1);
            out.swap(k, other);
        }
        out
    }
}
