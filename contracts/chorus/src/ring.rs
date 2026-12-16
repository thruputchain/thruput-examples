//! Linkable ring signatures over Ristretto255, checked with the runtime's MSM host call.
//!
//! A ring is a list of public keys, `P = x·G` for each member's secret key `x`. A member signs for
//! a motion without saying which key is theirs. The signature carries a *tag*, `T = x·H`, where
//! `H` is the motion's base point: a point hashed from the motion, so that nobody knows its
//! logarithm. A member's tag is the same every time they sign for that motion, so the contract
//! counts each tag once. Another motion has another base, and so another tag: the tags a member
//! leaves on two motions cannot be told to be theirs, or each other's, without their secret key.
//!
//! The signature is a ring of challenges: the linkable ring signature of Liu, Wei and Wong, in the
//! compact form Monero's documentation calls bLSAG. There the base is hashed from the ring or from
//! each key; here it is the motion's, so a tag links one member's approvals of one motion, and
//! nothing else. The signature proves that for some member `i`, one `x` gives both `P_i = x·G` and
//! `T = x·H`, without saying which `i`:
//!
//! ```text
//! sign, as member p with secret x, for a ring of n:
//!     T = x·H
//!     a random;  c[p+1] = h(a·G, a·H)
//!     for i = p+1, p+2, ... p-1 (mod n):
//!         s[i] random;  c[i+1] = h(s[i]·G + c[i]·P[i],  s[i]·H + c[i]·T)
//!     s[p] = a - c[p]·x  (mod l)
//!     signature: T, c[0], s[0..n]
//!
//! verify:
//!     c = c[0]
//!     for i in 0..n:  c = h(s[i]·G + c·P[i],  s[i]·H + c·T)
//!     accept if c == c[0]
//! ```
//!
//! At the signer's own index the ring closes: `s[p]·G + c[p]·P[p]` is `a·G` again, and
//! `s[p]·H + c[p]·T` is `a·H`, which is where the signer started. Without a secret key for some
//! member, no choice of `s` closes it. And with one, every member's step looks the same.
//!
//! `h` is SHA-256 of a prefix and the two points, cut to 252 bits so that every challenge is a
//! scalar below the group's order without reducing it. The prefix binds the ring to its network,
//! its contract, its motion, the ring's size and the tag: see [`prefix_preimage`].
//!
//! The contract does no arithmetic in the group itself. Each step is two calls to the
//! `ristretto255_msm` host call, which also checks every point and scalar it is given.

use thruput_sdk::crypto::{ristretto255_msm, sha256};
use thruput_sdk::{ContractAddress, SHA256Hash};

/// A compressed Ristretto255 point.
pub type Point = [u8; 32];

/// A Ristretto255 scalar: 32 bytes, little-endian, below the group's order.
pub type Scalar = [u8; 32];

/// The standard generator, `G`.
pub const BASEPOINT: Point = [
    0xe2, 0xf2, 0xae, 0x0a, 0x6a, 0xbc, 0x4e, 0x71, 0xa8, 0x84, 0xa9, 0x61, 0xc5, 0x00, 0x51, 0x5f,
    0x58, 0xe3, 0x0b, 0x6a, 0xa5, 0x82, 0xdd, 0x8d, 0xb6, 0xa6, 0x59, 0x45, 0xe0, 0x8d, 0x2d, 0x76,
];

/// The group's identity, which no key or tag may be: its key would be zero.
pub const IDENTITY: Point = [0; 32];

/// What an approval's challenges are bound to, before the motion's own fields.
pub const DOMAIN: &[u8] = b"thruput-examples/chorus/approval";

/// The bytes of [`prefix_preimage`]: the domain, three hashes or addresses, the ring's size and the
/// tag.
pub const PREFIX_PREIMAGE_BYTES: usize = DOMAIN.len() + 3 * 32 + 4 + 32;

/// The bytes the challenges' prefix hashes: [`DOMAIN`], the network's hash, the contract's
/// address, the motion's id, the ring's size (4 bytes, big-endian) and the tag.
///
/// The network and the contract keep an approval from being replayed anywhere else; the motion
/// keeps it from counting for another. The motion fixes its ring when it is proposed, so its id
/// and the ring's size name every key in the ring.
pub fn prefix_preimage(
    network: &SHA256Hash,
    chorus: &ContractAddress,
    motion: &SHA256Hash,
    ring: u32,
    tag: &Point,
) -> [u8; PREFIX_PREIMAGE_BYTES] {
    let mut bytes = [0u8; PREFIX_PREIMAGE_BYTES];
    let fields: [&[u8]; 6] = [
        DOMAIN,
        &**network,
        chorus.as_ref(),
        &**motion,
        &ring.to_be_bytes(),
        tag,
    ];
    let mut at = 0;
    for field in fields {
        bytes[at..at + field.len()].copy_from_slice(field);
        at += field.len();
    }
    bytes
}

/// The bytes of [`step_preimage`]: the prefix's hash and two points.
pub const STEP_PREIMAGE_BYTES: usize = 3 * 32;

/// The bytes one step of the ring hashes: the prefix's hash, then the step's two points, `s·G +
/// c·P` on the left and `s·H + c·T` on the right.
pub fn step_preimage(
    prefix: &SHA256Hash,
    left: &Point,
    right: &Point,
) -> [u8; STEP_PREIMAGE_BYTES] {
    let mut bytes = [0u8; STEP_PREIMAGE_BYTES];
    bytes[..32].copy_from_slice(&**prefix);
    bytes[32..64].copy_from_slice(left);
    bytes[64..].copy_from_slice(right);
    bytes
}

/// The challenge a digest makes: its first 252 bits, read little-endian. Every such number is
/// below the group's order, about 2^252.
pub fn challenge(digest: &[u8; 32]) -> Scalar {
    let mut c = *digest;
    c[31] &= 0x0f;
    c
}

/// Whether `c` has the shape [`challenge`] produces: its top four bits are clear.
fn is_challenge(c: &Scalar) -> bool {
    c[31] & 0xf0 == 0
}

/// `a·p + b·q`, if `a` and `b` are scalars and `p` and `q` are points.
fn combine(a: &Scalar, p: &Point, b: &Scalar, q: &Point) -> Option<Point> {
    // Each term is a scalar, 32 bytes little-endian, then a point.
    let mut terms = [0u8; 128];
    terms[..32].copy_from_slice(a);
    terms[32..64].copy_from_slice(p);
    terms[64..96].copy_from_slice(b);
    terms[96..].copy_from_slice(q);
    ristretto255_msm(&terms).ok().map(|sum| *sum)
}

/// Whether `bytes` are a point the host call accepts: one in its only encoding.
pub fn is_point(bytes: &Point) -> bool {
    // One term: the scalar 1, then the point.
    let mut term = [0u8; 64];
    term[0] = 1;
    term[32..].copy_from_slice(bytes);
    ristretto255_msm(&term).is_ok()
}

/// A point hashed from `seed`: the first `SHA-256(seed ‖ i)`, for `i` from 0, that is a point once
/// its top bit and bottom bit are cleared, as an encoding needs. Nobody picks it, so nobody knows
/// its logarithm.
///
/// `None` after 256 tries, which happens with probability under 2^-100.
pub fn hash_to_point(seed: &SHA256Hash) -> Option<Point> {
    let mut bytes = [0u8; 33];
    bytes[..32].copy_from_slice(&**seed);
    for counter in 0..=u8::MAX {
        bytes[32] = counter;
        let mut candidate = *sha256(&bytes);
        candidate[0] &= 0xfe;
        candidate[31] &= 0x7f;
        if is_point(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Whether `responses` and `first_challenge` close the ring of `members` with tag `tag` on base
/// `base`, under the prefix whose hash is `prefix`: see the [module docs](self).
///
/// `members` must yield exactly one key per response; the caller checks the counts.
pub fn verify(
    prefix: &SHA256Hash,
    base: &Point,
    tag: &Point,
    first_challenge: &Scalar,
    responses: &[Scalar],
    members: impl Iterator<Item = Point>,
) -> bool {
    if *tag == IDENTITY || !is_challenge(first_challenge) {
        return false;
    }
    let mut c = *first_challenge;
    for (key, s) in members.zip(responses) {
        // The host call refuses a response that is not a scalar, and a tag that is not a point.
        let (Some(left), Some(right)) =
            (combine(s, &BASEPOINT, &c, &key), combine(s, base, &c, tag))
        else {
            return false;
        };
        c = challenge(&sha256(&step_preimage(prefix, &left, &right)));
    }
    c == *first_challenge
}
