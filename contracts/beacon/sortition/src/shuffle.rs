//! The swap-or-not shuffle (Hoang, Morris and Rogaway), as Ethereum's consensus layer uses it to
//! pick committees: `compute_shuffled_index`.
//!
//! It is a permutation of `0..count`, keyed by a seed, that tells where one index goes without
//! shuffling the rest. Each of its 90 rounds hashes a pivot, and pairs every index `i` with
//! `pivot - i`; a hashed bit for the pair says whether they swap. A round is its own inverse, so
//! running the rounds backwards undoes the shuffle: [`unshuffled`] finds the index that lands in a
//! position.
//!
//! A draw puts its candidates in the order they enrolled and shuffles them; the first `seats`
//! positions are seated. So exactly `seats` are drawn, and finding whether one candidate is, or
//! who holds one seat, takes 180 hashes, whatever the size of the pool.

use thruput_sdk::crypto::{SHA256Hash, sha256};

/// Rounds of the shuffle: Ethereum's `SHUFFLE_ROUND_COUNT`.
pub const ROUNDS: u8 = 90;

/// The position `index` lands in, in the shuffle of `0..count` keyed by `seed`.
pub fn shuffled(index: u32, count: u32, seed: &SHA256Hash) -> u32 {
    assert!(index < count);
    (0..ROUNDS).fold(index, |index, round| step(index, count, seed, round))
}

/// The index that lands in `position`: the shuffle, undone.
pub fn unshuffled(position: u32, count: u32, seed: &SHA256Hash) -> u32 {
    assert!(position < count);
    (0..ROUNDS)
        .rev()
        .fold(position, |index, round| step(index, count, seed, round))
}

// One round: swap `index` with its partner `pivot - index`, if the pair's bit says so.
fn step(index: u32, count: u32, seed: &SHA256Hash, round: u8) -> u32 {
    let (index, count) = (u64::from(index), u64::from(count));
    let mut input = [0u8; 37];
    input[..32].copy_from_slice(&**seed);
    input[32] = round;
    let pivot = u64::from_le_bytes(sha256(&input[..33])[..8].try_into().expect("8 bytes")) % count;
    let flip = (pivot + count - index) % count;
    // Both of the pair read the bit at the larger of the two.
    let position = index.max(flip);
    input[33..].copy_from_slice(&((position / 256) as u32).to_le_bytes());
    let source = sha256(&input);
    let byte = source[((position % 256) / 8) as usize];
    let swap = (byte >> (position % 8)) & 1 == 1;
    (if swap { flip } else { index }) as u32
}
