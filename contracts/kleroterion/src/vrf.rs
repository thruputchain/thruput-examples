//! A verifiable random function on Ristretto255, in the style of RFC 9381's ECVRF.
//!
//! A juror's key is `Y = x·B`, for the standard generator `B` and a secret scalar `x`. Each round
//! of a dispute has a base point `H`, hashed so that nobody knows its logarithm. The juror's
//! output for the round is the SHA-256 of `Γ = x·H`. Computing `Γ` takes `x`, so nobody but the
//! juror can tell whether the round draws them. Once they say so, a proof shows that `Γ` and `Y`
//! have one logarithm, base `H` and base `B`: a Chaum–Pedersen proof, made non-interactive by
//! hashing. So the output is the only one the juror could have, and they cannot pick another.
//!
//! The contract does no group arithmetic itself: the runtime's experimental `ristretto255_msm`
//! host call multiplies points, and validates every point and scalar it is given.

use thruput_sdk::crypto::{ristretto255_msm, sha256};
use thruput_sdk::types::Ristretto255Point;
use thruput_sdk::*;

/// A compressed Ristretto255 point.
pub type Point = [u8; 32];

/// The standard generator, `B`.
pub const BASEPOINT: Point = [
    0xe2, 0xf2, 0xae, 0x0a, 0x6a, 0xbc, 0x4e, 0x71, 0xa8, 0x84, 0xa9, 0x61, 0xc5, 0x00, 0x51, 0x5f,
    0x58, 0xe3, 0x0b, 0x6a, 0xa5, 0x82, 0xdd, 0x8d, 0xb6, 0xa6, 0x59, 0x45, 0xe0, 0x8d, 0x2d, 0x76,
];

/// The identity's encoding: the key of the secret 0, whose outputs anyone can compute.
pub const IDENTITY: Point = [0; 32];

/// Tags the hash a proof's challenge is cut from.
pub const CHALLENGE_DOMAIN: &[u8] = b"thruput-examples/kleroterion/challenge";

/// Tags the hash of `Γ` that is the output.
pub const OUTPUT_DOMAIN: &[u8] = b"thruput-examples/kleroterion/output";

/// A proof that `gamma` is `x·H`, for the `x` of the key `x·B`.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Proof {
    /// `Γ = x·H`, the point the output is hashed from.
    pub gamma: Point,
    /// The challenge `c`, 16 bytes little-endian: RFC 9381's size.
    pub challenge: [u8; 16],
    /// The response `s = k − c·x` modulo the group's order, 32 bytes little-endian.
    pub response: [u8; 32],
}

/// `a·p + b·q`, if `a` and `b` are canonical scalars, little-endian, and `p` and `q` are points.
fn combine(a: &[u8; 32], p: &Point, b: &[u8; 32], q: &Point) -> Option<Point> {
    // Two terms, each a scalar and then a point.
    let mut terms = [0u8; 128];
    terms[..32].copy_from_slice(a);
    terms[32..64].copy_from_slice(p);
    terms[64..96].copy_from_slice(b);
    terms[96..].copy_from_slice(q);
    ristretto255_msm(&terms)
        .ok()
        .map(Ristretto255Point::into_inner)
}

/// The challenge for a proof by `owner`'s key: the first 16 bytes of the SHA-256 of
/// [`CHALLENGE_DOMAIN`], then the owner's address, the key, the base, `Γ`, and the prover's two
/// commitments `U = k·B` and `V = k·H`, 32 bytes each.
///
/// The owner is in the hash so that nobody can take a juror's proof and send it as their own.
pub fn challenge(
    owner: &ContractAddress,
    key: &Point,
    base: &Point,
    gamma: &Point,
    u: &Point,
    v: &Point,
) -> [u8; 16] {
    let mut bytes = [0u8; CHALLENGE_DOMAIN.len() + 6 * 32];
    bytes[..CHALLENGE_DOMAIN.len()].copy_from_slice(CHALLENGE_DOMAIN);
    let fields: [&[u8]; 6] = [owner.as_ref(), key, base, gamma, u, v];
    for (i, field) in fields.iter().enumerate() {
        let at = CHALLENGE_DOMAIN.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    let digest = sha256(&bytes);
    let mut challenge = [0u8; 16];
    challenge.copy_from_slice(&digest[..16]);
    challenge
}

/// The output of `gamma`: the SHA-256 of [`OUTPUT_DOMAIN`] and `gamma`.
pub fn output(gamma: &Point) -> SHA256Hash {
    let mut bytes = [0u8; OUTPUT_DOMAIN.len() + 32];
    bytes[..OUTPUT_DOMAIN.len()].copy_from_slice(OUTPUT_DOMAIN);
    bytes[OUTPUT_DOMAIN.len()..].copy_from_slice(gamma);
    sha256(&bytes)
}

/// Check `proof` that `owner`'s `key` gives `proof.gamma` on `base`, and return its output.
///
/// The verifier recomputes the prover's commitments as `U = s·B + c·Y` and `V = s·H + c·Γ`,
/// which are `k·B` and `k·H` only if `Γ` has `Y`'s logarithm, and checks that they hash to `c`.
/// Two host calls of two terms each.
pub fn verify(
    owner: &ContractAddress,
    key: &Point,
    base: &Point,
    proof: &Proof,
) -> Option<SHA256Hash> {
    let mut c = [0u8; 32];
    c[..16].copy_from_slice(&proof.challenge);
    let u = combine(&proof.response, &BASEPOINT, &c, key)?;
    let v = combine(&proof.response, base, &c, &proof.gamma)?;
    let expected = challenge(owner, key, base, &proof.gamma, &u, &v);
    (expected == proof.challenge).then(|| output(&proof.gamma))
}

/// A point hashed from `seed`: the first `SHA-256(seed ‖ i)`, for `i` from 0, that is a point
/// once its top bit and bottom bit are cleared, which an encoding needs. Nobody picks it, so
/// nobody knows its logarithm. The Canary example hashes its Ristretto255 rung the same way.
///
/// About one in four such strings is a point. `None` after 256 tries, which happens with
/// probability under 2⁻¹⁰⁰.
pub fn hash_to_point(seed: &SHA256Hash) -> Option<Point> {
    // The scalar 1, little-endian, to check a candidate is a point by multiplying it.
    let mut term = [0u8; 64];
    term[0] = 1;
    let mut bytes = [0u8; 33];
    bytes[..32].copy_from_slice(&**seed);
    for counter in 0..=u8::MAX {
        bytes[32] = counter;
        let mut candidate = *sha256(&bytes);
        candidate[0] &= 0xfe;
        candidate[31] &= 0x7f;
        term[32..].copy_from_slice(&candidate);
        if ristretto255_msm(&term).is_ok() {
            return Some(candidate);
        }
    }
    None
}

/// The threshold at which `seats` seats draw `panel` jurors on average: each is drawn with
/// probability `panel / seats`, as a fraction of 2⁶⁴. Every seat is drawn when there are no more
/// seats than the panel.
pub fn threshold(panel: u32, seats: u64) -> u64 {
    if seats <= u64::from(panel) {
        return u64::MAX;
    }
    // Past the early return, the panel is below the seats, so the quotient is below 2⁶⁴.
    ((u128::from(panel) << 64) / u128::from(seats)) as u64
}

/// Whether `output` draws its juror at `threshold`: its first 8 bytes, big-endian, are below it.
pub fn is_drawn(output: &SHA256Hash, threshold: u64) -> bool {
    let mut head = [0u8; 8];
    head.copy_from_slice(&output[..8]);
    u64::from_be_bytes(head) < threshold
}
