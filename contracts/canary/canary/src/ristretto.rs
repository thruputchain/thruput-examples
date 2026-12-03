//! Ristretto255: the prime-order group under Ed25519 keys. A logarithm here is an Ed25519 private
//! key's, so whoever takes this rung could sign as anyone with an Ed25519 key.
//!
//! The contract does no arithmetic in this group itself: the runtime's experimental
//! `ristretto255_msm` host call multiplies points, and validates every point it is given.

use thruput_sdk::crypto::{ristretto255_msm, sha256};
use thruput_sdk::{SHA256Hash, U256};

/// A compressed Ristretto255 point.
pub type Point = [u8; 32];

/// The standard generator.
pub const BASEPOINT: Point = [
    0xe2, 0xf2, 0xae, 0x0a, 0x6a, 0xbc, 0x4e, 0x71, 0xa8, 0x84, 0xa9, 0x61, 0xc5, 0x00, 0x51, 0x5f,
    0x58, 0xe3, 0x0b, 0x6a, 0xa5, 0x82, 0xdd, 0x8d, 0xb6, 0xa6, 0x59, 0x45, 0xe0, 0x8d, 0x2d, 0x76,
];

/// The group's order, ℓ = 2²⁵² + 27742317777372353535851937790883648493.
pub const ORDER: U256 = U256::from_be_bytes([
    0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x14, 0xde, 0xf9, 0xde, 0xa2, 0xf7, 0x9c, 0xd6, 0x58, 0x12, 0x63, 0x1a, 0x5c, 0xf5, 0xd3, 0xed,
]);

/// `k·point`, if `point` is a point and `k` is below [`ORDER`].
pub fn multiply(k: U256, point: &Point) -> Option<Point> {
    if k >= ORDER {
        return None;
    }
    // One term: the scalar, 32 bytes little-endian, then the point.
    let mut term = [0u8; 64];
    term[..32].copy_from_slice(&k.to_be_bytes());
    term[..32].reverse();
    term[32..].copy_from_slice(point);
    ristretto255_msm(&term).ok().map(|product| *product)
}

/// A point hashed from `seed`: the first `SHA-256(seed ‖ i)`, for `i` from 0, that is a point
/// once its top bit and bottom bit are cleared, which an encoding needs. Nobody picks it, so
/// nobody knows its logarithm.
///
/// About one in four such strings is a point. `None` after 256 tries, which happens with
/// probability under 2⁻¹⁰⁰.
pub fn hash_to_point(seed: &SHA256Hash) -> Option<Point> {
    let mut bytes = [0u8; 33];
    bytes[..32].copy_from_slice(&**seed);
    for counter in 0..=u8::MAX {
        bytes[32] = counter;
        let mut candidate = *sha256(&bytes);
        candidate[0] &= 0xfe;
        candidate[31] &= 0x7f;
        if multiply(U256::ONE, &candidate).is_some() {
            return Some(candidate);
        }
    }
    None
}

/// Whether `log` is the logarithm of `point`: below [`ORDER`], and `log·B = point` for the
/// standard generator `B`.
pub fn is_log(log: U256, point: &Point) -> bool {
    multiply(log, &BASEPOINT).is_some_and(|product| product == *point)
}
