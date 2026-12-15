//! The dictionary: a Merkle tree of every word a crossword accepts, of which the contract stores
//! only the root.
//!
//! A word's leaf is the SHA-256 of [`WORD_DOMAIN`] and its letters. A node is the SHA-256 of its
//! two children, the smaller first, so a proof is just the siblings on the way up, with no record
//! of which side each is on. A leaf hashes at most `31 + 16` bytes and a node 64, so no leaf can
//! pass for a node.
//!
//! A client builds the tree from the word list the crossword was started with, and sends the
//! proof for its word with each placement.

use crate::grid::{MAX_LEN, Word};
use thruput_sdk::crypto::sha256;
use thruput_sdk::*;

/// Tags a word's leaf as one of this example's dictionaries.
pub const WORD_DOMAIN: &[u8] = b"thruput-examples/crossword/word";

/// The most siblings in a proof: enough for 2²⁴ words, many more than any language has.
pub const MAX_PROOF: u32 = 24;

/// A word's proof: the siblings from its leaf up to the root.
pub type Proof = VecM<SHA256Hash, MAX_PROOF>;

/// A word's leaf.
pub fn leaf(word: &Word) -> SHA256Hash {
    let word = word.as_slice();
    let mut bytes = [0u8; WORD_DOMAIN.len() + MAX_LEN as usize];
    let len = WORD_DOMAIN.len() + word.len();
    bytes[..WORD_DOMAIN.len()].copy_from_slice(WORD_DOMAIN);
    bytes[WORD_DOMAIN.len()..len].copy_from_slice(word);
    sha256(&bytes[..len])
}

/// The node above `a` and `b`, in either order.
pub fn node(a: &SHA256Hash, b: &SHA256Hash) -> SHA256Hash {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let mut bytes = [0u8; 64];
    bytes[..32].copy_from_slice(low.as_ref());
    bytes[32..].copy_from_slice(high.as_ref());
    sha256(&bytes)
}

/// The root that a word's leaf, `word_leaf`, and its `proof` lead to.
pub fn root(word_leaf: SHA256Hash, proof: &[SHA256Hash]) -> SHA256Hash {
    proof
        .iter()
        .fold(word_leaf, |hash, sibling| node(&hash, sibling))
}
